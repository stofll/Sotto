//! X11 passive button grabs and non-consuming right-side modifier gestures.
//! Subscribe to XI2 only for an explicitly selected modifier. Other key presses
//! merely invalidate a tap, without decoding or storing any typed characters.
use std::{
    os::{fd::AsRawFd, unix::net::UnixStream},
    thread,
};

use tauri::Emitter;
use x11rb::{
    connection::Connection,
    protocol::{
        xinput::{self, ConnectionExt as _, XIEventMask},
        xkb::{self, ConnectionExt as _},
        xproto::{ButtonIndex, ConnectionExt, EventMask, GrabMode, ModMask},
        Event,
    },
    rust_connection::RustConnection,
};

use super::*;

pub(super) fn start(
    app: AppHandle,
    state: AppState,
    trigger: NativeTrigger,
) -> Result<ActiveListener, String> {
    let (conn, screen) = x11rb::connect(None).map_err(|e| e.to_string())?;
    let root = conn.setup().roots[screen].root;
    let button = match trigger {
        NativeTrigger::MouseMiddle => Some(2u8),
        NativeTrigger::Mouse4 => Some(8),
        NativeTrigger::Mouse5 => Some(9),
        _ => None,
    };
    let version = conn
        .xinput_xi_query_version(2, 1)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    if (version.major_version, version.minor_version) < (2, 1) {
        return Err("XInput 2.1 required".into());
    }
    let mask = if button.is_some() {
        XIEventMask::RAW_BUTTON_RELEASE
    } else {
        XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE | XIEventMask::RAW_BUTTON_PRESS
    };
    conn.xinput_xi_select_events(
        root,
        &[xinput::EventMask {
            deviceid: xinput::Device::ALL_MASTER.into(),
            mask: vec![mask],
        }],
    )
    .map_err(|e| e.to_string())?
    .check()
    .map_err(|e| e.to_string())?;
    let code = if let Some(button) = button {
        conn.grab_button(
            false,
            root,
            EventMask::BUTTON_PRESS,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
            x11rb::NONE,
            x11rb::NONE,
            ButtonIndex::from(button),
            ModMask::ANY,
        )
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
        button
    } else {
        let name = match trigger {
            NativeTrigger::RightCtrl => b"RCTL",
            NativeTrigger::RightAlt => b"RALT",
            _ => return Err(unsupported_message(trigger)),
        };
        physical_key(&conn, name)?
    };
    // Seed once, then follow XI2 order. A query during a delayed key
    // press can already include unrelated keys from after its release.
    let mut keys = if button.is_none() {
        PressedKeys(
            conn.query_keymap()
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?
                .keys,
        )
    } else {
        PressedKeys::default()
    };
    let (stop, wake) = UnixStream::pair().map_err(|e| e.to_string())?;
    let retired = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = retired.clone();
    let worker = thread::Builder::new()
        .name("x11-trigger".into())
        .spawn(move || {
            let mut machine = TriggerStateMachine::new(trigger);
            let mut captured = false;
            let mut checked = std::time::Instant::now();
            while let Some(event) = next_event(
                &conn,
                &wake,
                &mut checked,
                &mut keys,
                machine.is_down().then_some((code, button.is_some(), root)),
            ) {
                if stopped.load(std::sync::atomic::Ordering::Acquire) {
                    break;
                }
                if !machine.is_down() {
                    checked = std::time::Instant::now();
                }
                let input = match event {
                    None => {
                        keys.update(code, false);
                        TriggerEvent::Interrupted
                    }
                    Some(Event::ButtonPress(e)) if button == Some(e.detail) => {
                        // Only the trigger press is consumed. XI2 reports the release
                        // even if another window takes a grab in the meantime.
                        if conn.ungrab_pointer(e.time).is_err() || conn.flush().is_err() {
                            break;
                        }
                        captured = capturing();
                        if captured {
                            let _ = app.emit_to("main", "captured-current-shortcut", ());
                            continue;
                        }
                        TriggerEvent::Down
                    }
                    Some(Event::XinputRawButtonRelease(e))
                        if button.map(u32::from) == Some(e.detail) =>
                    {
                        if std::mem::take(&mut captured) {
                            continue;
                        }
                        TriggerEvent::Up
                    }
                    Some(Event::XinputRawKeyPress(e)) => {
                        let Ok(key) = u8::try_from(e.detail) else {
                            continue;
                        };
                        keys.update(key, true);
                        if key == code {
                            if machine.is_down() {
                                continue;
                            }
                            keys.modifier_press(code)
                        } else if machine.is_down() {
                            TriggerEvent::OtherInput
                        } else {
                            continue;
                        }
                    }
                    Some(Event::XinputRawKeyRelease(e)) => {
                        let Ok(key) = u8::try_from(e.detail) else {
                            continue;
                        };
                        keys.update(key, false);
                        if key != code {
                            continue;
                        }
                        TriggerEvent::Up
                    }
                    Some(Event::XinputRawButtonPress(_)) if machine.is_down() => {
                        TriggerEvent::OtherInput
                    }
                    _ => continue,
                };
                handle_trigger_event(&mut machine, &app, &state, input);
            }
            handle_trigger_event(&mut machine, &app, &state, TriggerEvent::Interrupted);
            if !stopped.swap(true, std::sync::atomic::Ordering::AcqRel) {
                let _ = app.emit_to("main", "linux-input-changed", ());
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(ActiveListener {
        trigger,
        retired: retired.clone(),
        stop: Box::new(move || {
            retired.store(true, std::sync::atomic::Ordering::Release);
            drop(stop);
            let _ = worker.join();
        }),
    })
}

#[derive(Default)]
struct PressedKeys([u8; 32]);

impl PressedKeys {
    fn update(&mut self, code: u8, pressed: bool) {
        let byte = &mut self.0[usize::from(code / 8)];
        let mask = 1 << (code % 8);
        if pressed {
            *byte |= mask
        } else {
            *byte &= !mask
        }
    }

    // The trigger is already up. Finish a queued tap, or preserve the
    // unrelated key transition before interrupting the gesture immediately.
    fn buffered_release(&mut self, event: Event, code: u8, mouse: bool) -> Option<Event> {
        match &event {
            Event::XinputRawKeyRelease(e) if !mouse && e.detail == u32::from(code) => {
                return Some(event)
            }
            Event::XinputRawButtonRelease(e) if mouse && e.detail == u32::from(code) => {
                return Some(event)
            }
            Event::XinputRawKeyPress(e) => self.update(u8::try_from(e.detail).ok()?, true),
            Event::XinputRawKeyRelease(e) => self.update(u8::try_from(e.detail).ok()?, false),
            _ => (),
        }
        None
    }

    fn modifier_press(&self, code: u8) -> TriggerEvent {
        let mut other = self.0;
        other[usize::from(code / 8)] &= !(1 << (code % 8));
        if other == [0; 32] {
            TriggerEvent::Down
        } else {
            TriggerEvent::ChordDown
        }
    }
}

#[test]
fn interrupted_gesture_preserves_buffered_key_transitions() {
    let mut keys = PressedKeys::default();
    let other = xinput::RawKeyPressEvent {
        detail: 38,
        ..Default::default()
    };
    assert!(keys
        .buffered_release(Event::XinputRawKeyPress(other.clone()), 105, false)
        .is_none());
    assert!(matches!(keys.modifier_press(105), TriggerEvent::ChordDown));
    assert!(keys
        .buffered_release(Event::XinputRawKeyRelease(other), 105, false)
        .is_none());
    assert!(matches!(keys.modifier_press(105), TriggerEvent::Down));
    let trigger = xinput::RawKeyReleaseEvent {
        detail: 105,
        ..Default::default()
    };
    assert!(keys
        .buffered_release(Event::XinputRawKeyRelease(trigger), 105, false)
        .is_some());
}

#[test]
fn queued_keys_only_cancel_a_tap_when_they_overlap() {
    let tap = |events: &[(u8, bool)]| {
        let mut keys = PressedKeys::default();
        let mut machine = TriggerStateMachine::new(NativeTrigger::RightCtrl);
        let mut toggles = 0;
        for &(key, pressed) in events {
            keys.update(key, pressed);
            let input = match (key, pressed) {
                (105, true) => keys.modifier_press(key),
                (105, false) => TriggerEvent::Up,
                (_, true) => TriggerEvent::OtherInput,
                _ => continue,
            };
            if machine.handle(input, true) == Some(TriggerAction::Toggle) {
                toggles += 1
            }
        }
        toggles
    };
    assert_eq!(tap(&[(105, true), (105, false), (42, true)]), 1);
    assert_eq!(tap(&[(105, true), (42, true), (105, false)]), 0);
    assert_eq!(
        tap(&[(42, true), (105, true), (42, false), (105, false)]),
        0
    );
}

fn physical_key(conn: &RustConnection, name: &[u8; 4]) -> Result<u8, String> {
    conn.xkb_use_extension(1, 0)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    let names = conn
        .xkb_get_names(xkb::ID::USE_CORE_KBD.into(), xkb::NameDetail::KEY_NAMES)
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    names
        .value_list
        .key_names
        .unwrap_or_default()
        .iter()
        .position(|k| &k.name == name)
        .map(|index| names.first_key + index as u8)
        .ok_or_else(|| "XKB: physical key missing".into())
}

#[test]
#[ignore = "requires Xvfb with evdev keycodes"]
fn native_x11_physical_modifiers() {
    let (conn, _) = x11rb::connect(None).unwrap();
    assert_eq!(physical_key(&conn, b"RALT").unwrap(), 108);
    assert_eq!(physical_key(&conn, b"RCTL").unwrap(), 105);
}

// Closing the control socket wakes an idle listener without polling or
// synthesizing any keyboard events. Dropping its connection releases the grab.
fn next_event(
    conn: &RustConnection,
    wake: &UnixStream,
    checked: &mut std::time::Instant,
    keys: &mut PressedKeys,
    held: Option<(u8, bool, u32)>,
) -> Option<Option<Event>> {
    let mut fds = [wake.as_raw_fd(), conn.stream().as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        let timeout = if held.is_some() {
            100_i32.saturating_sub(checked.elapsed().as_millis().min(100) as i32)
        } else {
            -1
        };
        if timeout != 0 {
            if let Some(event) = conn.poll_for_event().ok()? {
                return Some(Some(event));
            }
        }
        // Both descriptors are borrowed for this call and the array has two slots.
        let result = if timeout == 0 {
            0
        } else {
            unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) }
        };
        if result < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if result == 0 {
            *checked = std::time::Instant::now();
            let (code, mouse, root) = held?;
            let down = if mouse {
                let device = conn
                    .xinput_xi_get_client_pointer(x11rb::NONE)
                    .ok()?
                    .reply()
                    .ok()?
                    .deviceid;
                conn.xinput_xi_query_pointer(root, device)
                    .ok()?
                    .reply()
                    .ok()?
                    .buttons
                    .first()
                    .is_some_and(|mask| mask & (1 << code) != 0)
            } else {
                conn.query_keymap().ok()?.reply().ok()?.keys[usize::from(code / 8)]
                    & (1 << (code % 8))
                    != 0
            };
            if !down {
                return Some(
                    conn.poll_for_event()
                        .ok()?
                        .and_then(|event| keys.buffered_release(event, code, mouse)),
                );
            }
            continue;
        }
        if result < 0 || fds[0].revents != 0 || fds[1].revents != libc::POLLIN {
            return None;
        }
    }
}
