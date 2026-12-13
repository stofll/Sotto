//! Linux preserves plain text and images. Compare the actual snapshot
//! again before replacing it. There is no atomic compare-and-swap, so
//! another application can still race the final write.

use crate::clipboard::bounded_read;
use arboard::Error::ContentNotAvailable;
use std::sync::Arc;
use tauri::image::Image;
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

use super::WriteError;

pub struct Clipboard {
    app: AppHandle,
}

impl Clipboard {
    pub fn new(app: &AppHandle) -> Self {
        Self { app: app.clone() }
    }
}

impl super::Store for Clipboard {
    type Session = Plugin;

    fn open(&self) -> Result<Plugin, String> {
        Ok(Plugin(self.app.clone(), read_snapshot()?))
    }
}

pub struct Plugin(AppHandle, Arc<Snapshot>);

#[derive(PartialEq)]
pub enum Snapshot {
    Empty,
    Text(String),
    Image {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
}

type Stamp = Arc<Snapshot>;

fn confirm(expected: &Stamp, current: Result<Stamp, String>) -> Result<(), WriteError<Stamp>> {
    match current {
        Ok(actual) if &actual == expected => Ok(()),
        Ok(_) => Err(WriteError::Changed),
        Err(error) => Err(WriteError::Failed { error, left: None }),
    }
}

// An unsupported or interrupted transfer can look like missing content.
// Clear on restore only if there really was no owner before the paste.
fn no_selection() -> bool {
    if crate::linux_input::wayland() {
        use wl_clipboard_rs::paste::{get_mime_types, ClipboardType, Error, Seat};
        match get_mime_types(ClipboardType::Regular, Seat::Unspecified) {
            Err(Error::ClipboardEmpty) => return true,
            Err(Error::MissingProtocol { .. }) => (),
            _ => return false,
        }
    }
    use x11rb::protocol::xproto::ConnectionExt;
    let Ok((conn, _)) = x11rb::connect(None) else {
        return false;
    };
    let owner = || {
        let atom = conn
            .intern_atom(false, b"CLIPBOARD")
            .ok()?
            .reply()
            .ok()?
            .atom;
        Some(conn.get_selection_owner(atom).ok()?.reply().ok()?.owner)
    };
    owner() == Some(x11rb::NONE)
}

fn read_snapshot() -> Result<Arc<Snapshot>, String> {
    bounded_read(|| {
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        match clipboard.get_text() {
            Ok(text) => return Ok(Arc::new(Snapshot::Text(text))),
            Err(ContentNotAvailable) => (),
            Err(e) => return Err(e.to_string()),
        }
        match clipboard.get_image() {
            Ok(image) => Ok(Arc::new(Snapshot::Image {
                rgba: image.bytes.into_owned(),
                width: image.width as u32,
                height: image.height as u32,
            })),
            Err(ContentNotAvailable) if no_selection() => Ok(Arc::new(Snapshot::Empty)),
            Err(e) => Err(e.to_string()),
        }
    })
}

impl super::Session for Plugin {
    type Snapshot = Arc<Snapshot>;
    type Stamp = Stamp;

    fn stamp(&self) -> Stamp {
        self.1.clone()
    }

    fn capture(&self) -> Result<Arc<Snapshot>, String> {
        Ok(self.1.clone())
    }

    fn replace_with_text(
        &mut self,
        text: &str,
        expected: &Stamp,
    ) -> Result<Stamp, WriteError<Stamp>> {
        confirm(expected, read_snapshot())?;
        match crate::clipboard::copy_to_clipboard(&self.0, text) {
            Ok(()) => Ok(Arc::new(Snapshot::Text(text.to_owned()))),
            Err(error) => Err(WriteError::Failed { error, left: None }),
        }
    }

    fn replace_with(
        &mut self,
        snapshot: &Arc<Snapshot>,
        expected: &Stamp,
    ) -> Result<Stamp, WriteError<Stamp>> {
        confirm(expected, read_snapshot())?;
        let clipboard = self.0.clipboard();
        let written = match snapshot.as_ref() {
            Snapshot::Empty => clipboard.clear(),
            Snapshot::Text(text) => clipboard.write_text(text.as_str()),
            Snapshot::Image {
                rgba,
                width,
                height,
            } => clipboard.write_image(&Image::new_owned(rgba.clone(), *width, *height)),
        };
        match written {
            Ok(()) => Ok(snapshot.clone()),
            Err(error) => Err(WriteError::Failed {
                error: error.to_string(),
                left: None,
            }),
        }
    }
}

#[test]
fn changing_image_or_unknown_read_never_matches() {
    let image = |v| {
        Arc::new(Snapshot::Image {
            rgba: vec![v; 4],
            width: 1,
            height: 1,
        })
    };
    assert!(image(1) == image(1));
    assert!(image(1) != image(2));
    assert!(matches!(
        confirm(&image(1), Err("timeout".into())),
        Err(WriteError::Failed { left: None, .. })
    ));
    assert!(matches!(
        confirm(&image(1), Ok(image(2))),
        Err(WriteError::Changed)
    ));
    assert!(confirm(&image(1), Ok(image(1))).is_ok());
}
