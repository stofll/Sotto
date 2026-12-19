//! Windows-only helpers for paste: capture/restore foreground HWND, release
//! stuck modifier keys, verify clipboard writes.
//!
//! All public items are `cfg(windows)`; the module is empty on macOS/Linux.
//! Hotkey handler and paste pipeline run in different threads (hotkey-handler
//! thread vs. the delivery thread), so the captured HWND lives in a
//! process-wide `Mutex` — NOT a `thread_local`.

#![cfg(windows)]

use std::sync::Mutex;

use windows_sys::Win32::Foundation::{HGLOBAL, HWND};
use windows_sys::Win32::System::DataExchange::GetClipboardData;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, OpenClipboard};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD,
    KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_CONTROL,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsWindow, SetForegroundWindow,
};

/// Win32 clipboard format for Unicode text. Declared as a local constant
/// rather than imported from `Win32::System::Ole` to avoid pulling in the
/// full OLE/COM feature surface just for one `#define`. The numeric value
/// (13) has been stable since Windows 2000 and is part of the Win32 ABI.
const CF_UNICODETEXT: u32 = 13;

/// Process-wide storage for the captured target HWND. Hotkey handler and
/// paste pipeline run in different threads (hotkey-handler thread vs. the
/// delivery thread), so a `thread_local` would not
/// work — capture writes from one thread, paste reads from another.
static CAPTURED: Mutex<Option<HWND>> = Mutex::new(None);

/// All modifier VKs the production `release_stuck_modifiers` iterates
/// over. `keybd_event` takes `bVk: u8` but windows-sys 0.52 exports VK
/// constants as `VIRTUAL_KEY` (a `u16` alias), so we cast at the call
/// site (`vk as u8`).
const MODIFIER_VKS: [VIRTUAL_KEY; 11] = [
    VK_CONTROL,
    VK_LCONTROL,
    VK_RCONTROL,
    VK_SHIFT,
    VK_MENU,
    VK_LMENU,
    VK_RMENU,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN,
];

/// Snapshot the foreground window's HWND into the process-wide `Mutex`.
/// Returns `None` if there is no foreground window (e.g. service session
/// or test environment with no focused UI).
///
/// Called from the hotkey handler at the moment of Press so the paste
/// pipeline can restore focus to the user's window after the recording
/// session ends. On macOS this is a no-op (no alternative focus-tracking
/// mechanism needed — `enigo` operates on the active app directly).
pub fn capture_target_hwnd() -> Option<HWND> {
    // SAFETY: argument-free query, callable from any thread; the returned
    // handle is only ever passed back to Win32, never dereferenced.
    let hwnd = unsafe { GetForegroundWindow() };
    // `windows-sys 0.52` exports `HWND` as `isize`; null is `0`.
    // (Newer `windows-sys` versions wrap HWND in a pointer type with
    // `.is_null()`; the runtime check is identical either way.)
    if hwnd == 0 {
        return None;
    }
    *crate::mutex_recover::lock(&CAPTURED) = Some(hwnd);
    Some(hwnd)
}

/// Read-only accessor for the captured HWND. Returns `None` if either no
/// snapshot has been taken yet or `clear_captured_hwnd` was called.
pub fn get_captured_hwnd() -> Option<HWND> {
    *crate::mutex_recover::lock(&CAPTURED)
}

/// Centre point of the captured window, in physical screen coordinates.
///
/// Used to decide which monitor the recording overlay belongs on: the
/// overlay should appear where the user is looking, which is the window
/// they are about to dictate into — not necessarily the primary display.
///
/// `None` when nothing was captured (recording started from the in-app
/// button rather than the hotkey) or the window has since gone away, which
/// leaves the caller on its existing fallback.
pub fn captured_window_center() -> Option<(f64, f64)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let hwnd = get_captured_hwnd()?;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // Zero means the window is gone — a stale HWND from a closed window is
    // exactly the case this guards.
    //
    // SAFETY: `rect` is a live, fully initialised `RECT` and the callee
    // writes no more than that. A stale handle is a correctness problem —
    // Windows reuses HWND values, so it can name someone else's window —
    // but never a memory-safety one: it is an index, not a pointer.
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return None;
    }
    Some((
        f64::from(rect.left) + f64::from(rect.right - rect.left) / 2.0,
        f64::from(rect.top) + f64::from(rect.bottom - rect.top) / 2.0,
    ))
}

/// Drop the captured HWND. Called on the cancel path so a cancelled
/// recording does not leak a stale HWND into the next session.
pub fn clear_captured_hwnd() {
    *crate::mutex_recover::lock(&CAPTURED) = None;
}

fn validate_paste_target(hwnd: HWND) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetWindowLongW, ES_READONLY, GWL_STYLE,
    };
    let mut name = [0u16; 64];
    // SAFETY: Win32 validates the handle and writes at most name.len() units.
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) };
    let class = String::from_utf16_lossy(&name[..len as usize]).to_ascii_lowercase();
    // Custom editors and browsers can accept paste without a native caret.
    let edit = class == "edit" || class.starts_with("richedit");
    if matches!(class.as_str(), "" | "button" | "static" | "progman" | "workerw" | "shell_traywnd")
        // SAFETY: GWL_STYLE reads only the control's style bits.
        || (edit && unsafe { GetWindowLongW(hwnd, GWL_STYLE) } & ES_READONLY != 0)
    {
        return Err(crate::ui_text::t("Выберите поле для ввода текста."));
    }
    Ok(())
}

pub fn check_paste_focus(expected: Option<HWND>) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetGUIThreadInfo, GUITHREADINFO, GUI_INMENUMODE,
    };
    // SAFETY: all fields are numeric. Thread zero queries the foreground queue.
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    if unsafe { GetGUIThreadInfo(0, &mut info) } == 0
        || info.hwndActive == 0
        || expected.is_some_and(|hwnd| hwnd != info.hwndActive)
        || info.flags & GUI_INMENUMODE != 0
    {
        return Err(crate::ui_text::t("Выберите поле для ввода текста."));
    }
    validate_paste_target(info.hwndFocus)
}

/// Restore the dictation target without injecting Alt, which activates menu
/// access keys in editors such as Notepad. Refuse to paste into another app
/// when Windows denies the foreground request. Returns whether focus changed.
fn force_focus(hwnd: HWND) -> Result<bool, String> {
    // SAFETY: IsWindow only queries the handle.
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return Err("paste target no longer exists".into());
    }
    // SAFETY: Win32 validates these opaque handles; no pointers are dereferenced.
    unsafe {
        if GetForegroundWindow() == hwnd {
            return Ok(false);
        }
        SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            // Where the text can be found instead is the caller's to say:
            // a preserving paste puts the old clipboard back.
            return Err("could not restore paste target focus".into());
        }
    }
    Ok(true)
}

pub fn prepare_paste_target(hwnd: HWND, clipboard_confirmed: bool) -> Result<(), String> {
    let restored = force_focus(hwnd)?;
    let released = release_stuck_modifiers();
    if needs_paste_delay(clipboard_confirmed, restored, released) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    check_paste_focus(Some(hwnd))
}

fn needs_paste_delay(clipboard_confirmed: bool, restored: bool, released: bool) -> bool {
    !clipboard_confirmed || restored || released
}

/// `V`. Hardcoded rather than imported because windows-sys does not
/// export letter VKs (they are just their ASCII codepoints).
const VK_V: VIRTUAL_KEY = 0x56;

/// Build one keyboard `INPUT` record for `SendInput`.
fn key_input(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Synthesize Ctrl+V via `SendInput` using RAW virtual-key codes.
///
/// Use raw virtual keys because
/// enigo cannot do this correctly under a non-Latin keyboard layout.
/// `enigo::Key::Unicode('v')` resolves the key through `VkKeyScanW`
/// against the FOREGROUND WINDOW's layout; with a Russian layout active
/// there is no `v` to find, so enigo logs "Unable to enter the key as a
/// virtual key / Falling back to entering it as text" and injects the
/// literal character with `KEYEVENTF_UNICODE` instead.
///
/// That fallback is doubly wrong. `queue_char` emits a complete
/// down+up pair per call, and `queue_key` routes BOTH the Press and the
/// Release call into it, so one logical Ctrl+V became two whole
/// character injections. Apps that treat Ctrl + a `v` character as the
/// paste accelerator (Telegram/Qt) pasted twice; apps that ignore
/// synthetic unicode for accelerators (terminals) pasted nothing. It
/// only ever worked with a Latin layout in front.
///
/// Virtual-key codes are layout-independent, so this path behaves the
/// same whichever layout the target window has. Scan codes are filled
/// in from `MapVirtualKeyW` — the VK→VSC mapping is positional and
/// identical across layouts — because some targets read the scan code
/// rather than the VK.
///
/// Returns `Err` when `SendInput` injects fewer events than requested,
/// including when UIPI blocks injection.
pub fn send_ctrl_v_sendinput() -> Result<(), String> {
    send_ctrl_v_with(|inputs| {
        // SAFETY: the count and pointer come from the same live INPUT slice.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        }
    })
}

fn send_ctrl_v_with(mut send: impl FnMut(&[INPUT]) -> u32) -> Result<(), String> {
    // SAFETY: `MapVirtualKeyW` is a pure VK→scan-code lookup with no
    // pointer arguments.
    let ctrl_scan = unsafe { MapVirtualKeyW(VK_CONTROL as u32, MAPVK_VK_TO_VSC) } as u16;
    let v_scan = unsafe { MapVirtualKeyW(VK_V as u32, MAPVK_VK_TO_VSC) } as u16;

    let inputs = [
        key_input(VK_CONTROL, ctrl_scan, 0),
        key_input(VK_V, v_scan, 0),
        key_input(VK_V, v_scan, KEYEVENTF_KEYUP),
        key_input(VK_CONTROL, ctrl_scan, KEYEVENTF_KEYUP),
    ];
    let sent = send(&inputs);
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        // Release only keys left down by the accepted prefix. Never repeat V-down.
        match sent {
            1 | 3 => _ = send(&inputs[3..]),
            2 => _ = send(&inputs[2..]),
            _ => {}
        }
        Err(format!(
            "SendInput injected {sent}/{} events (UIPI block?)",
            inputs.len()
        ))
    }
}

/// Synthesize a single Enter press via `SendInput`.
///
/// Used by the auto-submit setting to send the dictated text on: a chat
/// window or a search box needs Enter after the paste, and reaching for the
/// keyboard is exactly what dictation is meant to avoid.
///
/// Same raw-VK approach as [`send_ctrl_v_sendinput`], for the same reason —
/// nothing here may depend on the foreground window's keyboard layout. Enter
/// is layout-invariant either way, but the failure mode (a partial
/// `SendInput` under UIPI) is worth reporting identically.
pub fn send_enter_sendinput() -> Result<(), String> {
    // SAFETY: pure VK→scan-code lookup, no pointers involved.
    let scan = unsafe { MapVirtualKeyW(VK_RETURN as u32, MAPVK_VK_TO_VSC) } as u16;
    let inputs = [
        key_input(VK_RETURN, scan, 0),
        key_input(VK_RETURN, scan, KEYEVENTF_KEYUP),
    ];
    // SAFETY: `inputs` is a live array, and both the count and the struct
    // size passed alongside it are derived from that array — a mismatched
    // `cbSize` is the documented way to make `SendInput` read wrong.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(format!(
            "SendInput injected {sent}/{} events (UIPI block?)",
            inputs.len()
        ))
    }
}

/// Release held modifiers and report whether any key-up events were queued.
///
/// Rationale: if the user is holding (say) Shift when a paste failure
/// cancels mid-flight, Shift stays "logically down" in the OS. Without
/// this release the next text input is silently shifted — a subtle but
/// catastrophic UX bug. Iterating every modifier VK guarantees none
/// remain stuck regardless of which side of the keyboard the user was
/// pressing.
pub fn release_stuck_modifiers() -> bool {
    let mut released = false;
    // SAFETY: keybd_event takes only scalar arguments.
    unsafe {
        for vk in MODIFIER_VKS.iter().copied() {
            // Do not send unsolicited Alt releases to the target menu.
            if GetAsyncKeyState(vk as i32) < 0 {
                keybd_event(vk as u8, 0, KEYEVENTF_KEYUP, 0);
                released = true;
            }
        }
    }
    released
}

/// Decode only complete UTF-16 units through the first terminator. GlobalSize
/// can include trailing padding, or a foreign block can be missing its NUL.
fn clipboard_text_matches(bytes: &[u8], expected: &str) -> bool {
    let (units, _) = bytes.as_chunks::<2>();
    let Some(end) = units.iter().position(|pair| *pair == [0, 0]) else {
        return false;
    };
    let text = units[..end].iter().copied().map(u16::from_le_bytes);
    char::decode_utf16(text)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .eq(expected.chars())
}

/// Read the current clipboard text and compare it to `expected`.
///
/// This answers exactly one question: "is `expected` on the clipboard
/// right now?" It is NOT a paste-success test. Ctrl+V does not modify
/// the clipboard, so this returns `true` after a paste that landed AND
/// after a paste that was swallowed. Its only correct use is verifying
/// our OWN write (`copy_to_clipboard`) took effect before we send the
/// keystroke — see `wait_for_clipboard_write`.
///
/// Returns `false` on every error path — clipboard unavailable, format
/// mismatch, parse failure, lock contention. Note that a `false` from
/// lock contention says nothing about the clipboard's contents: another
/// process (commonly the paste target itself, or a clipboard manager)
/// simply had it open at that instant.
///
/// The text itself is read under a bound derived from `GlobalSize`, not
/// up to the first NUL: a foreign process owns that buffer. A block too
/// small to hold one UTF-16 unit and a block with no NUL inside it both
/// yield `false`.
pub fn clipboard_contains(expected: &str) -> bool {
    // SAFETY: the clipboard is opened before any of these calls and closed
    // on the way out; the handle is only used while it is open and locked,
    // and the one raw read is bounded by `GlobalSize` (see below).
    unsafe {
        // A null owner is sufficient for readback.
        if OpenClipboard(0) == 0 {
            return false;
        }
        let result = match GetClipboardData(CF_UNICODETEXT) {
            0 => false,
            handle => {
                // CF_UNICODETEXT is a global memory block.
                let hg = handle as HGLOBAL;
                let ptr = GlobalLock(hg) as *const u8;
                if ptr.is_null() {
                    false
                } else {
                    // SAFETY: GlobalSize reports the locked allocation in bytes.
                    // Keep the entire view inside the lock, including the comparison.
                    let bytes = std::slice::from_raw_parts(ptr, GlobalSize(hg));
                    let matched = clipboard_text_matches(bytes, expected);
                    // Balance the GlobalLock. The lock count is per-handle
                    // and persists after CloseClipboard, so skipping this
                    // leaks a lock on every single readback.
                    GlobalUnlock(hg);
                    matched
                }
            }
        };
        let _ = CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_paste_only_releases_keys_left_down() {
        for (sent, expected) in [
            (0, vec![]),
            (1, vec![VK_CONTROL]),
            (2, vec![VK_V, VK_CONTROL]),
            (3, vec![VK_CONTROL]),
            (4, vec![]),
        ] {
            let mut first = true;
            let mut released = Vec::new();
            let result = send_ctrl_v_with(|events| {
                if first {
                    first = false;
                    return sent;
                }
                for event in events {
                    // SAFETY: the shortcut is built entirely with key_input.
                    let key = unsafe { event.Anonymous.ki };
                    assert_eq!(key.dwFlags, KEYEVENTF_KEYUP);
                    released.push(key.wVk);
                }
                events.len() as u32
            });
            assert_eq!(result.is_ok(), sent == 4);
            assert_eq!(released, expected);
        }
    }

    #[test]
    fn paste_rejects_non_editable_native_controls() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, ES_READONLY, HWND_MESSAGE,
        };
        for (class, style, accepts) in [
            ("Edit", 0, true),
            ("Edit", ES_READONLY as u32, false),
            ("Button", 0, false),
        ] {
            let name: Vec<_> = class.encode_utf16().chain([0]).collect();
            // SAFETY: private message-only controls never take focus or receive input.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    name.as_ptr(),
                    std::ptr::null(),
                    style,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    0,
                    0,
                    std::ptr::null(),
                )
            };
            assert_ne!(hwnd, 0);
            let allowed = validate_paste_target(hwnd).is_ok();
            // SAFETY: created above on this thread.
            unsafe { DestroyWindow(hwnd) };
            assert_eq!(allowed, accepts, "{class} style {style}");
        }
    }

    #[test]
    fn only_a_confirmed_paste_into_an_unchanged_target_can_skip_settling() {
        assert!(!needs_paste_delay(true, false, false));
        assert!(needs_paste_delay(false, false, false));
        assert!(needs_paste_delay(true, true, false));
        assert!(needs_paste_delay(true, false, true));
        assert!(needs_paste_delay(true, true, true));
    }

    #[test]
    fn focus_restoration_rejects_null_and_non_window_handles() {
        // SAFETY: only query the desktop handle, never try to focus it.
        let desktop = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert!(validate_paste_target(desktop).is_ok());
        // HWND_MESSAGE is a special parent value, never a focusable window.
        for handle in [0, windows_sys::Win32::UI::WindowsAndMessaging::HWND_MESSAGE] {
            assert!(validate_paste_target(handle).is_err());
            assert!(force_focus(handle).is_err());
        }
    }

    #[test]
    fn a_missing_paste_target_is_rejected_even_with_confirmed_text() {
        assert!(prepare_paste_target(0, true).is_err());
    }

    /// Regression guard: a refactor that drops any modifier VK from
    /// `MODIFIER_VKS` would leave that key "stuck" on the user's
    /// keyboard after every paste — catastrophic. This test asserts the
    /// production array still covers every documented modifier constant.
    #[test]
    fn modifier_vks_covers_all_modifiers() {
        for vk in [
            VK_CONTROL, VK_SHIFT, VK_MENU, VK_LMENU, VK_RMENU, VK_LSHIFT, VK_RSHIFT, VK_LWIN,
            VK_RWIN,
        ] {
            assert!(MODIFIER_VKS.contains(&vk), "missing modifier VK 0x{:X}", vk);
        }
    }

    /// `SendInput` silently injects nothing when `cbSize` does not match
    /// the real `INPUT` layout — no error, no events, just a paste that
    /// never happens. The same class of bug bit the legacy Python
    /// implementation (32 bytes passed for a 40-byte struct). Pin the
    /// size so a windows-sys bump that changes the layout fails here
    /// instead of in the field.
    #[test]
    fn input_struct_is_the_size_sendinput_expects() {
        assert_eq!(std::mem::size_of::<INPUT>(), 40, "x64 INPUT is 40 bytes");
    }

    /// The whole point of Strategy 1 is that it does NOT go through the
    /// keyboard layout: `VK_V` must stay a raw virtual-key code, never a
    /// character lookup. A layout-dependent variant broke pasting under
    /// the Russian layout (duplicate paste in Qt apps, no paste at all in
    /// terminals).
    #[test]
    fn ctrl_v_uses_raw_virtual_key_codes() {
        assert_eq!(VK_V, 0x56, "VK_V is the ASCII codepoint of 'V'");
        let input = key_input(VK_V, 0x2F, KEYEVENTF_KEYUP);
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        // SAFETY: we just built this union as the keyboard variant.
        let ki = unsafe { input.Anonymous.ki };
        assert_eq!(ki.wVk, VK_V);
        assert_eq!(ki.wScan, 0x2F);
        assert_eq!(ki.dwFlags, KEYEVENTF_KEYUP);
    }

    /// Scan-code resolution must work regardless of the active layout —
    /// VK→VSC is positional. A zero here would mean we send a scan code
    /// of 0 to targets that read it instead of the VK.
    #[test]
    fn vk_to_scan_code_resolves_for_ctrl_and_v() {
        let ctrl_scan = unsafe { MapVirtualKeyW(VK_CONTROL as u32, MAPVK_VK_TO_VSC) };
        let v_scan = unsafe { MapVirtualKeyW(VK_V as u32, MAPVK_VK_TO_VSC) };
        assert_ne!(ctrl_scan, 0, "VK_CONTROL must map to a scan code");
        assert_ne!(v_scan, 0, "VK_V must map to a scan code");
    }

    /// Exercises the `CAPTURED` Mutex round-trip directly — we cannot
    /// call `capture_target_hwnd` without a real foreground window, but
    /// the read/write/clear contract is the same code path that the
    /// production caller hits.
    #[test]
    fn capture_then_get_returns_same_hwnd() {
        clear_captured_hwnd();
        assert_eq!(get_captured_hwnd(), None);

        let fake_hwnd = 0xDEAD_BEEF_usize as HWND;
        *CAPTURED.lock().unwrap() = Some(fake_hwnd);
        assert_eq!(get_captured_hwnd(), Some(fake_hwnd));

        clear_captured_hwnd();
        assert_eq!(get_captured_hwnd(), None);
    }

    /// Sanity check: VK constants are `VIRTUAL_KEY = u16` in
    /// windows-sys 0.52 — the production `keybd_event(vk as u8, ...)`
    /// cast would silently truncate or fail to compile if that ever
    /// changes. Assert the type at the test site so the refactor would
    /// fail here first.
    #[test]
    fn vk_alias_is_u16_in_windows_sys_0_52() {
        // `VIRTUAL_KEY` is a type alias for `u16`; this compile-time
        // assignment would fail at the binding if the underlying type
        // were ever widened to `u32`.
        let _typed: u16 = VK_SHIFT;
        // And the const itself is u16.
        let _also_typed: VIRTUAL_KEY = VK_SHIFT;
    }

    #[test]
    fn readback_requires_a_terminator_and_an_exact_text_match() {
        let expected = "caf\u{e9}\r\n\u{1f642}";
        let mut bytes: Vec<_> = expected.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(!clipboard_text_matches(&bytes, expected));
        bytes.push(0);
        assert!(!clipboard_text_matches(&bytes, expected));
        bytes.push(0);
        assert!(clipboard_text_matches(&bytes, expected));
        bytes.extend([1, 0, 0, 0]);
        assert!(clipboard_text_matches(&bytes, expected));
        assert!(!clipboard_text_matches(&bytes, "caf\u{e9}"));
        assert!(!clipboard_text_matches(&bytes, "caf\u{e9}\n\u{1f642}"));
        assert!(!clipboard_text_matches(&bytes, &format!("{expected}!")));
    }

    #[test]
    fn readback_distinguishes_empty_text_from_an_unreadable_block() {
        assert!(!clipboard_text_matches(&[], ""));
        assert!(!clipboard_text_matches(&[0], ""));
        assert!(clipboard_text_matches(&[0, 0], ""));
        assert!(!clipboard_text_matches(&[0, 0], "x"));
        assert!(clipboard_text_matches(&[0, 0xd8, 0, 0], "\u{fffd}"));
    }
}
