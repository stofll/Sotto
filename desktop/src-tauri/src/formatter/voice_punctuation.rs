//! Opt-in spoken punctuation commands for Russian dictation.
//!
//! Runs after `PunctuationFilter` so a spoken «точка» still inserts a period
//! and capitalizes the next sentence even when automatic punctuation and
//! automatic sentence capitalization (`aa`) are off.

use super::{is_line_break, FormatStep, SENTENCE_CLOSERS};
use regex::Regex;
use std::sync::LazyLock;

static SPOKEN_PERIOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?P<lead>[ \t]*[,;:]?[ \t]*)\bточка\b(?P<trail>[ \t]*[.,;:!?…]*)")
        .expect("valid spoken period pattern")
});

const NOUN_MODIFIERS_BEFORE: &[&str] = &[
    "болевая",
    "триггерная",
    "исходная",
    "отправная",
    "контрольная",
    "конечная",
    "начальная",
    "крайняя",
    "высшая",
    "низшая",
    "нижняя",
    "верхняя",
    "центральная",
    "опорная",
    "узловая",
    "критическая",
    "мертвая",
    "мёртвая",
    "слепая",
    "горячая",
    "слабая",
    "сильная",
    "жирная",
    "белая",
    "чёрная",
    "черная",
    "красная",
    "синяя",
    "зелёная",
    "зеленая",
    "одна",
    "эта",
    "та",
    "каждая",
    "любая",
    "данная",
    "нужная",
    "первая",
    "вторая",
    "третья",
    "новая",
    "старая",
    "другая",
    "следующая",
    "предыдущая",
    "входная",
    "выходная",
    "основная",
    "главная",
    "единственная",
];

const NOUN_COMPLEMENTS_AFTER: &[&str] = &[
    "зрения",
    "фиксации",
    "прикрепления",
    "входа",
    "выхода",
    "доступа",
    "отсчёта",
    "отсчета",
    "опоры",
    "роста",
    "кипения",
    "замерзания",
    "плавления",
    "росы",
    "пересечения",
    "касания",
    "соприкосновения",
    "сборки",
    "сбора",
    "продажи",
    "продаж",
    "выдачи",
    "назначения",
    "приложения",
    "невозврата",
    "бифуркации",
    "пульсации",
    "инъекции",
    "пункции",
    "биопсии",
];

fn bare_lower(token: &str) -> String {
    token
        .trim_matches(|c: char| !c.is_alphabetic())
        .to_lowercase()
}

fn is_noun_collocation(before: &str, after: &str) -> bool {
    let boundary = |c| is_line_break(c) || matches!(c, '.' | '!' | '?' | '…');
    let before = before.rsplit(boundary).next().unwrap_or_default();
    let after = after.split(boundary).next().unwrap_or_default();
    let prev = before.split_whitespace().next_back().map(bare_lower);
    if prev
        .as_deref()
        .is_some_and(|word| NOUN_MODIFIERS_BEFORE.contains(&word))
    {
        return true;
    }
    let next = after.split_whitespace().next().map(bare_lower);
    next.as_deref()
        .is_some_and(|word| NOUN_COMPLEMENTS_AFTER.contains(&word))
}

fn capitalize_leading_word(text: &str) -> String {
    let Some((offset, first)) = text.char_indices().find(|(_, ch)| ch.is_alphanumeric()) else {
        return text.to_owned();
    };
    if !first.is_lowercase() {
        return text.to_owned();
    }
    // Keep protected markers and intentionally mixed-case identifiers (e.g. iPhone).
    let rest = &text[offset + first.len_utf8()..];
    if text[..offset].ends_with('\u{e000}')
        || rest
            .chars()
            .take_while(|ch| ch.is_alphanumeric())
            .any(char::is_uppercase)
    {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..offset]);
    out.extend(first.to_uppercase());
    out.push_str(rest);
    out
}

fn is_literal(text: &str, matched: regex::Match<'_>) -> bool {
    let before = &text[..matched.start()];
    let after = &text[matched.end()..];
    // Keep «Точка ...» at the start of text/line and lexical collocations.
    let line_before = before.rsplit(is_line_break).next().unwrap_or("").trim_end();
    let attached_hyphen = line_before.ends_with('-') || after.starts_with('-');
    let quoted = line_before.ends_with(['«', '“', '‘', '"', '\'', '(', '[', '{'])
        && after.starts_with(SENTENCE_CLOSERS);
    let complement = if matched.as_str().trim_end().ends_with(['.', '!', '?', '…']) {
        ""
    } else {
        after
    };
    line_before.is_empty() || attached_hyphen || quoted || is_noun_collocation(before, complement)
}

pub(super) struct VoicePunctuation {
    pub enabled: bool,
    pub language: Option<String>,
}

impl VoicePunctuation {
    /// Apply spoken «точка» rules and report whether an explicit spoken «точка»
    /// produced the terminal period at the end of `text`.
    pub(super) fn apply_after_filter(
        &self,
        text: &str,
        filter: Option<&super::punctuation::PunctuationFilter>,
    ) -> (String, bool) {
        // The filter changes punctuation and spaces, never the order of whole words.
        // Classify before it removes quotation marks and sentence boundaries.
        let filtered = filter.map(|step| step.apply_unprotected(text));
        if !self.enabled() || text.is_empty() {
            return (filtered.unwrap_or_else(|| text.to_owned()), false);
        }
        let mut literals =
            filter.map(|_| SPOKEN_PERIOD.find_iter(text).map(|m| is_literal(text, m)));
        let text = filtered.as_deref().unwrap_or(text);
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        let mut capitalize_next = false;
        let mut last_was_voice_period = false;

        for matched in SPOKEN_PERIOD.find_iter(text) {
            let after = &text[matched.end()..];
            let chunk = &text[cursor..matched.start()];

            if literals
                .as_mut()
                .and_then(Iterator::next)
                .unwrap_or_else(|| is_literal(text, matched))
            {
                let literal = &text[cursor..matched.end()];
                if capitalize_next {
                    out.push_str(&capitalize_leading_word(literal));
                    capitalize_next = false;
                } else {
                    out.push_str(literal);
                }
                last_was_voice_period = false;
                cursor = matched.end();
                continue;
            }

            if capitalize_next && chunk.is_empty() && out.ends_with(". ") {
                // Consecutive commands share one period. A literal «точка зрения»
                // has already taken the branch above and keeps its leading space.
                out.pop();
            } else if capitalize_next {
                out.push_str(&capitalize_leading_word(chunk));
            } else {
                out.push_str(chunk);
            }
            // The spoken command overrides punctuation guessed on either side.
            out.truncate(out.trim_end_matches(['.', '!', '?', '…']).len());
            out.push('.');
            // Ensure a space after the period when more prose follows on the same line.
            let next_char = after.chars().next();
            if next_char.is_some_and(|c| !c.is_whitespace() && !SENTENCE_CLOSERS.contains(&c)) {
                out.push(' ');
            }
            capitalize_next = true;
            last_was_voice_period = true;
            cursor = matched.end();
        }

        let tail = &text[cursor..];
        if last_was_voice_period
            && tail.ends_with('.')
            && tail[..tail.len() - 1]
                .chars()
                .all(|c| SENTENCE_CLOSERS.contains(&c))
        {
            out.push_str(&tail[..tail.len() - 1]);
            return (out, true);
        }
        if !tail.trim().trim_end_matches(SENTENCE_CLOSERS).is_empty() {
            last_was_voice_period = false;
        }
        if capitalize_next {
            out.push_str(&capitalize_leading_word(tail));
        } else {
            out.push_str(tail);
        }
        (out, last_was_voice_period)
    }
}

impl FormatStep for VoicePunctuation {
    fn name(&self) -> &str {
        "Voice punctuation"
    }

    fn description(&self) -> &str {
        "Convert spoken Russian «точка» into a period and capitalized next sentence"
    }

    fn enabled(&self) -> bool {
        self.enabled && matches!(self.language.as_deref(), Some("ru" | "auto"))
    }

    fn set_enabled(&mut self, value: bool) {
        self.enabled = value;
    }

    fn apply_unprotected(&self, text: &str) -> String {
        self.apply_after_filter(text, None).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str) -> String {
        VoicePunctuation {
            enabled: true,
            language: Some("ru".into()),
        }
        .apply(text)
    }

    #[test]
    fn spoken_tochka_inserts_period_and_capitalizes_next_word() {
        assert_eq!(
            apply("очаг не выявлен точка следующий раздел"),
            "очаг не выявлен. Следующий раздел"
        );
        assert_eq!(
            apply("первое предложение точка второе предложение точка третье"),
            "первое предложение. Второе предложение. Третье"
        );
        assert_eq!(apply("очаг не выявлен точка"), "очаг не выявлен.");
        assert_eq!(
            apply("очаг не выявлен, точка. следующий раздел"),
            "очаг не выявлен. Следующий раздел"
        );
        assert_eq!(
            apply("первый абзац точка\nвторой абзац"),
            "первый абзац.\nВторой абзац"
        );
    }

    #[test]
    fn a_spoken_period_preserves_mixed_case_and_only_marks_the_final_break() {
        let step = VoicePunctuation {
            enabled: true,
            language: Some("ru".into()),
        };
        for (input, expected, terminal) in [
            (
                "готово точка iPhone работает",
                "готово. iPhone работает",
                false,
            ),
            (
                "готово точка iPhone работает точка",
                "готово. iPhone работает.",
                true,
            ),
            ("скажи «точка»", "скажи «точка»", false),
            ("«готово точка»", "«готово.»", true),
            ("готово точка\nдоступа нет", "готово.\nДоступа нет", false),
        ] {
            assert_eq!(
                step.apply_after_filter(input, None),
                (expected.to_owned(), terminal),
                "{input}"
            );
        }
    }

    #[test]
    fn preserves_lexical_collocations_and_line_starts() {
        for phrase in [
            "это моя точка зрения",
            "пальпируется болевая точка",
            "выбрана точка фиксации",
            "исходная точка отсчёта",
            "Точка доступа активна",
            "узел 5 мм точка-тире",
        ] {
            assert_eq!(apply(phrase), phrase, "{phrase}");
        }
    }

    #[test]
    fn respects_opt_in_and_language_gate() {
        let disabled = VoicePunctuation {
            enabled: false,
            language: Some("ru".into()),
        };
        assert_eq!(disabled.apply("фраза точка далее"), "фраза точка далее");
        let english = VoicePunctuation {
            enabled: true,
            language: Some("en".into()),
        };
        assert_eq!(english.apply("фраза точка далее"), "фраза точка далее");
    }
}
