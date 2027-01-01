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
    owned: Option<u64>,
    _stop: oneshot::Sender<()>,
}

struct Keyboard {
    generation: u64,
    session: Arc<Session>,
    _stop: oneshot::Sender<()>,
}

static BINDING: Mutex<Option<Binding>> = Mutex::new(None);
struct Permission {
    generation: u64,
    active: Option<Keyboard>,
}
impl Permission {
    fn invalidate(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }
    fn check_request(&self, generation: u64, enabled: bool) -> Result<(), String> {
        if enabled && generation == self.generation {
            Ok(())
        } else {
            Err(t("Запрос на вставку Wayland отменён или заменён новым."))
        }
    }

    fn current(&self, session: &Arc<Session>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|k| Arc::ptr_eq(&k.session, session))
    }
}
static KEYBOARD: Mutex<Permission> = Mutex::new(Permission {
    generation: 0,
    active: None,
});
static STARTUP_ERROR: Mutex<bool> = Mutex::new(false);

pub fn status() -> serde_json::Value {
    let wayland = wayland();
    let failed = !wayland && hotkey::listener_failed();
    let binding = lock(&BINDING);
    serde_json::json!({
        "wayland": wayland,
        "shortcut": binding.as_ref().map(|b| b.description.clone()),
        "shortcut_failed": failed || *lock(&STARTUP_ERROR),
        "paste_granted": lock(&KEYBOARD).active.is_some(),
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
    owner: zbus::proxy::OwnerChangedStream<'static>,
}

impl Prepared {
    // Do not publish a revoked assignment or dispatch key presses that
    // happened while the preferences dialog or disk transaction was open.
    pub fn validate(&mut self) -> Result<(), String> {
        use futures_util::FutureExt;
        if self.owner.next().now_or_never().is_some() || self.closed.next().now_or_never().is_some()
        {
            return Err(shortcut_error());
        }
        let expected = shortcut_id(&self.spec);
        while let Some(next) = self.signals.next().now_or_never() {
            let message = next.ok_or_else(shortcut_error)?;
            if message
                .header()
                .member()
                .is_some_and(|m| m.as_str() == "ShortcutsChanged")
            {
                let (handle, shortcuts) = message
                    .body()
                    .deserialize::<(OwnedObjectPath, Shortcuts)>()
                    .map_err(|_| shortcut_error())?;
                if handle == self.session.handle {
                    self.description =
                        description(shortcuts, &expected).ok_or_else(shortcut_error)?;
                }
            }
        }
        Ok(())
    }
}

async fn bind(spec: HotkeySpec, app_id: &'static str) -> Result<Prepared, ()> {
    let (session, mut owner) = Session::create(portal::SHORTCUTS, app_id).await?;
    let signals = session.portal.receive_all_signals().await.map_err(|_| ())?;
    let mut closed = session
        .session
        .receive_signal("Closed")
        .await
        .map_err(|_| ())?;
    let id = shortcut_id(&spec);
    let key = trigger(&spec);
    let label = t("Диктовка Sotto");
    let mut reply = tokio::select! {
        biased;
        _=closed.next()=>return Err(()),
        _=owner.next()=>return Err(()),
        result=session.bind(&id,&key,&label)=>result?,
    };
    let shortcuts = Shortcuts::try_from(reply.remove("shortcuts").ok_or(())?).map_err(|_| ())?;
    Ok(Prepared {
        spec,
        session,
        description: description(shortcuts, &id).ok_or(())?,
        signals,
        closed,
        owner,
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
    timeout(GRANT_TIMEOUT, bind(spec, portal::portal_id()?))
        .await
        .ok()
        .and_then(Result::ok)
        .map(Some)
        .ok_or_else(shortcut_error)
}

// GNOME can omit Deactivated if a modifier comes up first. Only use
// silence after a repeat as a release. With no repeat, bound the hold
// even when the compositor never reports a release.
fn gnome_repeat_timeout() -> Option<Duration> {
    use gio::prelude::SettingsExt;
    if !std::env::var("XDG_CURRENT_DESKTOP")
        .ok()?
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("GNOME"))
    {
        return None;
    }
    let Some(schema) = gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup("org.gnome.desktop.peripherals.keyboard", true))
    else {
        return Some(Duration::from_secs(15));
    };
    if !["repeat", "delay", "repeat-interval"]
        .iter()
        .all(|key| schema.has_key(key))
    {
        return Some(Duration::from_secs(15));
    }
    let keyboard = gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None);
    Some(if keyboard.boolean("repeat") {
        let delay = u64::from(keyboard.uint("delay"));
        let interval = u64::from(keyboard.uint("repeat-interval"));
        Duration::from_millis((delay.max(interval) + 600).min(15000))
    } else {
        Duration::from_secs(15)
    })
}

// GNOME repeats Activated. KWin can produce adjacent Deactivated/Activated
// pairs with no timestamp during key repeat. Give only those releases a
// short grace period. A genuine press still starts immediately.
#[derive(Default)]
struct PortalPress {
    repeat_timeout: Option<Duration>,
    first: Option<tokio::time::Instant>,
    last: Option<tokio::time::Instant>,
    release: Option<tokio::time::Instant>,
}

impl PortalPress {
    fn signal(&mut self, member: &str, timestamp: u64) -> Option<ShortcutState> {
        match member {
            "Activated" => {
                let now = tokio::time::Instant::now();
                self.first.get_or_insert(now);
                let previous = self.last.replace(now);
                let repeated = previous.is_some_and(|last| {
                    if self.repeat_timeout == Some(Duration::from_secs(15)) {
                        now.duration_since(last) < Duration::from_millis(500)
                    } else {
                        timestamp == 0
                            || self.repeat_timeout.is_some()
                            || now.duration_since(last) < Duration::from_millis(900)
                    }
                });
                self.release = self.repeat_timeout.map(|timeout| {
                    let start = if timeout == Duration::from_secs(15) {
                        self.first.unwrap_or(now)
                    } else {
                        now
                    };
                    start + timeout
                });
                (!repeated).then_some(ShortcutState::Pressed)
            }
            "Deactivated"
                if self
                    .first
                    .is_some_and(|t| t.elapsed() >= Duration::from_millis(200))
                    && timestamp == 0 =>
            {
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
        self.first = None;
        self.last = None;
        self.release = None;
        ShortcutState::Released
    }
}

pub fn install(app: &AppHandle, prepared: Prepared) {
    let Prepared {
        spec,
        session,
        description: label,
        mut signals,
        mut closed,
        mut owner,
    } = prepared;
    let (stop, mut stopped) = oneshot::channel();
    let path = session.handle.clone();
    let expected = shortcut_id(&spec);
    let mut active = lock(&BINDING);
    let owned = active.as_ref().and_then(|b| b.owned);
    active.replace(Binding {
        owned,
        spec,
        path: path.clone(),
        description: label,
        _stop: stop,
    });
    let worker = app.clone();
    *lock(&STARTUP_ERROR) = false;
    drop(active);
    let _ = app.emit_to("main", "linux-input-changed", ());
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
                _ = owner.next() => break,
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
                if let Some(id) = dispatch(event) {
                    // Starting may read config while another writer replaces
                    // the binding. Publish under the same lock as replacement,
                    // or stop the orphaned capture outside that lock.
                    let mut current = lock(&BINDING);
                    if let Some(binding) = current.as_mut().filter(|b| b.path == path) {
                        binding.owned = Some(id);
                    } else {
                        drop(current);
                        stop_owned(&worker, id);
                    }
                }
            }
        }
        // Toggle outlives the key release. A vanished portal cannot
        // deliver the next press, so stop only this listener's own capture.
        drop(session);
        let mut active = lock(&BINDING);
        if let Some(lost) = active.take_if(|b| b.path == path) {
            *lock(&STARTUP_ERROR) = true;
            drop(active);
            if let Some(id) = lost.owned {
                stop_owned(&worker, id);
            }
            let _ = worker.emit_to("main", "linux-input-changed", ());
        }
    });
}

fn stop_owned(app: &AppHandle, id: u64) {
    if let Err(message) = crate::dictation::stop_if_current(app, &app.state::<AppState>(), id) {
        let _ = app.emit("hotkey-error", message);
    }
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
            if let Ok(Some(mut prepared)) = result {
                if prepared.validate().is_ok() {
                    install(&app, prepared);
                    return;
                }
            }
            changed(&app, true);
        });
    });
}

pub fn paste_grant() -> Option<u64> {
    if !wayland() {
        return Some(0);
    }
    let permission = lock(&KEYBOARD);
    permission.active.as_ref().map(|k| k.generation)
}

pub fn disable_paste(app: &AppHandle) {
    let mut permission = lock(&KEYBOARD);
    permission.invalidate();
    if permission.active.take().is_some() {
        let _ = app.emit_to("main", "linux-input-changed", ());
    }
}

pub async fn enable_paste(app: AppHandle) -> Result<(), String> {
    let generation = lock(&KEYBOARD).invalidate();
    let app_id = portal::portal_id()?;
    let request = async {
        let (session, mut owner) = Session::create(portal::KEYBOARD, app_id).await?;
        let mut closed = session
            .session
            .receive_signal("Closed")
            .await
            .map_err(|_| ())?;
        tokio::select! {
            biased;
            _=closed.next()=>return Err(()),
            _=owner.next()=>return Err(()),
            result=session.allow_keyboard()=>result?,
        }
        Ok::<_, ()>((Arc::new(session), closed, owner))
    };
    let denied = || {
        t("Wayland не разрешил автоматическую вставку. Скопируйте текст из истории или повторите запрос.")
    };
    let (session, mut closed, mut owner) = timeout(GRANT_TIMEOUT, request)
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or_else(denied)?;
    let (stop, stopped) = oneshot::channel();
    let path = session.handle.clone();
    // The checkbox may have been cleared while the system dialog was open.
    crate::config::read_locked(&crate::config::config_path(&app)?, |cfg| {
        let mut permission = lock(&KEYBOARD);
        permission.check_request(generation, cfg.as_value()["auto_paste"] != false)?;
        permission.active = Some(Keyboard {
            generation,
            session,
            _stop: stop,
        });
        Ok::<(), String>(())
    })??;
    let _ = app.emit_to("main", "linux-input-changed", ());
    tauri::async_runtime::spawn(async move {
        tokio::select! {
            _ = stopped => return,
            _ = closed.next() => (),
            _ = owner.next() => (),
        }
        if lock(&KEYBOARD)
            .active
            .take_if(|k| k.session.handle == path)
            .is_some()
        {
            let _ = app.emit_to("main", "linux-input-changed", ());
        }
    });
    Ok(())
}

fn resolve_paste_keys(key: impl Fn(u32) -> Option<i32>) -> Option<(i32, i32)> {
    // The portal still sends a fixed Enter code for optional auto-submit.
    if key(0xff0d)? != 28 {
        return None;
    }
    Some((key(0xffe3)?, key(u32::from(b'v'))?))
}

// GDK exposes the compositor's XKB map on the GTK thread. Reject
// ambiguous groups and XWayland maps instead of guessing an evdev code.
fn wayland_paste_keys(app: &AppHandle) -> Option<(i32, i32)> {
    use gio::prelude::ObjectExt;
    fn read() -> Option<(i32, i32)> {
        let display = gdk::Display::default()?;
        if display.type_().name() != "GdkWaylandDisplay" {
            return None;
        }
        let map = gdk::Keymap::for_display(&display)?;
        let key = |symbol: u32| {
            let keys = map.entries_for_keyval(symbol);
            let code = keys.iter().find(|k| k.level() == 0)?.keycode();
            let same = keys
                .iter()
                .filter(|k| k.level() == 0)
                .all(|k| k.keycode() == code);
            let unambiguous = map
                .entries_for_keycode(code)
                .iter()
                .all(|(k, s)| k.level() != 0 || *s == symbol);
            (same && unambiguous).then_some(i32::try_from(code).ok()? - 8)
        };
        resolve_paste_keys(key)
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    app.run_on_main_thread(move || {
        let _ = tx.send(read());
    })
    .ok()?;
    rx.recv_timeout(Duration::from_millis(250)).ok()?
}

#[derive(Debug, PartialEq, Eq)]
pub enum PasteResult {
    Delivered,
    SubmitSkipped,
    SubmitUnconfirmed,
}

fn report_paste(app: &AppHandle, result: PasteResult) {
    let warning = match result {
        PasteResult::Delivered => return,
        PasteResult::SubmitSkipped => t("Комбинация вставки отправлена. Enter пропущен. Проверьте активное окно."),
        PasteResult::SubmitUnconfirmed if wayland() => t("Комбинация вставки отправлена. Проверьте, сработал ли Enter, и заново разрешите вставку Wayland."),
        PasteResult::SubmitUnconfirmed => t("Комбинация вставки отправлена. Проверьте, сработал ли Enter."),
    };
    let _ = app.emit_to("main", "submit-warning", warning);
}

pub fn send_paste(
    app: &AppHandle,
    text: &str,
    auto_submit: bool,
    grant: Option<u64>,
) -> Result<(), String> {
    let matches = || crate::clipboard::linux_matches(text);
    if !wayland() {
        report_paste(app, x11::paste(auto_submit, matches)?);
        return Ok(());
    }
    let keyboard = lock(&KEYBOARD)
        .active
        .as_ref()
        .filter(|k| Some(k.generation) == grant)
        .map(|k| k.session.clone());
    if let Some(session) = keyboard {
        let keys = wayland_paste_keys(app)
            .ok_or_else(|| t("Не удалось определить клавишу вставки. Проверьте раскладку."))?;
        let valid = || {
            wayland_paste_keys(app) == Some(keys) && matches() && lock(&KEYBOARD).current(&session)
        };
        let result = tauri::async_runtime::block_on(session.paste(auto_submit, keys, valid));
        match result {
            Ok(PasteResult::SubmitUnconfirmed) => (),
            Ok(delivery) => {
                report_paste(app, delivery);
                return Ok(());
            }
            Err(portal::KeyError::Changed) => {
                return Err(t("Буфер обмена изменился. Вставка отменена."))
            }
            Err(portal::KeyError::Transport) => (),
        }
        if lock(&KEYBOARD)
            .active
            .take_if(|k| Arc::ptr_eq(&session, &k.session))
            .is_some()
        {
            let _ = app.emit_to("main", "linux-input-changed", ());
        }
        if let Ok(delivery) = result {
            report_paste(app, delivery);
            return Ok(());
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
        if hotkey::capturing() {
            return;
        }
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
    fn wayland_paste_respects_remapped_control_and_requires_unambiguous_keys() {
        let resolve = |ctrl, v, enter| {
            resolve_paste_keys(|symbol| match symbol {
                0xffe3 => ctrl,
                0xff0d => enter,
                0x76 => v,
                _ => None,
            })
        };
        // XKB ctrl:swap_lalt_lctl moves Control_L to the physical left Alt key.
        assert_eq!(resolve(Some(56), Some(47), Some(28)), Some((56, 47)));
        assert_eq!(resolve(None, Some(47), Some(28)), None);
        assert_eq!(resolve(Some(56), None, Some(28)), None);
        assert_eq!(resolve(Some(56), Some(47), Some(96)), None);
    }

    #[test]
    fn late_grants_fail_even_after_reenabling_auto_paste() {
        let mut grant = Permission {
            generation: 0,
            active: None,
        };
        let first = grant.invalidate();
        assert!(grant.check_request(first, false).is_err());
        let second = grant.invalidate();
        assert!(grant.check_request(first, true).is_err());
        assert!(grant.check_request(second, true).is_ok());
    }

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
        // An early tap is released immediately, including a second tap
        // inside the long-hold repeat grace period.
        assert_eq!(key.signal("Deactivated", 0), Some(ShortcutState::Released));
        assert_eq!(key.signal("Activated", 0), Some(ShortcutState::Pressed));
        key.first = Some(tokio::time::Instant::now() - Duration::from_millis(400));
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

    #[tokio::test(start_paused = true)]
    async fn kde_taps_are_distinct_but_long_repeats_are_coalesced() {
        let mut key = PortalPress::default();
        for _ in 0..2 {
            assert_eq!(key.signal("Activated", 0), Some(ShortcutState::Pressed));
            tokio::time::advance(Duration::from_millis(40)).await;
            assert_eq!(key.signal("Deactivated", 0), Some(ShortcutState::Released));
            tokio::time::advance(Duration::from_millis(100)).await;
        }
        assert_eq!(key.signal("Activated", 0), Some(ShortcutState::Pressed));
        tokio::time::advance(Duration::from_millis(500)).await;
        assert_eq!(key.signal("Deactivated", 0), None);
        tokio::time::advance(Duration::from_millis(100)).await;
        assert_eq!(key.signal("Activated", 0), None);
        assert!(key.release.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn repeated_taps_cannot_extend_the_no_repeat_safety_limit() {
        let mut key = PortalPress {
            repeat_timeout: Some(Duration::from_secs(15)),
            ..Default::default()
        };
        key.signal("Activated", 1);
        let deadline = key.release.unwrap();
        tokio::time::advance(Duration::from_secs(10)).await;
        assert_eq!(key.signal("Activated", 10001), Some(ShortcutState::Pressed));
        assert_eq!(key.release, Some(deadline));
        tokio::time::sleep_until(deadline).await;
        assert_eq!(key.finish(), ShortcutState::Released);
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
