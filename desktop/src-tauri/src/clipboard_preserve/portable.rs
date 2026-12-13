//! Linux preserves plain text and images. Compare the actual snapshot
//! again before replacing it. There is no atomic compare-and-swap, so
//! another application can still race the final write.

use crate::clipboard::{bounded_read, ClipboardAccess};
use arboard::Error::ContentNotAvailable;
use std::{cell::RefCell, sync::Arc};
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
        Ok(Plugin(self.app.clone(), RefCell::new(None)))
    }
}

pub struct Plugin(AppHandle, RefCell<Option<Arc<Snapshot>>>);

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

pub struct Stamp(Option<Arc<Snapshot>>);

impl PartialEq for Stamp {
    fn eq(&self, other: &Self) -> bool {
        self.0.is_some() && self.0 == other.0
    }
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
            Err(ContentNotAvailable) => Ok(Arc::new(Snapshot::Empty)),
            Err(e) => Err(e.to_string()),
        }
    })
}

impl super::Session for Plugin {
    type Snapshot = Arc<Snapshot>;
    type Stamp = Stamp;

    fn stamp(&self) -> Stamp {
        let snapshot = read_snapshot().ok();
        self.1.replace(snapshot.clone());
        Stamp(snapshot)
    }

    fn capture(&self) -> Result<Arc<Snapshot>, String> {
        self.1
            .take()
            .ok_or_else(|| "clipboard unavailable".to_string())
    }

    fn replace_with_text(
        &mut self,
        text: &str,
        expected: &Stamp,
    ) -> Result<Stamp, WriteError<Stamp>> {
        if &self.stamp() != expected {
            return Err(WriteError::Changed);
        }
        match crate::clipboard::copy_to_clipboard(&self.0, text) {
            Ok(()) => Ok(Stamp(Some(Arc::new(Snapshot::Text(text.to_owned()))))),
            Err(error) => Err(WriteError::Failed { error, left: None }),
        }
    }

    fn replace_with(
        &mut self,
        snapshot: &Arc<Snapshot>,
        expected: &Stamp,
    ) -> Result<Stamp, WriteError<Stamp>> {
        if &self.stamp() != expected {
            return Err(WriteError::Changed);
        }
        let clipboard = self.0.clipboard();
        let _guard =
            ClipboardAccess::acquire().map_err(|error| WriteError::Failed { error, left: None })?;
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
            Ok(()) => Ok(Stamp(Some(snapshot.clone()))),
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
        Stamp(Some(Arc::new(Snapshot::Image {
            rgba: vec![v; 4],
            width: 1,
            height: 1,
        })))
    };
    assert!(image(1) == image(1));
    assert!(image(1) != image(2));
    assert!(Stamp(None) != Stamp(None));
}
