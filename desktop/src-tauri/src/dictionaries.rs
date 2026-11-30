//! Dictionary membership, spelling choices and legacy configuration migration.

use crate::formatter::{TextFormattingConfig, DICTIONARY_PRESETS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictionarySet {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub enabled: bool,
    pub words: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct SpellingConflict {
    pub key: String,
    pub variants: Vec<String>,
    pub selected: Option<String>,
}

#[derive(Serialize)]
pub struct DictionaryAnalysis {
    pub effective_count: usize,
    pub conflicts: Vec<SpellingConflict>,
    pub unsupported_words: Vec<String>,
}

const MAX_ACTIVE_USER_TERMS: usize = 5_000;
const MAX_TERM_CHARS: usize = 128;
const MAX_TERM_WORDS: usize = 8;
const MAX_DICTIONARY_JSON_BYTES: usize = 16 * 1024 * 1024;

/// Portable content only: local IDs, enabled state and spelling choices stay
/// with the installation that imports the file.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DictionaryFile {
    version: u8,
    name: String,
    description: String,
    words: Vec<String>,
}

pub(crate) fn dictionary_export_content(content: &str) -> Result<String, String> {
    if content.len() > MAX_DICTIONARY_JSON_BYTES {
        return Err(crate::ui_text::t(
            "JSON-файл словаря должен быть не больше 16 МиБ.",
        ));
    }
    let dictionary: DictionaryFile = serde_json::from_str(content).map_err(|_| {
        crate::ui_text::t(
            "Некорректный JSON словаря. Ожидаются version, name, description и words.",
        )
    })?;
    if dictionary.version != 1 {
        return Err(crate::ui_text::t(
            "Эта версия файла словаря не поддерживается.",
        ));
    }
    if dictionary.name.trim().is_empty() {
        return Err(crate::ui_text::t("У словаря должно быть название."));
    }
    for word in &dictionary.words {
        if word.trim().is_empty() || word.contains(['\r', '\n']) {
            return Err(crate::ui_text::t(
                "Каждый термин словаря должен быть непустой строкой без переносов.",
            ));
        }
        if word.chars().count() > MAX_TERM_CHARS || word.split_whitespace().count() > MAX_TERM_WORDS
        {
            return Err(crate::ui_text::t(
                "Термин словаря должен содержать не более 128 символов и 8 слов.",
            ));
        }
    }
    // A stored, disabled set can exceed the active-term budget. Export never
    // truncates its terms or changes their spelling/order.
    let output = serde_json::to_string_pretty(&dictionary)
        .map_err(|_| crate::ui_text::t("Не удалось подготовить файл словаря."))?;
    if output.len() > MAX_DICTIONARY_JSON_BYTES {
        // The validated IPC payload already fits the JSON import limit.
        return Ok(content.to_owned());
    }
    Ok(output)
}

fn user_terms(config: &TextFormattingConfig) -> impl Iterator<Item = &str> {
    config
        .custom_words
        .iter()
        .chain(config.dictionary_sets.iter().flat_map(|set| &set.words))
        .map(String::as_str)
}

fn oversized_terms(config: &TextFormattingConfig) -> HashSet<String> {
    user_terms(config)
        .map(str::trim)
        .filter(|term| {
            term.chars().count() > MAX_TERM_CHARS
                || term.split_whitespace().count() > MAX_TERM_WORDS
        })
        .map(str::to_owned)
        .collect()
}

fn active_user_term_count(config: &TextFormattingConfig) -> usize {
    config
        .custom_words
        .iter()
        .chain(
            config
                .dictionary_sets
                .iter()
                .filter(|set| set.enabled)
                .flat_map(|set| &set.words),
        )
        .map(|term| term.trim().to_lowercase())
        .filter(|term| !term.is_empty())
        .collect::<HashSet<_>>()
        .len()
}

/// Apply new limits at save time without invalidating old, already-loaded
/// dictionaries. A legacy over-limit dictionary can still be reduced or saved
/// alongside unrelated settings; an edit cannot introduce a new violation.
pub fn validate_change(previous: &Value, candidate: &Value) -> Result<(), String> {
    if ["custom_words", "dictionary_sets"].iter().all(|key| {
        previous
            .get("text_formatting")
            .and_then(|formatting| formatting.get(key))
            == candidate
                .get("text_formatting")
                .and_then(|formatting| formatting.get(key))
    }) {
        return Ok(());
    }
    let parse = |value: &Value| -> Result<TextFormattingConfig, String> {
        match value.get("text_formatting") {
            Some(formatting) => serde_json::from_value(formatting.clone())
                .map_err(|_| "Invalid dictionary configuration".to_string()),
            None => Ok(TextFormattingConfig::default()),
        }
    };
    let previous = parse(previous)?;
    let candidate = parse(candidate)?;
    if oversized_terms(&candidate)
        .difference(&oversized_terms(&previous))
        .next()
        .is_some()
    {
        return Err(crate::ui_text::t(
            "Термин словаря должен содержать не более 128 символов и 8 слов.",
        ));
    }
    let count = active_user_term_count(&candidate);
    if count > MAX_ACTIVE_USER_TERMS && count > active_user_term_count(&previous) {
        return Err(crate::ui_text::t(
            "В активных пользовательских словарях допускается не более 5000 разных терминов.",
        ));
    }
    Ok(())
}

fn variants(config: &TextFormattingConfig) -> BTreeMap<String, BTreeSet<String>> {
    let mut terms: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for word in config.custom_words.iter().chain(
        config
            .dictionary_sets
            .iter()
            .filter(|set| set.enabled)
            .flat_map(|set| &set.words),
    ) {
        let word = word.trim();
        if !word.is_empty() {
            terms
                .entry(word.to_lowercase())
                .or_default()
                .insert(word.to_owned());
        }
    }
    terms
}

pub fn conflicts(config: &TextFormattingConfig) -> Vec<SpellingConflict> {
    variants(config)
        .into_iter()
        .filter(|(_, words)| words.len() > 1)
        .map(|(key, words)| {
            let selected = config
                .dictionary_spellings
                .iter()
                .find(|word| words.contains(*word))
                .cloned();
            SpellingConflict {
                key,
                variants: words.into_iter().collect(),
                selected,
            }
        })
        .collect()
}

pub fn effective_words(config: &TextFormattingConfig) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let choices: BTreeMap<_, _> = conflicts(config)
        .into_iter()
        .map(|conflict| {
            // Hand-edited invalid configurations remain deterministic. Normal saves
            // require an explicit choice before a conflicting set can be enabled.
            let selected = conflict.selected.unwrap_or_else(|| {
                config
                    .custom_words
                    .iter()
                    .map(|word| word.trim())
                    .find(|word| word.to_lowercase() == conflict.key)
                    .map(str::to_owned)
                    .unwrap_or_else(|| conflict.variants[0].clone())
            });
            (conflict.key, selected)
        })
        .collect();
    let mut push = |word: &str| {
        let word = word.trim();
        let key = word.to_lowercase();
        if !word.is_empty() && seen.insert(key.clone()) {
            out.push(
                choices
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| word.to_owned()),
            );
        }
    };
    for word in &config.custom_words {
        push(word);
    }
    for set in config.dictionary_sets.iter().filter(|set| set.enabled) {
        for word in &set.words {
            push(word);
        }
    }
    for id in &config.enabled_presets {
        if let Some(set) = DICTIONARY_PRESETS.iter().find(|set| set.id == id) {
            for word in set.words {
                push(word);
            }
        }
    }
    out
}

/// Lower-cased terms of enabled built-in sets that no personal term repeats.
pub fn builtin_only_words(config: &TextFormattingConfig) -> HashSet<String> {
    let personal: HashSet<String> = config
        .custom_words
        .iter()
        .chain(
            config
                .dictionary_sets
                .iter()
                .filter(|set| set.enabled)
                .flat_map(|set| &set.words),
        )
        .map(|word| word.trim().to_lowercase())
        .collect();
    DICTIONARY_PRESETS
        .iter()
        .filter(|set| config.enabled_presets.iter().any(|id| id == set.id))
        .flat_map(|set| set.words.iter())
        .map(|word| word.to_lowercase())
        .filter(|word| !personal.contains(word))
        .collect()
}

#[tauri::command]
pub fn analyze_dictionary(formatting: TextFormattingConfig) -> DictionaryAnalysis {
    let unsupported_words = formatting
        .dictionary_sets
        .iter()
        .flat_map(|set| &set.words)
        .chain(formatting.custom_words.iter())
        .map(|word| word.trim())
        .filter(|word| !word.is_empty() && !crate::formatter::custom_word_supported(word))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    DictionaryAnalysis {
        effective_count: effective_words(&formatting).len(),
        conflicts: conflicts(&formatting),
        unsupported_words,
    }
}

/// Read migration only: persistence happens with the next successful save.
pub fn migrate(config: &mut Value) {
    let Some(formatting) = config
        .get_mut("text_formatting")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if formatting.contains_key("dictionary_sets") {
        return;
    }
    let Some(words) = formatting
        .get("custom_words")
        .and_then(Value::as_array)
        .cloned()
    else {
        return;
    };
    let has_words = words
        .iter()
        .any(|word| word.as_str().is_some_and(|word| !word.trim().is_empty()));
    let sets = if has_words {
        vec![
            json!({ "id": "legacy-personal", "name": "", "description": "", "enabled": true, "words": words }),
        ]
    } else {
        Vec::new()
    };
    // Preserve the old first-spelling-wins behavior, including case variants.
    let mut seen = HashSet::new();
    let spellings: Vec<_> = words
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|word| !word.is_empty() && seen.insert(word.to_lowercase()))
        .collect();
    formatting.insert("dictionary_sets".into(), json!(sets));
    formatting.insert("dictionary_spellings".into(), json!(spellings));
    formatting.insert("custom_words".into(), json!([]));
}

pub fn validate(config: &Value) -> Result<(), String> {
    let Some(formatting) = config.get("text_formatting") else {
        return Ok(());
    };
    if formatting.get("dictionary_sets").is_none() {
        return Ok(());
    }
    let formatting: TextFormattingConfig = serde_json::from_value(formatting.clone())
        .map_err(|_| "Invalid dictionary configuration".to_string())?;
    let mut ids = HashSet::new();
    for set in &formatting.dictionary_sets {
        if set.id.trim().is_empty()
            || !ids.insert(&set.id)
            || (set.name.trim().is_empty() && set.id != "legacy-personal")
        {
            return Err("Dictionary sets require unique IDs and non-empty names".into());
        }
    }
    if conflicts(&formatting)
        .iter()
        .any(|conflict| conflict.selected.is_none())
    {
        return Err("Choose a spelling for conflicting dictionary terms".into());
    }
    Ok(())
}

/// Ready-made term sets for the dictionary.
///
/// We hand over the id and the words; the set's name is displayed by the
/// frontend because the name is translatable while the word list is not.
#[tauri::command]
pub(crate) fn dictionary_presets() -> Vec<(String, Vec<String>)> {
    DICTIONARY_PRESETS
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
#[derive(Serialize)]
pub(crate) struct ParasiteSetInfo {
    id: String,
    language: String,
    words: Vec<String>,
    default_on: bool,
}

/// The built-in parasite word sets.
///
/// Handed to the frontend so that settings can show the words and let them be
/// switched off. Before this existed the list was invisible: a person could see
/// that something had been taken out of their dictation but had no way to find
/// out what, or to stop it.
///
/// Which sets are ON is not reported here — that lives in the config, which the
/// frontend already holds. This is the catalogue, and `default_on` is what a
/// config that has never been touched resolves to.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatter::{Formatter, FormatterConfig};

    fn set(id: &str, words: &[&str], enabled: bool) -> DictionarySet {
        DictionarySet {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            enabled,
            words: words.iter().map(|word| (*word).into()).collect(),
        }
    }

    #[test]
    fn new_dictionary_limits_accept_boundaries_and_reject_excess() {
        let prior = json!({});
        let words: Vec<String> = (0..MAX_ACTIVE_USER_TERMS)
            .map(|index| format!("Term{index}"))
            .collect();
        let candidate = |words: Vec<String>| json!({"text_formatting": {"custom_words": words, "dictionary_sets": []}});
        assert!(validate_change(&prior, &candidate(words.clone())).is_ok());
        let mut too_many = words;
        too_many.push("OneMoreTerm".into());
        assert!(validate_change(&prior, &candidate(too_many)).is_err());
        assert!(validate_change(&prior, &candidate(vec!["x".repeat(MAX_TERM_CHARS)])).is_ok());
        assert!(validate_change(&prior, &candidate(vec!["x".repeat(MAX_TERM_CHARS + 1)])).is_err());
        assert!(validate_change(&prior, &candidate(vec!["word ".repeat(MAX_TERM_WORDS)])).is_ok());
        assert!(
            validate_change(&prior, &candidate(vec!["word ".repeat(MAX_TERM_WORDS + 1)])).is_err()
        );
    }

    #[test]
    fn five_thousand_active_terms_are_counted_across_sets_without_duplicates() {
        let words: Vec<String> = (0..5_000).map(|index| format!("Term{index}")).collect();
        let mut candidate = json!({"text_formatting": {
            "custom_words": ["term0"],
            "dictionary_spellings": ["term0"],
            "dictionary_sets": [
                {"id": "first", "name": "First", "enabled": true, "words": &words[..2_500]},
                {"id": "second", "name": "Second", "enabled": true, "words": &words[2_500..]},
                {"id": "stored", "name": "Stored", "enabled": false, "words": ["ExtraTerm"]}
            ]
        }});
        assert!(validate(&candidate).is_ok());
        assert!(validate_change(&json!({}), &candidate).is_ok());
        let formatting: TextFormattingConfig =
            serde_json::from_value(candidate["text_formatting"].clone()).unwrap();
        assert_eq!(active_user_term_count(&formatting), 5_000);
        candidate["text_formatting"]["dictionary_sets"][2]["enabled"] = json!(true);
        assert!(validate_change(&json!({}), &candidate).is_err());
        candidate["text_formatting"]["dictionary_sets"][0]["enabled"] = json!(false);
        assert!(validate_change(&json!({}), &candidate).is_ok());
    }

    #[test]
    fn inactive_sets_can_store_more_than_the_active_budget() {
        let words: Vec<String> = (0..5_001).map(|index| format!("Term{index}")).collect();
        let mut candidate = json!({"text_formatting": {"dictionary_sets": [
            {"id": "stored", "name": "Stored", "enabled": false, "words": words}
        ]}});
        assert!(validate(&candidate).is_ok());
        assert!(validate_change(&json!({}), &candidate).is_ok());
        let saved = candidate.clone();
        candidate["text_formatting"]["dictionary_sets"][0]["enabled"] = json!(true);
        assert!(validate_change(&saved, &candidate).is_err());
    }

    #[test]
    fn dictionary_export_preserves_portable_content_without_an_active_term_cap() {
        let words: Vec<String> = (0..MAX_ACTIVE_USER_TERMS + 1)
            .map(|index| format!("Термин{index}"))
            .collect();
        let file = json!({"version": 1, "name": "Медицинские термины", "description": "Локальный набор", "words": words});
        let output = dictionary_export_content(&file.to_string()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), file);
        let boundary = json!({"version": 1, "name": "Boundary", "description": "", "words": ["я".repeat(128), "one two three four five six seven eight"]});
        assert!(dictionary_export_content(&boundary.to_string()).is_ok());
    }

    #[test]
    fn dictionary_export_rejects_invalid_or_oversized_files_before_writing() {
        let valid = json!({"version": 1, "name": "Terms", "description": "", "words": ["Термин"]});
        for invalid in [
            json!([]),
            json!({"version": 2, "name": "Terms", "description": "", "words": []}),
            json!({"version": 1, "name": "Terms", "words": []}),
            json!({"version": 1, "name": " ", "description": "", "words": []}),
            json!({"version": 1, "name": "Terms", "description": "", "words": [42]}),
            json!({"version": 1, "name": "Terms", "description": "", "words": [], "enabled": true}),
        ] {
            assert!(
                dictionary_export_content(&invalid.to_string()).is_err(),
                "{invalid}"
            );
        }
        for word in [
            " ".to_string(),
            "one\ntwo".into(),
            "one\rtwo".into(),
            "я".repeat(129),
            "word ".repeat(9),
        ] {
            let mut invalid = valid.clone();
            invalid["words"] = json!([word]);
            assert!(dictionary_export_content(&invalid.to_string()).is_err());
        }
        let mut oversized = valid;
        oversized["description"] = json!("x".repeat(MAX_DICTIONARY_JSON_BYTES));
        assert!(dictionary_export_content(&oversized.to_string()).is_err());
    }

    #[test]
    fn dictionary_export_accepts_a_near_limit_txt_set_as_json() {
        let words: Vec<_> = (0..5000)
            .map(|index| format!("{}{}{index:04}", "😀".repeat(100), "\\".repeat(14)))
            .collect();
        let content = json!({"version": 1, "name": "Terms", "description": "", "words": words});
        assert!(content.to_string().len() > 2 * 1024 * 1024);
        let exported = dictionary_export_content(&content.to_string()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&exported).unwrap(), content);
    }

    #[test]
    fn old_oversized_dictionary_can_be_saved_and_reduced_but_not_grown() {
        let words: Vec<String> = (0..MAX_ACTIVE_USER_TERMS + 2)
            .map(|index| format!("Term{index}"))
            .collect();
        let prior = json!({"text_formatting": {"custom_words": words, "dictionary_sets": [
            {"id": "old", "name": "Old", "enabled": false, "words": ["x".repeat(MAX_TERM_CHARS + 1)]}
        ]}});
        assert!(validate_change(&prior, &prior).is_ok());
        let mut reduced = prior.clone();
        reduced["text_formatting"]["custom_words"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(validate_change(&prior, &reduced).is_ok());
        let mut grown = prior.clone();
        grown["text_formatting"]["custom_words"]
            .as_array_mut()
            .unwrap()
            .push(json!("AnotherTerm"));
        assert!(validate_change(&prior, &grown).is_err());
        let mut new_long_term = prior.clone();
        new_long_term["text_formatting"]["dictionary_sets"][0]["words"] = json!([
            "x".repeat(MAX_TERM_CHARS + 1),
            "y".repeat(MAX_TERM_CHARS + 1)
        ]);
        assert!(validate_change(&prior, &new_long_term).is_err());
    }

    #[test]
    fn migration_preserves_words_order_spelling_and_preset_selection() {
        let mut config = json!({"text_formatting": {"custom_words": ["cargo", "Cargo", "  Claude Code  "], "enabled_presets": ["development"], "remove_parasites": false}});
        migrate(&mut config);
        let once = config.clone();
        migrate(&mut config);
        assert_eq!(config, once);
        assert_eq!(
            config["text_formatting"]["dictionary_sets"][0]["words"],
            json!(["cargo", "Cargo", "  Claude Code  "])
        );
        let formatting: TextFormattingConfig =
            serde_json::from_value(config["text_formatting"].clone()).unwrap();
        assert!(!formatting.remove_parasites);
        assert_eq!(formatting.enabled_presets, ["development"]);
        assert!(validate(&config).is_ok());
        let words = effective_words(&formatting);
        assert_eq!(&words[..2], ["cargo", "Claude Code"]);
        assert!(!words.contains(&"Cargo".into()));
    }

    #[test]
    fn empty_legacy_dictionary_does_not_create_a_set() {
        let mut config = json!({"text_formatting": {"custom_words": []}});
        migrate(&mut config);
        assert_eq!(config["text_formatting"]["dictionary_sets"], json!([]));
        let mut fresh = json!({});
        migrate(&mut fresh);
        assert_eq!(fresh, json!({}));
    }

    #[test]
    fn membership_and_deduplication_follow_enabled_sets() {
        let mut config = TextFormattingConfig {
            dictionary_sets: vec![
                set("a", &["Claude Code", "Rust", ""], true),
                set("b", &["Rust", "Tauri"], true),
            ],
            ..Default::default()
        };
        assert_eq!(effective_words(&config), ["Claude Code", "Rust", "Tauri"]);
        config.dictionary_sets[0].enabled = false;
        assert_eq!(effective_words(&config), ["Rust", "Tauri"]);
        config.dictionary_sets.remove(0);
        assert_eq!(effective_words(&config), ["Rust", "Tauri"]);
        config.dictionary_sets[0].enabled = false;
        assert!(effective_words(&config).is_empty());
    }

    #[test]
    fn explicit_spelling_wins_independently_of_set_order() {
        let mut config = TextFormattingConfig {
            dictionary_sets: vec![
                set("a", &["TypeScript"], true),
                set("b", &["typescript"], true),
            ],
            ..Default::default()
        };
        assert!(conflicts(&config)[0].selected.is_none());
        assert!(validate(&json!({"text_formatting": config})).is_err());
        config.dictionary_spellings = vec!["typescript".into()];
        assert_eq!(effective_words(&config), ["typescript"]);
        config.dictionary_sets.reverse();
        assert_eq!(effective_words(&config), ["typescript"]);
        assert!(validate(&json!({"text_formatting": config})).is_ok());
        config.dictionary_sets[0].enabled = false;
        assert_eq!(effective_words(&config), ["TypeScript"]);
    }

    #[test]
    fn similar_words_are_not_spelling_conflicts_and_short_words_stay_available() {
        let config = TextFormattingConfig {
            dictionary_sets: vec![set("a", &["Node", "Vite", "Claude Code", "Клод Код"], true)],
            ..Default::default()
        };
        let analysis = analyze_dictionary(config);
        assert!(analysis.conflicts.is_empty());
        assert_eq!(analysis.effective_count, 4);
        assert_eq!(analysis.unsupported_words, ["Node", "Vite"]);
    }

    #[test]
    fn set_switch_controls_observable_text_correction() {
        let mut config = FormatterConfig::default();
        config.text_formatting.dictionary_sets = vec![set("a", &["Tauri"], true)];
        let on = Formatter::from_config(&config).process("собрано в таури");
        assert!(on.contains("Tauri"), "{on}");
        config.text_formatting.dictionary_sets[0].enabled = false;
        let off = Formatter::from_config(&config).process("собрано в таури");
        assert!(off.contains("таури"), "{off}");
        config.text_formatting.dictionary_sets[0].enabled = true;
        // The Cleanup switch does not govern dictionaries.
        config.text_formatting.enabled = false;
        assert_eq!(
            Formatter::from_config(&config).process("собрано в таури"),
            "собрано в Tauri"
        );
        assert_eq!(effective_words(&config.text_formatting), ["Tauri"]);
    }

    #[test]
    fn thematic_presets_are_opt_in_and_share_terms_without_duplicates() {
        let mut config = FormatterConfig::default();
        assert!(!config
            .text_formatting
            .enabled_presets
            .contains(&"ai_voice".into()));
        assert!(!config
            .text_formatting
            .enabled_presets
            .contains(&"work_apps".into()));
        config.text_formatting.enabled_presets =
            vec!["development".into(), "ai_voice".into(), "work_apps".into()];
        let words = effective_words(&config.text_formatting);
        assert_eq!(words.iter().filter(|word| *word == "Whisper").count(), 1);
        assert_eq!(
            words.iter().filter(|word| *word == "Claude Code").count(),
            1
        );
        assert!(words.contains(&"Meta".into()));
        assert!(words.contains(&"Notion".into()));
        assert!(analyze_dictionary(config.text_formatting.clone())
            .unsupported_words
            .is_empty());
        // Built-in catalog terms use reviewed aliases only: «мета», «кодекс»
        // and «клоуд код» are not among them.
        assert_eq!(
            Formatter::from_config(&config).process("Сравни мета и ноушен"),
            "Сравни мета и Notion."
        );
        assert_eq!(
            Formatter::from_config(&config).process("Запусти кодекс и клоуд код"),
            "Запусти кодекс и клоуд код."
        );
        config.text_formatting.enabled_presets = vec!["development".into()];
        assert_eq!(
            Formatter::from_config(&config).process("Сравни мета и ноушен"),
            "Сравни мета и ноушен."
        );
        config.text_formatting.dictionary_sets = vec![set("copy", &["Notion"], true)];
        assert_eq!(
            Formatter::from_config(&config).process("Сравни мета и ноушен"),
            "Сравни мета и Notion."
        );
    }

    #[test]
    fn personal_terms_keep_fuzzy_matching_when_the_catalog_knows_them() {
        let mut config = FormatterConfig::default();
        config.text_formatting.enabled_presets = vec!["development".into(), "ai_voice".into()];
        config.text_formatting.dictionary_sets =
            vec![set("mine", &["Codex", "Claude Code", "Notion"], true)];
        assert_eq!(
            Formatter::from_config(&config).process("Запусти кодекс и клоуд код в нотион"),
            "Запусти Codex и Claude Code в Notion."
        );
        config.text_formatting.dictionary_sets[0].enabled = false;
        assert_eq!(
            Formatter::from_config(&config).process("Запусти кодекс и клоуд код в нотион"),
            "Запусти кодекс и клоуд код в нотион."
        );
    }

    #[test]
    fn catalog_terms_without_aliases_follow_the_ordinary_length_limit() {
        let config = TextFormattingConfig {
            dictionary_sets: vec![set("mine", &["Zoom", "UI", "Codex"], true)],
            ..FormatterConfig::default().text_formatting
        };
        assert_eq!(analyze_dictionary(config).unsupported_words, ["Zoom"]);
    }

    #[test]
    fn custom_set_spelling_overrides_builtin_without_mutating_it() {
        let config = TextFormattingConfig {
            dictionary_sets: vec![set("a", &["cargo"], true)],
            enabled_presets: vec!["development".into()],
            ..Default::default()
        };
        assert!(effective_words(&config).contains(&"cargo".into()));
        assert!(!effective_words(&config).contains(&"Cargo".into()));
        assert!(DICTIONARY_PRESETS[0].words.contains(&"Cargo"));
    }
}
