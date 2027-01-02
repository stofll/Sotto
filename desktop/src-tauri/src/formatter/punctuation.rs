//! Opt-in removal of recognizer punctuation without damaging numeric notation.

use super::{is_line_break, is_sentence_abbreviation, pauses::PauseNormalizer, FormatStep};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{ops::Range, sync::LazyLock};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PunctuationMode {
    NoSentenceBreaks,
    None,
    #[default]
    #[serde(other)]
    Automatic,
}

static NUMERIC_NOTATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:[+−-][ \t]*)?[0-9]+(?:[.,:][0-9]+)*(?:[ \t]*[–—−-][ \t]*[+−-]?[0-9]+(?:[.,:][0-9]+)*)?")
        .expect("valid numeric punctuation pattern")
});

static MAC_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:[0-9a-f]{2}:){5}[0-9a-f]{2}\b").expect("valid MAC address")
});

pub(super) struct PunctuationFilter {
    pub enabled: bool,
    pub mode: PunctuationMode,
    pub lowercase_after_breaks: bool,
}

pub(super) fn should_lowercase_after_break(text: &str, offset: usize) -> bool {
    let tail = &text[offset..];
    let mut chars = tail.chars();
    let Some(first) = chars.next().filter(|c| c.is_uppercase()) else {
        return false;
    };
    let word_len = tail
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '-' | '\'' | '’')))
        .map_or(tail.len(), |(i, _)| i);
    let word = tail[..word_len].trim_end_matches(['\'', '’']);
    let rest = &word[first.len_utf8()..];
    // Preserve abbreviations, mixed-case identifiers, initials, and English "I".
    if word == "I"
        // Both abbreviation dots and adjacent digits may already be masked.
        || tail[word_len..].starts_with('\u{e000}')
        || (rest.is_empty() && tail[word_len..].starts_with('.'))
        || rest.chars().any(|c| c.is_uppercase() || c.is_numeric())
    {
        return false;
    }
    // Lowercase only Cyrillic words confirmed as ordinary dictionary entries so
    // proper names («Москва», «Анна», «Иванов») and Latin brands stay capitalized.
    crate::spelling::is_lowercase_russian_word(word)
}

impl FormatStep for PunctuationFilter {
    fn name(&self) -> &str {
        "Punctuation policy"
    }

    fn description(&self) -> &str {
        "Remove automatic prose punctuation, preserving numeric and technical notation"
    }

    fn permits_empty_output(&self) -> bool {
        true
    }

    fn protected_spans(&self, text: &str) -> Vec<Range<usize>> {
        // This also separates pause ellipses from dotted technical names.
        let mut spans = PauseNormalizer { enabled: true }.protected_spans(text);
        // Decide from original context: masking a number must not turn
        // «рис. 2» into a sentence boundary by hiding its numeric argument.
        spans.extend(text.char_indices().filter_map(|(offset, ch)| {
            (ch == '.' && is_sentence_abbreviation(&text[..offset], &text[offset + 1..]))
                .then_some(offset..offset + 1)
        }));
        spans.extend(NUMERIC_NOTATION.find_iter(text).map(|m| m.range()));
        spans.extend(MAC_ADDRESS.find_iter(text).map(|m| m.range()));
        spans
    }

    fn apply_unprotected(&self, text: &str) -> String {
        if !self.enabled || self.mode == PunctuationMode::Automatic {
            return text.to_owned();
        }
        let mut result = String::with_capacity(text.len());
        let mut after_removed_break = false;
        for (offset, ch) in text.char_indices() {
            let before = &text[..offset];
            let after = &text[offset + ch.len_utf8()..];
            let remove = match ch {
                '.' => !is_sentence_abbreviation(before, after),
                '!' | '?' | '…' => true,
                // Brackets can carry arithmetic grouping even outside code.
                ',' | ':' | ';' | '«' | '»' | '“' | '”' | '„' | '‹' | '›' | '"' => {
                    self.mode == PunctuationMode::None
                }
                '\'' | '‘' | '’' => {
                    self.mode == PunctuationMode::None
                        && !(before.ends_with(char::is_alphanumeric)
                            && after.starts_with(char::is_alphanumeric))
                }
                '-' | '–' | '—' => {
                    self.mode == PunctuationMode::None
                        && !(before.ends_with(char::is_alphanumeric)
                            && after.starts_with(char::is_alphanumeric))
                }
                _ => false,
            };
            if remove {
                if matches!(ch, '.' | '!' | '?' | '…') {
                    after_removed_break = true;
                }
                result.push(' ');
            } else if is_line_break(ch) {
                after_removed_break = false;
                result.push(ch);
            } else if after_removed_break && ch.is_alphanumeric() {
                if self.lowercase_after_breaks && should_lowercase_after_break(text, offset) {
                    result.extend(ch.to_lowercase());
                } else {
                    result.push(ch);
                }
                after_removed_break = false;
            } else {
                if after_removed_break
                    && !ch.is_whitespace()
                    && !super::SENTENCE_CLOSERS.contains(&ch)
                    && !matches!(ch, '(' | '[' | '{' | '«' | '“' | '‘')
                {
                    after_removed_break = false;
                }
                result.push(ch);
            }
        }
        compact_spacing(&result)
    }

    fn enabled(&self) -> bool {
        self.enabled && self.mode != PunctuationMode::Automatic
    }

    fn set_enabled(&mut self, value: bool) {
        self.enabled = value;
    }
}

/// Only horizontal whitespace introduced around punctuation is collapsed;
/// existing paragraph breaks and protected-token contents remain intact.
fn compact_spacing(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut pending_space = false;
    let mut double_quoted = false;
    let mut single_quoted = false;
    let mut low_quote = false;
    let mut after_opening = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            ch if is_line_break(ch) => {
                pending_space = false;
                after_opening = false;
                result.push(ch);
            }
            ch if ch.is_whitespace() => pending_space = true,
            _ => {
                let apostrophe = ch == '\''
                    && !pending_space
                    && result.ends_with(char::is_alphanumeric)
                    && chars.peek().is_some_and(|c| c.is_alphanumeric());
                let closing = matches!(
                    ch,
                    '»' | '”' | '’' | '›' | ')' | ']' | '}' | ',' | ':' | ';'
                ) || (ch == '“' && low_quote)
                    || (ch == '"' && double_quoted)
                    || (ch == '\'' && single_quoted && !apostrophe);
                if pending_space
                    && !result.is_empty()
                    && !result.ends_with(is_line_break)
                    && !after_opening
                    && !closing
                {
                    result.push(' ');
                }
                after_opening = matches!(ch, '(' | '[' | '{' | '«' | '„' | '‹' | '‘')
                    || (ch == '“' && !low_quote)
                    || (ch == '"' && !double_quoted)
                    || (ch == '\'' && !single_quoted && !apostrophe);
                if matches!(ch, '„' | '“') {
                    low_quote = ch == '„';
                } else if ch == '"' {
                    double_quoted = !double_quoted;
                } else if ch == '\'' && !apostrophe {
                    single_quoted = !single_quoted;
                }
                result.push(ch);
                pending_space = false;
            }
        }
    }
    result.trim().to_owned()
}

/// The selected punctuation policy also applies to accepted LLM responses.
/// This small snapshot follows delayed responses without copying dictionaries.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OutputPunctuation {
    mode: PunctuationMode,
    lowercase_start: bool,
}

impl OutputPunctuation {
    pub(crate) fn from_config(config: &super::TextFormattingConfig) -> Self {
        Self {
            mode: if config.enabled {
                config.punctuation_mode
            } else {
                PunctuationMode::Automatic
            },
            lowercase_start: !config.capitalize_sentences,
        }
    }

    pub(crate) fn apply(self, text: &str) -> String {
        if self.mode == PunctuationMode::Automatic {
            return text.to_owned();
        }
        let filtered = PunctuationFilter {
            enabled: true,
            mode: self.mode,
            lowercase_after_breaks: self.lowercase_start,
        }
        .apply(text);
        if self.lowercase_start {
            super::ChatStartLowercaser {
                enabled: true,
                removing_breaks: true,
            }
            .apply(&filtered)
        } else {
            filtered
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(text: &str, mode: PunctuationMode) -> String {
        PunctuationFilter {
            enabled: true,
            mode,
            lowercase_after_breaks: false,
        }
        .apply(text)
    }

    #[test]
    fn sentence_mode_keeps_clause_punctuation_and_existing_line_breaks() {
        assert_eq!(
            filter(
                "Размеры: 8,8 мм. Затем, возможно... Проверим?\nГотово!",
                PunctuationMode::NoSentenceBreaks
            ),
            "Размеры: 8,8 мм Затем, возможно Проверим\nГотово"
        );
        assert_eq!(
            filter("можно...добавить", PunctuationMode::NoSentenceBreaks),
            "можно добавить"
        );
        assert_eq!(filter("...?!", PunctuationMode::NoSentenceBreaks), "");
        assert_eq!(
            filter(
                "«Готово.» (Проверено!) Затем, да.",
                PunctuationMode::NoSentenceBreaks
            ),
            "«Готово» (Проверено) Затем, да"
        );
        assert_eq!(
            filter(
                "Он. \"Готово.\" Затем. 'Проверено!'",
                PunctuationMode::NoSentenceBreaks
            ),
            "Он \"Готово\" Затем 'Проверено'"
        );
    }

    #[test]
    fn full_removal_preserves_numbers_ranges_hyphens_and_apostrophes() {
        for (input, expected) in [
            (
                "Размеры: 8,8 х 3.5 мм; время 10:30!",
                "Размеры 8,8 х 3.5 мм время 10:30",
            ),
            (
                "От -0,5 до +2.0, диапазон 5 – 8 и 1...3.",
                "От -0,5 до +2.0 диапазон 5 – 8 и 1...3",
            ),
            (
                "«Кое-что» — это (проверка), don't, O’Neill.",
                "Кое-что это (проверка) don't O’Neill",
            ),
            (
                "Значение - 0,5, выражение (1 + 2) * 3 и x - 5.",
                "Значение - 0,5 выражение (1 + 2) * 3 и x - 5",
            ),
            ("Первый; второй:\n\nтретий!", "Первый второй\n\nтретий"),
        ] {
            let actual = filter(input, PunctuationMode::None);
            assert_eq!(actual, expected, "{input}");
            assert_eq!(filter(&actual, PunctuationMode::None), actual);
        }
    }

    #[test]
    fn apostrophes_and_dashes_need_a_word_on_both_sides() {
        assert_eq!(
            filter(
                "‘слово’ 'don't' O’Neill и кто-то —да нет—",
                PunctuationMode::None
            ),
            "слово don't O’Neill и кто-то да нет"
        );
        assert_eq!(
            filter(
                "Он сказал ' don't! ' и « да! »",
                PunctuationMode::NoSentenceBreaks
            ),
            "Он сказал 'don't' и «да»"
        );
    }

    #[test]
    fn removed_breaks_lowercase_prose_but_keep_names_and_identifiers() {
        let filter = PunctuationFilter {
            enabled: true,
            mode: PunctuationMode::NoSentenceBreaks,
            lowercase_after_breaks: true,
        };
        for (input, expected) in [
            ("Готово! (Затем проверим)", "Готово (затем проверим)"),
            ("Готово? «Затем проверим»", "Готово «затем проверим»"),
            ("Готово! #Затем", "Готово #Затем"),
            ("Готово! Анна и Лев", "Готово Анна и Лев"),
            ("Готово! ТЕСТ. Затем...", "Готово ТЕСТ затем"),
            ("Готово! Тест2", "Готово Тест2"),
        ] {
            assert_eq!(filter.apply(input), expected, "{input}");
        }
    }

    #[test]
    fn technical_content_and_abbreviations_are_preserved() {
        for mode in [PunctuationMode::NoSentenceBreaks, PunctuationMode::None] {
            let input = "См. рис. 2: https://example.test/a?q=8,8, a.b@example.test; `x = 8.8;` и Cargo.toml.";
            let result = filter(input, mode);
            assert!(result.contains("См. рис. 2"), "{result}");
            assert!(result.contains("https://example.test/a?q=8,8"), "{result}");
            assert!(result.contains("a.b@example.test"), "{result}");
            assert!(result.contains("`x = 8.8;`"), "{result}");
            assert!(result.ends_with("Cargo.toml"), "{result}");
            assert_eq!(
                filter("рис. 2, рис. 2.5.", mode),
                if mode == PunctuationMode::None {
                    "рис. 2 рис. 2.5"
                } else {
                    "рис. 2, рис. 2.5"
                }
            );
            assert_eq!(
                filter("А. С. Пушкин, т. е. автор.", mode),
                if mode == PunctuationMode::None {
                    "А. С. Пушкин т. е. автор"
                } else {
                    "А. С. Пушкин, т. е. автор"
                }
            );
        }
    }

    #[test]
    fn disabled_and_unknown_modes_keep_existing_behavior() {
        let input = "Готово. Да, проверено!";
        assert_eq!(filter(input, PunctuationMode::Automatic), input);
        assert_eq!(
            PunctuationFilter {
                enabled: false,
                mode: PunctuationMode::None,
                lowercase_after_breaks: false,
            }
            .apply(input),
            input
        );
        assert_eq!(
            serde_json::from_str::<PunctuationMode>("\"future_mode\"").unwrap(),
            PunctuationMode::Automatic
        );
    }

    #[test]
    fn accepted_ai_output_uses_the_same_policy_without_rerunning_replacements() {
        let config = super::super::TextFormattingConfig {
            punctuation_mode: PunctuationMode::None,
            capitalize_sentences: false,
            ..Default::default()
        };
        assert_eq!(
            OutputPunctuation::from_config(&config).apply("Размеры: 8,8 мм. Готово!"),
            "размеры 8,8 мм готово"
        );
        assert_eq!(
            OutputPunctuation::from_config(&config).apply(
                "Очаг в левой доле. Следующей проблемой является отек. Москва и МРТ и FLAIR."
            ),
            "очаг в левой доле следующей проблемой является отек Москва и МРТ и FLAIR"
        );
        assert_eq!(
            OutputPunctuation::from_config(&config)
                .apply("Готово. А. С. Пушкин. С4. В12. О2. Том2."),
            "готово А. С. Пушкин С4 В12 О2 Том2"
        );
        let disabled = super::super::TextFormattingConfig {
            enabled: false,
            ..config
        };
        assert_eq!(
            OutputPunctuation::from_config(&disabled).apply("Готово."),
            "Готово."
        );
    }
}
