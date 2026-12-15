//! Lazy native input triggers for standalone right-side modifiers and extra
//! mouse buttons, which OS global-shortcut APIs cannot register.
//!
//! No listener runs when the user selects a standard keyboard shortcut.
//! - Windows: `RegisterRawInputDevices(RIDEV_INPUTSINK)` for right modifiers
//!   (no `WH_KEYBOARD_LL`), lazy `WH_MOUSE_LL` only for extra mouse buttons so
//!   Mouse4/Mouse5 clicks do not navigate Back/Forward in browsers.
//! - macOS: `CGEventTap` gated on Accessibility permission.
//! - X11: XInput2 for right modifiers and passive grabs for extra buttons.
//! - Other platforms: rejected cleanly.

use std::sync::{LazyLock, Mutex};
#[cfg(any(windows, target_os = "macos", test))]
use std::time::{Duration, Instant};

use tauri::AppHandle;

use crate::state::AppState;

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
use super::{capturing, hotkey_do_stop};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NativeTrigger {
    RightCtrl,
    RightAlt,
    RightCmd,
    MouseMiddle,
    Mouse4,
    Mouse5,
}

impl NativeTrigger {
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "rctrl" | "rightctrl" | "rightcontrol" | "controlright" => Some(Self::RightCtrl),
            "ralt" | "rightalt" | "roption" | "rightoption" | "altright" => Some(Self::RightAlt),
            "rcmd" | "rightcmd" | "rightcommand" | "rightmeta" | "rightsuper" | "metaright" => {
                Some(Self::RightCmd)
            }
            "mousemiddle" | "middleclick" | "mouse3" => Some(Self::MouseMiddle),
            "mouse4" | "mouseback" | "xbutton1" => Some(Self::Mouse4),
            "mouse5" | "mouseforward" | "xbutton2" => Some(Self::Mouse5),
            _ => None,
        }
    }

    #[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
    pub const fn is_mouse(self) -> bool {
        matches!(self, Self::MouseMiddle | Self::Mouse4 | Self::Mouse5)
    }

    pub fn supported_on_current_platform(self) -> bool {
        #[cfg(windows)]
        {
            !matches!(self, Self::RightCmd)
        }
        #[cfg(target_os = "macos")]
        {
            let _ = self;
            true
        }
        #[cfg(target_os = "linux")]
        {
            !crate::linux_input::wayland() && !matches!(self, Self::RightCmd)
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = self;
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
pub(crate) enum TriggerEvent {
    Down,
    ChordDown,
    Up,
    Interrupted,
    OtherInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
pub(crate) enum TriggerAction {
    Toggle,
    Start,
    Stop,
}

/// Pure, platform-independent trigger state machine.
///
/// Mouse triggers fire immediately on press in toggle mode,
/// while right-side keyboard modifiers fire on release in toggle mode only if
/// no other modifier was held and no key or mouse button was pressed during
/// the hold. Push-to-talk starts on down and stops on up for both.
#[derive(Debug, Clone)]
#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
pub(crate) struct TriggerStateMachine {
    trigger: NativeTrigger,
    down: bool,
    chord_dirty: bool,
    holding: bool,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    session: Option<u64>,
}

#[cfg(any(windows, target_os = "macos", target_os = "linux", test))]
impl TriggerStateMachine {
    pub(crate) fn new(trigger: NativeTrigger) -> Self {
        Self {
            trigger,
            down: false,
            chord_dirty: false,
            holding: false,
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            session: None,
        }
    }

    pub(crate) const fn is_down(&self) -> bool {
        self.down
    }

    pub(crate) fn handle(&mut self, event: TriggerEvent, is_toggle: bool) -> Option<TriggerAction> {
        match event {
            TriggerEvent::Down | TriggerEvent::ChordDown => {
                if self.down {
                    return None;
                }
                // Mouse buttons have no keyboard repeat. A lost Up must not eat the next click.
                if is_toggle && self.trigger.is_mouse() {
                    return Some(TriggerAction::Toggle);
                }
                self.down = true;
                self.holding = !is_toggle;
                self.chord_dirty = event == TriggerEvent::ChordDown;
                if is_toggle {
                    None
                } else {
                    Some(TriggerAction::Start)
                }
            }
            TriggerEvent::OtherInput => {
                if self.down && !self.trigger.is_mouse() {
                    self.chord_dirty = true;
                }
                None
            }
            TriggerEvent::Up | TriggerEvent::Interrupted => {
                if !self.down {
                    return None;
                }
                let was_dirty = self.chord_dirty;
                self.down = false;
                self.chord_dirty = false;
                if std::mem::take(&mut self.holding) {
                    Some(TriggerAction::Stop)
                } else {
                    (event == TriggerEvent::Up
                        && is_toggle
                        && !self.trigger.is_mouse()
                        && !was_dirty)
                        .then_some(TriggerAction::Toggle)
                }
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn dispatch_action(
    app: &AppHandle,
    state: &AppState,
    action: TriggerAction,
    config: Option<crate::config::Config>,
    session: &mut Option<u64>,
) {
    use std::sync::atomic::Ordering;
    use tauri::Emitter;
    match action {
        // An existing toggle recording still needs its stop after switching to hold.
        TriggerAction::Toggle | TriggerAction::Start
            if state.toggle_armed.swap(false, Ordering::AcqRel) =>
        {
            hotkey_do_stop(app, state);
        }
        TriggerAction::Start | TriggerAction::Toggle => {
            let Some(config) = config else { return };
            match crate::dictation::start_with_config(app, state, config) {
                Ok(id) if action == TriggerAction::Start => *session = Some(id),
                Ok(_) => {}
                Err(message) => {
                    let _ = app.emit("hotkey-error", message);
                }
            }
        }
        TriggerAction::Stop => {
            // A refused start or a cancelled hold must not stop a later UI recording.
            if let Some(id) = session.take() {
                if let Err(message) = crate::dictation::stop_if_current(app, state, id) {
                    let _ = app.emit("hotkey-error", message);
                }
            }
        }
    }
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn handle_trigger_event(
    machine: &mut TriggerStateMachine,
    app: &AppHandle,
    state: &AppState,
    event: TriggerEvent,
) {
    let event = if capturing() {
        TriggerEvent::Interrupted
    } else {
        event
    };
    // Avoid reading config on every unrelated key/click across the system.
    if matches!(event, TriggerEvent::OtherInput) {
        machine.handle(event, true);
        return;
    }
    if machine.is_down() && matches!(event, TriggerEvent::Down | TriggerEvent::ChordDown) {
        return;
    }
    // Use the same snapshot to classify the gesture and arm its session.
    // Recheck pending taps on release, but always let an existing hold stop.
    let config = if matches!(event, TriggerEvent::Down | TriggerEvent::ChordDown)
        || (event == TriggerEvent::Up && machine.down && !machine.holding && !machine.chord_dirty)
    {
        match crate::config::Config::load(app) {
            Ok(config) => Some(config),
            Err(message) => {
                use tauri::Emitter;
                let _ = app.emit("hotkey-error", message);
                machine.handle(TriggerEvent::Interrupted, false);
                return;
            }
        }
    } else {
        None
    };
    let toggle = config
        .as_ref()
        .is_some_and(|c| c.get_string("recording_mode").as_deref() != Some("push_to_talk"));
    if let Some(action) = machine.handle(event, toggle) {
        dispatch_action(app, state, action, config, &mut machine.session);
    }
}

// A hook may miss Up on a desktop switch. Check physical state only while held.
#[cfg(any(windows, target_os = "macos"))]
fn dispatch_events(
    app: AppHandle,
    state: AppState,
    trigger: NativeTrigger,
    rx: std::sync::mpsc::Receiver<TriggerEvent>,
    retired: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    process_events(trigger, rx, &retired, |machine, event| {
        handle_trigger_event(machine, &app, &state, event);
    });
}

// Queued input during a hold must not postpone the physical release check.
#[cfg(any(windows, target_os = "macos", test))]
fn physical_check_timeout(armed_at: Instant, now: Instant) -> Duration {
    let deadline = armed_at + Duration::from_millis(250);
    deadline.saturating_duration_since(now)
}

#[cfg(any(windows, target_os = "macos"))]
fn process_events(
    trigger: NativeTrigger,
    rx: std::sync::mpsc::Receiver<TriggerEvent>,
    retired: &std::sync::atomic::AtomicBool,
    mut handle: impl FnMut(&mut TriggerStateMachine, TriggerEvent),
) {
    use std::sync::mpsc::RecvTimeoutError;
    let mut machine = TriggerStateMachine::new(trigger);
    let mut armed_at = Instant::now();
    loop {
        let event = if machine.is_down() {
            match rx.recv_timeout(physical_check_timeout(armed_at, Instant::now())) {
                Ok(event) => event,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    armed_at = Instant::now();
                    if platform::physically_down(trigger) {
                        continue;
                    }
                    TriggerEvent::Interrupted
                }
            }
        } else {
            let Ok(event) = rx.recv() else { break };
            armed_at = Instant::now();
            event
        };
        // Disconnecting the channel still drains buffered inputs. Discard them
        // once retired, but finish any push-to-talk session owned by this worker.
        if retired.load(std::sync::atomic::Ordering::Acquire) {
            break;
        }
        handle(&mut machine, event);
    }
    if machine.is_down() {
        handle(&mut machine, TriggerEvent::Interrupted);
    }
}

struct ActiveListener {
    trigger: NativeTrigger,
    #[cfg(target_os = "linux")]
    retired: std::sync::Arc<std::sync::atomic::AtomicBool>,
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    stop: Box<dyn FnOnce() + Send>,
}

impl ActiveListener {
    fn running(&self) -> bool {
        #[cfg(target_os = "linux")]
        return !self.retired.load(std::sync::atomic::Ordering::Acquire);
        #[cfg(not(target_os = "linux"))]
        true
    }

    fn stop(self) {
        #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
        (self.stop)();
    }
}

static ACTIVE: LazyLock<Mutex<Option<ActiveListener>>> = LazyLock::new(|| Mutex::new(None));

#[cfg(target_os = "linux")]
pub(super) fn listener_failed() -> bool {
    crate::mutex_recover::lock(&ACTIVE)
        .as_ref()
        .is_some_and(|listener| !listener.running())
}

#[cfg(target_os = "linux")]
pub(super) fn forget_failed_listener() {
    let retired = crate::mutex_recover::lock(&ACTIVE).take_if(|l| !l.running());
    if let Some(listener) = retired {
        listener.stop();
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn listener_exit_is_local_to_its_registration() {
    let listener = || ActiveListener {
        trigger: NativeTrigger::RightCtrl,
        retired: std::sync::Arc::default(),
        stop: Box::new(|| {}),
    };
    let old = listener();
    let replacement = listener();
    old.retired
        .store(true, std::sync::atomic::Ordering::Release);
    assert!(!old.running());
    assert!(replacement.running());
}

pub fn active_trigger() -> Option<NativeTrigger> {
    crate::mutex_recover::lock(&ACTIVE)
        .as_ref()
        .filter(|listener| listener.running())
        .map(|listener| listener.trigger)
}

pub fn uninstall() {
    if let Some(listener) = crate::mutex_recover::lock(&ACTIVE).take() {
        listener.stop();
    }
}

pub fn install(app: &AppHandle, state: &AppState, trigger: NativeTrigger) -> Result<(), String> {
    replace_listener(app, state, trigger, false)
}

pub(super) fn replace_listener(
    app: &AppHandle,
    state: &AppState,
    trigger: NativeTrigger,
    force: bool,
) -> Result<(), String> {
    if !trigger.supported_on_current_platform() {
        return Err(unsupported_message(trigger));
    }
    let mut guard = crate::mutex_recover::lock(&ACTIVE);
    if !force
        && guard
            .as_ref()
            .is_some_and(|active| active.trigger == trigger && active.running())
    {
        return Ok(());
    }
    // Start the replacement listener before tearing down the existing one so a
    // registration failure preserves the previously active native trigger.
    let listener = platform::start(app.clone(), state.clone(), trigger)?;
    #[cfg(target_os = "macos")]
    crate::accessibility::listener_ready();
    if let Some(prev) = guard.replace(listener) {
        prev.stop();
    }
    Ok(())
}

pub(crate) fn unsupported_message(trigger: NativeTrigger) -> String {
    #[cfg(target_os = "linux")]
    if crate::linux_input::wayland() {
        return crate::ui_text::t("Wayland требует сочетание клавиш.");
    }
    if matches!(trigger, NativeTrigger::RightCmd) {
        crate::ui_text::t("Right Command доступен только на macOS.")
    } else {
        crate::ui_text::t("Правые модификаторы и кнопки мыши поддерживаются на Windows и macOS.")
    }
}

#[cfg(any(windows, test))]
const WIN_VK_CONTROL: u16 = 0x11;
#[cfg(any(windows, test))]
const WIN_VK_MENU: u16 = 0x12;
#[cfg(any(windows, test))]
const WIN_VK_RCONTROL: u16 = 0xA3;
#[cfg(any(windows, test))]
const WIN_VK_RMENU: u16 = 0xA5;
#[cfg(any(windows, test))]
const WIN_RI_KEY_BREAK: u32 = 0x01;
#[cfg(any(windows, test))]
const WIN_RI_KEY_E0: u32 = 0x02;

#[cfg(any(windows, test))]
fn win_modifier_down(trigger: NativeTrigger, held: impl Fn(u16) -> bool) -> TriggerEvent {
    const VK_SHIFT: u16 = 0x10;
    const VK_LWIN: u16 = 0x5B;
    const VK_RWIN: u16 = 0x5C;
    const VK_LCONTROL: u16 = 0xA2;
    const VK_LMENU: u16 = 0xA4;
    // AltGr reports a paired Left Ctrl with Right Alt.
    let other = match trigger {
        NativeTrigger::RightCtrl => held(VK_LCONTROL) || held(WIN_VK_RMENU),
        NativeTrigger::RightAlt => held(WIN_VK_RCONTROL),
        _ => false,
    };
    if other || [VK_SHIFT, VK_LMENU, VK_LWIN, VK_RWIN].into_iter().any(held) {
        TriggerEvent::ChordDown
    } else {
        TriggerEvent::Down
    }
}

// Update from the raw queue in event order, even when dispatch lags behind key-up.
#[cfg(any(windows, test))]
#[derive(Default)]
struct WinModifiers {
    held: u16,
}

#[cfg(any(windows, test))]
impl WinModifiers {
    fn update(&mut self, key: u16, flags: u32, scan: u16) {
        let right = flags & WIN_RI_KEY_E0 != 0;
        let key = match key {
            0x10 => {
                if scan == 0x36 {
                    0xA1
                } else {
                    0xA0
                }
            }
            WIN_VK_CONTROL => {
                if right {
                    WIN_VK_RCONTROL
                } else {
                    0xA2
                }
            }
            WIN_VK_MENU => {
                if right {
                    WIN_VK_RMENU
                } else {
                    0xA4
                }
            }
            _ => key,
        };
        let bit = Self::mask(key);
        if flags & WIN_RI_KEY_BREAK == 0 {
            self.held |= bit;
        } else {
            self.held &= !bit;
        }
    }

    fn mask(key: u16) -> u16 {
        match key {
            0x10 => 3, // either Shift
            0xA0..=0xA5 => 1 << (key - 0xA0),
            0x5B => 1 << 6,
            0x5C => 1 << 7,
            _ => 0,
        }
    }

    fn down(&self, trigger: NativeTrigger) -> TriggerEvent {
        win_modifier_down(trigger, |key| self.held & Self::mask(key) != 0)
    }
}

#[cfg(any(windows, test))]
fn classify_win_raw_keyboard(
    vkey: u16,
    flags: u32,
    trigger: NativeTrigger,
    trigger_down: bool,
) -> Option<TriggerEvent> {
    let is_up = (flags & WIN_RI_KEY_BREAK) != 0;
    let is_e0 = (flags & WIN_RI_KEY_E0) != 0;
    let matches_trigger = match trigger {
        NativeTrigger::RightCtrl => vkey == WIN_VK_RCONTROL || (vkey == WIN_VK_CONTROL && is_e0),
        NativeTrigger::RightAlt => vkey == WIN_VK_RMENU || (vkey == WIN_VK_MENU && is_e0),
        _ => false,
    };
    if matches_trigger {
        return Some(if is_up {
            TriggerEvent::Up
        } else {
            TriggerEvent::Down
        });
    }
    // On Windows AltGr layouts, holding physical Right Alt emits a paired
    // non-E0 VK_CONTROL before/during auto-repeat. Ignore it while RightAlt is
    // held so long presses do not cancel toggle mode.
    if trigger == NativeTrigger::RightAlt && trigger_down && vkey == WIN_VK_CONTROL && !is_e0 {
        return None;
    }
    if !is_up {
        Some(TriggerEvent::OtherInput)
    } else {
        None
    }
}

#[cfg(any(target_os = "macos", test))]
const MAC_FLAG_CONTROL: u64 = 1 << 18;
#[cfg(any(target_os = "macos", test))]
const MAC_FLAG_ALTERNATE: u64 = 1 << 19;
#[cfg(any(target_os = "macos", test))]
const MAC_FLAG_COMMAND: u64 = 1 << 20;
// Device-dependent left/right modifier bits from IOKit/hidsystem/IOLLEvent.h.
#[cfg(any(target_os = "macos", test))]
const MAC_DEVICE_LCTRL: u64 = 0x0000_0001;
#[cfg(any(target_os = "macos", test))]
const MAC_DEVICE_LCMD: u64 = 0x0000_0008;
#[cfg(any(target_os = "macos", test))]
const MAC_DEVICE_RCMD: u64 = 0x0000_0010;
#[cfg(any(target_os = "macos", test))]
const MAC_DEVICE_LALT: u64 = 0x0000_0020;
#[cfg(any(target_os = "macos", test))]
const MAC_DEVICE_RALT: u64 = 0x0000_0040;
#[cfg(any(target_os = "macos", test))]
const MAC_DEVICE_RCTRL: u64 = 0x0000_2000;
#[cfg(any(target_os = "macos", test))]
const MAC_KEYCODE_RIGHT_CMD: i64 = 54;
#[cfg(any(target_os = "macos", test))]
const MAC_KEYCODE_RIGHT_ALT: i64 = 61;
#[cfg(any(target_os = "macos", test))]
const MAC_KEYCODE_RIGHT_CTRL: i64 = 62;

#[cfg(any(target_os = "macos", test))]
fn classify_mac_flags_changed(
    keycode: i64,
    flags: u64,
    trigger: NativeTrigger,
) -> Option<TriggerEvent> {
    // flagsChanged covers both edges. Prefer side bits if the device supplies them.
    let side_down = |right_key, generic, right, left| {
        if flags & (right | left) == 0 {
            flags & generic != 0
        } else {
            flags & (if keycode == right_key { right } else { left }) != 0
        }
    };
    let (bound, down) = match keycode {
        MAC_KEYCODE_RIGHT_CTRL | 59 => (
            trigger == NativeTrigger::RightCtrl && keycode == MAC_KEYCODE_RIGHT_CTRL,
            side_down(
                MAC_KEYCODE_RIGHT_CTRL,
                MAC_FLAG_CONTROL,
                MAC_DEVICE_RCTRL,
                MAC_DEVICE_LCTRL,
            ),
        ),
        MAC_KEYCODE_RIGHT_ALT | 58 => (
            trigger == NativeTrigger::RightAlt && keycode == MAC_KEYCODE_RIGHT_ALT,
            side_down(
                MAC_KEYCODE_RIGHT_ALT,
                MAC_FLAG_ALTERNATE,
                MAC_DEVICE_RALT,
                MAC_DEVICE_LALT,
            ),
        ),
        MAC_KEYCODE_RIGHT_CMD | 55 => (
            trigger == NativeTrigger::RightCmd && keycode == MAC_KEYCODE_RIGHT_CMD,
            side_down(
                MAC_KEYCODE_RIGHT_CMD,
                MAC_FLAG_COMMAND,
                MAC_DEVICE_RCMD,
                MAC_DEVICE_LCMD,
            ),
        ),
        56 | 60 => (false, side_down(60, 1 << 17, 4, 2)), // Shift
        57 => (false, true),                              // Caps Lock toggles on either transition.
        63 => (false, flags & (1 << 23) != 0),            // Fn
        _ => return None,
    };
    match (bound, down) {
        (true, true) => {
            // Match Shift, Fn and other modifiers, including the opposite side
            // of the bound key. Latched Caps Lock alone is not a chord.
            let others = match trigger {
                NativeTrigger::RightCtrl => MAC_FLAG_ALTERNATE | MAC_FLAG_COMMAND,
                NativeTrigger::RightAlt => MAC_FLAG_CONTROL | MAC_FLAG_COMMAND,
                NativeTrigger::RightCmd => MAC_FLAG_CONTROL | MAC_FLAG_ALTERNATE,
                _ => return None,
            };
            let left = MAC_DEVICE_LCTRL | MAC_DEVICE_LALT | MAC_DEVICE_LCMD;
            Some(
                if flags & (others | left | (1 << 17) | (1 << 23) | 2 | 4) != 0 {
                    TriggerEvent::ChordDown
                } else {
                    TriggerEvent::Down
                },
            )
        }
        (true, false) => Some(TriggerEvent::Up),
        (false, true) => Some(TriggerEvent::OtherInput),
        (false, false) => None,
    }
}

// ---------------------------------------------------------------------------
// Windows backend: Raw Input for right modifiers, lazy WH_MOUSE_LL for mouse
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod platform {
    use super::*;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, OnceLock};
    use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
        PeekMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, HC_ACTION, HHOOK, HWND_MESSAGE, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT,
        PM_NOREMOVE, RI_MOUSE_BUTTON_1_DOWN, RI_MOUSE_BUTTON_2_DOWN, RI_MOUSE_BUTTON_3_DOWN,
        RI_MOUSE_BUTTON_4_DOWN, RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_HWHEEL, RI_MOUSE_WHEEL,
        WH_MOUSE_LL, WM_INPUT, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_QUIT, WM_TIMER, WM_XBUTTONDOWN,
        WM_XBUTTONUP,
    };

    pub(super) fn start(
        app: AppHandle,
        state: AppState,
        trigger: NativeTrigger,
    ) -> Result<ActiveListener, String> {
        if trigger.is_mouse() {
            start_mouse_hook(app, state, trigger)
        } else {
            start_raw_keyboard(app, state, trigger)
        }
    }

    pub(super) fn physically_down(trigger: NativeTrigger) -> bool {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_MBUTTON, VK_RCONTROL, VK_RMENU, VK_XBUTTON1, VK_XBUTTON2,
        };
        let key = match trigger {
            NativeTrigger::RightCtrl => VK_RCONTROL,
            NativeTrigger::RightAlt => VK_RMENU,
            NativeTrigger::MouseMiddle => VK_MBUTTON,
            NativeTrigger::Mouse4 => VK_XBUTTON1,
            NativeTrigger::Mouse5 => VK_XBUTTON2,
            NativeTrigger::RightCmd => return false,
        };
        unsafe { GetAsyncKeyState(i32::from(key)) < 0 }
    }

    // Only the most recently registered window owns the process-wide usages.
    static RAW_OWNER: Mutex<HWND> = Mutex::new(0);

    fn start_raw_keyboard(
        app: AppHandle,
        state: AppState,
        trigger: NativeTrigger,
    ) -> Result<ActiveListener, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let retired = Arc::new(AtomicBool::new(false));
        let raw_retired = Arc::clone(&retired);
        let handle = std::thread::Builder::new()
            .name("sotto-raw-trigger".into())
            .spawn(move || {
                let thread_id = unsafe { GetCurrentThreadId() };
                let class: [u16; 7] = [
                    'S' as u16, 'T' as u16, 'A' as u16, 'T' as u16, 'I' as u16, 'C' as u16, 0,
                ];
                let hwnd: HWND = unsafe {
                    CreateWindowExW(
                        0,
                        class.as_ptr(),
                        std::ptr::null(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        0,
                        0 as HINSTANCE,
                        std::ptr::null(),
                    )
                };
                if hwnd == 0 {
                    let _ = ready_tx.send(Err("CreateWindowExW for raw input failed".into()));
                    return;
                }
                // Observe mouse chords without consuming clicks or installing a hook.
                // Seed keys already held when the listener is installed. Subsequent
                // transitions come exclusively from the ordered raw input queue.
                let mut modifiers = WinModifiers::default();
                for key in [0xA0u16, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0x5B, 0x5C] {
                    if unsafe {
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                            i32::from(key),
                        )
                    } < 0
                    {
                        modifiers.update(key, 0, 0);
                    }
                }
                let devices = [0x06, 0x02].map(|usage| RAWINPUTDEVICE {
                    usUsagePage: 0x01,
                    usUsage: usage,
                    dwFlags: RIDEV_INPUTSINK,
                    hwndTarget: hwnd,
                });
                let mut owner = crate::mutex_recover::lock(&RAW_OWNER);
                let ok = unsafe {
                    RegisterRawInputDevices(
                        devices.as_ptr(),
                        devices.len() as u32,
                        size_of::<RAWINPUTDEVICE>() as u32,
                    )
                };
                if ok == 0 {
                    unsafe { DestroyWindow(hwnd) };
                    let _ = ready_tx.send(Err("RegisterRawInputDevices failed".into()));
                    return;
                }
                *owner = hwnd;
                drop(owner);
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_NOREMOVE) };
                let _ = ready_tx.send(Ok(thread_id));

                let mut machine = TriggerStateMachine::new(trigger);
                while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
                    if raw_retired.load(Ordering::Acquire) {
                        break;
                    }
                    if msg.message == WM_INPUT {
                        if let Some(event) = decode_raw_input(
                            msg.lParam as HRAWINPUT,
                            trigger,
                            machine.is_down(),
                            &mut modifiers,
                        ) {
                            let was_down = machine.is_down();
                            handle_trigger_event(&mut machine, &app, &state, event);
                            if was_down != machine.is_down() {
                                if machine.is_down() {
                                    unsafe { SetTimer(hwnd, 1, 250, None) };
                                } else {
                                    unsafe { KillTimer(hwnd, 1) };
                                }
                            }
                        }
                    } else if msg.message == WM_TIMER
                        && machine.is_down()
                        && !physically_down(trigger)
                    {
                        unsafe { KillTimer(hwnd, 1) };
                        handle_trigger_event(&mut machine, &app, &state, TriggerEvent::Interrupted);
                    }
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                if machine.is_down() {
                    handle_trigger_event(&mut machine, &app, &state, TriggerEvent::Interrupted);
                }
                let mut owner = crate::mutex_recover::lock(&RAW_OWNER);
                if *owner == hwnd {
                    let remove = devices.map(|device| RAWINPUTDEVICE {
                        dwFlags: RIDEV_REMOVE,
                        hwndTarget: 0,
                        ..device
                    });
                    if unsafe {
                        RegisterRawInputDevices(
                            remove.as_ptr(),
                            remove.len() as u32,
                            size_of::<RAWINPUTDEVICE>() as u32,
                        )
                    } == 0
                    {
                        log::warn!("Failed to unregister raw input devices");
                    }
                    *owner = 0;
                }
                drop(owner);
                unsafe { DestroyWindow(hwnd) };
            })
            .map_err(|error| format!("spawn raw trigger thread: {error}"))?;

        let thread_id = ready_rx
            .recv()
            .map_err(|_| "raw trigger thread exited unexpectedly".to_string())??;
        Ok(ActiveListener {
            trigger,
            stop: Box::new(move || {
                retired.store(true, Ordering::Release);
                unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
                let _ = handle.join();
            }),
        })
    }

    fn decode_raw_input(
        hraw: HRAWINPUT,
        trigger: NativeTrigger,
        trigger_down: bool,
        modifiers: &mut WinModifiers,
    ) -> Option<TriggerEvent> {
        let mut size: u32 = size_of::<RAWINPUT>() as u32;
        let header_size = size_of::<RAWINPUTHEADER>() as u32;
        let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
        let read = unsafe {
            GetRawInputData(
                hraw,
                RID_INPUT,
                std::ptr::from_mut(&mut raw).cast(),
                &mut size,
                header_size,
            )
        };
        if read == u32::MAX || (read as usize) < size_of::<RAWINPUTHEADER>() {
            return None;
        }
        classify_raw_input(&raw, trigger, trigger_down, modifiers)
    }

    fn classify_raw_input(
        raw: &RAWINPUT,
        trigger: NativeTrigger,
        trigger_down: bool,
        modifiers: &mut WinModifiers,
    ) -> Option<TriggerEvent> {
        // Precision touchpads may report hDevice == 0 for real scrolls.
        if raw.header.dwType == RIM_TYPEMOUSE && trigger_down {
            const DOWN: u32 = RI_MOUSE_BUTTON_1_DOWN
                | RI_MOUSE_BUTTON_2_DOWN
                | RI_MOUSE_BUTTON_3_DOWN
                | RI_MOUSE_BUTTON_4_DOWN
                | RI_MOUSE_BUTTON_5_DOWN
                | RI_MOUSE_WHEEL
                | RI_MOUSE_HWHEEL;
            let flags = unsafe { raw.data.mouse.Anonymous.Anonymous.usButtonFlags };
            return (u32::from(flags) & DOWN != 0).then_some(TriggerEvent::OtherInput);
        }
        // Ignore synthetic keyboard events (such as Sotto's own Ctrl+V paste).
        if raw.header.dwType != RIM_TYPEKEYBOARD || raw.header.hDevice == 0 {
            return None;
        }
        let kb = unsafe { raw.data.keyboard };
        modifiers.update(kb.VKey, u32::from(kb.Flags), kb.MakeCode);
        let event = classify_win_raw_keyboard(kb.VKey, u32::from(kb.Flags), trigger, trigger_down)?;
        if event == TriggerEvent::Down && !trigger_down {
            return Some(modifiers.down(trigger));
        }
        Some(event)
    }

    #[test]
    fn touchpad_scroll_with_no_device_handle_cancels_a_modifier_tap() {
        let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
        raw.header.dwType = RIM_TYPEMOUSE;
        raw.data.mouse.Anonymous.Anonymous.usButtonFlags = RI_MOUSE_WHEEL as u16;
        assert_eq!(
            classify_raw_input(
                &raw,
                NativeTrigger::RightCtrl,
                true,
                &mut WinModifiers::default()
            ),
            Some(TriggerEvent::OtherInput)
        );
        assert_eq!(
            classify_raw_input(
                &raw,
                NativeTrigger::RightCtrl,
                false,
                &mut WinModifiers::default()
            ),
            None
        );
        raw.header.dwType = RIM_TYPEKEYBOARD;
        raw.data.keyboard.VKey = WIN_VK_RCONTROL;
        assert_eq!(
            classify_raw_input(
                &raw,
                NativeTrigger::RightCtrl,
                false,
                &mut WinModifiers::default()
            ),
            None
        );
    }

    #[test]
    fn physical_right_ctrl_press_and_release_are_delivered_to_the_trigger() {
        let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
        raw.header.dwType = RIM_TYPEKEYBOARD;
        raw.header.hDevice = 1;
        raw.data.keyboard.VKey = WIN_VK_RCONTROL;
        let mut modifiers = WinModifiers::default();
        let trigger = NativeTrigger::RightCtrl;
        assert_eq!(
            classify_raw_input(&raw, trigger, false, &mut modifiers),
            Some(TriggerEvent::Down)
        );
        raw.data.keyboard.Flags = WIN_RI_KEY_BREAK as u16;
        assert_eq!(
            classify_raw_input(&raw, trigger, true, &mut modifiers),
            Some(TriggerEvent::Up)
        );
    }

    #[test]
    fn raw_mouse_chords_cancel_toggle_on_button_down_or_scroll() {
        let trigger = NativeTrigger::RightCtrl;
        let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
        raw.header.dwType = RIM_TYPEMOUSE;
        raw.header.hDevice = 1;
        for flags in [1, 4, 16, 64, 256, 1024, 2048, 0, 2] {
            raw.data.mouse.Anonymous.Anonymous.usButtonFlags = flags;
            let mut machine = TriggerStateMachine::new(trigger);
            machine.handle(TriggerEvent::Down, true);
            if let Some(event) = classify_raw_input(
                &raw,
                trigger,
                machine.is_down(),
                &mut WinModifiers::default(),
            ) {
                machine.handle(event, true);
            }
            let expected = matches!(flags, 0 | 2).then_some(TriggerAction::Toggle);
            assert_eq!(machine.handle(TriggerEvent::Up, true), expected);
        }
    }

    struct MouseHookCtx {
        generation: u64,
        trigger: NativeTrigger,
        tx: mpsc::Sender<TriggerEvent>,
    }

    static MOUSE_CTX: OnceLock<Mutex<Option<MouseHookCtx>>> = OnceLock::new();
    static MOUSE_GEN: AtomicU64 = AtomicU64::new(1);

    unsafe extern "system" fn mouse_hook_proc(
        ncode: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if ncode == HC_ACTION as i32 && lparam != 0 && !capturing() {
            let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
            if (info.flags & LLMHF_INJECTED) == 0 {
                if let Some(lock) = MOUSE_CTX.get() {
                    if let Ok(guard) = lock.try_lock() {
                        if let Some(ctx) = guard.as_ref() {
                            if let Some(event) =
                                match_mouse_message(wparam as u32, info.mouseData, ctx.trigger)
                            {
                                let _ = ctx.tx.send(event);
                                return 1;
                            }
                        }
                    }
                }
            }
        }
        unsafe { CallNextHookEx(0 as HHOOK, ncode, wparam, lparam) }
    }

    fn match_mouse_message(
        message: u32,
        mouse_data: u32,
        trigger: NativeTrigger,
    ) -> Option<TriggerEvent> {
        let xbutton = (mouse_data >> 16) as u16;
        match (trigger, message) {
            (NativeTrigger::MouseMiddle, WM_MBUTTONDOWN) => Some(TriggerEvent::Down),
            (NativeTrigger::MouseMiddle, WM_MBUTTONUP) => Some(TriggerEvent::Up),
            (NativeTrigger::Mouse4, WM_XBUTTONDOWN) if xbutton == 1 => Some(TriggerEvent::Down),
            (NativeTrigger::Mouse4, WM_XBUTTONUP) if xbutton == 1 => Some(TriggerEvent::Up),
            (NativeTrigger::Mouse5, WM_XBUTTONDOWN) if xbutton == 2 => Some(TriggerEvent::Down),
            (NativeTrigger::Mouse5, WM_XBUTTONUP) if xbutton == 2 => Some(TriggerEvent::Up),
            _ => None,
        }
    }

    fn start_mouse_hook(
        app: AppHandle,
        state: AppState,
        trigger: NativeTrigger,
    ) -> Result<ActiveListener, String> {
        let generation = MOUSE_GEN.fetch_add(1, Ordering::Relaxed);
        let retired = Arc::new(AtomicBool::new(false));
        let worker_retired = Arc::clone(&retired);
        let (event_tx, event_rx) = mpsc::channel::<TriggerEvent>();

        let worker = std::thread::Builder::new()
            .name("sotto-mouse-dispatch".into())
            .spawn(move || dispatch_events(app, state, trigger, event_rx, worker_retired))
            .map_err(|error| format!("spawn mouse dispatch thread: {error}"))?;

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let hook_thread = std::thread::Builder::new()
            .name("sotto-mouse-hook".into())
            .spawn(move || {
                let thread_id = unsafe { GetCurrentThreadId() };
                let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), 0, 0) };
                if hook == 0 {
                    // Dropping event_tx ends the worker cleanly without
                    // disturbing any previously installed MOUSE_CTX.
                    let _ = ready_tx.send(Err("SetWindowsHookExW(WH_MOUSE_LL) failed".into()));
                    return;
                }
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                // Ensure the thread message queue exists before signalling
                // readiness so an immediate PostThreadMessageW(WM_QUIT) is not lost.
                unsafe { PeekMessageW(&mut msg, 0, 0, 0, PM_NOREMOVE) };
                let ctx_lock = MOUSE_CTX.get_or_init(|| Mutex::new(None));
                *crate::mutex_recover::lock(ctx_lock) = Some(MouseHookCtx {
                    generation,
                    trigger,
                    tx: event_tx,
                });
                let _ = ready_tx.send(Ok(thread_id));
                while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
                    unsafe {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                unsafe { UnhookWindowsHookEx(hook) };
                let mut guard = crate::mutex_recover::lock(ctx_lock);
                if guard.as_ref().is_some_and(|c| c.generation == generation) {
                    *guard = None;
                }
            })
            .map_err(|error| format!("spawn mouse hook thread: {error}"))?;

        let thread_id = match ready_rx.recv() {
            Ok(Ok(id)) => id,
            Ok(Err(error)) => {
                let _ = hook_thread.join();
                let _ = worker.join();
                return Err(error);
            }
            Err(_) => {
                let _ = hook_thread.join();
                let _ = worker.join();
                return Err("mouse hook thread exited unexpectedly".into());
            }
        };

        Ok(ActiveListener {
            trigger,
            stop: Box::new(move || {
                retired.store(true, Ordering::Release);
                unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) };
                let _ = hook_thread.join();
                let _ = worker.join();
            }),
        })
    }
}

// ---------------------------------------------------------------------------
// macOS backend: CGEventTap (Accessibility, pass through all unbound events)
// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};

    type CFMachPortRef = *mut c_void;
    type CFRunLoopSourceRef = *mut c_void;
    type CFRunLoopObserverRef = *mut c_void;
    type CFRunLoopRef = *mut c_void;
    type CFStringRef = *const c_void;
    type CGEventTapProxy = *mut c_void;
    type CGEventRef = *mut c_void;
    type CGEventType = u32;
    type CGEventMask = u64;
    type CGEventFlags = u64;

    const K_CG_SESSION_EVENT_TAP: u32 = 1;
    const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
    const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
    const K_CG_EVENT_SCROLL_WHEEL: CGEventType = 22;

    const K_CG_EVENT_LEFT_MOUSE_DOWN: CGEventType = 1;
    const K_CG_EVENT_RIGHT_MOUSE_DOWN: CGEventType = 3;
    const K_CG_EVENT_KEY_DOWN: CGEventType = 10;
    const K_CG_EVENT_FLAGS_CHANGED: CGEventType = 12;
    const K_CG_EVENT_OTHER_MOUSE_DOWN: CGEventType = 25;
    const K_CG_EVENT_OTHER_MOUSE_UP: CGEventType = 26;
    const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: CGEventType = 0xFFFFFFFE;
    const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: CGEventType = 0xFFFFFFFF;

    const CHORD_INPUTS: CGEventMask = (1 << K_CG_EVENT_SCROLL_WHEEL)
        | (1 << K_CG_EVENT_KEY_DOWN)
        | (1 << K_CG_EVENT_LEFT_MOUSE_DOWN)
        | (1 << K_CG_EVENT_RIGHT_MOUSE_DOWN)
        | (1 << K_CG_EVENT_OTHER_MOUSE_DOWN);

    const K_CG_MOUSE_EVENT_BUTTON_NUMBER: u32 = 3;
    const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;

    const K_CF_RUN_LOOP_ENTRY: usize = 1 << 0;
    const K_CF_RUN_LOOP_BEFORE_WAITING: usize = 1 << 5;

    type CGEventTapCallBack = unsafe extern "C" fn(
        proxy: CGEventTapProxy,
        event_type: CGEventType,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef;

    type CFRunLoopObserverCallBack =
        unsafe extern "C" fn(observer: CFRunLoopObserverRef, activity: usize, info: *mut c_void);

    #[repr(C)]
    struct CFRunLoopObserverContext {
        version: isize,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: CGEventMask,
            callback: CGEventTapCallBack,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
        fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
        fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
        fn CGEventGetFlags(event: CGEventRef) -> CGEventFlags;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFRunLoopCommonModes: CFStringRef;
        fn CFMachPortInvalidate(port: CFMachPortRef);
        fn CFRunLoopSourceInvalidate(source: CFRunLoopSourceRef);
        fn CFRunLoopObserverInvalidate(observer: CFRunLoopObserverRef);
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        fn CFRunLoopObserverCreate(
            allocator: *const c_void,
            activities: usize,
            repeats: u8,
            order: isize,
            callout: CFRunLoopObserverCallBack,
            context: *mut CFRunLoopObserverContext,
        ) -> CFRunLoopObserverRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopAddSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopRemoveSource(rl: CFRunLoopRef, source: CFRunLoopSourceRef, mode: CFStringRef);
        fn CFRunLoopAddObserver(
            rl: CFRunLoopRef,
            observer: CFRunLoopObserverRef,
            mode: CFStringRef,
        );
        fn CFRunLoopRemoveObserver(
            rl: CFRunLoopRef,
            observer: CFRunLoopObserverRef,
            mode: CFStringRef,
        );
        fn CFRunLoopRun();
        fn CFRunLoopStop(rl: CFRunLoopRef);
        fn CFRunLoopWakeUp(rl: CFRunLoopRef);
        fn CFRetain(cf: *const c_void) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    unsafe extern "C" fn stop_observer_callback(
        _observer: CFRunLoopObserverRef,
        _activity: usize,
        info: *mut c_void,
    ) {
        if !info.is_null() {
            let stop_flag = unsafe { &*(info as *const AtomicBool) };
            if stop_flag.load(Ordering::Acquire) {
                unsafe { CFRunLoopStop(CFRunLoopGetCurrent()) };
            }
        }
    }

    pub(super) fn physically_down(trigger: NativeTrigger) -> bool {
        const HID_SYSTEM_STATE: i32 = 1;
        unsafe {
            match trigger {
                NativeTrigger::RightCtrl => {
                    CGEventSourceKeyState(HID_SYSTEM_STATE, MAC_KEYCODE_RIGHT_CTRL as u16)
                }
                NativeTrigger::RightAlt => {
                    CGEventSourceKeyState(HID_SYSTEM_STATE, MAC_KEYCODE_RIGHT_ALT as u16)
                }
                NativeTrigger::RightCmd => {
                    CGEventSourceKeyState(HID_SYSTEM_STATE, MAC_KEYCODE_RIGHT_CMD as u16)
                }
                NativeTrigger::MouseMiddle => CGEventSourceButtonState(HID_SYSTEM_STATE, 2),
                NativeTrigger::Mouse4 => CGEventSourceButtonState(HID_SYSTEM_STATE, 3),
                NativeTrigger::Mouse5 => CGEventSourceButtonState(HID_SYSTEM_STATE, 4),
            }
        }
    }

    struct TapContext {
        trigger: NativeTrigger,
        tap: std::cell::Cell<CFMachPortRef>,
        tx: mpsc::Sender<TriggerEvent>,
    }

    unsafe extern "C" fn tap_callback(
        _proxy: CGEventTapProxy,
        event_type: CGEventType,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef {
        if user_info.is_null() {
            return event;
        }
        let ctx = unsafe { &*(user_info as *const TapContext) };
        if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
            || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
        {
            let _ = ctx.tx.send(TriggerEvent::Interrupted);
            if !ctx.tap.get().is_null() {
                unsafe { CGEventTapEnable(ctx.tap.get(), true) };
            }
            return event;
        }
        if capturing() {
            return event;
        }
        if ctx.trigger.is_mouse() {
            let expected_button = match ctx.trigger {
                NativeTrigger::MouseMiddle => 2,
                NativeTrigger::Mouse4 => 3,
                NativeTrigger::Mouse5 => 4,
                _ => -1,
            };
            if event_type == K_CG_EVENT_OTHER_MOUSE_DOWN || event_type == K_CG_EVENT_OTHER_MOUSE_UP
            {
                let button =
                    unsafe { CGEventGetIntegerValueField(event, K_CG_MOUSE_EVENT_BUTTON_NUMBER) };
                if button == expected_button {
                    let trigger_event = if event_type == K_CG_EVENT_OTHER_MOUSE_DOWN {
                        TriggerEvent::Down
                    } else {
                        TriggerEvent::Up
                    };
                    let _ = ctx.tx.send(trigger_event);
                    // Swallow bound extra mouse button so Back/Forward does not fire.
                    return std::ptr::null_mut();
                }
            }
            return event;
        }

        if event_type == K_CG_EVENT_FLAGS_CHANGED {
            let keycode =
                unsafe { CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) };
            let flags = unsafe { CGEventGetFlags(event) };
            if let Some(trigger_event) = classify_mac_flags_changed(keycode, flags, ctx.trigger) {
                let _ = ctx.tx.send(trigger_event);
            }
        } else if event_type < CGEventMask::BITS && CHORD_INPUTS & (1 << event_type) != 0 {
            let _ = ctx.tx.send(TriggerEvent::OtherInput);
        }
        event
    }

    pub(super) fn start(
        app: AppHandle,
        state: AppState,
        trigger: NativeTrigger,
    ) -> Result<ActiveListener, String> {
        if !crate::accessibility::is_accessibility_granted() {
            crate::accessibility::emit_accessibility_error(&app);
            return Err(crate::ui_text::t(
                "Для правых модификаторов и кнопок мыши разрешите Sotto доступ в настройках универсального доступа macOS.",
            ));
        }

        let (event_tx, event_rx) = mpsc::channel::<TriggerEvent>();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let worker_retired = Arc::clone(&stop_flag);
        let worker = std::thread::Builder::new()
            .name("sotto-trigger-dispatch".into())
            .spawn(move || dispatch_events(app, state, trigger, event_rx, worker_retired))
            .map_err(|error| format!("spawn trigger dispatch thread: {error}"))?;

        let stop_flag_thread = Arc::clone(&stop_flag);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<usize, String>>(1);
        let tap_thread = std::thread::Builder::new()
            .name("sotto-cgevent-tap".into())
            .spawn(move || {
                let mask: CGEventMask = if trigger.is_mouse() {
                    (1u64 << K_CG_EVENT_OTHER_MOUSE_DOWN) | (1u64 << K_CG_EVENT_OTHER_MOUSE_UP)
                } else {
                    (1u64 << K_CG_EVENT_FLAGS_CHANGED) | CHORD_INPUTS
                };
                // Only this run loop calls the callback. Keep its context alive until
                // the source and port are invalidated, including early exits.
                let ctx = TapContext {
                    trigger,
                    tap: std::cell::Cell::new(std::ptr::null_mut()),
                    tx: event_tx,
                };
                let tap = unsafe {
                    CGEventTapCreate(
                        K_CG_SESSION_EVENT_TAP,
                        K_CG_HEAD_INSERT_EVENT_TAP,
                        K_CG_EVENT_TAP_OPTION_DEFAULT,
                        mask,
                        tap_callback,
                        std::ptr::from_ref(&ctx).cast_mut().cast(),
                    )
                };
                if tap.is_null() {
                    let _ = ready_tx.send(Err(crate::ui_text::t(
                        "Не удалось создать обработчик событий macOS. Проверьте разрешения в Универсальном доступе.",
                    )));
                    return;
                }
                ctx.tap.set(tap);
                let source = unsafe { CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0) };
                if source.is_null() {
                    unsafe { CFMachPortInvalidate(tap); CFRelease(tap) };
                    let _ = ready_tx.send(Err("CFMachPortCreateRunLoopSource failed".into()));
                    return;
                }
                let mut obs_ctx = CFRunLoopObserverContext {
                    version: 0,
                    info: Arc::as_ptr(&stop_flag_thread) as *mut c_void,
                    retain: std::ptr::null(),
                    release: std::ptr::null(),
                    copy_description: std::ptr::null(),
                };
                let observer = unsafe {
                    CFRunLoopObserverCreate(
                        std::ptr::null(),
                        K_CF_RUN_LOOP_ENTRY | K_CF_RUN_LOOP_BEFORE_WAITING,
                        1,
                        0,
                        stop_observer_callback,
                        &mut obs_ctx,
                    )
                };
                if observer.is_null() {
                    unsafe {
                        CFRunLoopSourceInvalidate(source);
                        CFMachPortInvalidate(tap);
                        CFRelease(source);
                        CFRelease(tap);
                    }
                    let _ = ready_tx.send(Err("CFRunLoopObserverCreate failed".into()));
                    return;
                }
                let run_loop = unsafe { CFRunLoopGetCurrent() };
                unsafe {
                    // Retain the run loop for the caller's stop closure so
                    // CFRunLoopStop/WakeUp stays valid even if this thread exits first.
                    CFRetain(run_loop);
                    CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
                    CFRunLoopAddObserver(run_loop, observer, kCFRunLoopCommonModes);
                    CGEventTapEnable(tap, true);
                }
                let _ = ready_tx.send(Ok(run_loop as usize));
                if !stop_flag_thread.load(Ordering::Acquire) {
                    unsafe { CFRunLoopRun() };
                }
                unsafe {
                    CGEventTapEnable(tap, false);
                    CFRunLoopRemoveObserver(run_loop, observer, kCFRunLoopCommonModes);
                    CFRunLoopRemoveSource(run_loop, source, kCFRunLoopCommonModes);
                    CFRunLoopObserverInvalidate(observer);
                    CFRunLoopSourceInvalidate(source);
                    CFMachPortInvalidate(tap);
                    CFRelease(observer);
                    CFRelease(source);
                    CFRelease(tap);
                }
                drop(stop_flag_thread);
            })
            .map_err(|error| format!("spawn CGEventTap thread: {error}"))?;

        let run_loop_addr = match ready_rx.recv() {
            Ok(Ok(addr)) => addr,
            Ok(Err(error)) => {
                let _ = tap_thread.join();
                let _ = worker.join();
                return Err(error);
            }
            Err(_) => {
                let _ = tap_thread.join();
                let _ = worker.join();
                return Err("CGEventTap thread exited unexpectedly".into());
            }
        };

        Ok(ActiveListener {
            trigger,
            stop: Box::new(move || {
                stop_flag.store(true, Ordering::Release);
                unsafe {
                    CFRunLoopStop(run_loop_addr as CFRunLoopRef);
                    CFRunLoopWakeUp(run_loop_addr as CFRunLoopRef);
                }
                let _ = tap_thread.join();
                unsafe { CFRelease(run_loop_addr as *const c_void) };
                let _ = worker.join();
            }),
        })
    }
    #[test]
    fn modifier_mouse_chords_do_not_toggle() {
        for click in [
            22, // Scroll wheel
            K_CG_EVENT_LEFT_MOUSE_DOWN,
            K_CG_EVENT_RIGHT_MOUSE_DOWN,
            K_CG_EVENT_OTHER_MOUSE_DOWN,
        ] {
            let (tx, rx) = mpsc::channel();
            let trigger = NativeTrigger::RightCtrl;
            let mut ctx = TapContext {
                trigger,
                tap: std::cell::Cell::new(std::ptr::null_mut()),
                tx,
            };
            let mut machine = TriggerStateMachine::new(trigger);
            machine.handle(TriggerEvent::Down, true);
            // Modifier taps classify clicks by event type alone.
            unsafe {
                tap_callback(
                    std::ptr::null_mut(),
                    click,
                    std::ptr::null_mut(),
                    std::ptr::addr_of_mut!(ctx).cast(),
                )
            };
            for event in rx.try_iter() {
                machine.handle(event, true);
            }
            assert_eq!(
                machine.handle(TriggerEvent::Up, true),
                None,
                "click type {click}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[path = "native_trigger/linux.rs"]
mod platform;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
mod platform {
    use super::*;

    pub(super) fn start(
        _app: AppHandle,
        _state: AppState,
        trigger: NativeTrigger,
    ) -> Result<ActiveListener, String> {
        Err(unsupported_message(trigger))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_to_hold_discards_a_pending_toggle() {
        let mut sm = TriggerStateMachine::new(NativeTrigger::RightCtrl);
        assert_eq!(sm.handle(TriggerEvent::Down, true), None);
        assert_eq!(sm.handle(TriggerEvent::Up, false), None);
        assert_eq!(
            sm.handle(TriggerEvent::Down, false),
            Some(TriggerAction::Start)
        );
        assert_eq!(sm.handle(TriggerEvent::Up, true), Some(TriggerAction::Stop));
    }

    #[test]
    fn right_modifier_toggle_fires_on_clean_tap_and_cancels_on_chord() {
        let mut sm = TriggerStateMachine::new(NativeTrigger::RightCtrl);
        // Clean tap
        assert_eq!(sm.handle(TriggerEvent::Down, true), None);
        // Auto-repeat while held does nothing
        assert_eq!(sm.handle(TriggerEvent::Down, true), None);
        assert_eq!(
            sm.handle(TriggerEvent::Up, true),
            Some(TriggerAction::Toggle)
        );
        // Duplicate up does nothing
        assert_eq!(sm.handle(TriggerEvent::Up, true), None);

        // Chord (RightCtrl + another key) cancels tap
        assert_eq!(sm.handle(TriggerEvent::Down, true), None);
        assert_eq!(sm.handle(TriggerEvent::OtherInput, true), None);
        assert_eq!(sm.handle(TriggerEvent::Up, true), None);
    }

    #[test]
    fn right_modifier_push_to_talk_starts_on_down_and_stops_on_up() {
        let mut sm = TriggerStateMachine::new(NativeTrigger::RightAlt);
        assert_eq!(
            sm.handle(TriggerEvent::Down, false),
            Some(TriggerAction::Start)
        );
        assert_eq!(sm.handle(TriggerEvent::Down, false), None);
        assert_eq!(
            sm.handle(TriggerEvent::Up, false),
            Some(TriggerAction::Stop)
        );
        assert_eq!(sm.handle(TriggerEvent::Up, false), None);
    }

    #[test]
    fn mouse_toggle_does_not_need_a_previous_up() {
        let mut sm = TriggerStateMachine::new(NativeTrigger::Mouse4);
        for _ in 0..2 {
            assert_eq!(
                sm.handle(TriggerEvent::Down, true),
                Some(TriggerAction::Toggle)
            );
        }
    }

    #[test]
    fn mouse_buttons_toggle_on_down_and_ignore_other_input() {
        let mut sm = TriggerStateMachine::new(NativeTrigger::Mouse4);
        assert_eq!(
            sm.handle(TriggerEvent::Down, true),
            Some(TriggerAction::Toggle)
        );
        assert_eq!(sm.handle(TriggerEvent::OtherInput, true), None);
        assert_eq!(sm.handle(TriggerEvent::Up, true), None);

        assert_eq!(
            sm.handle(TriggerEvent::Down, false),
            Some(TriggerAction::Start)
        );
        assert_eq!(
            sm.handle(TriggerEvent::Up, false),
            Some(TriggerAction::Stop)
        );
    }

    #[test]
    fn parses_right_modifiers_and_extra_mouse_buttons_only() {
        for (raw, expected) in [
            ("rctrl", NativeTrigger::RightCtrl),
            ("rightctrl", NativeTrigger::RightCtrl),
            ("ralt", NativeTrigger::RightAlt),
            ("roption", NativeTrigger::RightAlt),
            ("rcmd", NativeTrigger::RightCmd),
            ("mousemiddle", NativeTrigger::MouseMiddle),
            ("mouse4", NativeTrigger::Mouse4),
            ("mouse5", NativeTrigger::Mouse5),
        ] {
            assert_eq!(NativeTrigger::parse(raw), Some(expected), "{raw}");
        }
        for rejected in [
            "ctrl",
            "lctrl",
            "alt",
            "lalt",
            "shift",
            "lshift",
            "cmd",
            "mouseleft",
            "mouseright",
        ] {
            assert_eq!(NativeTrigger::parse(rejected), None, "{rejected}");
        }
    }

    #[test]
    fn interrupted_holds_stop_once_and_toggles_rearm_without_firing() {
        for trigger in [NativeTrigger::Mouse4, NativeTrigger::RightCtrl] {
            let mut sm = TriggerStateMachine::new(trigger);
            assert_eq!(
                sm.handle(TriggerEvent::Down, false),
                Some(TriggerAction::Start)
            );
            assert_eq!(
                sm.handle(TriggerEvent::Interrupted, true),
                Some(TriggerAction::Stop)
            );
            assert!(!sm.is_down());
            assert_eq!(sm.handle(TriggerEvent::Up, true), None);
            let first = sm.handle(TriggerEvent::Down, true);
            assert_eq!(sm.handle(TriggerEvent::Interrupted, true), None);
            assert_eq!(sm.handle(TriggerEvent::Down, true), first);
            assert_eq!(
                sm.handle(TriggerEvent::Up, true),
                (!trigger.is_mouse()).then_some(TriggerAction::Toggle)
            );
        }
    }

    #[test]
    fn physical_release_check_waits_only_for_the_remaining_hold_interval() {
        let pressed = Instant::now();
        for (elapsed, remaining) in [(0, 250), (100, 150), (250, 0), (300, 0)] {
            let now = pressed + Duration::from_millis(elapsed);
            assert_eq!(
                physical_check_timeout(pressed, now),
                Duration::from_millis(remaining)
            );
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn retiring_a_listener_discards_queued_clicks_and_finishes_its_hold() {
        use std::sync::atomic::{AtomicBool, Ordering};
        for toggle in [true, false] {
            let retired = AtomicBool::new(false);
            let (tx, rx) = std::sync::mpsc::channel();
            for event in [TriggerEvent::Down, TriggerEvent::Up, TriggerEvent::Down] {
                tx.send(event).unwrap();
            }
            drop(tx);
            let mut actions = Vec::new();
            process_events(NativeTrigger::Mouse4, rx, &retired, |machine, event| {
                actions.extend(machine.handle(event, toggle));
                retired.store(true, Ordering::Release);
            });
            if toggle {
                assert_eq!(actions, [TriggerAction::Toggle]);
            } else {
                assert_eq!(actions, [TriggerAction::Start, TriggerAction::Stop]);
            }
        }
    }

    #[test]
    fn both_caps_lock_transitions_cancel_a_modifier_tap() {
        for flags in [MAC_FLAG_CONTROL, MAC_FLAG_CONTROL | (1 << 16)] {
            let mut machine = TriggerStateMachine::new(NativeTrigger::RightCtrl);
            machine.handle(TriggerEvent::Down, true);
            if let Some(event) = classify_mac_flags_changed(57, flags, NativeTrigger::RightCtrl) {
                machine.handle(event, true);
            }
            assert_eq!(machine.handle(TriggerEvent::Up, true), None);
        }
    }

    #[test]
    fn mac_left_side_modifiers_never_start_a_right_side_binding() {
        for (trigger, key, flags) in [
            (
                NativeTrigger::RightCtrl,
                59,
                MAC_FLAG_CONTROL | MAC_DEVICE_LCTRL,
            ),
            (
                NativeTrigger::RightAlt,
                58,
                MAC_FLAG_ALTERNATE | MAC_DEVICE_LALT,
            ),
            (
                NativeTrigger::RightCmd,
                55,
                MAC_FLAG_COMMAND | MAC_DEVICE_LCMD,
            ),
        ] {
            assert_eq!(
                classify_mac_flags_changed(key, flags, trigger),
                Some(TriggerEvent::OtherInput)
            );
            assert_eq!(classify_mac_flags_changed(key, 0, trigger), None);
        }
    }

    #[test]
    fn preheld_modifiers_cancel_only_toggle_even_if_released_first() {
        for (trigger, key, flags, left) in [
            (
                NativeTrigger::RightCtrl,
                MAC_KEYCODE_RIGHT_CTRL,
                MAC_FLAG_CONTROL | MAC_DEVICE_RCTRL,
                MAC_DEVICE_LCTRL,
            ),
            (
                NativeTrigger::RightAlt,
                MAC_KEYCODE_RIGHT_ALT,
                MAC_FLAG_ALTERNATE | MAC_DEVICE_RALT,
                MAC_DEVICE_LALT,
            ),
            (
                NativeTrigger::RightCmd,
                MAC_KEYCODE_RIGHT_CMD,
                MAC_FLAG_COMMAND | MAC_DEVICE_RCMD,
                MAC_DEVICE_LCMD,
            ),
        ] {
            for other in [
                1 << 17,
                2,
                4,
                left,
                1 << 23,
                MAC_FLAG_CONTROL,
                MAC_FLAG_COMMAND,
                MAC_FLAG_ALTERNATE,
            ] {
                if flags & other != 0 {
                    continue;
                }
                let down = classify_mac_flags_changed(key, flags | other, trigger).unwrap();
                let up = classify_mac_flags_changed(key, 0, trigger).unwrap();
                let mut machine = TriggerStateMachine::new(trigger);
                assert_eq!(machine.handle(down, true), None);
                assert_eq!(machine.handle(up, true), None);
                assert_eq!(machine.handle(down, false), Some(TriggerAction::Start));
                assert_eq!(machine.handle(up, false), Some(TriggerAction::Stop));
                let clean = classify_mac_flags_changed(key, flags | (1 << 16), trigger).unwrap();
                machine.handle(clean, true);
                assert_eq!(machine.handle(up, true), Some(TriggerAction::Toggle));
            }
        }
    }

    #[test]
    fn pressing_fn_interrupts_a_modifier_tap_but_releasing_it_does_not() {
        let trigger = NativeTrigger::RightCtrl;
        assert_eq!(
            classify_mac_flags_changed(63, 1 << 23, trigger),
            Some(TriggerEvent::OtherInput)
        );
        assert_eq!(classify_mac_flags_changed(63, 0, trigger), None);
    }

    #[test]
    fn releasing_another_modifier_does_not_cancel_a_tap() {
        assert_eq!(
            classify_mac_flags_changed(56, MAC_FLAG_CONTROL, NativeTrigger::RightCtrl),
            None
        );
    }

    #[test]
    fn mac_flags_changed_uses_right_device_mask_and_marks_other_modifiers() {
        // LeftCmd already held while RightCmd presses and releases: RightCmd
        // must still produce Up instead of sticking down on generic Command mask.
        let both_cmds = MAC_FLAG_COMMAND | MAC_DEVICE_LCMD | MAC_DEVICE_RCMD;
        let only_left_cmd = MAC_FLAG_COMMAND | MAC_DEVICE_LCMD;
        assert_eq!(
            classify_mac_flags_changed(MAC_KEYCODE_RIGHT_CMD, both_cmds, NativeTrigger::RightCmd),
            Some(TriggerEvent::ChordDown)
        );
        assert_eq!(
            classify_mac_flags_changed(
                MAC_KEYCODE_RIGHT_CMD,
                only_left_cmd,
                NativeTrigger::RightCmd
            ),
            Some(TriggerEvent::Up)
        );
        // Virtual keyboard without device-specific low bits falls back to generic mask.
        assert_eq!(
            classify_mac_flags_changed(
                MAC_KEYCODE_RIGHT_CTRL,
                MAC_FLAG_CONTROL,
                NativeTrigger::RightCtrl
            ),
            Some(TriggerEvent::Down)
        );
        assert_eq!(
            classify_mac_flags_changed(MAC_KEYCODE_RIGHT_CTRL, 0, NativeTrigger::RightCtrl),
            Some(TriggerEvent::Up)
        );
        // Another modifier (e.g. Shift keycode 56) emits OtherInput to cancel toggle chords.
        assert_eq!(
            classify_mac_flags_changed(56, 1 << 17, NativeTrigger::RightCtrl),
            Some(TriggerEvent::OtherInput)
        );
    }

    #[cfg(windows)]
    #[test]
    fn right_command_is_unavailable_on_windows_but_right_control_is_supported() {
        assert!(NativeTrigger::RightCtrl.supported_on_current_platform());
        assert!(!NativeTrigger::RightCmd.supported_on_current_platform());
        assert!(unsupported_message(NativeTrigger::RightCmd).contains("macOS"));
    }

    #[test]
    fn win_releasing_one_shift_keeps_the_other_in_the_chord() {
        for (first, second, released) in [(0x2a, 0x36, 0xA1), (0x36, 0x2a, 0xA0)] {
            let mut keys = WinModifiers::default();
            keys.update(0x10, 0, first);
            keys.update(0x10, 0, second);
            keys.update(0x10, WIN_RI_KEY_BREAK, first);
            assert_eq!(keys.down(NativeTrigger::RightCtrl), TriggerEvent::ChordDown);
            // A side-specific release must clear the matching generic Shift press.
            keys.update(released, WIN_RI_KEY_BREAK, second);
            assert_eq!(keys.down(NativeTrigger::RightCtrl), TriggerEvent::Down);
        }
    }

    #[test]
    fn win_raw_chords_preserve_modifier_sides_and_release_state() {
        for (key, flags, trigger, expected) in [
            (0x5B, 0, NativeTrigger::RightCtrl, TriggerEvent::ChordDown),
            (0x5C, 0, NativeTrigger::RightAlt, TriggerEvent::ChordDown),
            (
                WIN_VK_CONTROL,
                0,
                NativeTrigger::RightCtrl,
                TriggerEvent::ChordDown,
            ),
            (
                WIN_VK_CONTROL,
                WIN_RI_KEY_E0,
                NativeTrigger::RightAlt,
                TriggerEvent::ChordDown,
            ),
            (
                WIN_VK_MENU,
                0,
                NativeTrigger::RightAlt,
                TriggerEvent::ChordDown,
            ),
            (
                WIN_VK_MENU,
                WIN_RI_KEY_E0,
                NativeTrigger::RightCtrl,
                TriggerEvent::ChordDown,
            ),
            (
                WIN_VK_MENU,
                WIN_RI_KEY_E0,
                NativeTrigger::RightAlt,
                TriggerEvent::Down,
            ),
        ] {
            let mut keys = WinModifiers::default();
            keys.update(key, flags, 0);
            assert_eq!(keys.down(trigger), expected, "{key:#x} flags {flags}");
            keys.update(key, flags | WIN_RI_KEY_BREAK, 0);
            assert_eq!(keys.down(trigger), TriggerEvent::Down);
        }
    }

    #[test]
    fn win_left_and_extended_keys_do_not_masquerade_as_the_bound_modifier() {
        for (trigger, key) in [
            (NativeTrigger::RightCtrl, WIN_VK_CONTROL),
            (NativeTrigger::RightAlt, WIN_VK_MENU),
        ] {
            assert_eq!(
                classify_win_raw_keyboard(key, 0, trigger, false),
                Some(TriggerEvent::OtherInput)
            );
            assert_eq!(
                classify_win_raw_keyboard(key, WIN_RI_KEY_E0, trigger, false),
                Some(TriggerEvent::Down)
            );
        }
        assert_eq!(
            classify_win_raw_keyboard(WIN_VK_CONTROL, WIN_RI_KEY_E0, NativeTrigger::RightAlt, true),
            Some(TriggerEvent::OtherInput)
        );
    }

    #[test]
    fn win_queued_shift_release_does_not_turn_a_chord_into_a_tap() {
        let mut keys = WinModifiers::default();
        let mut sm = TriggerStateMachine::new(NativeTrigger::RightCtrl);
        keys.update(0x10, 0, 0x2a);
        keys.update(WIN_VK_CONTROL, WIN_RI_KEY_E0, 0);
        sm.handle(keys.down(NativeTrigger::RightCtrl), true);
        keys.update(0x10, WIN_RI_KEY_BREAK, 0x2a);
        assert_eq!(sm.handle(TriggerEvent::Up, true), None);
        sm.handle(keys.down(NativeTrigger::RightCtrl), true);
        assert_eq!(
            sm.handle(TriggerEvent::Up, true),
            Some(TriggerAction::Toggle)
        );
    }

    #[test]
    fn win_preheld_modifiers_exclude_the_bound_key_and_altgr_pair() {
        for (trigger, own, left) in [
            (NativeTrigger::RightCtrl, WIN_VK_RCONTROL, 0xA2),
            (NativeTrigger::RightAlt, WIN_VK_RMENU, 0xA4),
        ] {
            assert_eq!(win_modifier_down(trigger, |k| k == own), TriggerEvent::Down);
            for other in [0x10, left, 0x5B, 0x5C] {
                assert_eq!(
                    win_modifier_down(trigger, |k| k == own || k == other),
                    TriggerEvent::ChordDown
                );
            }
        }
        assert_eq!(
            win_modifier_down(NativeTrigger::RightAlt, |k| k == WIN_VK_RMENU || k == 0xA2),
            TriggerEvent::Down
        );
    }

    #[test]
    fn win_raw_keyboard_ignores_altgr_synthetic_ctrl_repeat_while_right_alt_held() {
        assert_eq!(
            classify_win_raw_keyboard(WIN_VK_MENU, WIN_RI_KEY_E0, NativeTrigger::RightAlt, false),
            Some(TriggerEvent::Down)
        );
        assert_eq!(
            classify_win_raw_keyboard(WIN_VK_CONTROL, 0, NativeTrigger::RightAlt, false),
            Some(TriggerEvent::OtherInput)
        );
        // Synthetic non-E0 VK_CONTROL auto-repeat during AltGr hold must not cancel toggle.
        assert_eq!(
            classify_win_raw_keyboard(WIN_VK_CONTROL, 0, NativeTrigger::RightAlt, true),
            None
        );
        // Real non-modifier key (e.g. 'A' = 0x41) still cancels toggle as OtherInput.
        assert_eq!(
            classify_win_raw_keyboard(0x41, 0, NativeTrigger::RightAlt, true),
            Some(TriggerEvent::OtherInput)
        );
        assert_eq!(
            classify_win_raw_keyboard(
                WIN_VK_MENU,
                WIN_RI_KEY_E0 | WIN_RI_KEY_BREAK,
                NativeTrigger::RightAlt,
                true
            ),
            Some(TriggerEvent::Up)
        );
    }
}
