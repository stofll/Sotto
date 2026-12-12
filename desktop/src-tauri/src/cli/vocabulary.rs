use super::Result;
use crate::dictionaries;
use crate::formatter::{self, FormatterConfig, TextFormattingConfig, DICTIONARY_PRESETS};
use clap::ArgMatches;
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::HashSet;

const PAGE_SIZE: usize = 100;

// JavaScript trim also removes the byte-order mark and preserves NEL.
pub(super) fn editor_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}

// Keep built-in IDs stable and escape the prefix itself to make this reversible.
fn personal_id(id: &str) -> Cow<'_, str> {
    if id.starts_with("personal:") || DICTIONARY_PRESETS.iter().any(|p| p.id == id) {
        Cow::Owned(format!("personal:{id}"))
    } else {
        Cow::Borrowed(id)
    }
}

fn terms(settings: &TextFormattingConfig, id: &str) -> Result<(Vec<String>, bool)> {
    if let Some(set) = settings
        .dictionary_sets
        .iter()
        .find(|s| personal_id(&s.id) == id)
    {
        return Ok((set.words.clone(), false));
    }
    let preset = DICTIONARY_PRESETS
        .iter()
        .find(|s| s.id == id)
        .ok_or("set_not_found")?;
    Ok((preset.words.iter().map(|s| s.to_string()).collect(), true))
}

pub(super) fn list(settings: &TextFormattingConfig, args: &ArgMatches) -> Result<Value> {
    let offset = *args.get_one::<usize>("offset").unwrap();
    if let Some(id) = args.get_one::<String>("set") {
        let (words, _) = terms(settings, id)?;
        let search = args.get_one::<String>("search").map(|s| s.to_lowercase());
        let matches: Vec<_> = words
            .into_iter()
            .filter(|s| search.as_ref().is_none_or(|q| s.to_lowercase().contains(q)))
            .collect();
        let total = matches.len();
        let page: Vec<_> = matches.into_iter().skip(offset).take(PAGE_SIZE).collect();
        return Ok(json!({"version":1,"id":id,"words":page,"total":total}));
    }
    let presets = DICTIONARY_PRESETS.iter().map(|set| json!({
        "id":set.id,"builtin":true,"enabled":settings.enabled_presets.iter().any(|id| id==set.id),
        "name":null,"count":set.words.len()
    }));
    let personal = settings.dictionary_sets.iter().map(|set| json!({
        "id":personal_id(&set.id),"builtin":false,"enabled":set.enabled,"name":set.name,"count":set.words.len()
    }));
    let sets: Vec<_> = presets
        .chain(personal)
        .skip(offset)
        .take(PAGE_SIZE)
        .collect();
    Ok(
        json!({"version":1,"sets":sets,"total":DICTIONARY_PRESETS.len()+settings.dictionary_sets.len()}),
    )
}

// The editor also checks duplicate searches across rows, regardless of case
// and alternative order, and rejects no-op "contains" rules.
fn invalid_rules(rules: &[formatter::ReplacementRule]) -> usize {
    let mut invalid: HashSet<_> = formatter::validate_replacement_rules(rules)
        .into_iter()
        .map(|error| error.index)
        .collect();
    let mut seen = HashSet::new();
    for (index, rule) in rules.iter().enumerate() {
        let variants: Vec<_> = formatter::replacement_variants(rule)
            .into_iter()
            .map(editor_trim)
            .collect();
        let mut keys: Vec<_> = variants.iter().map(|s| s.to_lowercase()).collect();
        keys.sort_unstable();
        let repeated = if rule.case_sensitive {
            let mut exact = HashSet::new();
            variants.iter().any(|value| !exact.insert(*value))
        } else {
            keys.windows(2).any(|pair| pair[0] == pair[1])
        };
        if repeated
            || keys.iter().any(String::is_empty)
            || (rule.match_ != formatter::ReplacementMatchMode::Regex
                && variants.len() == 1
                && variants[0] == rule.replace)
        {
            invalid.insert(index);
        }
        if !seen.insert((rule.match_, keys)) {
            invalid.insert(index);
        }
    }
    invalid.len()
}

pub(super) fn check(settings: FormatterConfig, args: &ArgMatches) -> Result<Value> {
    if let Some(id) = args.get_one::<String>("set") {
        let text = args.get_one::<String>("text").unwrap();
        let (words, builtin) = terms(&settings.text_formatting, id)?;
        let matches = formatter::check_terms(text, words, builtin);
        return Ok(json!({"version":1,"matches":matches}));
    }
    let mut analysis = dictionaries::analyze_dictionary(settings.text_formatting);
    let invalid = invalid_rules(&settings.replacement_rules);
    let conflicts = analysis.conflicts.len();
    let unsupported = analysis.unsupported_words.len();
    analysis.conflicts.truncate(PAGE_SIZE);
    analysis.unsupported_words.truncate(PAGE_SIZE);
    Ok(json!({
        "version":1, "effective_count":analysis.effective_count,
        "conflict_count":conflicts, "conflicts":analysis.conflicts,
        "unsupported_count":unsupported, "unsupported_words":analysis.unsupported_words,
        "invalid_rule_count":invalid, "replacements_paused":settings.replacements_paused
    }))
}
