//! JSON configuration, migrations, merge patches and live settings updates.

use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;
use tauri::{AppHandle, Manager};

pub use crate::speech_language::effective_language;
pub(crate) use crate::speech_language::{cloud_pipeline, explicit_language};

fn migrate_provider_urls(config: &mut Value) {
    fn migrate(route: &mut Value) {
        let base = route["base_url"]
            .as_str()
            .unwrap_or("")
            .trim()
            .trim_end_matches('/');
        let url = match (route["provider"].as_str(), base) {
            (Some("opencode-go"), "https://opencode.ai/zen/go/v1") => {
                crate::ai::providers::OPENCODE_GO_BASE_URL
            }
            (Some("compatible"), "https://opencode.ai/zen/v1") => {
                "https://opencode.ai/inference/openai/v1"
            }
            (Some("compatible"), "https://api.together.xyz/v1") => "https://api.together.ai/v1",
            _ => return,
        };
        route["base_url"] = Value::from(url);
    }
    if let Some(ai) = config.get_mut("ai_processing") {
        migrate(ai);
        if let Some(profiles) = ai.get_mut("profiles").and_then(Value::as_array_mut) {
            profiles.iter_mut().for_each(migrate);
        }
    }
}

#[cfg(target_os = "macos")]
const DEFAULT_HOTKEY: &str = "cmd+shift+space";
#[cfg(not(target_os = "macos"))]
const DEFAULT_HOTKEY: &str = "ctrl+shift+space";

// The application permits one process, but settings and hotkey commands can
// run concurrently. Serialize their entire read-modify-write operation.
static CONFIG_WRITES: Mutex<()> = Mutex::new(());
const STALE_REPLACEMENT_RULES: &str = "stale_replacement_rules";
type ReplacementBaseline = (Value, Value);

fn with_locked_config<T>(
    path: &Path,
    update: impl FnOnce(&mut Config, &Path) -> Result<T, String>,
) -> Result<T, String> {
    let _writer = crate::mutex_recover::lock(&CONFIG_WRITES);
    let mut config = Config::load_at(path)?;
    update(&mut config, path)
}

/// Run `read` on the settings saved at `path` while no writer can change them.
pub fn read_locked<T>(path: &Path, read: impl FnOnce(&Config) -> T) -> Result<T, String> {
    with_locked_config(path, |config, _| Ok(read(config)))
}

/// The last contents read or written for each config file, with the stamp
/// of the file they match.
///
/// A single dictation asks for the config several times, and most of those
/// reads sit between the transcript and the paste. A changed stamp — a hand
/// edit or another tool writing the file — sends the next load to disk.
/// Loads share the cached tree; a writer copies it on its first change.
static LOADED: LazyLock<Mutex<HashMap<PathBuf, Loaded>>> = LazyLock::new(Default::default);

type Loaded = (FileStamp, Arc<Value>);

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(FileStamp {
        modified: meta.modified().ok()?,
        len: meta.len(),
    })
}

fn remember(path: &Path, stamp: FileStamp, data: &Arc<Value>) {
    crate::mutex_recover::lock(&LOADED).insert(path.to_owned(), (stamp, Arc::clone(data)));
}

/// Value of the `device` config key meaning "run inference on the GPU".
pub const DEVICE_GPU: &str = "gpu";
/// Value of the `device` config key meaning "run inference on the CPU".
pub const DEVICE_CPU: &str = "cpu";

/// Load the saved hotkey from `config.json` in the app config dir.
/// Returns the default if the file or key is missing; read/parse errors propagate.
pub fn load_hotkey(app: &AppHandle) -> Result<String, String> {
    let config = Config::load(app)?;
    Ok(hotkey_from(&config))
}

/// Read the hotkey out of an already-loaded `Config`, falling back to the
/// default when the key is absent. Extracted from [`load_hotkey`] so the
/// fallback is testable without an `AppHandle`.
pub(crate) fn hotkey_from(config: &Config) -> String {
    config
        .get_string("hotkey")
        .unwrap_or_else(|| DEFAULT_HOTKEY.to_string())
}

/// Return a config view guaranteed to carry an explicit `language` for local
/// formatting steps, without mutating configs that already specify one.
pub fn with_effective_language(config: &Value) -> std::borrow::Cow<'_, Value> {
    let language = effective_language(config);
    if config.get("language").and_then(Value::as_str) == Some(language.as_str()) {
        return std::borrow::Cow::Borrowed(config);
    }
    let mut owned = config.clone();
    if let Some(obj) = owned.as_object_mut() {
        obj.insert("language".to_string(), Value::String(language));
    }
    std::borrow::Cow::Owned(owned)
}

/// Accept old numeric indexes as well as persistent device names.
pub fn microphone_selection(value: Option<Value>) -> Option<String> {
    match value {
        Some(Value::String(s)) if !s.is_empty() => Some(s),
        Some(Value::Number(n)) if n.is_u64() => Some(n.to_string()),
        _ => None,
    }
}

/// Where the app reads and writes `config.json`.
///
/// `pub` so startup can record it in the log. When the config reads as
/// empty the first question is always *which* file was opened, and
/// answering it from outside the process means re-deriving Tauri's
/// `app_config_dir()` by hand and hoping the derivation matches.
pub fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(dir) = crate::portable::data_dir() {
        return Ok(dir.join("config.json"));
    }
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("app_config_dir: {e}"))?;
    Ok(dir.join("config.json"))
}

/// Check the introduction's progress fields a patch writes. Only the patch is
/// checked: the window tolerates a hand-edited value (an invalid step reads as
/// the first one), so such a value must not make unrelated settings unsavable.
fn validate_onboarding_patch(patch: &Value) -> Result<(), String> {
    if patch
        .get("onboarding_model")
        .is_some_and(|value| !value.is_string())
    {
        return Err("Invalid onboarding_model".into());
    }
    if patch
        .get("onboarding_completed")
        .is_some_and(|value| !value.is_boolean())
    {
        return Err("Invalid onboarding_completed".into());
    }
    if patch
        .get("onboarding_step")
        .is_some_and(|value| value.as_u64().is_none_or(|step| step >= 4))
    {
        return Err("Invalid onboarding_step".into());
    }
    if patch
        .get("onboarding_replay")
        .is_some_and(|value| !value.is_boolean())
    {
        return Err("Invalid onboarding_replay".into());
    }
    Ok(())
}

/// Classify the installation before startup migrations or UI preferences write
/// to an empty config. An explicit unfinished introduction survives updates.
pub fn initialize_startup_config(app: &AppHandle) -> Result<(), String> {
    initialize_startup_config_at(&config_path(app)?, || {
        crate::model::list_model_infos("", None)
            .iter()
            .any(|model| model.downloaded)
    })
}

fn initialize_startup_config_at(
    path: &Path,
    has_models: impl FnOnce() -> bool,
) -> Result<(), String> {
    initialize_onboarding_at(path, has_models)?;
    // A migration marker alone would make a fresh installation look configured.
    #[cfg(all(target_os = "linux", sotto_sherpa, desktop))]
    migrate_linux_model(path)?;
    Ok(())
}

fn initialize_onboarding_at(path: &Path, has_models: impl FnOnce() -> bool) -> Result<(), String> {
    with_locked_config(path, |config, path| {
        let settings = config
            .as_value()
            .as_object()
            .ok_or_else(|| "config root is not a JSON object".to_string())?;
        if settings.contains_key("onboarding_completed") {
            return Ok(());
        }
        let completed = !settings.is_empty() || has_models();
        config.set("onboarding_completed", Value::Bool(completed))?;
        if !completed {
            config.set("onboarding_step", Value::from(0))?;
        }
        config.save_at(path)
    })
}

#[cfg(all(target_os = "linux", sotto_sherpa, desktop))]
fn migrate_linux_model(path: &Path) -> Result<(), String> {
    with_locked_config(path, |config, path| {
        const MIGRATED: &str = "linux_model_ids_migrated";
        if config.data.get(MIGRATED) == Some(&Value::Bool(true)) {
            return Ok(());
        }
        // Even an unchanged selection is final. Deleting a bundle later must
        // never reinterpret its ID as a colliding Whisper file on restart.
        crate::model::migrate_local_selection(Arc::make_mut(&mut config.data))?;
        config.set(MIGRATED, Value::Bool(true))?;
        config.save_at(path)
    })
}

/// Snapshot of `config.json`. Snapshots share one JSON tree until one of them
/// changes it. Disk writers load their snapshot inside `with_locked_config`.
#[derive(Debug, Clone)]
pub struct Config {
    data: Arc<Value>,
}

impl Config {
    /// Load `config.json` from the app config dir. Returns an empty config
    /// (`{}`) if the file does not exist — first-run case.
    pub fn load(app: &AppHandle) -> Result<Self, String> {
        Self::load_at(&config_path(app)?)
    }

    /// Load a config from an explicit path. Returns an empty config (`{}`)
    /// if the file does not exist — first-run case.
    fn load_at(path: &Path) -> Result<Self, String> {
        // Stamped before reading: a write that lands in between leaves an
        // older stamp next to newer contents, which costs one more read
        // rather than serving stale settings.
        let stamp = file_stamp(path);
        if let Some(stamp) = stamp {
            if let Some((cached, data)) = crate::mutex_recover::lock(&LOADED).get(path) {
                if *cached == stamp {
                    return Ok(Self {
                        data: Arc::clone(data),
                    });
                }
            }
        }
        // Only an absent file is a first run. A path whose metadata or read is
        // denied still exists, and reading it as empty would ignore settings
        // the user stored there.
        let raw = match fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    data: Arc::new(Value::Object(Map::new())),
                });
            }
            Err(error) => return Err(format!("read config.json: {error}")),
        };
        let mut data: Value =
            serde_json::from_str(&raw).map_err(|e| format!("parse config.json: {e}"))?;
        crate::dictionaries::migrate(&mut data);
        crate::overlay_preferences::migrate(&mut data);
        migrate_provider_urls(&mut data);
        let data = Arc::new(data);
        if let Some(stamp) = stamp {
            remember(path, stamp, &data);
        }
        Ok(Self { data })
    }

    /// Read-only accessor for a single key.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.data.get(key).cloned()
    }

    /// Set a single key in this owned snapshot.
    pub fn set(&mut self, key: &str, value: Value) -> Result<(), String> {
        let map = Arc::make_mut(&mut self.data)
            .as_object_mut()
            .ok_or_else(|| "config root is not a JSON object".to_string())?;
        map.insert(key.to_string(), value);
        Ok(())
    }

    /// Read a string value, or `None` if the key is absent or has another type.
    pub fn get_string(&self, key: &str) -> Option<String> {
        self.data.get(key)?.as_str().map(str::to_owned)
    }

    /// Borrow the underlying `serde_json::Value`. Used by callers that
    /// need to walk the on-disk JSON tree (e.g. `build_cloud_stt_request`
    /// which composes a request from multiple fields under
    /// `ai_processing`).
    pub fn as_value(&self) -> &Value {
        &self.data
    }

    /// Test-only snapshot from an in-memory value, so pure helpers can be
    /// exercised without a filesystem or a running app.
    #[cfg(test)]
    pub(crate) fn from_json(value: Value) -> Self {
        Self {
            data: Arc::new(value),
        }
    }

    /// Replace the file via a sibling temporary file. Production writers hold
    /// CONFIG_WRITES from snapshot loading through this rename and runtime sync.
    fn save_at(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("create config dir: {e}"))?;
        }
        let pretty = serde_json::to_string_pretty(&self.data)
            .map_err(|e| format!("serialize config: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        // Flushed before the rename: otherwise a power loss can leave the
        // renamed file empty, and every setting falls back to its default.
        let write = |tmp: &Path| {
            let mut file = fs::File::create(tmp)?;
            std::io::Write::write_all(&mut file, pretty.as_bytes())?;
            file.sync_all()
        };
        write(&tmp).map_err(|e| format!("write config tmp: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| format!("rename config tmp: {e}"))?;
        if let Some(stamp) = file_stamp(path) {
            remember(path, stamp, &self.data);
        }
        Ok(())
    }

    /// Apply an RFC 7396 JSON Merge Patch to the in-memory config.
    /// The patch is merged into `self.data` (objects recurse, null
    /// removes keys, scalars/arrays replace atomically).
    pub fn apply_merge_patch(&mut self, patch: &Value) -> Result<(), String> {
        let current = Arc::unwrap_or_clone(std::mem::take(&mut self.data));
        self.data = Arc::new(merge_json_patch(current, patch.clone()));
        Ok(())
    }
}

/// RFC 7396 JSON Merge Patch.
///
/// Returns a new `Value` that is the result of applying `patch` onto
/// `target`. Semantics:
/// - If `patch` is `null`, return `null` (delete the whole target).
/// - An object patch treats a non-object target as an empty object, then
///   recurses for each key: null in patch → delete; otherwise merge recursively.
/// - Otherwise, `patch` replaces `target` (arrays replace atomically;
///   they are NOT merged element-wise).
pub fn merge_json_patch(target: Value, patch: Value) -> Value {
    match (target, patch) {
        (target, Value::Object(p)) => {
            let mut t = match target {
                Value::Object(object) => object,
                _ => Map::new(),
            };
            for (k, v) in p {
                if v.is_null() {
                    t.remove(&k);
                } else {
                    let existing = t.remove(&k).unwrap_or(Value::Null);
                    t.insert(k, merge_json_patch(existing, v));
                }
            }
            Value::Object(t)
        }
        (_, p) => p,
    }
}

/// Resolve the `device` config key to the canonical `"gpu"` / `"cpu"`.
///
/// GPU is the default: whisper.cpp itself falls back to CPU at runtime when
/// the Vulkan/Metal device cannot be initialised, so an explicit `"cpu"` is
/// only for the cases where that fallback does not trigger (a driver that
/// initialises but then misbehaves) or for A/B-ing a suspected GPU problem.
///
/// `"cuda"` is the legacy spelling: the setting predates the Vulkan backend
/// and the app has never actually used CUDA. It is read as `"gpu"` here, and
/// [`migrate_legacy_device`] rewrites it on startup so the on-disk value and
/// the UI stop disagreeing.
pub fn resolve_device(config: &Value) -> &'static str {
    match config.get("device").and_then(Value::as_str) {
        Some(DEVICE_CPU) => DEVICE_CPU,
        _ => DEVICE_GPU,
    }
}

/// Convenience wrapper: does [`resolve_device`] say "use the GPU"?
pub fn device_uses_gpu(config: &Value) -> bool {
    resolve_device(config) == DEVICE_GPU
}

/// Key: after how many idle minutes the model is unloaded from RAM.
pub const MODEL_UNLOAD_KEY: &str = "model_unload_after_minutes";

/// How many idle minutes to wait when the config says nothing.
///
/// A large model holds several gigabytes in memory, and between dictations
/// nobody needs them. Five minutes is the compromise: people dictate in bursts,
/// and within a burst reloading would cost more than the freed memory is worth.
pub const DEFAULT_MODEL_UNLOAD_MINUTES: u64 = 5;

/// The values the interface offers. The config is also edited by hand, so
/// [`model_unload_after_minutes`] accepts any number in the range, not just
/// these four.
pub const MODEL_UNLOAD_CHOICES: [u64; 4] = [0, 5, 10, 30];

/// A day of idling is already "never", just written as a number. The upper
/// bound exists for the timer rather than the user: a `Duration` of thousands of
/// minutes is no better than unloading being off, yet it looks like a working
/// setting.
const MAX_MODEL_UNLOAD_MINUTES: u64 = 24 * 60;

/// After how many idle minutes to unload the model. `0` — never unload.
///
/// A missing key does not mean "never" but the default: unloading is on, and
/// old configs receive it along with the update.
pub fn model_unload_after_minutes(config: &Value) -> u64 {
    let minutes = config
        .get(MODEL_UNLOAD_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MODEL_UNLOAD_MINUTES);
    minutes.min(MAX_MODEL_UNLOAD_MINUTES)
}

/// Key: after how many minutes a recording stops by itself.
pub const RECORDING_LIMIT_KEY: &str = "recording_limit_minutes";

/// A recording left running in toggle mode grows by about 230 MB an hour and
/// then goes to the engine whole. The values are duplicated in
/// `src/pages/recordingLimitSettings.ts`.
pub const DEFAULT_RECORDING_LIMIT_MINUTES: u64 = 15;

/// Longer than any dictation, and still a bound on memory.
const MAX_RECORDING_LIMIT_MINUTES: u64 = 24 * 60;

/// After how many minutes of recording to stop and transcribe. `0` — never.
pub fn recording_limit_minutes(config: &Value) -> u64 {
    config
        .get(RECORDING_LIMIT_KEY)
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_RECORDING_LIMIT_MINUTES)
        .min(MAX_RECORDING_LIMIT_MINUTES)
}

/// One-shot startup migration of the compute-device settings.
///
/// - `device: "cuda"` → `"gpu"` (see [`resolve_device`]).
/// - `compute_type` is dropped: it is a faster-whisper leftover with no
///   whisper.cpp equivalent — quantisation is baked into the GGML file, so
///   the setting never did anything.
///
/// Only writes when something actually changed, so the common case does not
/// touch the disk. Errors are the caller's to log and ignore: a failed
/// migration leaves a config that [`resolve_device`] still reads correctly.
pub fn migrate_legacy_device(app: &AppHandle) -> Result<bool, String> {
    migrate_legacy_device_at(&config_path(app)?)
}

/// Path-closed variant of [`migrate_legacy_device`] so the migration can be
/// exercised against a temp file without an `AppHandle`.
fn migrate_legacy_device_at(path: &Path) -> Result<bool, String> {
    with_locked_config(path, migrate_legacy_device_config)
}

fn migrate_legacy_device_config(cfg: &mut Config, path: &Path) -> Result<bool, String> {
    let mut changed = false;
    if cfg.get_string("device").as_deref() == Some("cuda") {
        cfg.set("device", Value::String(DEVICE_GPU.to_string()))?;
        changed = true;
    }
    if cfg.data.get("compute_type").is_some() {
        if let Some(map) = Arc::make_mut(&mut cfg.data).as_object_mut() {
            map.remove("compute_type");
        }
        changed = true;
    }
    if changed {
        cfg.save_at(path)?;
    }
    Ok(changed)
}

/// Invariants a config must hold no matter who writes it.
///
/// This lives here rather than inside the settings command because the
/// hotkey updates reach the same file and must enforce the same rules.
///
/// Only config-only rules belong here. A rule that needs runtime state — what
/// the engine currently has loaded, what a device reports — cannot be decided
/// from a `Value` and stays with the caller that owns that state.
///
/// Deliberately not called from [`Config::save_at`]: `migrate_legacy_device`
/// writes through it to *repair* an old config, and a repair must not be
/// blocked by the very invariant it may be fixing.
pub fn validate(candidate: &Value) -> Result<(), String> {
    // The interface colour is free-form — the presets in the UI are shortcuts,
    // not the permitted set — so only the notation is checked here.
    if let Some(accent) = candidate.get("ui_accent") {
        let valid = accent.as_str().is_some_and(|value| {
            value.len() == 7
                && value.starts_with('#')
                && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        });
        if !valid {
            return Err("Invalid ui_accent".into());
        }
    }
    crate::overlay_preferences::validate(candidate)?;
    validate_speech_route(candidate)?;
    crate::dictionaries::validate(candidate)
}

/// Reject a local route outside the selected model's declared languages.
fn validate_speech_route(candidate: &Value) -> Result<(), String> {
    if cloud_pipeline(candidate) {
        return Ok(());
    }
    let Some(model) = candidate.get("model").and_then(Value::as_str) else {
        return Ok(());
    };
    let Some(languages) = crate::model::model_languages(model) else {
        return Ok(());
    };
    if crate::model::model_supports_language(model, &effective_language(candidate)) {
        return Ok(());
    }
    Err(crate::model::language_unsupported_message(languages))
}

/// Exercise serialized persistence without native settings effects.
#[cfg(test)]
fn save_with_merge_patch_at(path: &Path, patch: Value) -> Result<Value, String> {
    with_locked_config(path, |cfg, path| {
        validate_onboarding_patch(&patch)?;
        let previous = cfg.as_value().clone();
        cfg.apply_merge_patch(&patch)?;
        validate(cfg.as_value())?;
        crate::dictionaries::validate_change(&previous, cfg.as_value())?;
        cfg.save_at(path)?;
        Ok(cfg.as_value().clone())
    })
}

/// The part of `save_config` that needs no `AppHandle`: merge `patch` into a
/// copy of `current`, let `check` refuse the result, validate and write it.
/// A patch with a hotkey rebinds it first and restores the previous binding
/// if the write fails. `current` is left as it was; the saved copy is
/// returned.
fn persist_patch(
    current: &Config,
    path: &Path,
    patch: &Value,
    replacement_baseline: Option<&ReplacementBaseline>,
    check: impl FnOnce(&Config) -> Result<(), String>,
    replace_binding: impl FnOnce(&str, &str) -> Result<crate::hotkey::BindingRollback, String>,
) -> Result<Config, String> {
    validate_onboarding_patch(patch)?;
    if let Some((rules, legacy)) = replacement_baseline {
        let stored = current.as_value();
        if &stored["replacement_rules"] != rules || &stored["replacements"] != legacy {
            return Err(STALE_REPLACEMENT_RULES.into());
        }
    }
    let mut candidate = current.clone();
    candidate.apply_merge_patch(patch)?;
    // The model being downloaded during onboarding may not be the active route yet.
    if patch["onboarding_completed"] == true {
        candidate.set(
            "language",
            Value::String(effective_language(candidate.as_value())),
        )?;
    }
    if let Some(legacy) = patch
        .get("replacements")
        .filter(|_| replacement_baseline.is_some())
    {
        // Removed entries would survive the merge and reappear after deleting all rules.
        candidate.set("replacements", legacy.clone())?;
    }
    check(&candidate)?;
    validate(candidate.as_value())?;
    crate::dictionaries::validate_change(current.as_value(), candidate.as_value())?;
    if patch.get("hotkey").is_some() {
        persist_with_hotkey(&candidate, path, &hotkey_from(current), replace_binding)?;
    } else {
        candidate.save_at(path)?;
    }
    Ok(candidate)
}

fn persist_with_hotkey(
    config: &Config,
    path: &Path,
    old: &str,
    replace_binding: impl FnOnce(&str, &str) -> Result<crate::hotkey::BindingRollback, String>,
) -> Result<(), String> {
    let hotkey = hotkey_from(config);
    let rollback = replace_binding(old, &hotkey)?;
    if let Err(error) = config.save_at(path) {
        return match rollback() {
            Ok(()) => Err(error),
            Err(rollback) => Err(format!("{error}; restore previous shortcut: {rollback}")),
        };
    }
    Ok(())
}

/// Return the full on-disk config as a JSON value.
#[tauri::command]
pub(crate) async fn get_config(app: AppHandle) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Config::load(&app).map(|cfg| cfg.as_value().clone())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Save a JSON Merge Patch to the on-disk config.
///
/// The frontend sends a partial config object
/// (`patch`) which is merged per RFC 7396: null removes keys,
/// scalars/arrays replace atomically, objects recurse.
/// Replacement editor saves compare both rule representations with the
/// draft's baseline and replace the legacy map as a whole.
/// Changing `device` (CPU / GPU) additionally triggers a model reload:
/// `use_gpu` is a *context* parameter in whisper.cpp, so it only takes
/// effect when the context is created. Without the reload the setting
/// would appear to save and change nothing until the next restart.
///
/// The reload runs detached so the settings UI is not blocked for the
/// second-plus a large model takes to load; the frontend already reacts to
/// the `whisper-loading` / `whisper-ready` events the engine emits.
#[tauri::command]
pub(crate) async fn save_config(
    app: AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
    patch: Value,
    replacement_baseline: Option<ReplacementBaseline>,
    telemetry_decision: Option<crate::telemetry::TelemetryDecision>,
) -> Result<Value, String> {
    let state = state.inner().clone();
    #[cfg(target_os = "linux")]
    let prepared = match patch.get("hotkey") {
        Some(value) => {
            crate::linux_input::prepare(value.as_str().unwrap_or(DEFAULT_HOTKEY)).await?
        }
        None => None,
    };
    // Neither disk I/O nor waiting for a writer/native menu may block the UI
    // thread or an async runtime worker.
    tauri::async_runtime::spawn_blocking(move || {
        with_locked_config(&config_path(&app)?, |current_config, path| {
            let key = crate::telemetry::enabled_config_key();
            let previous = current_config.as_value().get(key).and_then(Value::as_bool);
            let choice = patch.get(key).and_then(Value::as_bool);
            let saved = save_config_locked(
                &app,
                &state,
                current_config,
                path,
                patch,
                replacement_baseline.as_ref(),
                #[cfg(target_os = "linux")]
                prepared,
            )?;
            if let (Some(decision), Some(enabled)) = (telemetry_decision, choice) {
                app.state::<crate::telemetry::Telemetry>()
                    .record_decision(decision, previous, enabled, &state.db);
            }
            Ok(saved)
        })
    })
    .await
    .map_err(|error| format!("config worker: {error}"))?
}

fn save_config_locked(
    app: &AppHandle,
    state: &crate::state::AppState,
    current_config: &mut Config,
    path: &Path,
    patch: Value,
    replacement_baseline: Option<&ReplacementBaseline>,
    #[cfg(target_os = "linux")] mut prepared: Option<crate::linux_input::Prepared>,
) -> Result<Value, String> {
    let device_before = resolve_device(current_config.as_value());
    let cloud_before = cloud_pipeline(current_config.as_value());
    // The configured-model half of the GigaAM language rule lives in
    // `config::validate`, which every writer goes through. This half cannot:
    // it asks what the engine has loaded right now, which no `Value` knows.
    let check_loaded_model = |candidate: &Config| {
        if cloud_pipeline(candidate.as_value())
            || (patch.get("language").is_none() && patch.get("model").is_none())
        {
            return Ok(());
        }
        let language = effective_language(candidate.as_value());
        let loaded_model = state.loaded_model_id();
        match loaded_model.as_deref() {
            Some(model) if !crate::model::model_supports_language(model, &language) => {
                let languages = crate::model::model_languages(model).unwrap_or_default();
                Err(crate::model::language_unsupported_message(languages))
            }
            _ => Ok(()),
        }
    };
    let saved = persist_patch(
        current_config,
        path,
        &patch,
        replacement_baseline,
        check_loaded_model,
        |old, new| {
            #[cfg(target_os = "linux")]
            if crate::linux_input::wayland() {
                // Keep the previous listener live through the disk transaction.
                let Some(binding) = prepared.as_mut() else {
                    return crate::linux_input::reuse(new);
                };
                binding.validate()?;
                return Ok(Box::new(|| Ok(())));
            }
            crate::hotkey::re_register_with_rollback(app, state, old, new)
        },
    )?
    .as_value()
    .clone();
    #[cfg(target_os = "linux")]
    {
        if let Some(mut binding) = prepared {
            if let Err(error) = binding.validate() {
                current_config.save_at(path)?;
                return Err(error);
            }
            crate::linux_input::install(app, binding);
        } else if patch.get("hotkey").is_some() && !crate::linux_input::wayland() {
            crate::linux_input::changed(app, false);
        }
        if saved["auto_paste"] == false {
            crate::linux_input::disable_paste(app);
        }
    }
    let device_after = resolve_device(&saved);
    let cloud_after = cloud_pipeline(&saved);
    if cloud_before != cloud_after {
        if cloud_after {
            state.request_cloud_model_release();
        } else {
            state.retain_local_model();
        }
    }
    apply_runtime_config(app, &saved, &patch);

    if !cloud_after && (device_before != device_after || cloud_before) {
        // Nothing to reload if no model is loaded — whatever loads next
        // reads the new setting through `load_model_into_engine`. Returning
        // from cloud also synchronizes a model explicitly kept in memory:
        // its compute device may have changed while local STT was unused.
        let loaded = state.loaded_model_id();
        if let Some(model) = loaded.filter(|model| {
            crate::model::model_engine(model) == Ok(crate::model::ModelEngine::Whisper)
        }) {
            log::info!("applying local compute device {device_after} to {model}");
            let reload_app = app.clone();
            let reload_tx = state.engine_cmd_tx.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = crate::load_model_into_engine(
                    &reload_app,
                    &reload_tx,
                    &model,
                    crate::whisper::ModelLoadReason::DeviceChanged,
                )
                .await
                {
                    log::warn!("reload after device change failed: {error}");
                }
            });
        }
    }

    Ok(saved)
}

/// Everything that has to happen inside the running app once a setting has
/// been written.
///
/// One place, rather than a `touches_X -> do_Y` chain growing in the middle of
/// the save command: a new live setting adds a branch here next to its
/// neighbours instead of another `if` three screens into an unrelated
/// function. Nothing here can fail the save — the value is already on disk,
/// so a subsystem that refuses to pick it up is logged, not propagated.
fn apply_runtime_config(app: &AppHandle, saved: &Value, patch: &Value) {
    use tauri::Manager;
    if patch.get("overlay").is_some() {
        crate::overlay::configure(saved);
    }
    // Waiting for a restart here would keep capturing events after the user
    // opted out, which is the one thing the switch must not do.
    if patch.get(crate::telemetry::enabled_config_key()).is_some() {
        app.state::<crate::telemetry::Telemetry>()
            .set_enabled(crate::telemetry::enabled_from_value(saved));
    }
    if patch
        .get(crate::telemetry::session_timeout_config_key())
        .is_some()
    {
        app.state::<crate::telemetry::Telemetry>()
            .set_session_timeout_minutes(crate::telemetry::session_timeout_minutes_from_value(
                saved,
            ));
    }
    if patch.get("auto_start").is_some() {
        crate::apply_autostart(app);
    }
    // Deleted now rather than at the next dictation: a shorter retention is
    // usually a request to get rid of the old entries. Still under the config
    // lock, so a prune never runs with a policy a later save has replaced.
    if crate::history::RetentionPolicy::is_changed_by(patch) {
        let retention = crate::history::RetentionPolicy::from_config(saved);
        let state = app.state::<crate::state::AppState>();
        let pruned = crate::history::prune(&crate::mutex_recover::lock(&state.db), retention);
        match pruned {
            Ok(recordings) => crate::recordings::remove(&recordings),
            Err(error) => log::warn!("history prune failed (non-fatal): {error}"),
        }
    }
    if patch.get(crate::ui_text::CONFIG_KEY).is_some() {
        crate::ui_text::set_from_config(saved);
        // Refresh native menu labels while retaining the existing tray icon.
        if let Err(error) = crate::tray::build_tray(app) {
            log::warn!("tray menu language update failed: {error}");
        }
    }
    // Unconditional: cheap, and the point of turning up logging is usually to
    // catch the thing that is happening right now.
    crate::structured_log::set_level(crate::debug::log_level_from_config(saved));
    #[cfg(windows)]
    crate::windows::overlay_diag::configure(saved);
}

// ---------------------------------------------------------------------------
// Configuration tests use owned JSON and temporary paths. The opt-in tray
// regression uses a native AppHandle without application setup or persistence.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn onboarding_classifies_new_and_existing_installations_without_losing_settings() {
        for (initial, has_models, completed) in [
            (None, false, false),
            (Some(json!({})), false, false),
            (None, true, true),
            (
                Some(json!({"hotkey": "ctrl+alt+x", "telemetry_enabled": false})),
                false,
                true,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.json");
            if let Some(initial) = &initial {
                fs::write(&path, initial.to_string()).unwrap();
            }
            initialize_onboarding_at(&path, || has_models).unwrap();
            let config = Config::load_at(&path).unwrap();
            assert_eq!(config.get("onboarding_completed"), Some(json!(completed)));
            assert_eq!(
                config.get("onboarding_step"),
                (!completed).then(|| json!(0))
            );
            if let Some(initial) = initial {
                for (key, value) in initial.as_object().unwrap() {
                    assert_eq!(config.get(key), Some(value.clone()));
                }
            }
            // UI preferences written after classification cannot hide a fresh run.
            save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();
            initialize_onboarding_at(&path, || panic!("already classified")).unwrap();
            assert_eq!(
                Config::load_at(&path).unwrap().get("onboarding_completed"),
                Some(json!(completed))
            );
        }
    }

    #[test]
    fn onboarding_resumes_after_settings_and_model_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            json!({"onboarding_completed": false, "onboarding_step": 2, "model": "turbo"})
                .to_string(),
        )
        .unwrap();
        initialize_onboarding_at(&path, || panic!("unfinished run must resume")).unwrap();
        let resumed = Config::load_at(&path).unwrap();
        assert_eq!(resumed.get("onboarding_completed"), Some(json!(false)));
        assert_eq!(resumed.get("onboarding_step"), Some(json!(2)));
        save_with_merge_patch_at(&path, json!({"onboarding_completed": true})).unwrap();
        initialize_onboarding_at(&path, || false).unwrap();
        assert_eq!(
            Config::load_at(&path).unwrap().get("onboarding_completed"),
            Some(json!(true))
        );
    }

    #[test]
    fn onboarding_checks_written_progress_and_tolerates_hand_edits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, json!({"onboarding_completed": false}).to_string()).unwrap();
        for patch in [
            json!({"onboarding_step": -1}),
            json!({"onboarding_step": 4}),
            json!({"onboarding_step": "2"}),
            json!({"onboarding_completed": "true"}),
            json!({"onboarding_model": 3}),
            json!({"onboarding_replay": "true"}),
        ] {
            assert!(save_with_merge_patch_at(&path, patch).is_err());
        }
        for step in 0..4 {
            save_with_merge_patch_at(&path, json!({"onboarding_step": step})).unwrap();
        }
        save_with_merge_patch_at(&path, json!({"onboarding_model": "gigaam-v3"})).unwrap();
        save_with_merge_patch_at(&path, json!({"onboarding_replay": true})).unwrap();

        // Hand-edited values already on disk block no other write.
        fs::write(
            &path,
            json!({"onboarding_completed": "yes", "onboarding_step": 7}).to_string(),
        )
        .unwrap();
        save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();

        fs::write(&path, "broken json").unwrap();
        assert!(initialize_onboarding_at(&path, || false).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "broken json");
    }

    /// `save_config` with a hotkey patch, minus the `AppHandle`: the same
    /// writer lock and [`persist_patch`], with the native rebind stubbed.
    fn change_hotkey_at(
        path: &Path,
        hotkey: &str,
        replace_binding: impl FnOnce(&str, &str) -> Result<crate::hotkey::BindingRollback, String>,
    ) -> Result<(), String> {
        with_locked_config(path, |config, path| {
            persist_patch(
                config,
                path,
                &json!({ "hotkey": hotkey }),
                None,
                |_| Ok(()),
                replace_binding,
            )
            .map(|_| ())
        })
    }

    #[test]
    fn unreadable_config_path_is_an_error_rather_than_an_empty_first_run() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert_eq!(
            Config::load_at(&missing).unwrap().as_value(),
            &json!({}),
            "a missing file is still the first-run empty config"
        );

        // An interior NUL fails both the metadata stamp and the read with
        // `InvalidInput`, never `NotFound`. Treating such a path as a first
        // run would hide an existing config the process cannot read, such as
        // telemetry's stored opt-out.
        let unreadable = dir.path().join("config\0.json");
        assert!(
            Config::load_at(&unreadable).is_err(),
            "an unreadable config path must not load as an empty config"
        );
    }

    #[test]
    fn concurrent_settings_and_hotkey_writers_preserve_independent_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let start = std::sync::Barrier::new(9);
        std::thread::scope(|scope| {
            for writer in 0..8 {
                let path = &path;
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    for update in 0..12 {
                        save_with_merge_patch_at(
                            path,
                            json!({
                                format!("writer_{writer}_{update}"): true
                            }),
                        )
                        .unwrap();
                    }
                });
            }
            start.wait();
            for _ in 0..12 {
                change_hotkey_at(&path, "ctrl+shift+a", |_, _| Ok(Box::new(|| Ok(())))).unwrap();
            }
        });
        let saved = Config::load_at(&path).unwrap();
        for writer in 0..8 {
            for update in 0..12 {
                assert_eq!(
                    saved.get(&format!("writer_{writer}_{update}")),
                    Some(json!(true))
                );
            }
        }
        assert_eq!(hotkey_from(&saved), "ctrl+shift+a");
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn failed_hotkey_write_restores_binding_and_preserves_disk_before_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({"hotkey": "ctrl+space", "theme": "dark"});
        fs::write(&path, original.to_string()).unwrap();
        fs::create_dir(path.with_extension("json.tmp")).unwrap();
        let binding = std::rc::Rc::new(std::cell::RefCell::new("ctrl+space".to_string()));
        let changes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let replace = |old: &str, new: &str| -> Result<crate::hotkey::BindingRollback, String> {
            assert_eq!(old, *binding.borrow());
            changes
                .borrow_mut()
                .push((old.to_string(), new.to_string()));
            *binding.borrow_mut() = new.to_string();
            let binding = binding.clone();
            let changes = changes.clone();
            let previous = old.to_string();
            Ok(Box::new(move || {
                changes
                    .borrow_mut()
                    .push((binding.borrow().clone(), previous.clone()));
                *binding.borrow_mut() = previous;
                Ok(())
            }))
        };
        assert!(change_hotkey_at(&path, "ctrl+shift+a", replace).is_err());
        fs::remove_dir(path.with_extension("json.tmp")).unwrap();
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &original);
        change_hotkey_at(&path, "ctrl+shift+a", replace).unwrap();
        assert_eq!(*binding.borrow(), "ctrl+shift+a");
        assert_eq!(
            *changes.borrow(),
            vec![
                ("ctrl+space".into(), "ctrl+shift+a".into()),
                ("ctrl+shift+a".into(), "ctrl+space".into()),
                ("ctrl+space".into(), "ctrl+shift+a".into()),
            ]
        );
        assert_eq!(
            Config::load_at(&path).unwrap().as_value(),
            &json!({
                "hotkey": "ctrl+shift+a", "theme": "dark"
            })
        );
    }

    #[test]
    fn failed_hotkey_write_runs_the_snapshot_undo_even_when_old_was_absent() {
        for old in ["invalid", "ctrl+alt+shift+f23"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.json");
            let original = json!({"hotkey": old});
            fs::write(&path, original.to_string()).unwrap();
            fs::create_dir(path.with_extension("json.tmp")).unwrap();
            let binding = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
            let error = change_hotkey_at(&path, "ctrl+alt+shift+f23", |_, new| {
                let previous = binding.borrow().clone();
                *binding.borrow_mut() = Some(new.to_string());
                let binding = binding.clone();
                Ok(Box::new(move || {
                    *binding.borrow_mut() = previous;
                    Ok(())
                }))
            })
            .unwrap_err();
            assert!(error.contains("write config tmp"));
            assert!(
                binding.borrow().is_none(),
                "rollback restores actual absence, not the old setting string"
            );
            assert_eq!(Config::load_at(&path).unwrap().as_value(), &original);
        }
    }

    #[test]
    fn replacement_save_compares_the_disk_baseline_and_replaces_the_legacy_map() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let old_rules = json!([{"find": "old", "replace": "Old"}]);
        let old_legacy = json!({"old": "Old"});
        fs::write(
            &path,
            json!({"replacement_rules": old_rules, "replacements": old_legacy}).to_string(),
        )
        .unwrap();
        let save = |baseline: &ReplacementBaseline| {
            with_locked_config(&path, |config, path| {
                persist_patch(
                    config,
                    path,
                    &json!({"replacement_rules": [], "replacements": {}}),
                    Some(baseline),
                    |_| Ok(()),
                    |_, _| panic!("must not rebind"),
                )
                .map(|saved| saved.as_value().clone())
            })
        };

        let new_rules = json!([{"find": "new", "replace": "New"}]);
        let updated = save_with_merge_patch_at(
            &path,
            json!({"replacement_rules": new_rules, "replacements": {"new": "New"}}),
        )
        .unwrap();
        assert_eq!(
            save(&(old_rules, old_legacy.clone())).unwrap_err(),
            STALE_REPLACEMENT_RULES
        );
        assert_eq!(
            save(&(new_rules.clone(), old_legacy)).unwrap_err(),
            STALE_REPLACEMENT_RULES
        );
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &updated);

        save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();
        let saved = save(&(new_rules, updated["replacements"].clone())).unwrap();
        assert_eq!(saved["replacement_rules"], json!([]));
        assert_eq!(saved["replacements"], json!({}));
        assert_eq!(saved["theme"], "light");
    }

    #[test]
    fn a_refused_patch_neither_rebinds_nor_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({"hotkey": "ctrl+space", "language": "ru"});
        fs::write(&path, original.to_string()).unwrap();
        let save = |patch: Value, check: fn(&Config) -> Result<(), String>| {
            with_locked_config(&path, |config, path| {
                persist_patch(config, path, &patch, None, check, |_, _| {
                    panic!("must not rebind")
                })
                .map(|saved| saved.as_value().clone())
            })
        };

        let error = save(json!({"hotkey": "ctrl+shift+a", "language": "en"}), |_| {
            Err("the loaded model is Russian-only".into())
        })
        .unwrap_err();
        assert_eq!(error, "the loaded model is Russian-only");
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &original);

        // Without a hotkey in the patch the binding is not touched at all.
        let saved = save(json!({"theme": "light"}), |_| Ok(())).unwrap();
        assert_eq!(saved["theme"], "light");
        assert_eq!(saved["hotkey"], "ctrl+space");
    }

    #[test]
    fn rejected_hotkey_never_changes_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({"hotkey": "ctrl+space", "theme": "light"});
        fs::write(&path, original.to_string()).unwrap();
        let error =
            change_hotkey_at(&path, "ctrl+shift+a", |_, _| Err("reserved".into())).unwrap_err();
        assert_eq!(error, "reserved");
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &original);
    }

    #[test]
    fn corrupt_config_does_not_touch_the_hotkey_and_rollback_failure_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "{").unwrap();
        let error =
            change_hotkey_at(&path, "ctrl+a", |_, _| panic!("must not rebind")).unwrap_err();
        assert!(error.contains("parse config"));
        fs::write(&path, "{}").unwrap();
        fs::create_dir(path.with_extension("json.tmp")).unwrap();
        let error = change_hotkey_at(&path, "ctrl+a", |_, _| {
            Ok(Box::new(|| Err("native restore failed".into())))
        })
        .unwrap_err();
        assert!(error.contains("write config tmp"));
        assert!(error.contains("native restore failed"));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "creates a native tray icon; requires a Windows desktop session"]
    fn language_changes_preserve_one_native_tray() {
        use tauri::tray::TrayIcon;

        // No application setup, plugins or windows: this test never opens the
        // user's config, database, microphone, model cache or global hotkey.
        let mut context = tauri::generate_context!();
        context.config_mut().identifier = "com.sotto.tray-test".into();
        context.config_mut().app.windows.clear();
        let app = tauri::Builder::default()
            .any_thread()
            .build(context)
            .expect("create isolated native app");
        let handle = app.handle();
        let menu_items = crate::tray::tray_menu(handle)
            .unwrap()
            .items()
            .unwrap()
            .into_iter()
            .map(|item| item.id().as_ref().to_string())
            .collect::<Vec<_>>();
        assert_eq!(menu_items, ["quit"]);
        let tray_resources = || {
            let resources = handle.resources_table();
            resources
                .names()
                .filter_map(|(id, _)| resources.get::<TrayIcon>(id).ok().map(|_| id))
                .collect::<Vec<_>>()
        };

        crate::tray::build_tray(handle).unwrap();
        let original = tray_resources();
        assert_eq!(original.len(), 1);
        for language in crate::ui_text::LOCALES
            .iter()
            .copied()
            .chain(["en", "en", "ru"])
        {
            let patch = json!({ "ui_language": language });
            apply_runtime_config(handle, &patch, &patch);
            assert_eq!(
                tray_resources(),
                original,
                "changing language must retain the original native tray resource"
            );
        }

        drop(handle.remove_tray_by_id("main-tray").unwrap());
        assert!(tray_resources().is_empty());
        assert!(handle.tray_by_id("main-tray").is_none());
    }

    #[test]
    fn custom_accent_requires_six_hex_digits_after_the_hash() {
        assert!(validate(&json!({"ui_accent": "#abC123"})).is_ok());
        for accent in ["#gggggg", "0000000", "#abc"] {
            assert!(validate(&json!({"ui_accent": accent})).is_err(), "{accent}");
        }
    }

    #[test]
    fn microphone_selection_accepts_legacy_indexes_and_names() {
        assert_eq!(microphone_selection(Some(json!(1))), Some("1".into()));
        assert_eq!(
            microphone_selection(Some(json!("name:USB Mic"))),
            Some("name:USB Mic".into())
        );
        assert_eq!(microphone_selection(Some(Value::Null)), None);
        assert_eq!(microphone_selection(Some(json!(""))), None);
        assert_eq!(microphone_selection(Some(json!(-1))), None);
    }

    fn make_config() -> Config {
        Config {
            data: Arc::new(json!({})),
        }
    }

    #[test]
    fn set_then_get_returns_value() {
        let mut c = make_config();
        c.set("hotkey", json!("ctrl+shift+a")).unwrap();
        assert_eq!(c.get_string("hotkey").as_deref(), Some("ctrl+shift+a"));
    }

    #[test]
    fn get_missing_key_returns_none() {
        let c = make_config();
        assert!(c.get("hotkey").is_none());
        assert!(c.get_string("hotkey").is_none());
    }

    #[test]
    fn set_overwrites_previous_value() {
        let mut c = make_config();
        c.set("hotkey", json!("ctrl+shift+a")).unwrap();
        c.set("hotkey", json!("ctrl+shift+b")).unwrap();
        assert_eq!(c.get_string("hotkey").as_deref(), Some("ctrl+shift+b"));
    }

    #[test]
    fn set_preserves_unrelated_keys() {
        let mut c = Config {
            data: Arc::new(json!({"theme": "dark", "hotkey": "ctrl+space"})),
        };
        c.set("hotkey", json!("ctrl+shift+a")).unwrap();
        assert_eq!(c.get_string("theme").as_deref(), Some("dark"));
        assert_eq!(c.get_string("hotkey").as_deref(), Some("ctrl+shift+a"));
    }

    #[test]
    fn set_rejects_non_object_root() {
        // Defensive: future code might call `Config::load` on a file
        // where someone hand-wrote `"hotkey"` (no object wrapper). The
        // setter must surface the error rather than panic.
        let mut c = Config {
            data: Arc::new(json!("not an object")),
        };
        let result = c.set("hotkey", json!("ctrl+shift+a"));
        assert!(result.is_err());
    }

    // ------------------------------------------------------------------
    // RFC 7396 JSON Merge Patch tests
    // ------------------------------------------------------------------

    #[test]
    fn merge_patch_replaces_scalar() {
        let target = json!({ "theme": "dark", "hotkey": "ctrl+space" });
        let patch = json!({ "hotkey": "alt+tab" });
        let result = merge_json_patch(target, patch);
        assert_eq!(result, json!({ "theme": "dark", "hotkey": "alt+tab" }));
    }

    #[test]
    fn merge_patch_recurses_into_object() {
        let target = json!({
            "ai_processing": {
                "provider": "anthropic",
                "model": "claude-3-haiku",
                "timeout": 12
            }
        });
        let patch = json!({
            "ai_processing": {
                "model": "claude-3-opus",
                "temperature": 0.5
            }
        });
        let result = merge_json_patch(target, patch);
        assert_eq!(
            result,
            json!({
                "ai_processing": {
                    "provider": "anthropic",
                    "model": "claude-3-opus",
                    "timeout": 12,
                    "temperature": 0.5
                }
            })
        );
    }

    #[test]
    fn merge_patch_null_removes_key() {
        let target = json!({ "theme": "dark", "hotkey": "ctrl+space", "experimental": true });
        let patch = json!({ "experimental": null });
        let result = merge_json_patch(target, patch);
        assert_eq!(result, json!({ "theme": "dark", "hotkey": "ctrl+space" }));
    }

    #[test]
    fn merge_patch_replaces_array_whole() {
        // Per RFC 7396: arrays are replaced atomically, NOT merged
        // element-wise.
        let target = json!({ "tags": ["a", "b", "c"] });
        let patch = json!({ "tags": ["x", "y"] });
        let result = merge_json_patch(target, patch);
        assert_eq!(result, json!({ "tags": ["x", "y"] }));
    }

    #[test]
    fn merge_patch_adds_new_key() {
        let target = json!({ "theme": "dark" });
        let patch = json!({ "hotkey": "ctrl+space" });
        let result = merge_json_patch(target, patch);
        assert_eq!(result, json!({ "theme": "dark", "hotkey": "ctrl+space" }));
    }

    #[test]
    fn merge_patch_deletes_null_members_when_creating_an_object() {
        for target in [Value::Null, json!(42), json!([1, 2]), json!("old")] {
            assert_eq!(
                merge_json_patch(target, json!({ "removed": null, "kept": true })),
                json!({ "kept": true })
            );
        }
        assert_eq!(
            merge_json_patch(json!({}), json!({ "a": { "bb": { "ccc": null } } })),
            json!({ "a": { "bb": {} } })
        );
    }

    // ------------------------------------------------------------------
    // Compute device resolution
    // ------------------------------------------------------------------

    #[test]
    fn device_defaults_to_gpu_when_unset_or_unknown() {
        assert_eq!(resolve_device(&json!({})), DEVICE_GPU);
        assert_eq!(resolve_device(&json!({ "device": "wat" })), DEVICE_GPU);
        assert_eq!(resolve_device(&json!({ "device": null })), DEVICE_GPU);
        assert!(device_uses_gpu(&json!({})));
    }

    #[test]
    fn device_cpu_is_honoured() {
        assert_eq!(resolve_device(&json!({ "device": "cpu" })), DEVICE_CPU);
        assert!(!device_uses_gpu(&json!({ "device": "cpu" })));
    }

    #[test]
    fn legacy_cuda_reads_as_gpu() {
        // Configs written before the Vulkan backend say "cuda". The app has
        // never used CUDA, so this must not be mistaken for a CPU request.
        assert_eq!(resolve_device(&json!({ "device": "cuda" })), DEVICE_GPU);
        assert!(device_uses_gpu(&json!({ "device": "cuda" })));
    }

    #[test]
    fn apply_merge_patch_mutates_config_in_place() {
        let mut cfg = Config {
            data: Arc::new(json!({ "theme": "dark" })),
        };
        cfg.apply_merge_patch(&json!({ "hotkey": "ctrl+space" }))
            .unwrap();
        assert_eq!(cfg.get_string("hotkey").as_deref(), Some("ctrl+space"));
        assert_eq!(cfg.get_string("theme").as_deref(), Some("dark"));
    }

    // ------------------------------------------------------------------
    // Path-closed `_at` helpers (extracted so the logic is testable
    // without `tauri::AppHandle`)
    // ------------------------------------------------------------------

    #[test]
    fn legacy_provider_urls_update_only_known_routes() {
        let mut config = serde_json::json!({"ai_processing":{
        "provider":"opencode-go","base_url":"https://opencode.ai/zen/go/v1/",
        "profiles":[
            {"provider":"compatible","base_url":"https://api.together.xyz/v1"},
            {"provider":"compatible","base_url":"https://opencode.ai/zen/v1"},
            {"provider":"opencode-go","base_url":"https://proxy.example/v1"}
        ]}});
        migrate_provider_urls(&mut config);
        let ai = &config["ai_processing"];
        assert_eq!(ai["base_url"], "https://opencode.ai/inference/go/openai/v1");
        assert_eq!(ai["profiles"][0]["base_url"], "https://api.together.ai/v1");
        assert_eq!(
            ai["profiles"][1]["base_url"],
            "https://opencode.ai/inference/openai/v1"
        );
        assert_eq!(ai["profiles"][2]["base_url"], "https://proxy.example/v1");
    }

    #[cfg(all(target_os = "linux", sotto_sherpa, desktop))]
    #[test]
    fn linux_model_migration_retries_after_storage_errors() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", &models);
        let path = dir.path().join("config.json");
        let initial = json!({"model": "gigaam-v3", "onboarding_completed": true});
        fs::write(&path, initial.to_string()).unwrap();

        // Both errors are deterministic even when tests run as root.
        fs::write(&models, "not a directory").unwrap();
        assert!(migrate_linux_model(&path).is_err());
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &initial);
        fs::remove_file(&models).unwrap();
        fs::create_dir(&models).unwrap();
        let file = models.join("gigaam-v3.bin");
        std::os::unix::fs::symlink(&file, &file).unwrap();
        assert!(migrate_linux_model(&path).is_err());
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &initial);

        fs::remove_file(&file).unwrap();
        fs::File::create(file)
            .unwrap()
            .set_len(64 * 1024 * 1024)
            .unwrap();
        migrate_linux_model(&path).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["model"], "local:gigaam-v3");
        assert_eq!(saved["linux_model_ids_migrated"], true);
    }

    #[cfg(all(target_os = "linux", sotto_sherpa, desktop))]
    #[test]
    fn failed_first_run_can_retry_before_linux_model_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let blocked = path.with_extension("json.tmp");
        fs::create_dir(&blocked).unwrap();
        assert!(initialize_startup_config_at(&path, || false).is_err());
        assert!(!path.exists());
        fs::remove_dir(blocked).unwrap();

        initialize_startup_config_at(&path, || false).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["onboarding_completed"], false);
        assert_eq!(saved["onboarding_step"], 0);
        assert_eq!(saved["linux_model_ids_migrated"], true);
    }

    #[cfg(all(target_os = "linux", sotto_sherpa, desktop))]
    #[test]
    fn old_linux_selection_resolves_a_colliding_whisper_file() {
        let dir = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", dir.path());
        let load = |name: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, r#"{"model":"gigaam-v3"}"#).unwrap();
            migrate_linux_model(&path).unwrap();
            Config::load_at(&path).unwrap().get_string("model").unwrap()
        };
        assert_eq!(load("missing.json"), "gigaam-v3");
        std::fs::File::create(dir.path().join("gigaam-v3.bin"))
            .unwrap()
            .set_len(64 * 1024 * 1024)
            .unwrap();
        assert_eq!(load("legacy.json"), "local:gigaam-v3");
        std::fs::create_dir(dir.path().join("gigaam-v3")).unwrap();
        assert_eq!(load("bundle.json"), "gigaam-v3");
        std::fs::remove_dir(dir.path().join("gigaam-v3")).unwrap();
        for name in ["bundle.json", "missing.json", "legacy.json"] {
            // Read a fresh path to bypass the in-process snapshot cache.
            let path = dir.path().join(format!("restart-{name}"));
            fs::copy(dir.path().join(name), &path).unwrap();
            migrate_linux_model(&path).unwrap();
            let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            let expected = if name == "legacy.json" {
                "local:gigaam-v3"
            } else {
                "gigaam-v3"
            };
            assert_eq!(saved["model"], expected);
        }
    }

    #[test]
    fn load_at_missing_file_yields_empty_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load_at(&dir.path().join("nope.json")).unwrap();
        assert!(cfg.as_value().as_object().unwrap().is_empty());
    }

    #[test]
    fn unsaved_change_stays_out_of_cached_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, json!({"theme": "dark"}).to_string()).unwrap();
        let mut edited = Config::load_at(&path).unwrap();
        let other = Config::load_at(&path).unwrap();
        edited.set("theme", json!("light")).unwrap();
        edited
            .apply_merge_patch(&json!({"hotkey": "alt+a"}))
            .unwrap();
        assert_eq!(other.as_value(), &json!({"theme": "dark"}));
        assert_eq!(
            Config::load_at(&path).unwrap().as_value(),
            &json!({"theme": "dark"})
        );
    }

    #[test]
    fn dictionary_migration_is_read_only_until_a_successful_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({"text_formatting": {"custom_words": ["Tauri"], "enabled_presets": ["development"]}}).to_string();
        fs::write(&path, &original).unwrap();
        let loaded = Config::load_at(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(
            crate::custom_words_prompt(&loaded)
                .unwrap()
                .split(", ")
                .next(),
            Some("Tauri")
        );
        let saved = save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();
        assert_eq!(
            saved["text_formatting"]["dictionary_sets"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &saved);
        assert_eq!(saved["text_formatting"]["custom_words"], json!([]));
        assert_eq!(
            saved["text_formatting"]["enabled_presets"],
            json!(["development"])
        );
    }

    #[test]
    fn legacy_oversized_dictionary_allows_unrelated_save_but_rejects_growth() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let words: Vec<String> = (0..5_001).map(|index| format!("Term{index}")).collect();
        fs::write(
            &path,
            json!({"text_formatting": {"custom_words": words}}).to_string(),
        )
        .unwrap();
        let loaded = Config::load_at(&path).unwrap();
        assert_eq!(
            loaded.as_value()["text_formatting"]["dictionary_sets"][0]["words"]
                .as_array()
                .unwrap()
                .len(),
            5_001
        );
        let saved = save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();
        assert_eq!(saved["theme"], "light");
        assert_eq!(
            saved["text_formatting"]["dictionary_sets"][0]["words"]
                .as_array()
                .unwrap()
                .len(),
            5_001
        );
        let mut grown = saved["text_formatting"]["dictionary_sets"].clone();
        grown[0]["words"]
            .as_array_mut()
            .unwrap()
            .push(json!("TermExtra"));
        assert!(save_with_merge_patch_at(
            &path,
            json!({"text_formatting": {"dictionary_sets": grown}})
        )
        .is_err());
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &saved);
    }

    #[test]
    fn invalid_dictionary_save_leaves_disk_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({"text_formatting": {"custom_words": ["Tauri"]}}).to_string();
        fs::write(&path, &original).unwrap();
        let result = save_with_merge_patch_at(
            &path,
            json!({"text_formatting": {"dictionary_sets": [
                {"id": "a", "name": "A", "enabled": true, "words": ["Rust", "rust"]}
            ]}}),
        );
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }

    #[test]
    fn failed_dictionary_write_can_be_retried_without_losing_original_words() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({"text_formatting": {"custom_words": ["Tauri"]}}).to_string();
        fs::write(&path, &original).unwrap();
        let patch = json!({"text_formatting": {"dictionary_sets": [
            {"id": "a", "name": "Work", "enabled": true, "words": ["Tauri", "Claude Code"]}
        ]}});
        let blocked_tmp = path.with_extension("json.tmp");
        fs::create_dir(&blocked_tmp).unwrap();
        assert!(save_with_merge_patch_at(&path, patch.clone()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        fs::remove_dir(&blocked_tmp).unwrap();
        let saved = save_with_merge_patch_at(&path, patch).unwrap();
        assert_eq!(
            saved["text_formatting"]["dictionary_sets"][0]["words"],
            json!(["Tauri", "Claude Code"])
        );
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &saved);
    }

    #[test]
    fn disabled_dictionary_sets_do_not_reach_whisper_prompt() {
        let cfg = Config {
            data: Arc::new(
                json!({"text_formatting": {"enabled": false, "dictionary_sets": [
                    {"id": "a", "name": "A", "enabled": false, "words": ["Hidden"]},
                    {"id": "b", "name": "B", "enabled": true, "words": ["Claude Code", "Tauri"]}
                ]}}),
            ),
        };
        assert_eq!(
            crate::custom_words_prompt(&cfg).as_deref(),
            Some("Claude Code, Tauri")
        );
    }

    #[test]
    fn repeated_loads_are_served_from_memory_until_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(
            Config::load_at(&path).unwrap().get_string("theme").unwrap(),
            "dark"
        );
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let rewrite = |contents: &str, modified: SystemTime| {
            fs::write(&path, contents).unwrap();
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(modified)
                .unwrap();
        };

        // Same stamp: the file is not read again.
        rewrite(r#"{"theme":"lite"}"#, modified);
        assert_eq!(
            Config::load_at(&path).unwrap().get_string("theme").unwrap(),
            "dark"
        );

        // A hand edit moves the stamp and is picked up.
        let edited = modified + std::time::Duration::from_secs(2);
        rewrite(r#"{"theme":"lite"}"#, edited);
        assert_eq!(
            Config::load_at(&path).unwrap().get_string("theme").unwrap(),
            "lite"
        );

        // A save updates memory along with the file.
        save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();
        let saved = fs::metadata(&path).unwrap().modified().unwrap();
        rewrite(
            &fs::read_to_string(&path).unwrap().replace("light", "LIGHT"),
            saved,
        );
        assert_eq!(
            Config::load_at(&path).unwrap().get_string("theme").unwrap(),
            "light"
        );
    }

    #[test]
    fn load_at_rejects_broken_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(Config::load_at(&path).is_err());
    }

    #[test]
    fn save_at_writes_readable_json_without_tmp_leftover() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let cfg = Config {
            data: Arc::new(json!({ "hotkey": "ctrl+shift+a", "theme": "dark" })),
        };
        cfg.save_at(&path).unwrap();

        // Round-trips through the same parser the app uses.
        let reloaded = Config::load_at(&path).unwrap();
        assert_eq!(reloaded.as_value(), cfg.as_value());
        // The atomic rename must not leave the sibling tmp behind.
        assert!(!dir.path().join("config.json.tmp").exists());
    }

    #[test]
    fn hotkey_from_returns_configured_value_or_default() {
        let cfg = Config {
            data: Arc::new(json!({ "hotkey": "alt+space" })),
        };
        assert_eq!(hotkey_from(&cfg), "alt+space");
        assert_eq!(
            hotkey_from(&Config {
                data: Arc::new(json!({}))
            }),
            DEFAULT_HOTKEY
        );
    }

    #[test]
    fn migrate_legacy_device_rewrites_cuda_to_gpu_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, json!({ "device": "cuda" }).to_string()).unwrap();

        assert_eq!(migrate_legacy_device_at(&path), Ok(true));
        // The migration must actually reach the disk, not just flip a flag.
        let on_disk = Config::load_at(&path).unwrap();
        assert_eq!(on_disk.get_string("device").as_deref(), Some(DEVICE_GPU));
    }

    #[test]
    fn migrate_legacy_device_drops_compute_type() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(
            &path,
            json!({ "device": "cpu", "compute_type": "int8" }).to_string(),
        )
        .unwrap();

        assert_eq!(migrate_legacy_device_at(&path), Ok(true));
        let on_disk = Config::load_at(&path).unwrap();
        assert_eq!(on_disk.get_string("device").as_deref(), Some(DEVICE_CPU));
        assert!(on_disk.get("compute_type").is_none());
    }

    #[test]
    fn migrate_legacy_device_touches_nothing_when_already_clean() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        // A config that needs no migration: the file must not be written,
        // and the call must report "nothing changed".
        let before = json!({ "device": "cpu" }).to_string();
        std::fs::write(&path, &before).unwrap();

        assert_eq!(migrate_legacy_device_at(&path), Ok(false));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[test]
    fn save_with_merge_patch_at_applies_and_returns_disk_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, json!({ "theme": "dark" }).to_string()).unwrap();

        let returned = save_with_merge_patch_at(&path, json!({ "hotkey": "ctrl+x" })).unwrap();
        assert_eq!(returned["hotkey"], json!("ctrl+x"));
        assert_eq!(returned["theme"], json!("dark"));

        // The returned value must match what actually landed on disk.
        let on_disk = Config::load_at(&path).unwrap();
        assert_eq!(on_disk.as_value(), &returned);
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn validate_refuses_a_russian_only_model_in_another_language() {
        let bad = json!({ "model": "gigaam-v3", "language": "en" });
        assert!(validate(&bad).is_err());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn validate_allows_the_languages_a_russian_only_model_can_serve() {
        for language in ["ru", "auto"] {
            let candidate = json!({ "model": "gigaam-v3", "language": language });
            assert!(validate(&candidate).is_ok(), "rejected {language}");
        }
        // A missing language is the Russian default, not a violation.
        assert!(validate(&json!({ "model": "gigaam-v3" })).is_ok());
    }

    #[test]
    fn validate_ignores_models_that_are_not_language_locked() {
        assert!(validate(&json!({ "model": "large-v3", "language": "en" })).is_ok());
        assert!(validate(&json!({ "language": "en" })).is_ok());
    }

    #[test]
    fn cloud_language_is_independent_of_the_dormant_local_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = json!({
            "model": "small.en",
            "language": "en",
            "ai_processing": {"pipeline_mode": "local"}
        });
        std::fs::write(&path, original.to_string()).unwrap();
        let cloud = save_with_merge_patch_at(
            &path,
            json!({"language": "ru", "ai_processing": {"pipeline_mode": "cloud"}}),
        )
        .unwrap();
        assert_eq!(cloud["language"], "ru");
        assert_eq!(cloud["model"], "small.en");

        for mode in ["local", "hybrid"] {
            let refused =
                save_with_merge_patch_at(&path, json!({"ai_processing": {"pipeline_mode": mode}}));
            assert!(refused.is_err());
            assert_eq!(Config::load_at(&path).unwrap().as_value(), &cloud);
        }
        assert!(save_with_merge_patch_at(
            &path,
            json!({"model": "tiny", "ai_processing": {"pipeline_mode": "local"}}),
        )
        .is_ok());
    }

    /// The seam exists so that *every* writer is covered, not just the
    /// settings command. A refused patch must also leave the previous config
    /// intact rather than half-applying it.
    #[test]
    fn merge_patch_refuses_an_invalid_pair_and_leaves_the_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let before = json!({ "model": "small.en", "language": "en", "theme": "dark" });
        std::fs::write(&path, before.to_string()).unwrap();

        let refused = save_with_merge_patch_at(&path, json!({ "language": "ru" }));

        assert!(refused.is_err());
        assert_eq!(Config::load_at(&path).unwrap().as_value(), &before);
    }

    #[test]
    fn recording_limit_defaults_caps_and_turns_off() {
        assert_eq!(
            recording_limit_minutes(&json!({})),
            DEFAULT_RECORDING_LIMIT_MINUTES
        );
        assert_eq!(
            recording_limit_minutes(&json!({ RECORDING_LIMIT_KEY: 0 })),
            0
        );
        assert_eq!(
            recording_limit_minutes(&json!({ RECORDING_LIMIT_KEY: 30 })),
            30
        );
        assert_eq!(
            recording_limit_minutes(&json!({ RECORDING_LIMIT_KEY: 100_000 })),
            24 * 60
        );
        assert_eq!(
            recording_limit_minutes(&json!({ RECORDING_LIMIT_KEY: "5" })),
            DEFAULT_RECORDING_LIMIT_MINUTES
        );
    }

    /// No key still means unloading is on: otherwise the update would quietly
    /// leave everyone already using the app without it.
    #[test]
    fn a_config_without_the_key_still_unloads_after_five_minutes() {
        assert_eq!(
            model_unload_after_minutes(&json!({})),
            DEFAULT_MODEL_UNLOAD_MINUTES
        );
    }

    #[test]
    fn zero_minutes_means_never_unload() {
        assert_eq!(
            model_unload_after_minutes(&json!({ MODEL_UNLOAD_KEY: 0 })),
            0
        );
    }

    /// A value outside the UI list is still a value: configs are edited by hand.
    #[test]
    fn a_hand_written_interval_is_taken_as_written() {
        assert_eq!(
            model_unload_after_minutes(&json!({ MODEL_UNLOAD_KEY: 2 })),
            2
        );
    }

    /// Garbage and negative numbers do not disable unloading but roll it back to
    /// the default: "we could not read it" is not "you asked for never".
    #[test]
    fn unreadable_values_fall_back_to_the_default() {
        for value in [json!("пять"), json!(-5), json!(null), json!(5.5)] {
            assert_eq!(
                model_unload_after_minutes(&json!({ MODEL_UNLOAD_KEY: value })),
                DEFAULT_MODEL_UNLOAD_MINUTES
            );
        }
    }

    #[test]
    fn an_absurd_interval_is_capped_at_a_day() {
        assert_eq!(
            model_unload_after_minutes(&json!({ MODEL_UNLOAD_KEY: 100_000 })),
            MAX_MODEL_UNLOAD_MINUTES
        );
    }
    #[test]
    fn retired_overlay_palettes_migrate_without_blocking_unrelated_saves() {
        for palette in ["accent", "coal", "amber"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.json");
            let original = json!({"overlay": {"palette": palette, "form": "bead", "size": "l"}});
            std::fs::write(&path, original.to_string()).unwrap();
            let before = std::fs::read(&path).unwrap();

            let loaded = Config::load_at(&path).unwrap();
            assert_eq!(loaded.as_value()["overlay"]["palette"], "copper");
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert!(save_with_merge_patch_at(&path, json!({"ui_accent": "invalid"})).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);

            let saved = save_with_merge_patch_at(&path, json!({"theme": "light"})).unwrap();
            assert_eq!(saved["theme"], "light");
            assert_eq!(
                saved["overlay"],
                json!({"palette": "copper", "form": "bead", "size": "l"})
            );
            assert_eq!(Config::load_at(&path).unwrap().as_value(), &saved);
        }
    }

    #[test]
    fn overlay_patch_preserves_siblings_and_invalid_writes_leave_disk_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        save_with_merge_patch_at(
            &path,
            json!({"overlay":{"form":"bead","size":"l"}, "ui_accent":"#5b8def"}),
        )
        .unwrap();
        let next = save_with_merge_patch_at(&path, json!({"overlay":{"edge_offset":0}})).unwrap();
        assert_eq!(next["overlay"]["form"], "bead");
        assert_eq!(next["overlay"]["size"], "l");
        let before = std::fs::read(&path).unwrap();
        for patch in [
            json!({"overlay":{"size":"xl"}}),
            json!({"ui_accent":"crimson"}),
        ] {
            assert!(save_with_merge_patch_at(&path, patch).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        let reset = save_with_merge_patch_at(&path, json!({"overlay":{"size":null}})).unwrap();
        assert!(reset["overlay"].get("size").is_none());
        assert_eq!(
            crate::overlay_preferences::OverlayPreferences::from_config(&reset).size,
            "m"
        );
    }

    #[test]
    fn explicit_language_preserves_auto_and_leaves_an_unset_recognizer_unset() {
        assert_eq!(
            explicit_language(&json!({"language":" auto "})),
            Some("auto")
        );
        assert_eq!(explicit_language(&json!({"language":" en "})), Some("en"));
        assert_eq!(explicit_language(&json!({"language":" "})), None);
        assert_eq!(explicit_language(&json!({"ui_language":"ru"})), None);
    }

    #[test]
    fn completing_onboarding_uses_active_route_even_during_another_download() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        for (mode, expected) in [("local", "en"), ("cloud", "ru")] {
            let config = json!({"model":"small.en","onboarding_model":"turbo","ui_language":"ru","language":"  ","ai_processing":{"pipeline_mode":mode}});
            fs::write(&path, config.to_string()).unwrap();
            let saved = with_locked_config(&path, |current, path| {
                persist_patch(
                    current,
                    path,
                    &json!({"onboarding_completed":true}),
                    None,
                    |_| Ok(()),
                    |_, _| unreachable!(),
                )
            })
            .unwrap();
            assert_eq!(saved.as_value()["language"], expected);
        }
        assert_eq!(
            with_effective_language(&json!({"language":" ru "}))["language"],
            "ru"
        );
    }

    #[test]
    fn effective_language_resolves_fresh_install_defaults_and_preserves_explicit_choice() {
        assert_eq!(effective_language(&json!({"ui_language":"ru"})), "ru");
        assert_eq!(
            with_effective_language(&json!({"ui_language":"ru","language":""}))["language"],
            "ru"
        );
        assert_eq!(
            effective_language(&json!({"ui_language":"ru","model": "gigaam-v4"})),
            "ru"
        );
        assert_eq!(
            effective_language(&json!({"ui_language": "en", "model": "gigaam-v4"})),
            "en"
        );
        assert_eq!(effective_language(&json!({"model": "small.en"})), "en");
        #[cfg(sotto_sherpa)]
        {
            assert_eq!(
                effective_language(&json!({"ui_language": "en", "model": "gigaam-v3"})),
                "ru"
            );
            assert_eq!(
                effective_language(&json!({"ui_language": "ru", "model": "sense-voice"})),
                "zh"
            );
        }
        assert_eq!(
            effective_language(&json!({"ui_language": "en", "language": "ru"})),
            "ru"
        );
        assert_eq!(effective_language(&json!({"language": "auto"})), "auto");

        let fresh = json!({
            "ui_language": "ru",
            "model": "gigaam-v4",
            "text_formatting": { "normalize_dimensions": true }
        });
        let resolved = with_effective_language(&fresh);
        assert_eq!(resolved["language"], "ru");
        assert_eq!(
            crate::formatter::format_with_config_value(&resolved, "на площади 47 на 35 мм"),
            "На площади 47 х 35 мм."
        );
    }

    #[test]
    #[cfg(sotto_sherpa)]
    fn tinyasr_language_follows_the_picker_without_changing_the_profile() {
        let mut config = json!({"model":"tinyasr-fr-de", "ui_language":"ru"});
        assert_eq!(effective_language(&config), "auto");
        assert_eq!(with_effective_language(&config)["language"], "auto");
        config["ui_language"] = json!("de");
        assert_eq!(effective_language(&config), "de");
        config["model"] = json!("tinyasr-ko");
        assert_eq!(effective_language(&config), "ko");
        assert!(config.get("language").is_none());
    }

    #[test]
    fn cloud_formatting_uses_the_base_language_of_a_tinyasr_variant() {
        let mut config = json!({"model":"tinyasr-zh", "language":"zh-Hant"});
        assert_eq!(effective_language(&config), "zh-Hant");
        config["ai_processing"] = json!({"pipeline_mode":"cloud"});
        assert_eq!(with_effective_language(&config)["language"], "zh");
        assert_eq!(effective_language(&config), "zh");
        assert_eq!(config["language"], "zh-Hant");
    }

    #[test]
    fn cloud_formatting_ignores_dormant_model_language() {
        let config = json!({"ui_language":"ru", "model":"small.en",
            "ai_processing":{"pipeline_mode":"cloud"}, "text_formatting":{"normalize_dimensions":true}});
        assert_eq!(
            crate::formatter::format_with_config_value(
                &with_effective_language(&config),
                "47 на 35 мм"
            ),
            "47 х 35 мм."
        );
    }

    #[test]
    fn missing_language_follows_system_interface_locale() {
        assert_eq!(effective_language(&json!({"ui_language":"pt-BR"})), "pt");
        assert_eq!(effective_language(&json!({"ui_language":"zh-Hant"})), "zh");
        assert_eq!(
            effective_language(&json!({"ui_language":"de","language":"fr"})),
            "fr"
        );
        let config = json!({});
        assert_eq!(
            effective_language(&config),
            crate::ui_text::interface_language(&config)
                .split('-')
                .next()
                .unwrap()
        );
    }
}
