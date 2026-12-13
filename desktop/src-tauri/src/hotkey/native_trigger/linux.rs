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
    let code = if let Some(button) = button {
        conn.grab_button(
            false,
            root,
            EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE,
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
        let symbols: &[u32] = match trigger {
            NativeTrigger::RightCtrl => &[0xffe4],
            NativeTrigger::RightAlt => &[0xffea, 0xfe03], // Alt_R or ISO_Level3_Shift
            _ => return Err(unsupported_message(trigger)),
        };
        let code = crate::linux_input::x11::keycode(&conn, symbols)?;
        conn.xinput_xi_query_version(2, 0)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        conn.xinput_xi_select_events(
            root,
            &[xinput::EventMask {
                deviceid: xinput::Device::ALL_MASTER.into(),
                mask: vec![
                    XIEventMask::RAW_KEY_PRESS
                        | XIEventMask::RAW_KEY_RELEASE
                        | XIEventMask::RAW_BUTTON_PRESS,
                ],
            }],
        )
        .map_err(|e| e.to_string())?
        .check()
        .map_err(|e| e.to_string())?;
        code
    };
    let (stop, wake) = UnixStream::pair().map_err(|e| e.to_string())?;
    let worker = thread::Builder::new()
        .name("x11-trigger".into())
        .spawn(move || {
            let mut machine = TriggerStateMachine::new(trigger);
            let mut captured = false;
            while let Some(event) = next_event(&conn, &wake) {
                let input = match event {
                    Event::ButtonPress(e) if button == Some(e.detail) => {
                        captured = capturing();
                        if captured {
                            let _ = app.emit_to("main", "captured-current-shortcut", ());
                            continue;
                        }
                        TriggerEvent::Down
                    }
                    Event::ButtonRelease(e) if button == Some(e.detail) => {
                        if std::mem::take(&mut captured) {
                            continue;
                        }
                        TriggerEvent::Up
                    }
                    Event::XinputRawKeyPress(e) if e.detail == u32::from(code) => {
                        if machine.is_down() {
                            continue;
                        }
                        // Inspect simultaneous key state only on the chosen modifier.
                        let alone = conn
                            .query_keymap()
                            .ok()
                            .and_then(|c| c.reply().ok())
                            .is_some_and(|mut reply| {
                                reply.keys[usize::from(code / 8)] &= !(1 << (code % 8));
                                reply.keys == [0; 32]
                            });
                        if alone {
                            TriggerEvent::Down
                        } else {
                            TriggerEvent::ChordDown
                        }
                    }
                    Event::XinputRawKeyRelease(e) if e.detail == u32::from(code) => {
                        TriggerEvent::Up
                    }
                    Event::XinputRawKeyPress(_) | Event::XinputRawButtonPress(_)
                        if machine.is_down() =>
                    {
                        TriggerEvent::OtherInput
                    }
                    _ => continue,
                };
                handle_trigger_event(&mut machine, &app, &state, input);
            }
            handle_trigger_event(&mut machine, &app, &state, TriggerEvent::Interrupted);
        })
        .map_err(|e| e.to_string())?;
    Ok(ActiveListener {
        trigger,
        stop: Box::new(move || {
            drop(stop);
            let _ = worker.join();
        }),
    })
}

// Closing the control socket wakes an idle listener without polling or
// synthesizing any keyboard events. Dropping its connection releases the grab.
fn next_event(conn: &RustConnection, wake: &UnixStream) -> Option<Event> {
    let mut fds = [wake.as_raw_fd(), conn.stream().as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    loop {
        if let Some(event) = conn.poll_for_event().ok()? {
            return Some(event);
        }
        // Both descriptors are borrowed for this call and the array has two slots.
        let result = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if result < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        if result <= 0 || fds[0].revents != 0 || fds[1].revents != libc::POLLIN {
            return None;
        }
    }
}
