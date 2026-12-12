//! Tauri command wrappers around the formatting pipeline.
//!
//! The frontend calls these via `invoke("preview_format", ...)` /
//! `invoke("preview_replacements", ...)` from the text settings page
//! (`TextPage.tsx`).
//!
//! Both commands accept a `patch` payload — a JSON Merge Patch fragment
//! that is merged into the saved config before running the formatter.
//! This lets the Settings UI show a live preview as the user tweaks
//! formatting options without saving first.

use std::io::{self, Write};
use std::path::Path;

use serde_json::{Map, Value};
use tauri::{AppHandle, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::config;

/// Resolve `Option<Value>` from a Tauri command to a concrete JSON Merge
/// Patch fragment. `None` (frontend omitted the field) → empty object
/// `{}`, which is a no-op merge against the saved config. Explicit
/// `Some(v)` is passed through unchanged.
fn resolve_patch(patch: Option<Value>) -> Value {
    match patch {
        Some(v) => v,
        None => Value::Object(Map::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `preview_format` and `preview_replacements` receive `patch:
    /// Option<Value>` from Tauri. When the frontend omits the field,
    /// Tauri sends `None`. The command must resolve it to an empty
    /// object `{}` so that `merge_json_patch(base, {})` returns `base`
    /// unchanged (instead of `merge_json_patch(base, null)` which
    /// returns `null`).
    #[test]
    fn none_patch_resolves_to_empty_object_for_merge() {
        let base = json!({ "theme": "dark", "hotkey": "ctrl+space" });
        let resolved = resolve_patch(None);
        assert_eq!(resolved, json!({}));
        // An empty-object patch must be a no-op merge:
        let merged = config::merge_json_patch(base.clone(), resolved);
        assert_eq!(merged, base);
    }

    #[test]
    fn some_patch_is_preserved_unchanged() {
        let resolved = resolve_patch(Some(json!({ "theme": "light" })));
        assert_eq!(resolved, json!({ "theme": "light" }));
    }

    #[test]
    fn export_writes_and_replaces_the_selected_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.json");
        let rules = r#"{"replacement_rules":[{"find":"flare","replace":"FLAIR"}]}"#;
        write_text_export(&path, rules).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), rules);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        }

        let updated = "{\"replacement_rules\":[]}";
        write_text_export(&path, updated).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), updated);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
    }

    #[test]
    fn failed_export_keeps_the_destination_and_removes_the_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.json");
        std::fs::create_dir(&path).unwrap();
        assert!(write_text_export(&path, "{}").is_err());
        assert!(path.is_dir());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

/// Load the current config, merge `patch` into it, and return the merged
/// root value. Used by both `preview_*` commands.
fn load_config_apply_patch(app: &AppHandle, patch: &Value) -> Result<Value, String> {
    let cfg = config::Config::load(app)?;
    let base = cfg.as_value().clone();
    Ok(config::merge_json_patch(base, patch.clone()))
}

/// Preview the full text-formatting pipeline with a temporary config
/// patch.
///
/// The frontend sends the current typing-buffer as `text` and a
/// partial config fragment as `patch`. This command merges the patch
/// into the saved config (without persisting), runs the formatter, and
/// returns `{ original, formatted }`.
#[tauri::command]
pub async fn preview_format(
    app: AppHandle,
    text: String,
    patch: Option<Value>,
) -> Result<crate::formatter::PreviewFormatResult, String> {
    let patch = resolve_patch(patch);
    let merged = load_config_apply_patch(&app, &patch)?;
    tauri::async_runtime::spawn_blocking(move || {
        let effective = config::with_effective_language(&merged);
        crate::formatter::preview_format(&text, &effective)
    })
    .await
    .map_err(|_| "Formatting worker failed".to_string())?
}

/// Preview just the replacement-rule pass with a temporary patch.
///
/// Same merge semantics as `preview_format`, but only runs
/// `apply_replacement_rules` instead of the full pipeline. The
/// result includes `applied_count` and `matched_rules` metadata
/// so the UI can highlight which rules fired.
#[tauri::command]
pub async fn preview_replacements(
    app: AppHandle,
    text: String,
    patch: Option<Value>,
) -> Result<crate::formatter::PreviewReplacementsResult, String> {
    let patch = resolve_patch(patch);
    let merged = load_config_apply_patch(&app, &patch)?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::formatter::preview_replacements(&text, &merged)
    })
    .await
    .map_err(|_| "Formatting worker failed".to_string())?
}

#[tauri::command]
pub async fn validate_replacement_rules(
    rules: Vec<crate::formatter::ReplacementRule>,
) -> Result<Vec<crate::formatter::ReplacementRuleValidationError>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::formatter::validate_replacement_rules(&rules)
    })
    .await
    .map_err(|_| crate::ui_text::t("Не удалось проверить правила замены."))
}

#[tauri::command]
pub async fn export_replacement_rules(
    window: WebviewWindow,
    content: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        export_json(&window, "replacement-rules.json", &content).map(|_| ())
    })
    .await
    .map_err(|error| {
        log::warn!("Replacement export worker failed: {error}");
        "Export worker failed".to_string()
    })?
}

#[tauri::command]
pub async fn export_dictionary_set(window: WebviewWindow, content: String) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let content = crate::dictionaries::dictionary_export_content(&content)?;
        export_json(&window, "dictionary.json", &content)
    })
    .await
    .map_err(|error| {
        log::warn!("Dictionary export worker failed: {error}");
        crate::ui_text::t("Не удалось сохранить файл словаря.")
    })?
}

fn export_json(window: &WebviewWindow, file_name: &str, content: &str) -> Result<bool, String> {
    let Some(path) = window
        .dialog()
        .file()
        .set_parent(window)
        .set_file_name(file_name)
        .add_filter("JSON", &["json"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = path.into_path().map_err(|_| {
        log::warn!("Text export requires a local path");
        "Non-local export destination".to_string()
    })?;
    write_text_export(&path, content).map_err(|error| {
        log::warn!("Text export write failed: {}", error.kind());
        error.kind().to_string()
    })?;
    Ok(true)
}

fn write_text_export(path: &Path, content: &str) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    let mut file = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o666))
        .tempfile_in(parent)?;
    #[cfg(not(unix))]
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    match std::fs::metadata(path) {
        Ok(metadata) => file
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(
                metadata.permissions().mode() & 0o777,
            ))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    file.write_all(content.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[tauri::command]
pub(crate) fn analyze_dictionary(
    formatting: crate::formatter::TextFormattingConfig,
) -> crate::dictionaries::DictionaryAnalysis {
    crate::dictionaries::analyze_dictionary(formatting)
}

/// Ready-made term sets for the dictionary.
///
/// We hand over the id and the words; the set's name is displayed by the
/// frontend because the name is translatable while the word list is not.
#[tauri::command]
pub(crate) fn dictionary_presets() -> Vec<(String, Vec<String>)> {
    crate::formatter::DICTIONARY_PRESETS
        .iter()
        .map(|set| {
            (
                set.id.to_string(),
                set.words.iter().map(|w| w.to_string()).collect(),
            )
        })
        .collect()
}

/// One built-in parasite word set, as the interface needs it.
#[derive(serde::Serialize)]
pub(crate) struct ParasiteSetInfo {
    id: String,
    language: String,
    words: Vec<String>,
    default_on: bool,
}

/// How each of `words` is matched, so the set editor can show what a term
/// reacts to: its reviewed spellings, and whether similar sounds count too.
#[tauri::command]
pub(crate) fn term_matching(
    words: Vec<String>,
    builtin: bool,
) -> Vec<crate::formatter::TermMatching> {
    words
        .iter()
        .map(|word| crate::formatter::term_matching(word, builtin))
        .collect()
}

/// What one set alone makes of `text`, for the check field in the set editor.
#[tauri::command]
pub(crate) fn check_dictionary_text(
    text: String,
    words: Vec<String>,
    builtin: bool,
) -> Vec<crate::formatter::DictionaryMatch> {
    crate::formatter::check_terms(&text, words, builtin)
}

#[tauri::command]
pub(crate) fn parasite_sets() -> Vec<ParasiteSetInfo> {
    crate::formatter::PARASITE_PRESETS
        .iter()
        .map(|preset| ParasiteSetInfo {
            id: preset.id.to_string(),
            language: preset.language.to_string(),
            words: preset.words.iter().map(|word| word.to_string()).collect(),
            default_on: preset.default_on,
        })
        .collect()
}
