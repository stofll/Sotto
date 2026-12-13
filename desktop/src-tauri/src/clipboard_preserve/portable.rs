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

// An owner can keep a Wayland data pipe open forever. Stop the read
// itself so that the next dictation can acquire the reader permit.
fn read_pipe(mut pipe: impl std::io::Read + std::os::fd::AsRawFd) -> std::io::Result<Vec<u8>> {
    use std::{
        io,
        time::{Duration, Instant},
    };
    let deadline = Instant::now() + Duration::from_millis(220);
    let mut fd = libc::pollfd {
        fd: pipe.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut bytes = Vec::new();
    let mut chunk = [0; 16384];
    loop {
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as i32;
        // SAFETY: this reader exclusively owns the pipe, and fd lives through poll.
        if wait == 0 || unsafe { libc::poll(&mut fd, 1, wait) } <= 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let count = pipe.read(&mut chunk)?;
        if count == 0 {
            return Ok(bytes);
        }
        if bytes.len() + count > 64 * 1024 * 1024 {
            return Err(io::Error::other("clipboard too large"));
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
}

fn wayland_snapshot(text_only: bool) -> Result<Option<Snapshot>, String> {
    use wl_clipboard_rs::paste::{
        get_contents, get_mime_types, ClipboardType, Error, MimeType, Seat,
    };
    let types = match get_mime_types(ClipboardType::Regular, Seat::Unspecified) {
        Err(Error::ClipboardEmpty) => return Ok(Some(Snapshot::Empty)),
        Err(Error::MissingProtocol { .. }) => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(types) => types,
    };
    let mime = selection_mime(&types, text_only)?;
    let (pipe, _) = get_contents(
        ClipboardType::Regular,
        Seat::Unspecified,
        MimeType::Specific(mime),
    )
    .map_err(|e| e.to_string())?;
    let bytes = read_pipe(pipe).map_err(|e| e.to_string())?;
    decode_selection(mime, bytes).map(Some)
}

fn selection_mime(
    types: &std::collections::HashSet<String>,
    text_only: bool,
) -> Result<&'static str, String> {
    if types.contains("x-kde-passwordManagerHint") {
        return Err("clipboard marked private".into());
    }
    let mime = [
        "text/plain;charset=utf-8",
        "text/plain;charset=UTF-8",
        "UTF8_STRING",
        "text/plain",
        "image/png",
    ]
    .into_iter()
    .find(|mime| types.contains(*mime) && (!text_only || *mime != "image/png"))
    .ok_or("unsupported clipboard format")?;
    Ok(mime)
}

#[test]
fn private_clipboard_cannot_be_republished_as_plain_text() {
    let mut types = std::collections::HashSet::from(["text/plain".to_owned()]);
    assert_eq!(selection_mime(&types, false).unwrap(), "text/plain");
    types.insert("x-kde-passwordManagerHint".into());
    for only in [false, true] {
        assert!(selection_mime(&types, only).is_err());
    }
}

fn decode_selection(mime: &str, bytes: Vec<u8>) -> Result<Snapshot, String> {
    if mime == "image/png" {
        let (width, height) =
            image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
                .into_dimensions()
                .map_err(|e| e.to_string())?;
        if u64::from(width) * u64::from(height) > 16 * 1024 * 1024 {
            return Err("clipboard image too large".into());
        }
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        return Ok(Snapshot::Image {
            width: image.width(),
            height: image.height(),
            rgba: image.into_raw(),
        });
    }
    Ok(Snapshot::Text(
        String::from_utf8(bytes).map_err(|e| e.to_string())?,
    ))
}

#[test]
fn wayland_pipe_deadline_does_not_depend_on_the_writer_closing() {
    use std::{io::Write, os::unix::net::UnixStream};
    let (mut owner, reader) = UnixStream::pair().unwrap();
    owner.write_all(b"partial").unwrap();
    assert_eq!(
        read_pipe(reader).unwrap_err().kind(),
        std::io::ErrorKind::TimedOut
    );
    let (mut owner, reader) = UnixStream::pair().unwrap();
    owner.write_all(b"next").unwrap();
    drop(owner);
    assert_eq!(read_pipe(reader).unwrap(), b"next");
}

pub(crate) fn matches(text: &str) -> bool {
    read_content(true).is_ok_and(|s| matches!(s.as_ref(),Snapshot::Text(current) if current==text))
}

fn read_snapshot() -> Result<Arc<Snapshot>, String> {
    read_content(false)
}

fn read_content(text_only: bool) -> Result<Arc<Snapshot>, String> {
    bounded_read(move || {
        if crate::linux_input::wayland() {
            if let Some(snapshot) = wayland_snapshot(text_only)? {
                return Ok(Arc::new(snapshot));
            }
        }
        let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        match clipboard.get_text() {
            Ok(text) => return Ok(Arc::new(Snapshot::Text(text))),
            Err(ContentNotAvailable) if !text_only => (),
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
            Snapshot::Text(text)
                if !crate::linux_input::wayland()
                    || wl_clipboard_rs::utils::is_primary_selection_supported().is_err() =>
            {
                // X11 does not expose the original owner's privacy flag via
                // arboard. Avoid adding restored text to KDE history.
                use arboard::SetExtLinux;
                arboard::Clipboard::new()
                    .and_then(|mut c| c.set().exclude_from_history().text(text.as_str()))
                    .map_err(Into::into)
            }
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
