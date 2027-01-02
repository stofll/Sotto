//! Opt-in spoken punctuation commands for Russian dictation.
//!
//! Runs after `PunctuationFilter` so a spoken «точка» still inserts a period
//! and capitalizes the next sentence even when automatic punctuation and
//! automatic sentence capitalization (`aa`) are off.

use super::{is_line_break, FormatStep};
use regex::Regex;
use std::sync::LazyLock;

static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:точка(?:(?:[\p{Zs}\t]*,[\p{Zs}\t]*|[\p{Zs}\t]+)с[\p{Zs}\t]+запятой)?|запятая|двоеточие|дефис|тире)\b")
        .expect("valid spoken punctuation pattern")
});

// Include the sign before a measurement or fraction is hidden by a marker.
static SIGNED_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[-−–][\p{Zs}\t]*[0-9]+").expect("valid signed number"));

fn horizontal(c: char) -> bool {
    c.is_whitespace() && !is_line_break(c)
}

fn sign(command: &str) -> Option<char> {
    // Unicode case folding in the regex also matches historical Cyrillic
    // variants. Do not silently interpret an unknown spelling as punctuation.
    let lower = command.to_lowercase();
    Some(match lower.as_str() {
        "точка" => '.',
        "запятая" => ',',
        "двоеточие" => ':',
        "дефис" => '-',
        "тире" => '—',
        _ if lower
            .split(|c| horizontal(c) || c == ',')
            .filter(|w| !w.is_empty())
            .eq(["точка", "с", "запятой"]) =>
        {
            ';'
        }
        _ => return None,
    })
}

fn boundary(ch: char) -> bool {
    horizontal(ch) || matches!(ch, '.' | ',' | ':' | ';' | '!' | '?' | '…' | '—' | '–')
}

fn after_command(text: &str) -> &str {
    let tail = text.trim_start_matches(boundary);
    // A detached dash can be guessed punctuation or the sign in «- 5».
    if let Some(after) = tail
        .strip_prefix('-')
        .filter(|s| s.starts_with([' ', '\t']))
    {
        let next = after.trim_start_matches(boundary);
        if !next.starts_with(char::is_numeric) {
            return next;
        }
    }
    tail
}

const NOUN_MODIFIERS_BEFORE: &[&str] = &[
    "важная",
    "ключевая",
    "последняя",
    "наша",
    "лишняя",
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

const OPEN: &[char] = &['«', '“', '„', '‹', '‘', '"', '\'', '(', '[', '{'];
pub(super) const CLOSE: &[char] = &['»', '”', '“', '›', '’', '"', '\'', ')', ']', '}'];

fn starts_with_closer(text: &str) -> bool {
    text.starts_with(CLOSE)
        && !(text.starts_with(['“', '"', '\''])
            && text.chars().nth(1).is_some_and(char::is_alphanumeric))
}

fn quoted(before: &str, after: &str) -> bool {
    before.trim_end_matches(horizontal).ends_with(OPEN)
        && after.trim_start_matches(boundary).starts_with(CLOSE)
}

fn bare_lower(token: &str) -> String {
    token
        .trim_matches(|c: char| !c.is_alphabetic())
        .to_lowercase()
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

fn is_literal(text: &str, matched: regex::Match<'_>, mark: char) -> bool {
    let before = text[..matched.start()].trim_end_matches(horizontal);
    let after = &text[matched.end()..];
    if before.ends_with(is_line_break)
        || text[..matched.start()].ends_with(['-', '\u{2010}', '\u{2011}'])
        || (after.starts_with(['-', '\u{2010}', '\u{2011}'])
            && !attached_recognizer_dash(before, after, mark))
        || quoted(before, after)
    {
        return true;
    }
    let break_at =
        |c: char| c.is_whitespace() || matches!(c, '.' | '!' | '?' | '…' | ',' | ';' | ':');
    let previous = bare_lower(before.rsplit(break_at).next().unwrap_or_default());
    let prev = previous.as_str();
    let earlier = || {
        before
            .split_whitespace()
            .rev()
            .skip(1)
            .take(4)
            .map(bare_lower)
    };
    let prior = || earlier().next().unwrap_or_default();
    let following = after.trim_start_matches(horizontal);
    let next = bare_lower(following.split(break_at).next().unwrap_or_default());
    if matches!(
        prev,
        "знак" | "называется" | "символ" | "отличается" | "клавишу"
    ) || (prev == "препинания" && prior() == "знак")
        || matches!(next.as_str(), "ставится" | "обозначает")
        || (before.is_empty() && matches!(next.as_str(), "нужна" | "нужен" | "нужно"))
        || (prev == "слово" && matches!(next.as_str(), "состоит" | "пишется" | "означает"))
        || (prev == "не" && earlier().any(|w| w == "это"))
        || (matches!(prev, "а" | "и" | "или" | "от" | "это")
            && earlier().any(|w| matches!(w.as_str(), "отличается" | "нужны" | "не")))
        || (matches!(mark, '-' | '—' | ':')
            && prev == "есть"
            && matches!(prior().as_str(), "слове" | "предложении" | "тексте"))
        || (matches!(mark, '-' | '—' | ':')
            && matches!(
                prev,
                "поставь"
                    | "поставьте"
                    | "поставить"
                    | "уберите"
                    | "убрать"
                    | "добавьте"
                    | "добавить"
                    | "вставьте"
                    | "вставить"
            ))
        || (matches!(prev, "стоит" | "стоять")
            && earlier().take(2).any(|w| {
                matches!(
                    w.as_str(),
                    "конце" | "начале" | "здесь" | "должен" | "должна" | "должно"
                )
            }))
    {
        return true;
    }
    match mark {
        '.' => {
            NOUN_MODIFIERS_BEFORE.contains(&prev)
                || prev == "нужна"
                || NOUN_COMPLEMENTS_AFTER.contains(&next.as_str())
                || (next == "на"
                    && following
                        .split_whitespace()
                        .nth(1)
                        .map(bare_lower)
                        .as_deref()
                        == Some("карте"))
                || before.is_empty()
                    && next.chars().count() == 1
                    && following.starts_with(char::is_uppercase)
                    && next != "я"
                    && following.split_whitespace().nth(1).is_none_or(|word| {
                        matches!(
                            bare_lower(word).as_str(),
                            "находится"
                                | "расположена"
                                | "лежит"
                                | "имеет"
                                | "на"
                                | "и"
                                | "принадлежит"
                        )
                    })
        }
        ',' | ';' => matches!(
            prev,
            "нужна"
                | "лишняя"
                | "пропущенная"
                | "последняя"
                | "эта"
                | "вторая"
                | "нужны"
        ),
        ':' => matches!(prev, "нужное" | "лишнее") || prev == "нужно" && prior() != "что",
        '—' if next == "между" => true,
        '—' => matches!(
            prev,
            "длинное"
                | "лишнее"
                | "короткое"
                | "от"
                | "отличается"
                | "нужно"
                | "через"
                | "стоять"
        ),
        '-' => matches!(
            prev,
            "длинный"
                | "лишний"
                | "нужный"
                | "короткий"
                | "от"
                | "отличается"
                | "нужен"
                | "через"
                | "стоять"
        ),
        _ => false,
    }
}

// Some punctuating recognizers emit «север дефис-запад». Keep standalone
// compound names like «точка-тире» and a minus before a number intact.
fn attached_recognizer_dash(before: &str, after: &str, mark: char) -> bool {
    let Some(right) = after.strip_prefix('-') else {
        return false;
    };
    matches!(mark, '-' | '—')
        && !before.is_empty()
        && right.starts_with(char::is_alphabetic)
        && !matches!(
            right.split_whitespace().next().map(bare_lower).as_deref(),
            Some("минус" | "пробел" | "тире" | "дефис" | "точка")
        )
}

pub(super) struct VoicePunctuation {
    pub enabled: bool,
    pub language: Option<String>,
}

/// Only tidy joins next to a surviving command. A replacement can expose a
/// closing quote, delete the following word, or supply its own template sign.
pub(super) fn clean_edges(
    text: String,
    marks: &mut Vec<usize>,
    templates: Vec<std::ops::Range<usize>>,
    removed_text: bool,
) -> (String, Vec<std::ops::Range<usize>>) {
    let mut cuts = Vec::new();
    for (index, &offset) in marks.iter().enumerate() {
        let sign = text[offset..].chars().next().unwrap();
        let end = offset + sign.len_utf8();
        let left = text[..offset].trim_end_matches(horizontal);
        let right = text[end..].trim_start_matches(horizontal);
        let gap_end = text.len() - right.len();
        // After a deletion two commands may now occupy the same boundary.
        // Retain the last one and let it control the join.
        if removed_text && marks.get(index + 1) == Some(&gap_end) {
            // Leave the entire gap to the next mark. It may contain a
            // multibyte space, and only the next mark knows if it needs one.
            cuts.push(left.len()..end);
            continue;
        }
        let previous_mark = index > 0 && marks[index - 1] + sign.len_utf8() == left.len();
        let effective_left = {
            let mut end = left.len();
            while let Some(cut) = cuts.iter().rev().find(|c| c.end == end) {
                end = text[..cut.start].trim_end_matches(horizontal).len();
            }
            &text[..end]
        };
        let gap = &text[left.len()..offset];
        let keep = if !effective_left.is_empty()
            && !effective_left.ends_with(is_line_break)
            && sign == '—'
        {
            gap.chars().next().map_or(0, char::len_utf8)
        } else {
            0
        };
        if left.ends_with(sign) && !previous_mark {
            let keep_until = templates
                .iter()
                .find(|t| t.end >= left.len() && t.end <= offset)
                .map_or(left.len(), |t| t.end);
            cuts.push(keep_until..end);
            if keep_until > left.len() && gap_end > end {
                cuts.push(end..gap_end);
            }
        } else if right.starts_with(sign) && templates.iter().any(|t| t.start == gap_end) {
            cuts.push(left.len() + keep..gap_end);
        } else if removed_text && left.len() + keep < offset {
            cuts.push(left.len() + keep..offset);
        }
        if removed_text && right.starts_with(['.', ',', ':', ';', '!', '?', '…']) {
            let rest = right.trim_start_matches(['.', ',', ':', ';', '!', '?', '…']);
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                cuts.push(end..text.len() - rest.len());
            }
        }
        if gap_end > end {
            if right.is_empty() || starts_with_closer(right) || right.starts_with(is_line_break) {
                cuts.push(end..gap_end);
            } else if removed_text && gap_end > end + 1 && text[end..].starts_with(' ') {
                cuts.push(end + 1..gap_end);
            }
        }
    }
    cuts.retain(|c| !templates.iter().any(|t| t.start < c.end && c.start < t.end));
    if cuts.is_empty() {
        return (text, templates);
    }
    cuts.sort_unstable_by_key(|cut| cut.start);
    cuts.dedup_by(|later, earlier| {
        if later.start > earlier.end {
            return false;
        }
        earlier.end = earlier.end.max(later.end);
        true
    });
    apply_cuts(text, marks, templates, cuts, removed_text)
}

fn apply_cuts(
    text: String,
    marks: &mut Vec<usize>,
    mut templates: Vec<std::ops::Range<usize>>,
    cuts: Vec<std::ops::Range<usize>>,
    removed_text: bool,
) -> (String, Vec<std::ops::Range<usize>>) {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut removed = Vec::new();
    for cut in &cuts {
        if cut.start > cursor {
            out.push_str(&text[cursor..cut.start]);
        }
        cursor = cursor.max(cut.end);
        removed.push(cursor - out.len());
    }
    out.push_str(&text[cursor..]);
    let shift = |i: usize| {
        let n = cuts.partition_point(|c| c.end <= i);
        if n == 0 {
            i
        } else {
            i - removed[n - 1]
        }
    };
    let mut recapitalize = Vec::new();
    marks.retain_mut(|i| {
        let n = cuts.partition_point(|c| c.end <= *i);
        if cuts.get(n).is_some_and(|c| c.start <= *i) {
            return false;
        }
        if removed_text
            && text[*i..].starts_with('.')
            && cuts
                .get(n)
                .is_some_and(|c| text[*i + 1..c.start].chars().all(horizontal))
        {
            recapitalize.push(shift(*i));
        }
        *i = shift(*i);
        true
    });
    for template in &mut templates {
        *template = shift(template.start)..shift(template.end);
    }
    if !recapitalize.is_empty() {
        // A removed placeholder may have been the word that consumed the
        // capital. Only touch newly exposed prose, never template contents.
        for i in recapitalize {
            let tail = out[i + 1..].trim_start();
            let start = out.len() - tail.len();
            let word = tail.split_whitespace().next().unwrap_or_default();
            if word.is_empty()
                || !word.starts_with(char::is_lowercase)
                || templates.iter().any(|t| t.contains(&start))
            {
                continue;
            }
            let capitalized = capitalize_leading_word(word);
            if capitalized.len() == word.len() {
                out.replace_range(start..start + word.len(), &capitalized);
            }
        }
    }
    (out, templates)
}

// Nemotron and Zipformer sometimes drop the short preposition «с».
// Accept this exact two-word variant only as the entire utterance.
fn isolated_semicolon(text: &str) -> bool {
    let mut parts = text
        .trim()
        .trim_end_matches(['.', ',', ':', ';', '!', '?', '…'])
        .split(horizontal)
        .filter(|word| !word.is_empty());
    matches!((parts.next(), parts.next(), parts.next()), (Some(a), Some(b), None)
        if a.to_lowercase() == "точка" && b.to_lowercase() == "запятой")
}

impl VoicePunctuation {
    /// Check the raw input too: cleanup can collapse repeats or remove fillers.
    pub(super) fn standalone(original: &str, output: &str) -> bool {
        let word = original
            .trim()
            .trim_end_matches(['.', ',', ':', ';', '!', '?', '…'])
            .trim_end();
        (output == ";" && isolated_semicolon(original))
            || COMMAND.find(word).is_some_and(|m| {
                m.as_str() == word
                    && sign(word).is_some_and(|ch| output.strip_prefix(ch) == Some(""))
            })
    }

    /// A rule for just «с запятой» must not expose the remaining «точка»
    /// as a different command when replacement matches are masked.
    pub(super) fn protect_commands(&self, text: &str, spans: &mut Vec<std::ops::Range<usize>>) {
        if !self.enabled() {
            return;
        }
        spans.extend(SIGNED_NUMBER.find_iter(text).map(|m| m.range()));
        if spans.is_empty() {
            return;
        }
        if isolated_semicolon(text) {
            let start = text.len() - text.trim_start().len();
            let end = text
                .trim_end()
                .trim_end_matches(['.', ',', ':', ';', '!', '?', '…'])
                .trim_end()
                .len();
            if start < end
                && spans
                    .iter()
                    .any(|span| span.start < end && start < span.end)
            {
                spans.push(start..end);
                return;
            }
        }
        for m in COMMAND.find_iter(text) {
            let overlaps = |start: usize, end: usize| {
                spans
                    .iter()
                    .any(|span| span.start < end && start < span.end)
            };
            let masked_quote = {
                let before = text[..m.start()].trim_end_matches(horizontal);
                let after = text[m.end()..].trim_start_matches(boundary);
                before
                    .chars()
                    .next_back()
                    .filter(|c| OPEN.contains(c))
                    .zip(after.chars().next().filter(|c| CLOSE.contains(c)))
                    .is_some_and(|(open, close)| {
                        overlaps(
                            before.len() - open.len_utf8(),
                            text.len() - after.len() + close.len_utf8(),
                        )
                    })
            };
            if masked_quote || m.as_str().contains(horizontal) && overlaps(m.start(), m.end()) {
                spans.push(m.range());
            }
        }
    }

    /// The filter may erase quotation marks and sentence boundaries. Classify
    /// on the original words, then place the signs in the filtered text.
    pub(super) fn apply_after_filter(
        &self,
        original: &str,
        filter: Option<&super::punctuation::PunctuationFilter>,
        marks: &mut Vec<usize>,
    ) -> (String, bool) {
        let filtered = filter.map(|step| step.apply_unprotected(original));
        if !self.enabled() || original.is_empty() {
            return (filtered.unwrap_or_else(|| original.to_owned()), false);
        }
        if isolated_semicolon(original) {
            marks.push(0);
            return (";".to_owned(), true);
        }
        let text = filtered.as_deref().unwrap_or(original);
        let mut originals = filter.map(|_| COMMAND.find_iter(original));
        let mut commands = COMMAND
            .find_iter(text)
            .filter_map(|m| {
                let raw = originals.as_mut().map_or(Some(m), Iterator::next)?;
                let mark = sign(raw.as_str())?;
                if is_literal(original, raw, mark) {
                    return None;
                }
                // Removing a sentence boundary can join «точка. С запятой».
                let end = if mark == '.' {
                    m.start() + raw.len()
                } else if attached_recognizer_dash(&text[..m.start()], &text[m.end()..], mark) {
                    m.end() + 1
                } else {
                    m.end()
                };
                Some((m.start(), end, mark))
            })
            .peekable();

        let mut out = String::with_capacity(text.len());
        let mut cursor = 0;
        let mut last = None;
        while let Some((start, mut end, mut mark)) = commands.next() {
            while let Some(&(_, next_end, next_mark)) = commands
                .peek()
                .filter(|(next, ..)| after_command(&text[end..*next]).is_empty())
            {
                end = next_end;
                mark = next_mark;
                commands.next();
            }
            let before = &text[cursor..start];
            let mut chunk = before.trim_end_matches(boundary);
            if let Some(left) = chunk
                .strip_suffix('-')
                .filter(|s| mark == '-' || s.ends_with(horizontal))
            {
                chunk = left.trim_end_matches(boundary);
            }
            // A comma can follow the dot in «руб.», but an explicit period
            // already supplies that dot.
            if mark != '.'
                && before[chunk.len()..].starts_with('.')
                && super::is_sentence_abbreviation(chunk, &text[start..])
            {
                chunk = &before[..chunk.len() + 1];
            }
            if last == Some('.') {
                out.push_str(&capitalize_leading_word(chunk));
            } else {
                out.push_str(chunk);
            }
            if mark == '—' && !out.is_empty() && !out.ends_with(is_line_break) {
                out.push(' ');
            }
            marks.push(out.len());
            out.push(mark);
            let after = after_command(&text[end..]);
            if mark != '-'
                && !after.is_empty()
                && !after.starts_with(char::is_whitespace)
                && !starts_with_closer(after)
            {
                out.push(' ');
            }
            cursor = text.len() - after.len();
            last = Some(mark);
        }
        let tail = &text[cursor..];
        if last.is_some() {
            let closers = tail.strip_suffix('.').unwrap_or(tail);
            if closers.chars().all(|c| CLOSE.contains(&c)) {
                out.push_str(closers);
                return (out, true);
            }
        }
        if last == Some('.') {
            out.push_str(&capitalize_leading_word(tail));
        } else {
            out.push_str(tail);
        }
        (out, false)
    }
}

impl FormatStep for VoicePunctuation {
    fn name(&self) -> &str {
        "Voice punctuation"
    }

    fn description(&self) -> &str {
        "Convert spoken Russian punctuation commands into signs"
    }

    fn enabled(&self) -> bool {
        self.enabled && matches!(self.language.as_deref(), Some("ru" | "auto"))
    }

    fn set_enabled(&mut self, value: bool) {
        self.enabled = value;
    }

    fn apply_unprotected(&self, text: &str) -> String {
        self.apply_after_filter(text, None, &mut Vec::new()).0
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
                step.apply_after_filter(input, None, &mut Vec::new()),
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
