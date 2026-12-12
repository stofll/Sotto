//! Opt-in spoken punctuation commands for Russian dictation.
//!
//! Runs after `PunctuationFilter` so a spoken «точка» still inserts a period
//! and capitalizes the next sentence even when automatic punctuation and
//! automatic sentence capitalization (`aa`) are off.

use super::{is_line_break, FormatStep};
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

pub(super) struct VoicePunctuation {
    pub enabled: bool,
    pub language: Option<String>,
}

impl VoicePunctuation {
    /// Apply spoken «точка» rules and report whether an explicit spoken «точка»
    /// produced the terminal period at the end of `text`.
    pub(super) fn apply_unprotected_with_meta(&self, text: &str) -> (String, bool) {
        if !self.enabled() || text.is_empty() {
            return (text.to_owned(), false);
        }
        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        let mut capitalize_next = false;
        let mut last_was_voice_period = false;

        for caps in SPOKEN_PERIOD.captures_iter(text) {
            let matched = caps.get(0).unwrap();
            let before = &text[..matched.start()];
            let after = &text[matched.end()..];
            let chunk = &text[cursor..matched.start()];

            // Keep «Точка ...» at the start of text/line and lexical collocations.
            let line_before = before.rsplit(is_line_break).next().unwrap_or("").trim_end();
            let attached_hyphen = line_before.ends_with('-') || after.starts_with('-');
            if line_before.is_empty() || attached_hyphen || is_noun_collocation(before, after) {
                if capitalize_next {
                    out.push_str(&capitalize_leading_word(chunk));
                    capitalize_next = false;
                } else {
                    out.push_str(chunk);
                }
                out.push_str(matched.as_str());
                last_was_voice_period = false;
                cursor = matched.end();
                continue;
            }

            if capitalize_next {
                out.push_str(&capitalize_leading_word(chunk));
            } else {
                out.push_str(chunk);
            }
            if !out.ends_with(['.', '!', '?', '…']) {
                out.push('.');
            }
            // Ensure a space after the period when more prose follows on the same line.
            let next_char = after.chars().next();
            if next_char.is_some_and(|c| !c.is_whitespace() && !is_line_break(c)) {
                out.push(' ');
            }
            capitalize_next = true;
            last_was_voice_period = true;
            cursor = matched.end();
        }

        let tail = &text[cursor..];
        if !tail.trim().is_empty() {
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
        self.apply_unprotected_with_meta(text).0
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
