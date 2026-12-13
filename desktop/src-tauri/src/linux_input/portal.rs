//! XDG requests return a handle immediately. Subscribe before the call so even
//! a portal with a remembered grant cannot race the response listener.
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

fn portal_id() -> &'static str {
    let Some(image) = std::env::var_os("APPIMAGE") else {
        return "Sotto";
    };
    let path = Path::new(&image);
    if let (Some(data), Some(entry)) = (dirs::data_dir(), appimage_entry(path)) {
        let directory = data.join("applications");
        let file = directory.join(format!("{APPIMAGE_ID}.desktop"));
        if path.is_file() && std::fs::create_dir_all(&directory).is_ok() {
            if let Ok(mut output) = std::fs::File::create_new(file) {
                let _ = output.write_all(entry.as_bytes());
            }
        }
    }
    APPIMAGE_ID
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
    pub async fn create(interface: &'static str) -> Result<Self, ()> {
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
                &(portal_id(), Options::new()),
            )
            .await;
        let portal = Proxy::new_owned(bus.clone(), SERVICE, PATH, interface)
            .await
            .map_err(|_| ())?;
        let id = token();
        let session_id = token();
        let options = Options::from([
            ("handle_token", Value::from(id.as_str())),
            ("session_handle_token", Value::from(session_id.as_str())),
        ]);
        let mut reply = request(&portal, "CreateSession", &id, &options).await?;
        // Despite its name, session_handle is a string in both desktop portals.
        let path = String::try_from(reply.remove("session_handle").ok_or(())?).map_err(|_| ())?;
        let handle = OwnedObjectPath::try_from(path).map_err(|_| ())?;
        let session = Proxy::new_owned(bus, SERVICE, handle.clone(), SESSION)
            .await
            .map_err(|_| ())?;
        Ok(Self {
            portal,
            handle,
            session,
        })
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

    pub async fn paste(&self, auto_submit: bool) -> Result<(), ()> {
        send_keys(auto_submit, |code, pressed| self.key(code, pressed)).await
    }
}

// A timed-out press may still have reached the compositor. Always release
// attempted presses, including Ctrl if either V event failed.
async fn send_keys<F: std::future::Future<Output = Result<(), ()>>>(
    auto_submit: bool,
    mut key: impl FnMut(i32, bool) -> F,
) -> Result<(), ()> {
    // RemoteDesktop uses evdev keycodes, without X11's +8 offset.
    const CTRL: i32 = 29;
    const V: i32 = 47;
    const ENTER: i32 = 28;
    let mut result = key(CTRL, true).await;
    if result.is_ok() {
        result = key(V, true).await.and(key(V, false).await);
    }
    result.and(key(CTRL, false).await)?;
    if auto_submit {
        tokio::time::sleep(Duration::from_millis(30)).await;
        key(ENTER, true).await.and(key(ENTER, false).await)?;
    }
    Ok(())
}

impl Drop for Session {
    fn drop(&mut self) {
        let session = self.session.clone();
        tauri::async_runtime::spawn(async move {
            let _ = session.call::<_, _, ()>("Close", &()).await;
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
            let result = send_keys(true, |code, pressed| {
                let failed = events.len() == failure;
                events.push((code, pressed));
                std::future::ready(if failed { Err(()) } else { Ok(()) })
            })
            .await;
            assert_eq!(result.is_ok(), failure == 6);
            match failure {
                0 => assert_eq!(events, [(29, true), (29, false)]),
                1..=3 => assert_eq!(events, chord),
                _ => assert_eq!(
                    events,
                    [chord.as_slice(), &[(28, true), (28, false)]].concat()
                ),
            }
        }
        let mut events = Vec::new();
        send_keys(false, |code, pressed| {
            events.push((code, pressed));
            std::future::ready(Ok(()))
        })
        .await
        .unwrap();
        assert_eq!(events, chord);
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
