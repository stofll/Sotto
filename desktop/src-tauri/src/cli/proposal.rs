use super::{history, vocabulary::editor_trim, Profile, Result};
use crate::dictionaries::{self, DictionarySet};
use crate::formatter::{self, Formatter, FormatterConfig, ReplacementMatchMode, ReplacementRule};
use clap::ArgMatches;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(super) const MAX_SAMPLES: usize = 10;
const MAX_CHARS: usize = 16_000;

fn add_word(settings: &mut FormatterConfig, value: &str) -> Result<Value> {
    // JS treats a BOM as whitespace even inside a term, unlike Rust.
    if value.contains('\u{feff}') {
        return Err("invalid_word");
    }
    let word = value.trim();
    let draft = json!({"version":1,"name":"Sotto","description":"","words":[word]});
    dictionaries::dictionary_export_content(&draft.to_string()).map_err(|_| "invalid_word")?;
    let key = word.to_lowercase();
    let fmt = &mut settings.text_formatting;
    // Migration consumes a legacy-only list. A mixed profile would lose the
    // remaining custom_words when the editor saves its dictionary patch.
    if fmt.custom_words.iter().any(|s| !s.trim().is_empty()) {
        return Err("mixed_vocabulary");
    }
    // Personal terms also enable fuzzy correction for a built-in spelling.
    let mut duplicate = false;
    for spelling in fmt
        .dictionary_sets
        .iter()
        .flat_map(|s| &s.words)
        .flat_map(|word| [word.trim(), editor_trim(word)])
    {
        if spelling.to_lowercase() == key {
            if spelling != word {
                return Err("conflict");
            }
            duplicate = true;
        }
    }
    if duplicate {
        return Err("duplicate");
    }

    let before = json!({"text_formatting":fmt});
    let mut id = String::from("sottoctl-draft");
    while fmt.dictionary_sets.iter().any(|set| set.id == id) {
        id.push('-');
    }
    fmt.dictionary_sets.push(DictionarySet {
        id,
        name: "Sotto".into(),
        description: String::new(),
        enabled: true,
        words: vec![word.to_owned()],
    });
    let after = json!({"text_formatting":fmt});
    dictionaries::validate_change(&before, &after).map_err(|_| "dictionary_limit")?;
    dictionaries::validate(&after).map_err(|_| "conflict")?;
    Ok(draft)
}

fn add_rule(settings: &mut FormatterConfig, find: &str, replace: &str) -> Result<Value> {
    let find = find.trim();
    if find.contains('\u{feff}')
        || replace
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .is_empty()
        || [find, replace].iter().any(|s| s.contains(['\n', '\r']))
    {
        return Err("invalid_rule");
    }
    let item = json!({"find":find,"replace":replace,"match":"word","split_variants":false});
    let rule = ReplacementRule::from_value(&item, settings.replacement_rules.len())
        .ok_or("invalid_rule")?;
    if !formatter::validate_replacement_rules(std::slice::from_ref(&rule)).is_empty() {
        return Err("invalid_rule");
    }
    // The editor compares lowercase keys. The formatter additionally equates
    // Unicode case variants such as the two lowercase forms of Greek sigma.
    let key = find.to_lowercase();
    let matcher = formatter::replacement_regex(&rule).map_err(|_| "invalid_rule")?;
    let mut duplicate = false;
    for existing in &settings.replacement_rules {
        let variants = formatter::replacement_variants(existing);
        if variants.iter().any(|s| {
            let trigger = editor_trim(s);
            trigger.to_lowercase() == key
                || matcher.find(trigger).is_some_and(|m| m.as_str() == trigger)
        }) {
            if existing.match_ != ReplacementMatchMode::Word
                || variants.len() != 1
                || existing.replace != replace
                || existing.case_sensitive
                || existing.preserve_case
                || !existing.enabled
                || existing.is_template()
            {
                return Err("conflict");
            }
            duplicate = true;
        }
    }
    if duplicate {
        return Err("duplicate");
    }
    settings.replacement_rules.push(rule);
    Ok(json!({"replacement_rules":[item]}))
}

fn samples(profile: &Profile, args: &ArgMatches) -> Result<Vec<(Option<i64>, String)>> {
    let inputs = if let Some(ids) = args.get_many::<i64>("id") {
        history::originals(profile, &ids.copied().collect::<Vec<_>>())?
    } else {
        let text = args.get_many::<String>("text").ok_or("usage")?;
        text.map(|s| (None, s.clone())).collect()
    };
    if inputs
        .iter()
        .any(|(_, s)| s.trim().is_empty() || s.chars().count() > MAX_CHARS)
    {
        return Err("invalid_sample");
    }
    Ok(inputs)
}

fn write_draft(path: &Path, draft: &Value) -> Result<()> {
    if path
        .extension()
        .is_none_or(|s| !s.eq_ignore_ascii_case("json"))
        || path
            .file_name()
            .is_none_or(|s| s.eq_ignore_ascii_case("config.json"))
    {
        return Err("output_unavailable");
    }
    let directory = path
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|_| "output_unavailable")?;
    writeln!(file, "{draft:#}").map_err(|_| "output_unavailable")?;
    file.as_file()
        .sync_all()
        .map_err(|_| "output_unavailable")?;
    file.persist_noclobber(path)
        .map_err(|_| "output_unavailable")?;
    Ok(())
}

pub(super) fn apply(
    profile: &Profile,
    settings: FormatterConfig,
    name: &str,
    args: &ArgMatches,
) -> Result<Value> {
    let mut proposed = settings.clone();
    let draft = if let Some(word) = args.get_one::<String>("word") {
        add_word(&mut proposed, word)?
    } else {
        add_rule(
            &mut proposed,
            args.get_one::<String>("find").unwrap(),
            args.get_one::<String>("replace").unwrap(),
        )?
    };
    if name == "draft" {
        write_draft(args.get_one::<PathBuf>("out").unwrap(), &draft)?;
        return Ok(json!({"version":1, "created":true,"import":draft}));
    }
    let inputs = samples(profile, args)?;
    let baseline = Formatter::from_config(&settings);
    let candidate = Formatter::from_config(&proposed);
    let mut rows = Vec::new();
    for (id, raw) in inputs {
        let before = baseline.process(&raw);
        let after = candidate.process(&raw);
        if before.chars().count() > MAX_CHARS || after.chars().count() > MAX_CHARS {
            return Err("preview_too_long");
        }
        rows.push(json!({"id":id,"before":before,"after":after,"changed":before!=after}));
    }
    let language = settings.language.filter(|tag| history::safe_language(tag));
    Ok(
        json!({"version":1,"language":language,"replacements_paused":settings.replacements_paused,"rows":rows}),
    )
}
