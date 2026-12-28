//! Speech language selection for dictation and local formatter previews.

use serde_json::Value;

pub(crate) fn explicit_language(config: &Value) -> Option<&str> {
    config
        .get("language")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// TinyASR variants belong to the local decoder. Keep the saved choice intact
/// so returning from cloud recognition restores the original dialect.
pub(crate) fn cloud_language(language: &str) -> &str {
    match language {
        "apc" | "afb" => "ar",
        "kmr" | "ckb" => "ku",
        _ => language.split_once('-').map_or(language, |(base, _)| base),
    }
}

/// Keep formatting in sync with the language shown in Settings.
pub fn effective_language(config: &Value) -> String {
    let cloud = cloud_pipeline(config);
    if let Some(lang) = explicit_language(config) {
        return if cloud { cloud_language(lang) } else { lang }.to_string();
    }
    let interface = crate::ui_text::interface_language(config);
    let preferred = interface
        .split_once('-')
        .map_or(interface, |(base, _)| base);
    let Some(model) = config
        .get("model")
        .and_then(Value::as_str)
        .filter(|_| !cloud)
    else {
        return preferred.to_string();
    };
    let languages = crate::model::model_languages(model).unwrap_or_default();
    if languages.is_empty() || languages.contains(&preferred) {
        return preferred.to_string();
    }
    if languages.len() > 1
        && crate::model::model_engine(model) == Ok(crate::model::ModelEngine::TinyAsr)
    {
        return "auto".to_string();
    }
    languages[0].to_string()
}

pub(crate) fn cloud_pipeline(config: &Value) -> bool {
    config
        .pointer("/ai_processing/pipeline_mode")
        .and_then(Value::as_str)
        == Some("cloud")
}
