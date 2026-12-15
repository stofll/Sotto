//! Conservative offline Russian spelling. Ambiguous words are left as dictated.

use std::collections::{HashMap, HashSet};

use spellbook::Dictionary;
use std::sync::LazyLock;

use crate::formatter::{is_sentence_abbreviation, FormatStep, SENTENCE_CLOSERS};

static RUSSIAN: LazyLock<Dictionary> = LazyLock::new(|| {
    Dictionary::new(
        include_str!("../resources/spelling/ru_RU.aff"),
        include_str!("../resources/spelling/ru_RU.dic"),
    )
    .expect("bundled Russian dictionary must parse")
});

const ALPHABET: &str = "абвгдеёжзийклмнопрстуфхцчшщъыьэюя";
const MAX_WORD_CHARS: usize = 24;
const MAX_UNKNOWN_WORDS: usize = 128;

pub(crate) fn prepare() {
    LazyLock::force(&RUSSIAN);
}

fn russian_letter(c: char) -> bool {
    matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё')
}

pub(crate) fn known_russian_word(word: &str) -> bool {
    !word.is_empty() && word.chars().all(russian_letter) && RUSSIAN.check(&word.to_lowercase())
}

/// True when the lowercased Russian word (including hyphenated adverbs like
/// «во-первых») is an ordinary dictionary entry, excluding capitalized proper
/// nouns such as «Москва» or «Анна».
pub(crate) fn is_lowercase_russian_word(word: &str) -> bool {
    // Preserve ambiguous names whose only dictionary entry is a common noun.
    if matches!(
        word,
        "Вера" | "Надежда" | "Любовь" | "Роза" | "Лев" | "Орёл" | "Орел"
    ) {
        return false;
    }
    !word.is_empty()
        && word.chars().all(|c| russian_letter(c) || c == '-')
        && !word.starts_with('-')
        && !word.ends_with('-')
        && RUSSIAN.check(&word.to_lowercase())
}

fn reviewed_correction(word: &str, before: &str, after: &str) -> Option<&'static str> {
    match word {
        "ширене" => Some("ширине"),
        "атамарным" => Some("атомарным"),
        "жаля" => {
            // «Жаля» can also be the participle of «жалить». Do not rewrite
            // it without a regret cue, and never cache this contextual choice.
            let previous = before
                .split_whitespace()
                .next_back()
                .unwrap_or("")
                .to_lowercase();
            let next = after
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| !c.is_alphabetic())
                .to_lowercase();
            let regret = matches!(
                previous.as_str(),
                "мне" | "нам" | "тебе" | "вам" | "ему" | "ей" | "им"
            ) || next == "что"
                || (next == "только"
                    && matches!(
                        previous.trim_end_matches(','),
                        "клёво" | "клево" | "хорошо" | "отлично" | "здорово" | "красиво"
                    ))
                || (before.trim().is_empty() && after.trim().is_empty());
            regret.then_some("жаль")
        }
        _ => None,
    }
}

fn unique_correction(word: &str) -> Option<String> {
    // Reviewed phrases only: two dictionary words do not prove a valid split.
    match word {
        "вобщем" => return Some("в общем".into()),
        "какбудто" => return Some("как будто".into()),
        _ => {}
    }
    let chars: Vec<char> = word.chars().collect();
    // Short function words need a narrower rule than the full edit neighbourhood.
    if chars.len() == 4 && chars[2] == chars[3] {
        let base: String = chars[..3].iter().collect();
        return matches!(base.as_str(), "так" | "как" | "что" | "это" | "тут" | "там")
            .then_some(base);
    }
    let mut found: Option<String> = None;
    // Do not trust suggestion ranking: enumerate the complete one-edit
    // neighbourhood and require agreement.
    let mut accept = |candidate: String| -> bool {
        if candidate != word && RUSSIAN.check(&candidate) && found.as_ref() != Some(&candidate) {
            if found.is_some() {
                return false;
            }
            found = Some(candidate);
        }
        true
    };
    for i in 0..chars.len() {
        let candidate = chars[..i].iter().chain(&chars[i + 1..]).collect();
        if !accept(candidate) {
            return None;
        }
        for letter in ALPHABET.chars() {
            let mut candidate = chars.clone();
            candidate[i] = letter;
            if !accept(candidate.into_iter().collect()) {
                return None;
            }
        }
        if i + 1 < chars.len() {
            let mut candidate = chars.clone();
            candidate.swap(i, i + 1);
            if !accept(candidate.into_iter().collect()) {
                return None;
            }
        }
    }
    for i in 0..=chars.len() {
        for letter in ALPHABET.chars().chain(std::iter::once('-')) {
            if letter == '-' {
                let left: String = chars[..i].iter().collect();
                let right: String = chars[i..].iter().collect();
                // Hunspell accepts arbitrary hyphenated compounds, including
                // invented «по-закрывать». Only productive Russian particles
                // justify inserting a hyphen without sentence context.
                if !(matches!(right.as_str(), "то" | "либо" | "нибудь") && indefinite_base(&left)
                    || left == "кое" && indefinite_base(&right))
                {
                    continue;
                }
            }
            let candidate = chars[..i]
                .iter()
                .copied()
                .chain(std::iter::once(letter))
                .chain(chars[i..].iter().copied())
                .collect();
            if !accept(candidate) {
                return None;
            }
        }
    }
    // Even a unique dictionary neighbour can replace unknown jargon with an
    // unrelated word («мержить» → «мерить»). Only mechanical edits are automatic.
    found.filter(|candidate| mechanical_edit(&chars, candidate))
}

fn indefinite_base(word: &str) -> bool {
    // A noun plus «-то» can be accepted as a compound by Hunspell. Limit
    // automatic joins to indefinite pronouns/adverbs, not names like «сотто».
    matches!(
        word,
        "кто"
            | "кого"
            | "кому"
            | "кем"
            | "ком"
            | "что"
            | "чего"
            | "чему"
            | "чем"
            | "чём"
            | "какой"
            | "какая"
            | "какое"
            | "какие"
            | "какого"
            | "какую"
            | "какому"
            | "каким"
            | "какими"
            | "каких"
            | "каком"
            | "чей"
            | "чья"
            | "чьё"
            | "чье"
            | "чьи"
            | "чьего"
            | "чьей"
            | "чьему"
            | "чью"
            | "чьим"
            | "чьими"
            | "чьих"
            | "чьём"
            | "чьем"
            | "который"
            | "которая"
            | "которое"
            | "которые"
            | "которого"
            | "которой"
            | "которую"
            | "которому"
            | "которым"
            | "которыми"
            | "которых"
            | "котором"
            | "сколько"
            | "скольких"
            | "скольким"
            | "сколькими"
            | "как"
            | "где"
            | "куда"
            | "откуда"
            | "когда"
            | "почему"
            | "зачем"
            | "отчего"
    )
}

fn mechanical_edit(chars: &[char], candidate: &str) -> bool {
    if candidate.contains('-') {
        return true;
    }
    for i in 0..chars.len() {
        if (i > 0 && chars[i - 1] == chars[i]) || (i + 1 == chars.len() && chars[i] == 'э') {
            let without: String = chars[..i].iter().chain(&chars[i + 1..]).collect();
            if without == candidate {
                return true;
            }
        }
        if chars.len() >= 7 && i + 1 < chars.len() {
            let mut swapped = chars.to_vec();
            swapped.swap(i, i + 1);
            if swapped.into_iter().collect::<String>() == candidate {
                return true;
            }
        }
    }
    false
}

fn ends_sentence(before: &str, after: &str) -> bool {
    let before = before.trim_end_matches(SENTENCE_CLOSERS);
    if before.ends_with(['!', '?']) {
        return true;
    }
    before.strip_suffix('.').is_some_and(|prefix| {
        let prefix = prefix.trim_end_matches(SENTENCE_CLOSERS);
        // A protected span ends in a marker, not a word or number.
        prefix.ends_with(char::is_alphanumeric) && !is_sentence_abbreviation(prefix, after)
    })
}

pub(crate) struct RussianSpellingCorrector {
    enabled: bool,
    protected: HashSet<String>,
}

impl RussianSpellingCorrector {
    pub(crate) fn new(enabled: bool, language: Option<&str>, terms: &[String]) -> Self {
        Self {
            enabled: enabled && language == Some("ru"),
            protected: terms
                .iter()
                .flat_map(|term| term.split_whitespace())
                .map(str::to_lowercase)
                .collect(),
        }
    }
}

impl FormatStep for RussianSpellingCorrector {
    fn name(&self) -> &str {
        "Russian spelling"
    }

    fn description(&self) -> &str {
        "однозначные опечатки в русских словах без LLM"
    }

    fn enabled(&self) -> bool {
        self.enabled
    }

    fn set_enabled(&mut self, value: bool) {
        self.enabled = value;
    }

    fn apply_unprotected(&self, text: &str) -> String {
        if !self.enabled {
            return text.to_string();
        }
        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        let mut out = String::with_capacity(text.len());
        let mut sentence_start = true;
        let mut offset = 0;
        for part in text.split_inclusive(char::is_whitespace) {
            let before = &text[..offset];
            offset += part.len();
            let token = part.trim_end_matches(char::is_whitespace);
            let word = token.trim_matches(|c| ".,!?;:()[]{}«»\"'…".contains(c));
            let mut letters = word.chars();
            let capitalized =
                letters.next().is_some_and(char::is_uppercase) && letters.all(char::is_lowercase);
            let allow_capital = sentence_start && capitalized;
            let after = &text[offset..];
            let sentence_end =
                !token.is_empty() && ends_sentence(&text[..before.len() + token.len()], after);
            if !token.is_empty() {
                sentence_start = sentence_end;
            }
            sentence_start |= part.contains('\n');
            let lower = word.to_lowercase();
            // Mid-sentence capitals may be names. Mixed scripts, identifiers,
            // hyphenated compounds and protected terms must not be guessed at.
            let eligible = (4..=MAX_WORD_CHARS).contains(&word.chars().count())
                && word.chars().all(russian_letter)
                && (allow_capital || word.chars().all(char::is_lowercase))
                && !self.protected.contains(&lower);
            if eligible {
                let after = if sentence_end || part.contains(['\n', '\r']) {
                    ""
                } else {
                    after
                };
                let reviewed = reviewed_correction(&lower, before, after);
                if reviewed.is_none()
                    && !known_russian_word(&lower)
                    && !cache.contains_key(&lower)
                    && cache.len() < MAX_UNKNOWN_WORDS
                {
                    let replacement = unique_correction(&lower);
                    cache.insert(lower.clone(), replacement);
                }
                if let Some(replacement) =
                    reviewed.or_else(|| cache.get(&lower).and_then(|r| r.as_deref()))
                {
                    let start = token.find(word).expect("trimmed word is a substring");
                    out.push_str(&part[..start]);
                    if allow_capital {
                        let mut letters = replacement.chars();
                        out.extend(letters.next().unwrap().to_uppercase());
                        out.push_str(letters.as_str());
                    } else {
                        out.push_str(replacement);
                    }
                    out.push_str(&part[start + word.len()..]);
                    continue;
                }
            }
            out.push_str(part);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionary_accepts_inflected_words() {
        for word in ["стал", "стать", "редактора", "словарями", "проверками"]
        {
            assert!(known_russian_word(word), "{word}");
        }
        assert!(!known_russian_word("итогуу"));
    }

    #[test]
    fn fixes_unambiguous_errors_and_preserves_layout() {
        let corrector = RussianSpellingCorrector::new(true, Some("ru"), &[]);
        assert_eq!(
            corrector.apply("по итогуу  проверки\nкакомуто пользователю нужен компьюетр"),
            "по итогу  проверки\nкакому-то пользователю нужен компьютер"
        );
    }

    #[test]
    fn keeps_ambiguous_words_names_and_technical_tokens() {
        let corrector = RussianSpellingCorrector::new(true, Some("ru"), &[]);
        let text = "имееть неронки илиная мержить чекбокс прессетов отцентруем позакрывать сотто Итогуу ИТОГУУ паруMCP `итогуу` итогуу.txt /итогуу итогуу_тест";
        assert_eq!(corrector.apply(text), text);
        let code = "`команда итогуу проверкка`\n``ещё итогуу``\n```\nпроверкка\n```";
        assert_eq!(corrector.apply(code), code);
        assert_eq!(
            corrector.apply("какда такк которае обновлени"),
            "какда так которае обновлени"
        );
    }

    #[test]
    fn reviewed_corrections_respect_names_and_sentence_boundaries() {
        let corrector = RussianSpellingCorrector::new(true, Some("ru"), &[]);
        for (input, expected) in [
            ("по ширене", "по ширине"),
            ("сделать атамарным", "сделать атомарным"),
            ("готово. Ширене", "готово. Ширине"),
            ("готово!\nШирене", "готово!\nШирине"),
            ("готово\nШирене", "готово\nШирине"),
            ("проф. Ширене", "проф. Ширене"),
            ("это Ширене и ШИРЕНЕ", "это Ширене и ШИРЕНЕ"),
            ("ширене-тест и `ширене`", "ширене-тест и `ширене`"),
            (
                "мне жаля, что оса летит, жаля меня",
                "мне жаль, что оса летит, жаля меня",
            ),
            (
                "оса летит, жаля. Что дальше?",
                "оса летит, жаля. Что дальше?",
            ),
            ("оса летит, жаля\nчто дальше", "оса летит, жаля\nчто дальше"),
        ] {
            assert_eq!(corrector.apply(input), expected, "{input}");
        }
        let custom = RussianSpellingCorrector::new(true, Some("ru"), &["ширене".into()]);
        assert_eq!(custom.apply("ширене"), "ширене");
    }

    #[test]
    fn a_stray_vowel_can_only_be_trimmed_at_the_end() {
        for (input, allowed) in [
            ("проверкаэ", true),
            ("провеэрка", false),
            ("проверкаа", true),
            ("проверкаи", false),
        ] {
            let letters: Vec<_> = input.chars().collect();
            assert_eq!(mechanical_edit(&letters, "проверка"), allowed, "{input}");
        }
    }

    #[test]
    fn russian_words_and_compounds_have_distinct_spelling_boundaries() {
        assert!(is_lowercase_russian_word("во-первых"));
        assert!(!known_russian_word("во-первых"));
        // Spellbook accepts numbers and strips trailing periods from abbreviations.
        for text in [
            "",
            "2026",
            "слово.",
            "-слово",
            "слово-",
            "x-слово",
            "СлоВо2",
            "Надежда",
            "Лев",
        ] {
            assert!(!is_lowercase_russian_word(text), "{text}");
        }
        let corrector = RussianSpellingCorrector::new(true, Some("ru"), &[]);
        for (text, expected) in [
            ("коммпьютер", "компьютер"),
            ("коекакому", "кое-какому"),
            ("коеслово", "коеслово"),
            ("компьютерx", "компьютерx"),
            ("позакрывать", "позакрывать"),
        ] {
            assert_eq!(corrector.apply(text), expected, "{text}");
        }
    }

    #[test]
    fn an_unknown_word_flood_still_allows_reviewed_and_cached_corrections() {
        let corrector = RussianSpellingCorrector::new(true, Some("ru"), &[]);
        let mut words = vec!["итогуу".to_string()];
        for left in ALPHABET.chars() {
            for right in ALPHABET.chars() {
                if words.len() == MAX_UNKNOWN_WORDS - 1 {
                    break;
                }
                words.push(format!("{left}{right}щщ"));
            }
        }
        let text = format!(
            "{} текст пример кода rust вобщем компьюетр итогуу ширене",
            words.join(" ")
        );
        let output = corrector.apply(&text);
        assert!(output.starts_with("итогу "));
        assert!(output.ends_with(" текст пример кода rust в общем компьюетр итогу ширине"));
    }

    #[test]
    fn respects_language_switch_and_custom_vocabulary() {
        for language in [None, Some("auto"), Some("en"), Some("uk")] {
            assert_eq!(
                RussianSpellingCorrector::new(true, language, &[]).apply("по итогуу"),
                "по итогуу"
            );
        }
        assert_eq!(
            RussianSpellingCorrector::new(false, Some("ru"), &[]).apply("по итогуу"),
            "по итогуу"
        );
        assert_eq!(
            RussianSpellingCorrector::new(true, Some("ru"), &["итогуу".into()]).apply("по итогуу"),
            "по итогуу"
        );
    }
}
