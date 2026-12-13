//! Desktop permissions are session-scoped. XWayland being present does not
//! make an X11 key grab or XTest event global to a Wayland session.
mod portal;
pub(crate) mod x11;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::ShortcutState;
use tokio::{sync::oneshot, time::timeout};
use zbus::{proxy::SignalStream, zvariant::OwnedObjectPath};

use crate::{
    hotkey::{self, HotkeySpec, ParsedBinding},
    mutex_recover::lock,
    state::AppState,
    ui_text::t,
};
use portal::{Results, Session};

const GRANT_TIMEOUT: Duration = Duration::from_secs(90);
// Both GNOME and KDE remember the grant by action ID and silently
// ignore a changed preferred_trigger for that ID. A changed preference
// needs a new grant. Keep it stable across launches and modifier aliases.
fn shortcut_id(spec: &HotkeySpec) -> String {
    format!("dictate-{}", trigger(spec).replace('+', "-"))
}

pub fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
}

struct Binding {
    spec: HotkeySpec,
    path: OwnedObjectPath,
    description: String,
    _stop: oneshot::Sender<()>,
}

struct Keyboard {
    session: Arc<Session>,
    _stop: oneshot::Sender<()>,
}

static BINDING: Mutex<Option<Binding>> = Mutex::new(None);
static KEYBOARD: Mutex<Option<Keyboard>> = Mutex::new(None);
static STARTUP_ERROR: Mutex<bool> = Mutex::new(false);

pub fn status() -> serde_json::Value {
    let wayland = wayland();
    serde_json::json!({
        "wayland": wayland,
        "shortcut": lock(&BINDING).as_ref().map(|b| b.description.clone()),
        "shortcut_failed": *lock(&STARTUP_ERROR),
        "paste_granted": lock(&KEYBOARD).is_some(),
    })
}

pub fn changed(app: &AppHandle, failed: bool) {
    *lock(&STARTUP_ERROR) = failed;
    let _ = app.emit_to("main", "linux-input-changed", ());
}

fn trigger(spec: &HotkeySpec) -> String {
    let mut keys = String::new();
    for (enabled, prefix) in [
        (spec.mods.ctrl, "CTRL+"),
        (spec.mods.alt, "ALT+"),
        (spec.mods.shift, "SHIFT+"),
        (spec.mods.meta, "LOGO+"),
    ] {
        if enabled {
            keys.push_str(prefix);
        }
    }
    let key = match spec.key.as_str() {
        "enter" => "Return",
        "esc" | "escape" => "Escape",
        "backspace" => "BackSpace",
        "tab" => "Tab",
        "left" => "Left",
        "right" => "Right",
        "up" => "Up",
        "down" => "Down",
        "home" => "Home",
        "end" => "End",
        "insert" => "Insert",
        "delete" => "Delete",
        "pageup" => "Page_Up",
        "pagedown" => "Page_Down",
        "quote" => "apostrophe",
        "backquote" => "grave",
        "numpadadd" => "KP_Add",
        "numpadsubtract" => "KP_Subtract",
        "numpadmultiply" => "KP_Multiply",
        "numpaddivide" => "KP_Divide",
        "numpaddecimal" => "KP_Decimal",
        "numpadenter" => "KP_Enter",
        k if k.starts_with("numpad") => return format!("{keys}KP_{}", &k[6..]),
        k if k.starts_with('f') && k.len() > 1 => return format!("{keys}{}", k.to_uppercase()),
        k => k,
    };
    keys + key
}

type Shortcuts = Vec<(String, Results)>;

fn description(shortcuts: Shortcuts, expected: &str) -> Option<String> {
    let (_, mut props) = shortcuts.into_iter().find(|(id, _)| id == expected)?;
    String::try_from(props.remove("trigger_description")?)
        .ok()
        .filter(|s| !s.trim().is_empty())
}

pub struct Prepared {
    spec: HotkeySpec,
    session: Session,
    description: String,
    signals: SignalStream<'static>,
    closed: SignalStream<'static>,
}

async fn bind(spec: HotkeySpec) -> Result<Prepared, ()> {
    let session = Session::create(portal::SHORTCUTS).await?;
    let signals = session.portal.receive_all_signals().await.map_err(|_| ())?;
    let closed = session
        .session
        .receive_signal("Closed")
        .await
        .map_err(|_| ())?;
    let id = shortcut_id(&spec);
    let mut reply = session
        .bind(&id, &trigger(&spec), &t("Диктовка Sotto"))
        .await?;
    let shortcuts = Shortcuts::try_from(reply.remove("shortcuts").ok_or(())?).map_err(|_| ())?;
    Ok(Prepared {
        spec,
        session,
        description: description(shortcuts, &id).ok_or(())?,
        signals,
        closed,
    })
}

fn shortcut_error() -> String {
    t("Wayland не назначил сочетание. Проверьте разрешение или настройте команду Sotto --toggle-dictation в системе.")
}

// The portal can revoke a grant or another writer can replace it between
// preparation and the config transaction. Never save a stale assignment.
pub fn reuse(key: &str) -> Result<hotkey::BindingRollback, String> {
    let spec = hotkey::parse(key)?;
    if lock(&BINDING).as_ref().is_some_and(|b| b.spec == spec) {
        Ok(Box::new(|| Ok(())))
    } else {
        Err(shortcut_error())
    }
}

// Never wait for the user's permission while holding the config writer lock.
pub async fn prepare(key: &str) -> Result<Option<Prepared>, String> {
    if !wayland() {
        return Ok(None);
    }
    hotkey::validate_hotkey(key.to_string())?;
    let ParsedBinding::Shortcut(spec) = hotkey::parse_binding(key)? else {
        return Err(t("Wayland требует сочетание клавиш."));
    };
    if lock(&BINDING).as_ref().is_some_and(|b| b.spec == spec) {
        return Ok(None);
    }
    timeout(GRANT_TIMEOUT, bind(spec))
        .await
        .ok()
        .and_then(Result::ok)
        .map(Some)
        .ok_or_else(shortcut_error)
}

// GNOME can omit Deactivated if a modifier comes up first. Only use
// silence after the first press as a release when repeat is enabled.
fn gnome_repeat_timeout() -> Option<Duration> {
    use gio::prelude::SettingsExt;
    if !std::env::var("XDG_CURRENT_DESKTOP")
        .ok()?
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("GNOME"))
    {
        return None;
    }
    let schema = gio::SettingsSchemaSource::default()?
        .lookup("org.gnome.desktop.peripherals.keyboard", true)?;
    if !["repeat", "delay", "repeat-interval"]
        .iter()
        .all(|key| schema.has_key(key))
    {
        return None;
    }
    let keyboard = gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None);
    keyboard.boolean("repeat").then(|| {
        let delay = u64::from(keyboard.uint("delay"));
        let interval = u64::from(keyboard.uint("repeat-interval"));
        Duration::from_millis(delay.max(interval) + 600)
    })
}

// GNOME repeats Activated. KWin can produce adjacent Deactivated/Activated
// pairs with no timestamp during key repeat. Give only those releases a
// short grace period. A genuine press still starts immediately.
#[derive(Default)]
struct PortalPress {
    repeat_timeout: Option<Duration>,
    last: Option<tokio::time::Instant>,
    release: Option<tokio::time::Instant>,
}

impl PortalPress {
    fn signal(&mut self, member: &str, timestamp: u64) -> Option<ShortcutState> {
        match member {
            "Activated" => {
                let now = tokio::time::Instant::now();
                let previous = self.last.replace(now);
                let repeated = previous.is_some_and(|last| {
                    timestamp == 0
                        || self.repeat_timeout.is_some()
                        || now.duration_since(last) < Duration::from_millis(900)
                });
                self.release = self.repeat_timeout.map(|timeout| now + timeout);
                (!repeated).then_some(ShortcutState::Pressed)
            }
            "Deactivated" if self.last.is_some() && timestamp == 0 => {
                // Under CPU contention the paired signals can straddle a
                // scheduler period even when the key is still held.
                self.release = Some(tokio::time::Instant::now() + Duration::from_millis(125));
                None
            }
            "Deactivated" if self.last.is_some() => Some(self.finish()),
            _ => None,
        }
    }

    fn finish(&mut self) -> ShortcutState {
        self.last = None;
        self.release = None;
        ShortcutState::Released
    }
}

pub fn install(app: &AppHandle, prepared: Prepared) -> hotkey::BindingRollback {
    let Prepared {
        spec,
        session,
        description: label,
        mut signals,
        mut closed,
    } = prepared;
    let (stop, mut stopped) = oneshot::channel();
    let path = session.handle.clone();
    let expected = shortcut_id(&spec);
    let old = lock(&BINDING).replace(Binding {
        spec,
        path: path.clone(),
        description: label,
        _stop: stop,
    });
    let worker = app.clone();
    let rollback_path = path.clone();
    tauri::async_runtime::spawn(async move {
        let mut dispatch = hotkey::shortcut_handler(&worker);
        let mut press = PortalPress {
            repeat_timeout: gnome_repeat_timeout(),
            ..Default::default()
        };
        loop {
            let message = tokio::select! {
                biased;
                _ = &mut stopped => return,
                _ = closed.next() => break,
                next = signals.next() => match next {
                    Some(message) => message,
                    None => break,
                },
                _ = tokio::time::sleep_until(press.release.unwrap_or_else(tokio::time::Instant::now)),
                    if press.release.is_some() => {
                        dispatch(press.finish());
                        continue;
                    }
            };
            let header = message.header();
            let member = header.member().map(|m| m.as_str());
            if member == Some("ShortcutsChanged") {
                if let Ok((handle, shortcuts)) =
                    message.body().deserialize::<(OwnedObjectPath, Shortcuts)>()
                {
                    if handle == path {
                        let Some(label) = description(shortcuts, &expected) else {
                            break;
                        };
                        if let Some(binding) = lock(&BINDING).as_mut().filter(|b| b.path == path) {
                            binding.description = label;
                        }
                        let _ = worker.emit_to("main", "linux-input-changed", ());
                    }
                }
                continue;
            }
            let Ok((handle, id, timestamp, _)) =
                message
                    .body()
                    .deserialize::<(OwnedObjectPath, String, u64, Results)>()
            else {
                continue;
            };
            if handle != path
                || id != expected
                || !lock(&BINDING).as_ref().is_some_and(|b| b.path == path)
            {
                continue;
            }
            if let Some(event) = member.and_then(|m| press.signal(m, timestamp)) {
                dispatch(event);
            }
        }
        drop(session);
        if lock(&BINDING).take_if(|b| b.path == path).is_some() {
            changed(&worker, true);
        }
    });
    Box::new(move || {
        let mut active = lock(&BINDING);
        if active.as_ref().is_some_and(|b| b.path == rollback_path) {
            *active = old;
        }
        Ok(())
    })
}

pub fn startup(app: AppHandle, key: String) {
    use tauri::Listener;
    tauri::async_runtime::spawn(async move {
        // A permission dialog shown before the first focus event can
        // end up underneath Settings. A hidden login launch has no focus.
        if let Some(window) = app.get_webview_window("main") {
            let (ready, shown) = oneshot::channel();
            let listener = window.once("tauri://focus", move |_| {
                let _ = ready.send(());
            });
            if window.is_visible().unwrap_or(false) && !window.is_focused().unwrap_or(false) {
                let _ = timeout(Duration::from_secs(2), shown).await;
            }
            window.unlisten(listener);
        }
        let result = prepare(&key).await;
        let Ok(path) = crate::config::config_path(&app) else {
            return;
        };
        let _ = crate::config::read_locked(&path, |config| {
            if crate::config::hotkey_from(config) != key || lock(&BINDING).is_some() {
                return;
            }
            if let Ok(Some(prepared)) = result {
                drop(install(&app, prepared));
                changed(&app, false);
            } else {
                changed(&app, true);
            }
        });
    });
}

pub fn can_paste() -> bool {
    !wayland() || lock(&KEYBOARD).is_some()
}

pub fn disable_paste(app: &AppHandle) {
    if lock(&KEYBOARD).take().is_some() {
        let _ = app.emit_to("main", "linux-input-changed", ());
    }
}

pub async fn enable_paste(app: AppHandle) -> Result<(), String> {
    let request = async {
        let session = Session::create(portal::KEYBOARD).await?;
        let closed = session
            .session
            .receive_signal("Closed")
            .await
            .map_err(|_| ())?;
        session.allow_keyboard().await?;
        Ok::<_, ()>((Arc::new(session), closed))
    };
    let (session, mut closed) = timeout(GRANT_TIMEOUT, request).await.ok().and_then(Result::ok)
        .ok_or_else(|| t("Wayland не разрешил автоматическую вставку. Скопируйте текст из истории или повторите запрос."))?;
    let (stop, stopped) = oneshot::channel();
    let path = session.handle.clone();
    // The checkbox may have been cleared while the system dialog was open.
    crate::config::read_locked(&crate::config::config_path(&app)?, |cfg| {
        if cfg.as_value()["auto_paste"] != false {
            *lock(&KEYBOARD) = Some(Keyboard {
                session,
                _stop: stop,
            });
        }
    })?;
    let _ = app.emit_to("main", "linux-input-changed", ());
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = stopped => {},
            _ = closed.next() => {
                if lock(&KEYBOARD).take_if(|k| k.session.handle == path).is_some() {
                    let _ = app.emit_to("main", "linux-input-changed", ());
                }
            }
        }
    });
    Ok(())
}

pub fn send_paste(app: &AppHandle, text: &str, auto_submit: bool) -> Result<(), String> {
    if !wayland() {
        use tauri_plugin_clipboard_manager::ClipboardExt;
        return x11::paste(auto_submit, || {
            app.clipboard().read_text().as_deref().ok() == Some(text)
        });
    }
    let keyboard = lock(&KEYBOARD).as_ref().map(|k| k.session.clone());
    if let Some(session) = keyboard {
        if tauri::async_runtime::block_on(session.paste(auto_submit)).is_ok() {
            return Ok(());
        }
        if lock(&KEYBOARD)
            .take_if(|k| k.session.handle == session.handle)
            .is_some()
        {
            let _ = app.emit_to("main", "linux-input-changed", ());
        }
        // A failed key-up may follow a successful paste. Drop the session
        // and never send a second Ctrl+V to find out.
        return Err(t("Сеанс вставки Wayland прерван. Проверьте текст в активном окне и заново разрешите вставку в настройках."));
    }
    Err(t(
        "Разрешите вставку Wayland в настройках Sotto или вставьте текст вручную.",
    ))
}

pub fn cancel(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let id = state.dictation_id();
    if id == 0 {
        return;
    }
    let app = app.clone();
    let state = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        if let Err(message) = crate::dictation::cancel(&app, &state, id).await {
            let _ = app.emit("hotkey-error", message);
        }
    });
}

pub fn toggle(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let id = state
        .current_session_id
        .load(std::sync::atomic::Ordering::Acquire);
    let result = if id == 0 {
        crate::dictation::start(app, &state).map(|_| ())
    } else {
        crate::dictation::stop_if_current(app, &state, id)
    };
    if let Err(message) = result {
        let _ = app.emit("hotkey-error", message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_portal_must_confirm_the_actual_dictation_shortcut() {
        use zbus::zvariant::{OwnedValue, Str};
        let granted = |name| {
            Results::from([(
                "trigger_description".into(),
                OwnedValue::from(Str::from_static(name)),
            )])
        };
        let description = |shortcuts| description(shortcuts, "dictate");
        assert!(description(vec![]).is_none());
        assert!(description(vec![("other".into(), granted("F1"))]).is_none());
        assert!(description(vec![("dictate".into(), granted(""))]).is_none());
        assert_eq!(
            description(vec![("dictate".into(), granted("F2"))]).as_deref(),
            Some("F2")
        );
    }

    #[test]
    fn portal_repeats_are_one_press_in_both_recording_modes() {
        let mut key = PortalPress::default();
        assert_eq!(key.signal("Activated", 0), Some(ShortcutState::Pressed));
        for _ in 0..140 {
            let before = tokio::time::Instant::now();
            assert_eq!(key.signal("Deactivated", 0), None);
            assert!(key.release.unwrap() > before + Duration::from_millis(80));
            assert_eq!(key.signal("Activated", 0), None);
            assert!(key.release.is_none());
        }
        assert_eq!(key.signal("Deactivated", 0), None);
        assert_eq!(key.finish(), ShortcutState::Released);
        assert_eq!(key.signal("Activated", 500), Some(ShortcutState::Pressed));
        assert_eq!(key.signal("Activated", 1000), None);
        assert_eq!(
            key.signal("Deactivated", 1001),
            Some(ShortcutState::Released)
        );
        assert_eq!(key.signal("Activated", 1002), Some(ShortcutState::Pressed));
    }

    #[test]
    fn missing_modifier_first_release_does_not_disable_future_presses() {
        let mut key = PortalPress::default();
        assert_eq!(key.signal("Activated", 30), Some(ShortcutState::Pressed));
        assert!(key.release.is_none());
        key.last = Some(tokio::time::Instant::now() - Duration::from_secs(2));
        assert_eq!(key.signal("Activated", 2030), Some(ShortcutState::Pressed));
        assert_eq!(key.signal("Activated", 2530), None);
        assert!(key.release.is_none());
        assert_eq!(key.finish(), ShortcutState::Released);
        assert_eq!(key.signal("Deactivated", 3100), None);
    }

    #[test]
    fn gnome_short_tap_and_repeat_both_have_a_release_deadline() {
        let mut key = PortalPress {
            repeat_timeout: Some(Duration::from_millis(1100)),
            ..Default::default()
        };
        assert_eq!(key.signal("Activated", 1), Some(ShortcutState::Pressed));
        assert!(key.release.is_some());
        assert_eq!(key.signal("Activated", 501), None);
        assert!(key.release.is_some());
        assert_eq!(key.finish(), ShortcutState::Released);
        assert!(key.release.is_none());
        assert_eq!(key.signal("Activated", 2000), Some(ShortcutState::Pressed));
    }

    #[test]
    fn cannot_save_a_shortcut_again_after_losing_the_portal_grant() {
        assert!(reuse("ctrl+shift+space").is_err());
    }

    #[test]
    fn shortcut_grants_follow_the_preference_across_restarts() {
        let id = |key| shortcut_id(&hotkey::parse(key).unwrap());
        assert_eq!(id("ctrl+shift+space"), id("shift+control+space"));
        assert_ne!(id("ctrl+shift+space"), id("ctrl+shift+j"));
        assert_ne!(id("ctrl+shift+space"), id("ctrl+space"));
    }

    #[test]
    fn portal_uses_xkb_names_for_shortcuts() {
        for (key, expected) in [
            ("ctrl+shift+space", "CTRL+SHIFT+space"),
            ("alt+f12", "ALT+F12"),
            ("super+enter", "LOGO+Return"),
            ("ctrl+pageup", "CTRL+Page_Up"),
            ("numpad2", "KP_2"),
            ("ctrl+f", "CTRL+f"),
        ] {
            assert_eq!(trigger(&hotkey::parse(key).unwrap()), expected);
        }
    }
}
