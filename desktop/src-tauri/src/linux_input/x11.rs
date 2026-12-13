use super::PasteResult;
use std::time::Duration;

use x11rb::{
    connection::Connection,
    protocol::{
        xkb::{self, ConnectionExt as _},
        xproto::{ConnectionExt, KeyButMask, KEY_PRESS_EVENT, KEY_RELEASE_EVENT},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

pub fn keycode(conn: &RustConnection, symbols: &[u32]) -> Result<u8, String> {
    // Core X11 exposes the unshifted levels of groups 1 and 2 in
    // columns 0 and 2. Never fall back to group 1 when another is active.
    let group = u8::from(
        conn.xkb_get_state(xkb::ID::USE_CORE_KBD.into())
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .group,
    );
    if group > 1 {
        return Err(crate::ui_text::t(
            "Не удалось определить клавишу вставки. Проверьте раскладку.",
        ));
    }
    let setup = conn.setup();
    let first = setup.min_keycode;
    let mapping = conn
        .get_keyboard_mapping(first, setup.max_keycode - first + 1)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    for symbol in symbols {
        if let Some(index) = mapping
            .keysyms
            .chunks(usize::from(mapping.keysyms_per_keycode))
            .position(|row| row.get(usize::from(group) * 2) == Some(symbol))
        {
            return Ok(first + index as u8);
        }
    }
    Err(crate::ui_text::t(
        "Не удалось определить клавишу вставки. Проверьте раскладку.",
    ))
}

fn clear_modifiers(mask: KeyButMask) -> bool {
    (mask
        & (KeyButMask::CONTROL
            | KeyButMask::SHIFT
            | KeyButMask::MOD1
            | KeyButMask::MOD3
            | KeyButMask::MOD4
            | KeyButMask::MOD5))
        == KeyButMask::default()
}

pub fn paste(auto_submit: bool, matches: impl Fn() -> bool) -> Result<PasteResult, String> {
    paste_when_ready(auto_submit, matches, || {
        std::thread::sleep(Duration::from_millis(10))
    })
}

fn paste_when_ready(
    auto_submit: bool,
    matches: impl Fn() -> bool,
    mut wait: impl FnMut(),
) -> Result<PasteResult, String> {
    let (conn, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
    conn.xkb_use_extension(1, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    let root = conn.setup().roots[screen].root;
    // Shift+Insert may paste PRIMARY instead of the verified CLIPBOARD.
    let modifier = keycode(&conn, &[0xffe3])?;
    let paste_key = keycode(&conn, &[u32::from(b'v')])?;
    let focus = || {
        conn.get_input_focus()
            .map_err(|e| e.to_string())?
            .reply()
            .map(|r| r.focus)
            .map_err(|e| e.to_string())
    };
    let target = focus()?;
    for n in 0..=25 {
        let mask = conn
            .query_pointer(root)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .mask;
        if clear_modifiers(mask) {
            break;
        }
        if n == 25 {
            return Err(crate::ui_text::t(
                "Отпустите клавиши и вставьте текст вручную.",
            ));
        }
        wait();
    }
    // A copy in the same window can change the selection while Ctrl is
    // held. Read it again, then check focus after the potentially slow read.
    if !matches() {
        return Err(crate::ui_text::t(
            "Буфер обмена изменился. Вставка отменена.",
        ));
    }
    if target <= 1
        || target == root
        || target != focus()?
        || !clear_modifiers(
            conn.query_pointer(root)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?
                .mask,
        )
    {
        return Err(crate::ui_text::t(
            "Активное окно изменилось. Вставьте текст вручную.",
        ));
    }
    let key = |code, event| {
        conn.xtest_fake_input(event, code, 0, root, 0, 0, 0)
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| e.to_string())
    };
    let enter = if auto_submit {
        Some(keycode(&conn, &[0xff0d])?)
    } else {
        None
    };
    send_keys(modifier, paste_key, enter, key, |submit| {
        if submit {
            std::thread::sleep(Duration::from_millis(30));
        }
        if !matches() || focus()? != target || keycode(&conn, &[u32::from(b'v')])? != paste_key {
            return Err("X11: paste target changed".into());
        }
        let mut mask = conn
            .query_pointer(root)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?
            .mask;
        if !submit {
            if u16::from(mask) & u16::from(KeyButMask::CONTROL) == 0 {
                return Err("X11: Ctrl released".into());
            }
            mask = KeyButMask::from(u16::from(mask) & !u16::from(KeyButMask::CONTROL));
        }
        if !clear_modifiers(mask) {
            return Err("X11: paste target changed".into());
        }
        Ok(())
    })
}

fn send_keys(
    modifier: u8,
    paste: u8,
    enter: Option<u8>,
    mut key: impl FnMut(u8, u8) -> Result<(), String>,
    mut check: impl FnMut(bool) -> Result<(), String>,
) -> Result<PasteResult, String> {
    let chord = key(modifier, KEY_PRESS_EVENT).and_then(|_| {
        check(false)?;
        key(paste, KEY_PRESS_EVENT).and(key(paste, KEY_RELEASE_EVENT))
    });
    chord.and(key(modifier, KEY_RELEASE_EVENT))?;
    if let Some(enter) = enter {
        if check(true).is_err() {
            return Ok(PasteResult::SubmitSkipped);
        }
        if key(enter, KEY_PRESS_EVENT)
            .and(key(enter, KEY_RELEASE_EVENT))
            .is_err()
        {
            return Ok(PasteResult::SubmitUnconfirmed);
        }
    }
    Ok(PasteResult::Delivered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_change_after_paste_skips_only_enter() {
        let mut events = Vec::new();
        let result = send_keys(
            1,
            2,
            Some(3),
            |key, event| {
                events.push((key, event));
                Ok(())
            },
            |submit| {
                if submit {
                    Err("changed".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result, Ok(PasteResult::SubmitSkipped));
        assert_eq!(
            events,
            [
                (1, KEY_PRESS_EVENT),
                (2, KEY_PRESS_EVENT),
                (2, KEY_RELEASE_EVENT),
                (1, KEY_RELEASE_EVENT)
            ]
        );
    }

    #[test]
    fn x11_errors_preserve_delivery_and_release_keys() {
        for failed in 0..6 {
            let mut events = vec![];
            let result = send_keys(
                1,
                2,
                Some(3),
                |code, event| {
                    events.push((code, event));
                    if events.len() == failed + 1 {
                        Err("lost".into())
                    } else {
                        Ok(())
                    }
                },
                |_| Ok(()),
            );
            if failed < 4 {
                assert!(result.is_err());
            } else {
                assert_eq!(result, Ok(PasteResult::SubmitUnconfirmed));
            }
            assert!(events.contains(&(1, KEY_RELEASE_EVENT)));
            assert_eq!(events.iter().any(|(code, _)| *code == 3), failed >= 4);
            assert_eq!(
                events.len(),
                match failed {
                    0 => 2,
                    1..=3 => 4,
                    _ => 6,
                }
            );
        }
    }

    #[test]
    fn held_modifiers_block_paste_but_locks_do_not() {
        assert!(clear_modifiers(KeyButMask::LOCK | KeyButMask::MOD2));
        for key in [
            KeyButMask::CONTROL,
            KeyButMask::SHIFT,
            KeyButMask::MOD1,
            KeyButMask::MOD3,
            KeyButMask::MOD4,
            KeyButMask::MOD5,
        ] {
            assert!(!clear_modifiers(key | KeyButMask::LOCK));
        }
    }

    #[test]
    #[ignore = "requires an isolated X server and a focused test editor"]
    fn native_x11_paste() {
        let result = paste(
            std::env::var_os("SOTTO_TEST_ENTER").is_some(),
            expected_clipboard,
        );
        assert_eq!(
            result.is_err(),
            std::env::var_os("SOTTO_TEST_NO_V").is_some(),
            "{result:?}"
        );
    }

    fn expected_clipboard() -> bool {
        let read = std::process::Command::new("xclip")
            .args(["-selection", "clipboard", "-o"])
            .output()
            .unwrap();
        read.status.success() && read.stdout == "Sotto тест".as_bytes()
    }

    #[test]
    #[ignore = "requires an isolated X server and a focused test editor"]
    fn native_x11_modifier_pressed_during_read_prevents_injection() {
        use std::{cell::Cell, process::Command};
        let count = Cell::new(0);
        let shift = |action| {
            Command::new("xdotool")
                .args([action, "Shift_L"])
                .status()
                .unwrap()
                .success()
        };
        let result = paste(true, || {
            count.set(count.get() + 1);
            if count.get() == 2 {
                assert!(shift("keydown"))
            }
            expected_clipboard()
        });
        assert!(shift("keyup"));
        assert_eq!(count.get(), 2);
        assert!(result.is_err());
    }

    #[test]
    #[ignore = "requires an isolated X server and a focused test editor"]
    fn native_x11_changed_selection_aborts_before_paste_and_submit() {
        use std::process::Command;

        assert!(expected_clipboard());
        let mut waited = false;
        let result = paste_when_ready(true, expected_clipboard, || {
            assert!(!waited);
            waited = true;
            assert!(Command::new("xclip")
                .args(["-selection", "clipboard", "replacement"])
                .status()
                .unwrap()
                .success());
            assert!(Command::new("xdotool")
                .args(["keyup", "Control_L"])
                .status()
                .unwrap()
                .success());
        });
        assert!(waited);
        assert!(!expected_clipboard());
        assert_eq!(
            result,
            Err(crate::ui_text::t(
                "Буфер обмена изменился. Вставка отменена."
            ))
        );
    }
}
