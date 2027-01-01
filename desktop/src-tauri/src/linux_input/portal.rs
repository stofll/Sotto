//! XDG requests return a handle immediately. Subscribe before the call so even
//! a portal with a remembered grant cannot race the response listener.
use super::PasteResult;
use std::{collections::HashMap, io::Write, path::Path, time::Duration};

use futures_util::StreamExt;
use tokio::time::timeout;
use zbus::{
    zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value},
    Connection, Proxy,
};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
pub const SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
pub const KEYBOARD: &str = "org.freedesktop.portal.RemoteDesktop";

pub type Results = HashMap<String, OwnedValue>;
pub type Options<'a> = HashMap<&'a str, Value<'a>>;

pub struct Session {
    pub portal: Proxy<'static>,
    pub handle: OwnedObjectPath,
    pub session: Proxy<'static>,
}

// Debian installs Sotto.desktop. An AppImage's bundled entry is invisible
// to the host portal. Give it a separate, non-menu identity without changing
// an existing launcher. Do not copy untrusted desktop fields or arguments.
const APPIMAGE_ID: &str = "com.sotto.app.AppImage";

fn appimage_entry(path: &Path) -> Option<String> {
    let name = path.to_str()?;
    if !path.is_absolute()
        || name.contains(['%', '=', '"', '\\', '$', '`'])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=Sotto\nNoDisplay=true\nExec=\"{name}\"\n"
    ))
}

fn publish_entry(directory: &Path, entry: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let file = directory.join(format!("{APPIMAGE_ID}.desktop"));
    let mut output = tempfile::NamedTempFile::new_in(directory)?;
    output.write_all(entry.as_bytes())?;
    output.as_file().sync_all()?;
    match output.persist_noclobber(&file) {
        Ok(_) => Ok(()),
        Err(e)
            if e.error.kind() == std::io::ErrorKind::AlreadyExists
                && std::fs::symlink_metadata(&file)?.is_file()
                && std::fs::read_to_string(&file)? == entry =>
        {
            Ok(())
        }
        Err(e) => Err(e.error),
    }
}

pub(super) fn portal_id() -> Result<&'static str, String> {
    let Some(image) = std::env::var_os("APPIMAGE") else {
        return Ok("Sotto");
    };
    let error = || {
        crate::ui_text::t("Не удалось зарегистрировать AppImage. Проверьте путь и скрытый файл com.sotto.app.AppImage.desktop в каталоге applications.")
    };
    let path = Path::new(&image);
    let entry = appimage_entry(path)
        .filter(|_| path.is_file())
        .ok_or_else(error)?;
    let directory = dirs::data_dir().ok_or_else(error)?.join("applications");
    publish_entry(&directory, &entry).map_err(|_| error())?;
    Ok(APPIMAGE_ID)
}

fn token() -> String {
    format!("sotto_{}", uuid::Uuid::new_v4().simple())
}

async fn request(
    portal: &Proxy<'_>,
    method: &str,
    token: &str,
    body: &(impl serde::Serialize + DynamicType),
) -> Result<Results, ()> {
    let bus = portal.connection();
    let sender = bus
        .unique_name()
        .ok_or(())?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let path = format!("{PATH}/request/{sender}/{token}");
    let request = Proxy::new(bus, SERVICE, path.as_str(), REQUEST)
        .await
        .map_err(|_| ())?;
    let mut replies = request.receive_signal("Response").await.map_err(|_| ())?;
    let returned: OwnedObjectPath = portal.call(method, body).await.map_err(|_| ())?;
    if returned.as_str() != path {
        return Err(());
    }
    let reply = replies.next().await.ok_or(())?;
    let (status, results): (u32, Results) = reply.body().deserialize().map_err(|_| ())?;
    if status != 0 {
        return Err(());
    }
    Ok(results)
}

impl Session {
    pub async fn create(
        interface: &'static str,
        app_id: &'static str,
    ) -> Result<(Self, zbus::proxy::OwnerChangedStream<'static>), ()> {
        // A separate bus connection ties pending dialogs to this session.
        let bus = Connection::session().await.map_err(|_| ())?;
        // The portal tracks identity per connection. A desktop launch can
        // supply it via systemd, but a direct launch has no app scope.
        // Register before even constructing a proxy (it may read properties).
        // Older portals and already identified callers can reject Register.
        let _ = bus
            .call_method(
                Some(SERVICE),
                PATH,
                Some("org.freedesktop.host.portal.Registry"),
                "Register",
                &(app_id, Options::new()),
            )
            .await;
        let portal = Proxy::new_owned(bus.clone(), SERVICE, PATH, interface)
            .await
            .map_err(|_| ())?;
        let id = token();
        let mut owner = portal.receive_owner_changed().await.map_err(|_| ())?;
        let session_id = token();
        let options = Options::from([
            ("handle_token", Value::from(id.as_str())),
            ("session_handle_token", Value::from(session_id.as_str())),
        ]);
        let mut reply = tokio::select! {
            biased;
            _=owner.next()=>return Err(()),
            result=request(&portal,"CreateSession",&id,&options)=>result?,
        };
        // Despite its name, session_handle is a string in both desktop portals.
        let path = String::try_from(reply.remove("session_handle").ok_or(())?).map_err(|_| ())?;
        let handle = OwnedObjectPath::try_from(path).map_err(|_| ())?;
        let session = Proxy::new_owned(bus, SERVICE, handle.clone(), SESSION)
            .await
            .map_err(|_| ())?;
        Ok((
            Self {
                portal,
                handle,
                session,
            },
            owner,
        ))
    }

    pub async fn bind(
        &self,
        action: &str,
        shortcut: &str,
        description: &str,
    ) -> Result<Results, ()> {
        let id = token();
        let options = Options::from([("handle_token", Value::from(id.as_str()))]);
        let properties = Options::from([
            ("description", Value::from(description)),
            ("preferred_trigger", Value::from(shortcut)),
        ]);
        let shortcuts = vec![(action, properties)];
        request(
            &self.portal,
            "BindShortcuts",
            &id,
            &(&self.handle, shortcuts, "", options),
        )
        .await
    }

    pub async fn allow_keyboard(&self) -> Result<(), ()> {
        const KEYBOARD_ONLY: u32 = 1;
        let select = token();
        let options = Options::from([
            ("handle_token", Value::from(select.as_str())),
            ("types", Value::from(KEYBOARD_ONLY)),
        ]);
        request(
            &self.portal,
            "SelectDevices",
            &select,
            &(&self.handle, options),
        )
        .await?;
        let id = token();
        let options = Options::from([("handle_token", Value::from(id.as_str()))]);
        let mut reply = request(&self.portal, "Start", &id, &(&self.handle, "", options)).await?;
        let devices = u32::try_from(reply.remove("devices").ok_or(())?).map_err(|_| ())?;
        (devices == KEYBOARD_ONLY).then_some(()).ok_or(())
    }

    async fn key(&self, code: i32, pressed: bool) -> Result<(), ()> {
        let args = (&self.handle, Options::new(), code, u32::from(pressed));
        timeout(
            Duration::from_secs(2),
            self.portal.call::<_, _, ()>("NotifyKeyboardKeycode", &args),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())
    }

    pub async fn paste(
        &self,
        auto_submit: bool,
        keys: (i32, i32),
        valid: impl FnMut() -> bool,
    ) -> Result<PasteResult, KeyError> {
        send_keys(auto_submit, keys, valid, |code, pressed| {
            self.key(code, pressed)
        })
        .await
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyError {
    Changed,
    Transport,
}

// A timed-out press may still have reached the compositor. Always release
// attempted presses, including Ctrl if either V event failed.
async fn send_keys<F: std::future::Future<Output = Result<(), ()>>>(
    auto_submit: bool,
    (ctrl, v): (i32, i32),
    mut valid: impl FnMut() -> bool,
    mut key: impl FnMut(i32, bool) -> F,
) -> Result<PasteResult, KeyError> {
    // RemoteDesktop uses evdev keycodes, without X11's +8 offset.
    const ENTER: i32 = 28;
    valid().then_some(()).ok_or(KeyError::Changed)?;
    let mut result = key(ctrl, true).await;
    if result.is_ok() {
        result = if valid() {
            key(v, true).await.and(key(v, false).await)
        } else {
            key(ctrl, false).await.map_err(|_| KeyError::Transport)?;
            return Err(KeyError::Changed);
        };
    }
    result
        .and(key(ctrl, false).await)
        .map_err(|_| KeyError::Transport)?;
    if auto_submit {
        tokio::time::sleep(Duration::from_millis(30)).await;
        if !valid() {
            return Ok(PasteResult::SubmitSkipped);
        }
        if key(ENTER, true).await.and(key(ENTER, false).await).is_err() {
            return Ok(PasteResult::SubmitUnconfirmed);
        }
    }
    Ok(PasteResult::Delivered)
}

impl Drop for Session {
    fn drop(&mut self) {
        let session = self.session.clone();
        tauri::async_runtime::spawn(async move {
            let _ = timeout(
                Duration::from_secs(2),
                session.call::<_, _, ()>("Close", &()),
            )
            .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_failed_key_event_returns_an_error_without_replaying() {
        let chord = [(29, true), (47, true), (47, false), (29, false)];
        for failure in 0..=6 {
            let mut events = Vec::new();
            let result = send_keys(
                true,
                (29, 47),
                || true,
                |code, pressed| {
                    let failed = events.len() == failure;
                    events.push((code, pressed));
                    std::future::ready(if failed { Err(()) } else { Ok(()) })
                },
            )
            .await;
            assert_eq!(
                result,
                match failure {
                    0..=3 => Err(KeyError::Transport),
                    4 | 5 => Ok(PasteResult::SubmitUnconfirmed),
                    _ => Ok(PasteResult::Delivered),
                }
            );
            match failure {
                0 => assert_eq!(events, [(29, true), (29, false)]),
                1..=3 => assert_eq!(events, chord),
                _ => assert_eq!(
                    events,
                    [chord.as_slice(), &[(28, true), (28, false)]].concat()
                ),
            }
        }
    }

    #[tokio::test]
    async fn remapped_control_is_pressed_and_released_without_auto_submit() {
        let mut events = Vec::new();
        send_keys(
            false,
            (56, 47),
            || true,
            |code, pressed| {
                events.push((code, pressed));
                std::future::ready(Ok(()))
            },
        )
        .await
        .unwrap();
        assert_eq!(events, [(56, true), (47, true), (47, false), (56, false)]);
    }

    #[tokio::test]
    async fn revoked_before_any_press_only_releases_attempted_keys() {
        for denied in 0..3 {
            let mut n = 0;
            let mut events = vec![];
            let result = send_keys(
                true,
                (56, 52),
                || {
                    n += 1;
                    n <= denied
                },
                |code, down| {
                    events.push((code, down));
                    std::future::ready(Ok(()))
                },
            )
            .await;
            assert_eq!(
                result,
                if denied == 2 {
                    Ok(PasteResult::SubmitSkipped)
                } else {
                    Err(KeyError::Changed)
                }
            );
            assert_eq!(
                events,
                [(56, true), (52, true), (52, false), (56, false)]
                    .into_iter()
                    .filter(|(k, _)| denied == 2 || denied == 1 && *k == 56)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn published_appimage_entry_is_idempotent_and_never_overwrites_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        publish_entry(dir.path(), "first").unwrap();
        publish_entry(dir.path(), "first").unwrap();
        assert!(publish_entry(dir.path(), "second").is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn appimage_portal_entry_is_hidden_and_cannot_inject_fields_or_arguments() {
        let entry = appimage_entry(Path::new("/My Apps/Sotto.AppImage")).unwrap();
        assert!(entry.contains("\nNoDisplay=true\n"));
        assert!(entry.ends_with("Exec=\"/My Apps/Sotto.AppImage\"\n"));
        for invalid in [
            "relative",
            "/tmp/file\nExec=other",
            "/tmp/a\" -x",
            "/tmp/%f",
            "/tmp/a\\b",
        ] {
            assert!(appimage_entry(Path::new(invalid)).is_none());
        }
    }
}
