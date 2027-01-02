//! Readable paragraphs without inventing punctuation or changing words.

pub(crate) const SENTENCE_CLOSERS: [char; 8] = ['»', '”', '’', '"', '\'', ')', ']', '}'];

fn is_initial(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(char::is_uppercase) && chars.next().is_none()
}

/// Some abbreviations need context because their spelling is also a word.
pub(crate) fn is_sentence_abbreviation(before_period: &str, after_period: &str) -> bool {
    let word = before_period
        .rsplit(|ch: char| !ch.is_alphabetic())
        .next()
        .unwrap_or_default();
    if word.is_empty() {
        return false;
    }
    let previous_words = || {
        before_period[..before_period.len() - word.len()]
            .split_whitespace()
            .rev()
            .map(|word| word.trim_start_matches(|ch: char| !ch.is_alphabetic()))
    };
    let next = after_period.trim_start();
    if is_initial(word) {
        let previous = previous_words().next().unwrap_or_default();
        let after_name = previous.starts_with(char::is_uppercase)
            && previous
                .strip_suffix('.')
                .map_or_else(|| previous.ends_with(char::is_alphabetic), is_initial);
        if after_name || (!matches!(word, "Я" | "I") && next.starts_with(char::is_uppercase)) {
            return true;
        }
    }

    match word.to_lowercase().as_str() {
        "доб" => next.starts_with(|ch: char| ch.is_ascii_digit()),
        "рис" => {
            let mut words = previous_words();
            next.starts_with(|ch: char| ch.is_ascii_digit())
                || match words.next().map(str::to_lowercase).as_deref() {
                    Some("см.") => true,
                    Some("на") => words
                        .next()
                        .is_some_and(|word| word.to_lowercase() == "подробнее"),
                    _ => false,
                }
        }
        "им" if next.starts_with(char::is_uppercase) => {
            let mut words = previous_words();
            let previous = words.next().unwrap_or_default();
            let previous = if previous.to_lowercase() == "отдыха"
                && words.next().is_some_and(|word| word.to_lowercase() == "и")
                && words
                    .next()
                    .is_some_and(|word| word.to_lowercase() == "культуры")
            {
                words.next().unwrap_or_default()
            } else {
                previous
            };
            let acronym = !previous.is_empty() && previous.chars().all(char::is_uppercase);
            let previous = previous.to_lowercase();
            acronym
                || [
                    "театр",
                    "музе",
                    "институт",
                    "университет",
                    "академи",
                    "школ",
                    "библиотек",
                    "парк",
                ]
                .iter()
                .any(|&prefix| previous.starts_with(prefix))
        }
        word => matches!(
            word,
            "г" | "ул"
                | "д"
                | "кв"
                | "стр"
                | "тов"
                | "проф"
                | "др"
                | "пр"
                | "руб"
                | "коп"
                | "тыс"
                | "млн"
                | "млрд"
                | "см"
                | "т"
                | "е"
                | "п"
                | "dr"
                | "mr"
                | "mrs"
                | "ms"
                | "prof"
                | "st"
                | "vs"
                | "etc"
                | "e"
                | "g"
        ),
    }
}

pub(super) fn split(text: &str, mut protected: Vec<std::ops::Range<usize>>) -> String {
    // Existing layout may be a list, code or a deliberate short paragraph.
    if text.contains(['\n', '\r']) || text.chars().take(250).count() < 250 {
        return text.to_owned();
    }
    protected.extend(crate::text_protection::cleanup_spans(text));
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut boundaries = Vec::new();
    let mut nesting = 0usize;
    let mut quoted = false;
    for (i, &(byte, ch)) in chars.iter().enumerate() {
        if protected.iter().any(|span| span.contains(&byte)) {
            continue;
        }
        match ch {
            '(' | '[' | '{' | '«' | '“' => nesting += 1,
            ')' | ']' | '}' | '»' | '”' => nesting = nesting.saturating_sub(1),
            '"' => quoted = !quoted,
            _ => {}
        }
        if nesting > 0 || quoted || !matches!(ch, '.' | '!' | '?') {
            continue;
        }
        let Some(&(next_byte, next)) = chars.get(i + 1) else {
            continue;
        };
        if !next.is_whitespace() {
            continue;
        }
        let tail = text[next_byte..].trim_start();
        if !tail.chars().next().is_some_and(char::is_uppercase) {
            continue;
        }
        if ch == '.' && is_sentence_abbreviation(&text[..byte], tail) {
            continue;
        }
        let next_word = text.len() - tail.len();
        if protected
            .iter()
            .any(|span| span.start < next_word && next_byte < span.end)
        {
            continue;
        }
        boundaries.push((next_byte, next_word));
    }
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    let mut sentences = 0;
    for (end, next) in boundaries {
        sentences += 1;
        let length = text[start..end].chars().count();
        if sentences >= 2
            && (length >= 250 || (sentences >= 4 && length >= 180))
            && text[next..].chars().take(60).count() == 60
        {
            out.push_str(&text[start..end]);
            out.push_str("\n\n");
            start = next;
            sentences = 0;
        }
    }
    out.push_str(&text[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraph_break_cannot_consume_template_indentation() {
        let prefix = format!(
            "Первое {}. Второе {}.",
            "слово ".repeat(24).trim(),
            "слово ".repeat(24).trim()
        );
        let template = format!("  Блок {}.", "слово ".repeat(14).trim());
        let text = format!("{prefix} {template}");
        let start = prefix.len() + 1;
        assert!(split(&text, vec![]).contains("\n\n"));
        assert_eq!(
            split(&text, std::iter::once(start..text.len()).collect()),
            text
        );
    }

    #[test]
    fn prose_spaces_touching_templates_are_valid_paragraph_boundaries() {
        let first = format!("Первое {}.", "слово ".repeat(24).trim());
        let second = format!("Второе {}.", "слово ".repeat(24).trim());
        let tail = format!("Далее {}.", "слово ".repeat(14).trim());
        let text = format!("{first} {second} {tail}");
        let boundary = first.len() + 1 + second.len();
        let protected = vec![first.len() + 1..boundary - 1, boundary + 1..text.len()];
        assert_eq!(
            split(&text, protected),
            format!("{first} {second}\n\n{tail}")
        );
    }

    #[test]
    fn initials_require_a_name_and_do_not_swallow_pronoun_sentence_breaks() {
        for (before, after, abbreviated) in [
            ("докладчик Иванов А", " завершил доклад", true),
            ("выступил «Иванов А", " сегодня", true),
            ("это я и Я", " Потом я ушёл", false),
            ("I think I", " We agree", false),
            ("вариант Б", " теперь выбран", false),
            ("вариант А", " Петров", true),
        ] {
            assert_eq!(
                is_sentence_abbreviation(before, after),
                abbreviated,
                "{before}."
            );
        }
    }

    #[test]
    fn short_notes_remain_intact_even_with_four_complete_sentences() {
        let text = format!(
            "{}Хорошо {}.",
            "Проверили настройки и сохранили полный отчёт. ".repeat(4),
            "слово ".repeat(9).trim_end()
        );
        assert!(text.chars().count() < 250);
        assert_eq!(split(&text, Vec::new()), text);
    }

    #[test]
    fn medium_text_requires_two_sentences_and_a_readable_tail() {
        let first = format!("Первое {}.", "слово ".repeat(22).trim_end());
        let second = format!("Второе {}.", "слово ".repeat(22).trim_end());
        for tail_length in [59, 60] {
            let tail = format!("Т{}.", "а".repeat(tail_length - 2));
            let text = format!("{first} {second} {tail}");
            let expected = if tail_length == 60 {
                format!("{first} {second}\n\n{tail}")
            } else {
                text.clone()
            };
            assert_eq!(split(&text, vec![]), expected);
            assert_eq!(split(&expected, vec![]), expected);
        }
        let text = format!(
            "Первое {}. Второе {}.",
            "слово ".repeat(50).trim_end(),
            "слово ".repeat(20).trim_end()
        );
        assert_eq!(split(&text, vec![]), text);
    }

    #[test]
    fn groups_sentences_without_changing_words_or_punctuation() {
        let sentence = "Это достаточно подробное предложение о настройке приложения и его поведении во время записи голоса.";
        let text = std::iter::repeat_n(sentence, 9)
            .collect::<Vec<_>>()
            .join(" ");
        let output = split(&text, vec![]);
        assert!(output.contains("\n\n"));
        assert_eq!(
            output.split_whitespace().collect::<Vec<_>>(),
            text.split_whitespace().collect::<Vec<_>>()
        );
        assert_eq!(split(&output, vec![]), output);
        assert!(output.split("\n\n").all(|p| p.matches('.').count() >= 2));
    }

    #[test]
    fn preserves_existing_layout_and_unpunctuated_speech() {
        for text in [
            "Короткая фраза.".to_owned(),
            "слово ".repeat(150),
            "Один абзац.\n\nДругой абзац. ".repeat(20),
        ] {
            assert_eq!(split(&text, vec![]), text);
        }
    }

    #[test]
    fn does_not_invent_boundaries_inside_technical_text_or_abbreviations() {
        for fragment in [
            "г. Москва ",
            "А. Пушкин ",
            "Dr. Smith ",
            "`first. Second` ",
            "https://example.org/Test ",
            "«Первое. Второе» ",
            "(Первое. Второе) ",
            "3.14 ",
        ] {
            let text = fragment.repeat(70);
            assert_eq!(split(&text, vec![]), text, "{fragment}");
        }
    }
}
