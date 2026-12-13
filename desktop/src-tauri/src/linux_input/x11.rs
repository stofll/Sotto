use std::time::Duration;

use x11rb::{
    connection::Connection,
    protocol::{
        xproto::{ConnectionExt, KeyButMask, KEY_PRESS_EVENT, KEY_RELEASE_EVENT},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

pub fn keycode(conn: &RustConnection, symbols: &[u32]) -> Result<u8, String> {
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
            .position(|row| row.contains(symbol))
        {
            return Ok(first + index as u8);
        }
    }
    Err("X11: missing key in keyboard map".into())
}

fn clear_modifiers(mask: KeyButMask) -> bool {
    (mask
        & (KeyButMask::CONTROL
            | KeyButMask::SHIFT
            | KeyButMask::MOD1
            | KeyButMask::MOD4
            | KeyButMask::MOD5))
        == KeyButMask::default()
}

pub fn paste(auto_submit: bool, matches: impl Fn() -> bool) -> Result<(), String> {
    paste_when_ready(auto_submit, matches, || {
        std::thread::sleep(Duration::from_millis(10))
    })
}

fn paste_when_ready(
    auto_submit: bool,
    matches: impl Fn() -> bool,
    mut wait: impl FnMut(),
) -> Result<(), String> {
    let (conn, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let root = conn.setup().roots[screen].root;
    // A physical V works across XKB groups. With only a Cyrillic group
    // GTK has no Latin accelerator, so choose Shift+Insert before sending.
    let (modifier, paste_key) = match keycode(&conn, &[u32::from(b'v')]) {
        Ok(v) => (keycode(&conn, &[0xffe3])?, v), // Control_L
        Err(_) => (keycode(&conn, &[0xffe1])?, keycode(&conn, &[0xff63])?),
    };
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
    if target == 0 || target != focus()? {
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
    let mut released = false;
    let result = key(modifier, KEY_PRESS_EVENT).and_then(|_| {
        let result = key(paste_key, KEY_PRESS_EVENT);
        released = key(paste_key, KEY_RELEASE_EVENT).is_ok();
        result
    });
    released &= key(modifier, KEY_RELEASE_EVENT).is_ok();
    result?;
    if auto_submit && released {
        std::thread::sleep(Duration::from_millis(30));
        let idle = conn
            .query_pointer(root)
            .ok()
            .and_then(|reply| reply.reply().ok())
            .is_some_and(|reply| clear_modifiers(reply.mask));
        if let Ok(enter) = keycode(&conn, &[0xff0d]) {
            if idle && matches() && focus().ok() == Some(target) {
                let _ = key(enter, KEY_PRESS_EVENT);
                let _ = key(enter, KEY_RELEASE_EVENT);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_modifiers_block_paste_but_locks_do_not() {
        assert!(clear_modifiers(KeyButMask::LOCK | KeyButMask::MOD2));
        for key in [
            KeyButMask::CONTROL,
            KeyButMask::SHIFT,
            KeyButMask::MOD1,
            KeyButMask::MOD4,
            KeyButMask::MOD5,
        ] {
            assert!(!clear_modifiers(key | KeyButMask::LOCK));
        }
    }

    #[test]
    #[ignore = "requires an isolated X server and a focused test editor"]
    fn native_x11_paste() {
        paste(
            std::env::var_os("SOTTO_TEST_ENTER").is_some(),
            expected_clipboard,
        )
        .unwrap();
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
