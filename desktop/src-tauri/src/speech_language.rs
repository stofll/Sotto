//! Speech language selection for dictation and local formatter previews.

use serde_json::Value;

pub(crate) fn explicit_language(config: &Value) -> Option<&str> {
    config
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Keep local formatting in sync with the language shown in Settings.
pub fn effective_language(config: &Value) -> String {
    if let Some(lang) = explicit_language(config) {
        return lang.to_string();
    }
    let interface = crate::ui_text::interface_language(config);
    let preferred = interface
        .split_once('-')
        .map_or(interface, |(base, _)| base);
    if cloud_pipeline(config) {
        return preferred.to_string();
    }
    if let Some(model) = config.get("model").and_then(Value::as_str) {
        if let Some(languages) = crate::model::model_languages(model) {
            if !languages.contains(&preferred) {
                if let Some(first) = languages.first() {
                    return (*first).to_string();
                }
            }
        }
    }
    preferred.to_string()
}

pub(crate) fn cloud_pipeline(config: &Value) -> bool {
    config
        .pointer("/ai_processing/pipeline_mode")
        .and_then(Value::as_str)
        == Some("cloud")
}
