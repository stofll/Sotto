//! Opt-in formatting of Russian numbers, dimensions and formulas.

use super::FormatStep;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

const NUMBER_TOKENS: &str = r"[\p{L}\p{N}_]+(?:[.,][0-9]+)?|×";
static TOKENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(NUMBER_TOKENS).expect("valid number token pattern"));
static FORMULA_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"\b[0-9]+/[0-9]+\b|{NUMBER_TOKENS}|[+−÷=-]"))
        .expect("valid formula token pattern")
});
static NUMERIC_IDENTIFIERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[0-9]+(?:[.,:][0-9]+){2,}\b|\b[0-9]+:[0-9]+\b|\b[0-9]+(?:[.,][0-9]+)?[ \t]*(?:[-–—]|\.{2,}|…)[ \t]*[0-9]+(?:[.,][0-9]+)?\b")
        .expect("valid numeric identifier pattern")
});
static WRITTEN_FORMULAS: LazyLock<Regex> = LazyLock::new(|| {
    const OPERAND: &str = r"[+−-]?\b[0-9]+(?:[.,/][0-9]+)?";
    Regex::new(&format!(
        r"(?:{OPERAND}(?:[ \t]+[+−×÷=][ \t]+{OPERAND})+|[+−-]?\b[0-9]+/[0-9]+)\b"
    ))
    .expect("valid written formula pattern")
});

pub(super) fn ends_with_formula_line(text: &str) -> bool {
    let line = text
        .rsplit(super::is_line_break)
        .next()
        .unwrap_or_default()
        .trim();
    WRITTEN_FORMULAS
        .find(line)
        .is_some_and(|found| found.as_str() == line)
}

fn separate_adjacent_formulas(mut text: String) -> String {
    let mut previous_end = 0;
    let mut separators = Vec::new();
    for formula in WRITTEN_FORMULAS.find_iter(&text) {
        let gap = &text[previous_end..formula.start()];
        let punctuation = gap.trim_matches(horizontal_whitespace);
        if previous_end > 0
            && !punctuation.is_empty()
            && punctuation
                .chars()
                .all(|c| matches!(c, '.' | '?' | '!' | '…'))
        {
            separators.push(previous_end..formula.start());
        }
        previous_end = formula.end();
    }
    for separator in separators.into_iter().rev() {
        text.replace_range(separator, "\n");
    }
    text
}

/// Keep a spoken measurement's "мм" from being mistaken for a hesitation.
/// A comma can mark a pause before the unit. A period can start a new utterance.
pub(super) fn preceded_by_number(text: &str) -> bool {
    let text = text.strip_suffix(',').unwrap_or(text);
    let mut words = text.split_whitespace().rev();
    let Some(word) = words.next().map(str::to_lowercase) else {
        return false;
    };
    small(&word).is_some()
        || matches!(word.as_str(), "полтора" | "полторы")
        || fraction_word(&word)
        || scale(&word).is_some()
        || denominator(&word).is_some()
        || joined_tenths(&word).is_some()
            && words
                .next()
                .is_some_and(|s| matches!(s.to_lowercase().as_str(), "целая" | "целых"))
        || literal(&word)
        || joined_axis_value(&word).is_some()
        || joined_decimal_digits(&word).is_some()
        || possible_measurement_fragment(&word)
        || fraction_denominator(&word).is_some()
            && words.next().is_some_and(|numerator| {
                let numerator = numerator.to_lowercase();
                small(&numerator).is_some() || scale(&numerator).is_some() || literal(&numerator)
            })
}

// Keep «мм» after mixed tokens like «0,л008» and «6ть». The unit can
// survive even when there is too little evidence to infer a value.
fn possible_measurement_fragment(word: &str) -> bool {
    let tail = word.rsplit(',').next().unwrap_or_default();
    tail.bytes().any(|c| c.is_ascii_digit())
        && tail
            .chars()
            .all(|c| matches!(c, 'а'..='я' | 'ё' | '0'..='9'))
}

/// Keep deliberate digit sequences, and optionally dimension chains, away
/// from repetition cleanup without inferring a value.
pub(super) fn repetition_spans(
    text: &str,
    preserve_axes: bool,
    preserve_formulas: bool,
) -> Vec<Range<usize>> {
    let tokens = tokenize(text, preserve_formulas);
    let mut spans = Vec::new();
    if preserve_formulas {
        spans.extend(WRITTEN_FORMULAS.find_iter(text).map(|found| found.range()));
    }
    let mut cursor = 0;
    while cursor < tokens.len() {
        let word = &tokens[cursor].word;
        if !(number_word(word) || preserve_formulas && (written_fraction(word) || sign_token(word)))
        {
            cursor += 1;
            continue;
        }
        let start = cursor;
        if preserve_formulas && !attached_left(text, &tokens[start]) {
            if let Some((end, _)) = formula(text, &tokens, start, false) {
                spans.push(tokens[start].span.start..tokens[end - 1].span.end);
                cursor = end;
                continue;
            }
        }
        let mut axes = 0;
        loop {
            axes += 1;
            let axis_start = cursor;
            if let Some(end) = code_digits_end(text, &tokens, axis_start) {
                spans.push(tokens[axis_start].span.start..tokens[end - 1].span.end);
            }
            cursor = operand_end(text, &tokens, cursor, number_word, false);
            protect_digit_groups(&tokens[axis_start..cursor], &mut spans);
            if !preserve_axes {
                break;
            }
            if let Some((end, _)) = following_unit(text, &tokens, cursor) {
                cursor = end;
            }
            if tokens.get(cursor).is_some_and(|separator| {
                dimension_separator(&separator.word)
                    && (next_to(text, &tokens[cursor - 1], separator)
                        || (separator.word == "на"
                            && comma_pause(
                                &text[tokens[cursor - 1].span.end..separator.span.start],
                            )))
                    && tokens.get(cursor + 1).is_some_and(|next| {
                        number_word(&next.word)
                            && (axis_starts_after(text, separator, next)
                                || (separator.word == "на"
                                    && comma_pause(&text[separator.span.end..next.span.start])))
                    })
            }) {
                cursor += 1;
            } else {
                break;
            }
        }
        if axes >= 2 {
            spans.push(tokens[start].span.start..tokens[cursor - 1].span.end);
        }
    }
    spans
}

fn follows_digit_cue(text: &str, tokens: &[Token], start: usize) -> bool {
    start.checked_sub(1).is_some_and(|previous| {
        let cue = &tokens[previous];
        let gap = &text[cue.span.end..tokens[start].span.start];
        let release_cue = cue.word == "новый"
            && previous.checked_sub(1).is_some_and(|i| {
                tokens[i].word == "релиз"
                    && horizontal_space(&text[tokens[i].span.end..cue.span.start])
            });
        (release_cue
            || matches!(
                cue.word.as_str(),
                "код"
                    | "пин"
                    | "номер"
                    | "телефон"
                    | "промокод"
                    | "релиз"
                    | "версия"
                    | "версию"
            ))
            && (comma_pause(gap)
                || gap
                    .chars()
                    .all(|c| matches!(c, ':' | '№') || horizontal_whitespace(c)))
    })
}

fn code_digits_end(text: &str, tokens: &[Token], start: usize) -> Option<usize> {
    if !decimal_digits(&tokens[start].word) || !follows_digit_cue(text, tokens, start) {
        return None;
    }
    let mut end = start + 1;
    while let Some(next) = tokens.get(end).filter(|token| decimal_digits(&token.word)) {
        let gap = &text[tokens[end - 1].span.end..next.span.start];
        if !comma_pause(gap) && !horizontal_space(gap) {
            break;
        }
        end += 1;
    }
    (end - start >= 2).then_some(end)
}

fn protect_digit_groups(run: &[Token], spans: &mut Vec<Range<usize>>) {
    // A second «запятая» may end a decimal. Never let it invalidate the
    // protection of repeated digits in the fraction that precedes it.
    for (index, group) in run
        .split(|token| matches!(token.word.as_str(), "запятая" | "целая" | "целых"))
        .enumerate()
    {
        let digits = if index == 0 {
            // Preserve leading zeroes in a digit string without guessing
            // whether the speaker meant a code or a decimal.
            let group = match group {
                [sign, rest @ ..] if matches!(sign.word.as_str(), "минус" | "плюс") => {
                    rest
                }
                _ => group,
            };
            let leading_zeroes = group.len() >= 3
                && digit(&group[0].word) == Some('0')
                && group.iter().all(|t| decimal_digits(&t.word));
            if !leading_zeroes && !group.iter().all(|t| literal(&t.word)) {
                continue;
            }
            group
        } else {
            // A formula operator or a new cardinal may follow the fraction.
            let len = group.iter().take_while(|t| decimal_digits(&t.word)).count();
            &group[..len]
        };
        if let [first, .., last] = digits {
            spans.push(first.span.start..last.span.end);
        }
    }
}

pub(super) struct RussianNumbers {
    pub enabled: bool,
    pub voice_punctuation: bool,
    pub normalize_numbers: bool,
    pub normalize_dimensions: bool,
    pub normalize_formulas: bool,
    pub separate_formulas: bool,
    pub language: Option<String>,
}

/// Recognize spoken values when checking an LLM's conversion to digits.
pub(crate) fn normalize_spoken_numbers(text: &str) -> String {
    RussianNumbers {
        enabled: true,
        voice_punctuation: false,
        normalize_numbers: true,
        normalize_dimensions: false,
        normalize_formulas: false,
        separate_formulas: false,
        language: Some("ru".into()),
    }
    .apply(text)
}

impl FormatStep for RussianNumbers {
    fn name(&self) -> &str {
        "Russian numbers, dimensions and formulas"
    }

    fn description(&self) -> &str {
        "Format Russian numbers, dimensions and formulas"
    }

    fn enabled(&self) -> bool {
        self.enabled
            && (self.normalize_numbers || self.normalize_dimensions || self.normalize_formulas)
            && matches!(self.language.as_deref(), Some("ru" | "auto"))
    }

    fn set_enabled(&mut self, value: bool) {
        self.enabled = value;
    }

    fn protected_spans(&self, text: &str) -> Vec<Range<usize>> {
        // The generic cleanup mask also hides "8 мм". This step must see that
        // measurement to format "8 на 8 мм", while preserving technical text.
        let mut spans = crate::text_protection::technical_spans(text);
        if self.normalize_formulas {
            // Exact numeric fractions can be operands; paths and code remain masked.
            spans.retain(|span| !written_fraction(&text[span.clone()]));
        }
        spans.extend(NUMERIC_IDENTIFIERS.find_iter(text).map(|m| m.range()));
        spans
    }

    fn apply_unprotected(&self, text: &str) -> String {
        if !self.enabled() {
            return text.to_owned();
        }
        let tokens = tokenize(text, self.normalize_formulas);
        let mut result = String::with_capacity(text.len());
        let mut copied = 0;
        let mut cursor = 0;
        while cursor < tokens.len() {
            let token = &tokens[cursor];
            // A decimal marker needs a whole part. A leading command belongs
            // to the punctuation step, even if a measurement follows it.
            if self.voice_punctuation && token.word == "запятая" {
                cursor += 1;
                continue;
            }
            let numeric = number_word(&token.word);
            let ordinary_number = numeric && !attached_right(text, token);
            let formula_candidate = self.normalize_formulas
                && (numeric || written_fraction(&token.word) || sign_token(&token.word));
            if !ordinary_number && !formula_candidate {
                cursor += 1;
                continue;
            }
            let attached_on_left = attached_left(text, token);
            if attached_on_left && !standalone_minus(text, token) {
                cursor = operand_end(text, &tokens, cursor, number_word, false);
                continue;
            }
            if !attached_on_left {
                let size = (self.normalize_dimensions && ordinary_number)
                    .then(|| dimension(text, &tokens, cursor, self.voice_punctuation))
                    .flatten();
                let formatted = size.or_else(|| {
                    formula_candidate
                        .then(|| formula(text, &tokens, cursor, self.voice_punctuation))
                        .flatten()
                });
                if let Some((end, value)) = formatted {
                    result.push_str(&text[copied..tokens[cursor].span.start]);
                    result.push_str(&value);
                    copied = tokens[end - 1].span.end;
                    cursor = end;
                    continue;
                }
            }
            if !ordinary_number {
                cursor += 1;
                continue;
            }
            let end = operand_end(text, &tokens, cursor, number_word, self.voice_punctuation);
            if attached_on_left
                && !tokens[cursor..end]
                    .iter()
                    .any(|token| token.word == "запятая")
            {
                cursor += 1;
                continue;
            }
            if self.normalize_numbers
                && !attached_right(text, &tokens[end - 1])
                && !unsupported_fraction(text, &tokens, end)
            {
                if let Some(mut value) = parse_number(&tokens[cursor..end]) {
                    let mut end = end;
                    if matches!(value.as_str(), "0" | "-0" | "+0") {
                        if let Some(digits) = marked_measurement_fraction(text, &tokens, end) {
                            value.push(',');
                            value.push_str(digits);
                            end += 1;
                        }
                    }
                    let (end, unit) = following_unit(text, &tokens, end)
                        .map_or((end, None), |(end, unit)| (end, Some(unit)));
                    result.push_str(&text[copied..tokens[cursor].span.start]);
                    result.push_str(&value);
                    if let Some(unit) = unit {
                        result.push(' ');
                        result.push_str(unit.symbol);
                    }
                    copied = tokens[end - 1].span.end;
                    cursor = end;
                    continue;
                }
            }
            // Do not turn an invalid phrase such as "двадцать третьего" into
            // a valid suffix after rejecting its first token.
            cursor = end;
        }
        result.push_str(&text[copied..]);
        if self.normalize_formulas && self.separate_formulas {
            separate_adjacent_formulas(result)
        } else {
            result
        }
    }
}

struct Token {
    span: Range<usize>,
    word: String,
}

fn tokenize(text: &str, include_fractions: bool) -> Vec<Token> {
    let pattern = if include_fractions {
        &FORMULA_TOKENS
    } else {
        &TOKENS
    };
    let mut tokens = Vec::new();
    for found in pattern.find_iter(text) {
        let word = found.as_str().to_lowercase();
        let joined = joined_axis_value(&word)
            .map(|value| ("на", value))
            .or_else(|| joined_decimal_digits(&word).map(|value| ("запятая", value)));
        if let Some((separator, value)) = joined {
            let separator_end = found.start() + separator.len();
            tokens.push(Token {
                span: found.start()..separator_end,
                word: separator.to_owned(),
            });
            tokens.push(Token {
                span: separator_end..found.end(),
                word: value.to_owned(),
            });
        } else {
            tokens.push(Token {
                span: found.range(),
                word,
            });
        }
    }
    tokens
}

fn joined_axis_value(word: &str) -> Option<&str> {
    word.strip_prefix("на").filter(|value| literal(value))
}

fn joined_decimal_digits(word: &str) -> Option<&str> {
    word.strip_prefix("запятая")
        .filter(|value| !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()))
}

// GigaAM v4 can leave part of «целых» attached to the fractional
// digits in «0,ы006 мм». Keep every digit, including leading zeroes.
fn marked_measurement_fraction<'a>(text: &str, tokens: &'a [Token], end: usize) -> Option<&'a str> {
    let whole = &tokens[end - 1];
    let next = tokens.get(end)?;
    if whole.word != "0" || !comma_pause(&text[whole.span.end..next.span.start]) {
        return None;
    }
    let (prefix, digits) = next.word.split_at(next.word.find('0')?);
    following_unit(text, tokens, end + 1)?;
    (matches!(prefix, "целых" | "елых" | "елы" | "лы" | "ых" | "ы")
        && (2..=9).contains(&digits.len())
        && digits.bytes().all(|c| c.is_ascii_digit()))
    .then_some(digits)
}

fn dimension_separator(word: &str) -> bool {
    matches!(word, "на" | "х" | "x" | "×")
}

fn horizontal_space(text: &str) -> bool {
    !text.is_empty() && text.chars().all(horizontal_whitespace)
}

fn horizontal_whitespace(c: char) -> bool {
    c.is_whitespace() && !super::is_line_break(c)
}

fn next_to(text: &str, left: &Token, right: &Token) -> bool {
    horizontal_space(&text[left.span.end..right.span.start])
}

fn comma_pause(gap: &str) -> bool {
    gap.trim_matches(horizontal_whitespace) == ","
}

fn joined_axis(separator: &Token, axis: &Token) -> bool {
    separator.word == "на" && separator.span.end == axis.span.start && literal(&axis.word)
}

fn joined_decimal(separator: &Token, digits: &Token) -> bool {
    separator.word == "запятая" && separator.span.end == digits.span.start
}

fn axis_starts_after(text: &str, separator: &Token, axis: &Token) -> bool {
    next_to(text, separator, axis) || joined_axis(separator, axis)
}

// Preserve hyphenated ranges, fractions, identifiers and compound words.
fn connected(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '–' | '−' | '/' | '\\')
}

fn attached_left(text: &str, token: &Token) -> bool {
    text[..token.span.start]
        .chars()
        .next_back()
        .is_some_and(connected)
}

fn attached_right(text: &str, token: &Token) -> bool {
    text[token.span.end..].chars().next().is_some_and(connected)
}

fn attached(text: &str, token: &Token) -> bool {
    attached_left(text, token) || attached_right(text, token)
}

fn standalone_minus(text: &str, token: &Token) -> bool {
    text[..token.span.start]
        .strip_suffix(['-', '−'])
        .is_some_and(|prefix| {
            prefix.is_empty()
                || prefix.ends_with(|c: char| c.is_whitespace() || matches!(c, '(' | '['))
        })
}

fn operand_end(
    text: &str,
    tokens: &[Token],
    start: usize,
    continues: impl Fn(&str) -> bool,
    voice_punctuation: bool,
) -> usize {
    let mut end = start + 1;
    let mut comma_around_decimal = false;
    let mut leading_fraction_zero = false;
    while let Some(right) = tokens.get(end).filter(|token| continues(&token.word)) {
        let left = &tokens[end - 1];
        let gap = &text[left.span.end..right.span.start];
        if !horizontal_space(gap) {
            let beside_marker = left.word == "запятая" || right.word == "запятая";
            let joined_fraction = joined_decimal(left, right);
            // A leading zero gives evidence that separated single digits
            // belong to the explicitly marked fraction.
            let between_fraction_digits = comma_around_decimal
                && leading_fraction_zero
                && digit(&left.word).is_some()
                && digit(&right.word).is_some();
            let comma = comma_pause(gap);
            if !(joined_fraction || comma && (beside_marker || between_fraction_digits)) {
                break;
            }
            comma_around_decimal |= comma && beside_marker;
        }
        // A named fraction on either side cannot be a decimal digit.
        // Leave ambiguous enumerations like «один запятая два запятая три» intact.
        if voice_punctuation
            && right.word == "запятая"
            && (denominator(&left.word).is_some()
                || joined_tenths(&left.word).is_some()
                || (tokens[start..end]
                    .iter()
                    .any(|t| matches!(t.word.as_str(), "целая" | "целых"))
                    && parse_number(&tokens[start..end]).is_some())
                || tokens[end + 1..]
                    .iter()
                    .enumerate()
                    .take_while(|(i, t)| {
                        next_to(text, &tokens[end + i], t)
                            && t.word != "запятая"
                            && continues(&t.word)
                    })
                    .any(|(_, t)| matches!(t.word.as_str(), "целая" | "целых")))
        {
            break;
        }
        if left.word == "запятая" {
            leading_fraction_zero = digit(&right.word) == Some('0');
        }
        end += 1;
    }
    if voice_punctuation && end > start + 1 && tokens[end - 1].word == "запятая" {
        end - 1
    } else {
        end
    }
}

fn unsupported_fraction(text: &str, tokens: &[Token], end: usize) -> bool {
    tokens.get(end).is_some_and(|next| {
        next_to(text, &tokens[end - 1], next)
            && (fraction_word(&next.word)
                || (matches!(next.word.as_str(), "с" | "и")
                    && tokens.get(end + 1).is_some_and(|after| {
                        next_to(text, next, after) && fraction_word(&after.word)
                    })))
    })
}

fn fraction_word(word: &str) -> bool {
    matches!(word, "половина" | "половиной" | "четверть" | "четвертью")
}

fn small(word: &str) -> Option<u64> {
    Some(match word {
        "ноль" | "нуль" => 0,
        "один" | "одна" | "одно" => 1,
        "два" | "две" => 2,
        "три" => 3,
        "четыре" => 4,
        "пять" => 5,
        "шесть" => 6,
        "семь" => 7,
        "восемь" => 8,
        "девять" => 9,
        "десять" => 10,
        "одиннадцать" => 11,
        "двенадцать" => 12,
        "тринадцать" => 13,
        "четырнадцать" => 14,
        "пятнадцать" => 15,
        "шестнадцать" => 16,
        "семнадцать" => 17,
        "восемнадцать" => 18,
        "девятнадцать" => 19,
        "двадцать" => 20,
        "тридцать" => 30,
        "сорок" => 40,
        "пятьдесят" => 50,
        "шестьдесят" => 60,
        "семьдесят" => 70,
        "восемьдесят" => 80,
        "девяносто" => 90,
        "сто" => 100,
        "двести" => 200,
        "триста" => 300,
        "четыреста" => 400,
        "пятьсот" => 500,
        "шестьсот" => 600,
        "семьсот" => 700,
        "восемьсот" => 800,
        "девятьсот" => 900,
        _ => return None,
    })
}

fn scale(word: &str) -> Option<u64> {
    Some(match word {
        "тысяча" | "тысячи" | "тысяч" => 1_000,
        "миллион" | "миллиона" | "миллионов" => 1_000_000,
        "миллиард" | "миллиарда" | "миллиардов" => 1_000_000_000,
        _ => return None,
    })
}

fn denominator(word: &str) -> Option<usize> {
    Some(match word {
        "десятая" | "десятых" => 1,
        "сотая" | "сотых" => 2,
        "тысячная" | "тысячных" => 3,
        _ => return None,
    })
}

fn literal(word: &str) -> bool {
    let mut separator = false;
    !word.is_empty()
        && word.chars().all(|c| {
            if matches!(c, '.' | ',') && !separator {
                separator = true;
                true
            } else {
                c.is_ascii_digit()
            }
        })
        && word.starts_with(|c: char| c.is_ascii_digit())
        && word.ends_with(|c: char| c.is_ascii_digit())
}

fn number_word(word: &str) -> bool {
    small(word).is_some()
        || scale(word).is_some()
        || denominator(word).is_some()
        || joined_tenths(word).is_some()
        || literal(word)
        || matches!(word, "минус" | "плюс" | "целая" | "целых" | "запятая")
        // Unsupported inflections and ordinals make the whole adjacent run
        // ineligible, rather than partially rewriting dates or identifiers.
        || ordinal(word)
        || [
            "пят", "шест", "сем", "восьм", "восем", "девят", "десят", "одиннадцат",
            "двенадцат", "тринадцат", "четырнадцат", "пятнадцат", "шестнадцат",
            "семнадцат", "восемнадцат", "девятнадцат", "двадцат", "тридцат",
        ]
        .iter()
        .any(|stem| word.strip_prefix(stem).is_some_and(|ending| matches!(ending, "и" | "ью")))
        || matches!(
            word,
            "одного" | "одной" | "одному" | "одним" | "одном" | "одну" | "двух" | "двум"
                | "двумя" | "трех" | "трёх" | "трем" | "трём" | "тремя" | "четырех"
                | "четырёх" | "четырем" | "четырём" | "четырьмя" | "ста" | "двухсот"
                | "трехсот" | "трёхсот" | "четырехсот" | "четырёхсот" | "сотня" | "сотни"
                | "сотен" | "тысяче" | "тысячей" | "тысячу" | "тысячам" | "тысячами"
                | "тысячах" | "миллиону" | "миллионом" | "миллионе" | "миллионам"
                | "миллионами" | "миллионах" | "миллиарду" | "миллиардом" | "миллиарде"
                | "миллиардам" | "миллиардами" | "миллиардах"
        )
}

fn ordinal(word: &str) -> bool {
    [
        "перв",
        "втор",
        "трет",
        "треть",
        "четверт",
        "четвёрт",
        "пят",
        "шест",
        "седьм",
        "восьм",
        "девят",
        "десят",
        "одиннадцат",
        "двенадцат",
        "тринадцат",
        "четырнадцат",
        "пятнадцат",
        "шестнадцат",
        "семнадцат",
        "восемнадцат",
        "девятнадцат",
        "двадцат",
        "тридцат",
        "сороков",
        "пятидесят",
        "шестидесят",
        "семидесят",
        "восьмидесят",
        "девяност",
        "сот",
        "тысячн",
        "миллионн",
        "миллиардн",
    ]
    .iter()
    .any(|stem| {
        word.strip_prefix(stem).is_some_and(|ending| {
            matches!(
                ending,
                "ый" | "ой"
                    | "ий"
                    | "ая"
                    | "яя"
                    | "ое"
                    | "ее"
                    | "ые"
                    | "ие"
                    | "ого"
                    | "его"
                    | "ому"
                    | "ему"
                    | "ую"
                    | "юю"
                    | "ых"
                    | "их"
                    | "ым"
                    | "им"
                    | "ыми"
                    | "ими"
                    | "ом"
                    | "ем"
            )
        })
    })
}

fn under_thousand(tokens: &[Token]) -> Option<u64> {
    if tokens.is_empty() {
        return None;
    }
    let mut cursor = 0;
    let mut result = 0;
    if let Some(value) = small(&tokens[0].word).filter(|&v| v >= 100) {
        result = value;
        cursor += 1;
    }
    if let Some(value) = tokens.get(cursor).and_then(|t| small(&t.word)) {
        if (20..100).contains(&value) {
            result += value;
            cursor += 1;
            if let Some(value) = tokens
                .get(cursor)
                .and_then(|t| small(&t.word))
                .filter(|&v| (1..10).contains(&v))
            {
                result += value;
                cursor += 1;
            }
        } else if value < 20 && (value != 0 || tokens.len() == 1) {
            result += value;
            cursor += 1;
        }
    }
    (cursor == tokens.len()).then_some(result)
}

fn cardinal(tokens: &[Token]) -> Option<u64> {
    if tokens.len() == 1 && tokens[0].word.bytes().all(|c| c.is_ascii_digit()) {
        return tokens[0].word.parse().ok();
    }
    let mut start = 0;
    let mut last_scale = u64::MAX;
    let mut result = 0;
    for (i, token) in tokens.iter().enumerate() {
        if let Some(unit) = scale(&token.word) {
            if unit >= last_scale {
                return None;
            }
            let coefficient = if start == i {
                // A bare singular scale is one; an omitted coefficient on a
                // later scale is not a valid cardinal phrase.
                if i != 0 || !matches!(token.word.as_str(), "тысяча" | "миллион" | "миллиард")
                {
                    return None;
                }
                1
            } else {
                under_thousand(&tokens[start..i])?
            };
            if coefficient == 0 {
                return None;
            }
            result += coefficient * unit;
            start = i + 1;
            last_scale = unit;
        }
    }
    if start < tokens.len() {
        let remainder = under_thousand(&tokens[start..])?;
        if start > 0 && remainder == 0 {
            return None;
        }
        result += remainder;
    } else if tokens.is_empty() {
        return None;
    }
    Some(result)
}

// Zipformer sometimes joins «семь десятых». A real ordinal such as
// «семидесятых» has a different stem and must stay literal.
fn joined_tenths(word: &str) -> Option<char> {
    let stem = word.strip_suffix("десятых")?;
    if matches!(
        stem,
        "две" | "три" | "четыре" | "пять" | "шесть" | "семь" | "восемь" | "девять"
    ) {
        digit(stem)
    } else {
        None
    }
}

fn parse_number(tokens: &[Token]) -> Option<String> {
    let (sign, tokens) = match tokens.first()?.word.as_str() {
        "минус" => ("-", &tokens[1..]),
        "плюс" => ("+", &tokens[1..]),
        _ => ("", tokens),
    };
    if tokens.len() == 1 && literal(&tokens[0].word) {
        return Some(format!("{sign}{}", tokens[0].word));
    }
    if let [whole @ .., marker, fraction] = tokens {
        if matches!(marker.word.as_str(), "целая" | "целых") {
            if let Some(tenth) = joined_tenths(&fraction.word) {
                return Some(format!("{sign}{},{tenth}", cardinal(whole)?));
            }
        }
    }
    // After «целых», accept individually spoken digits or an explicit
    // leading zero. A named denominator still determines place value.
    let decimal_marker = tokens.iter().position(|t| t.word == "запятая").or_else(|| {
        let marker = tokens
            .iter()
            .position(|t| matches!(t.word.as_str(), "целая" | "целых"))?;
        let tail = &tokens[marker + 1..];
        let spelled_digits = match tail {
            [only] => {
                only.word.len() > 1 && only.word.starts_with('0') && decimal_digits(&only.word)
            }
            [first, ..] if digit(&first.word) == Some('0') => {
                tail.iter().all(|t| decimal_digits(&t.word))
            }
            [_, _, ..] => tail.iter().all(|t| digit(&t.word).is_some()),
            _ => false,
        };
        spelled_digits.then_some(marker)
    });
    let number = if let Some(comma) = decimal_marker {
        let whole = cardinal(&tokens[..comma])?;
        let fraction = &tokens[comma + 1..];
        if fraction.is_empty() {
            return None;
        }
        let fraction = if fraction.iter().all(|token| decimal_digits(&token.word)) {
            let mut digits = String::new();
            for token in fraction {
                if let Some(digit) = digit(&token.word) {
                    digits.push(digit);
                } else {
                    digits.push_str(&token.word);
                }
            }
            if digits.len() > 9 {
                return None;
            }
            digits
        } else {
            let value = cardinal(fraction)?;
            if value >= 1_000_000_000 {
                return None;
            }
            value.to_string()
        };
        format!("{whole},{fraction}")
    } else if let Some(places) = tokens.last().and_then(|t| denominator(&t.word)) {
        let end = tokens.len() - 1;
        let (whole, fraction) = if let Some(marker) = tokens[..end]
            .iter()
            .position(|t| matches!(t.word.as_str(), "целая" | "целых"))
        {
            (cardinal(&tokens[..marker])?, &tokens[marker + 1..end])
        } else {
            (0, &tokens[..end])
        };
        let fraction = cardinal(fraction)?;
        if fraction >= 10_u64.pow(places as u32) {
            return None;
        }
        format!("{whole},{fraction:0places$}")
    } else {
        cardinal(tokens)?.to_string()
    };
    Some(format!("{sign}{number}"))
}

fn decimal_digits(word: &str) -> bool {
    digit(word).is_some() || word.bytes().all(|byte| byte.is_ascii_digit())
}

fn digit(word: &str) -> Option<char> {
    if let [digit @ b'0'..=b'9'] = word.as_bytes() {
        return Some(char::from(*digit));
    }
    small(word)
        .filter(|&v| v < 10)
        .map(|v| char::from(b'0' + v as u8))
}

#[derive(Clone, Copy)]
struct Unit {
    symbol: &'static str,
    length: bool,
}

fn unit(word: &str) -> Option<Unit> {
    let (symbol, length) = match word {
        "мм" | "миллиметр" | "миллиметра" | "миллиметров" => {
            ("мм", true)
        }
        "см" | "сантиметр" | "сантиметра" | "сантиметров" => {
            ("см", true)
        }
        "м" | "метр" | "метра" | "метров" => ("м", true),
        "мкм" | "микрометр" | "микрометра" | "микрометров" => {
            ("мкм", true)
        }
        "мл" | "миллилитр" | "миллилитра" | "миллилитров" => {
            ("мл", false)
        }
        "л" | "литр" | "литра" | "литров" => ("л", false),
        "мг" | "миллиграмм" | "миллиграмма" | "миллиграммов" => {
            ("мг", false)
        }
        "мкг" | "микрограмм" | "микрограмма" | "микрограммов" => {
            ("мкг", false)
        }
        "г" | "грамм" | "грамма" | "граммов" => ("г", false),
        "кг" | "килограмм" | "килограмма" | "килограммов" => {
            ("кг", false)
        }
        "процент" | "процента" | "процентов" => ("%", false),
        _ => return None,
    };
    Some(Unit { symbol, length })
}

fn following_unit(text: &str, tokens: &[Token], end: usize) -> Option<(usize, Unit)> {
    let next = tokens.get(end)?;
    if next_to(text, &tokens[end - 1], next) && !attached(text, next) {
        unit(&next.word).map(|unit| (end + 1, unit))
    } else {
        None
    }
}

/// Inside a multi-axis dimension, a recognizer pause comma before the final
/// length unit («47 на 35, мм») still denotes the measurement unit.
fn following_dimension_unit(
    text: &str,
    tokens: &[Token],
    end: usize,
    allow_comma_pause: bool,
) -> Option<(usize, Unit, bool)> {
    if let Some((end, unit)) = following_unit(text, tokens, end) {
        return Some((end, unit, false));
    }
    if !allow_comma_pause {
        return None;
    }
    let next = tokens.get(end)?;
    let gap = &text[tokens[end - 1].span.end..next.span.start];
    if comma_pause(gap) && !attached(text, next) {
        unit(&next.word)
            .filter(|unit| unit.length)
            .map(|unit| (end + 1, unit, true))
    } else {
        None
    }
}

/// Comparatives and spatial offsets following a length unit indicate a delta
/// («узел 5, на 2 мм меньше»), not a two-axis dimension.
fn delta_or_offset_follows(
    text: &str,
    tokens: &[Token],
    end: usize,
    paused: bool,
    size_cue: bool,
) -> bool {
    tokens.get(end).is_some_and(|next| {
        let gap = &text[tokens[end - 1].span.end..next.span.start];
        // Without any pause, «уже» can simply mean «already».
        (horizontal_space(gap) || comma_pause(gap))
            && (next.word != "уже" || paused || comma_pause(gap))
            && (matches!(
                next.word.as_str(),
                "больше"
                    | "меньше"
                    | "выше"
                    | "ниже"
                    | "шире"
                    | "уже"
                    | "длиннее"
                    | "короче"
                    | "глубже"
                    | "толще"
                    | "тоньше"
                    | "ближе"
                    | "дальше"
                    | "левее"
                    | "правее"
                    | "кпереди"
                    | "кзади"
                    | "латеральнее"
                    | "медиальнее"
                    | "краниальнее"
                    | "каудальнее"
            ) || (!size_cue
                && matches!(
                    next.word.as_str(),
                    "от" | "справа" | "слева" | "вправо" | "влево" | "вверх" | "вниз"
                )))
    })
}

fn preceded_by_range_preposition(text: &str, tokens: &[Token], start: usize) -> bool {
    start.checked_sub(1).is_some_and(|previous| {
        matches!(
            tokens[previous].word.as_str(),
            "с" | "со" | "до" | "от" | "на"
        ) && next_to(text, &tokens[previous], &tokens[start])
    })
}

fn sign_token(word: &str) -> bool {
    matches!(word, "+" | "-" | "−")
}

fn formula(
    text: &str,
    tokens: &[Token],
    start: usize,
    voice_punctuation: bool,
) -> Option<(usize, String)> {
    let (first_end, mut result) = formula_operand(text, tokens, start, voice_punctuation)?;
    let mut end = first_end;
    let mut uses_bare_times = false;
    let boundary = |c| super::is_line_break(c) || matches!(c, '.' | '!' | '?' | '…');
    let before = text[..tokens[start].span.start].trim_end_matches(horizontal_whitespace);
    let starts_at_boundary = before.is_empty() || before.ends_with(boundary);
    while let Some((symbol, next)) = formula_operator(text, tokens, end, end != first_end) {
        // Bare "на" is also a preposition. Require a standalone expression.
        if !uses_bare_times && tokens[end].word == "на" {
            if !starts_at_boundary {
                return None;
            }
            uses_bare_times = true;
        }
        let Some((next_end, value)) = formula_operand(text, tokens, next, voice_punctuation) else {
            if tokens[end].word == "получается" {
                break;
            }
            return None;
        };
        result.push(' ');
        result.push(symbol);
        result.push(' ');
        result.push_str(&value);
        end = next_end;
    }
    let standalone_operand = end == first_end;
    if standalone_operand && (!starts_at_boundary || !result.contains('/')) {
        return None;
    }
    if uses_bare_times || standalone_operand {
        let after = text[tokens[end - 1].span.end..].trim_start_matches(horizontal_whitespace);
        let spoken_end = voice_punctuation
            && tokens.get(end).is_some_and(|token| {
                token.word == "точка"
                    && next_to(text, &tokens[end - 1], token)
                    && text[token.span.end..]
                        .trim_matches(horizontal_whitespace)
                        .chars()
                        .all(boundary)
            });
        if !after.is_empty() && !after.starts_with(boundary) && !spoken_end {
            return None;
        }
    }
    Some((end, result))
}

fn formula_operand(
    text: &str,
    tokens: &[Token],
    start: usize,
    voice_punctuation: bool,
) -> Option<(usize, String)> {
    let first = tokens.get(start)?;
    let (sign, start) = if sign_token(&first.word) {
        let next = tokens.get(start + 1)?;
        if first.span.end != next.span.start || !next.word.starts_with(|c: char| c.is_ascii_digit())
        {
            return None;
        }
        (first.word.as_str(), start + 1)
    } else {
        ("", start)
    };
    let word = &tokens.get(start)?.word;
    let (end, mut value) = if written_fraction(word) {
        (start + 1, word.clone())
    } else {
        if !number_word(word) {
            return None;
        }
        let mut end = operand_end(
            text,
            tokens,
            start,
            |word| number_word(word) && !matches!(word, "плюс" | "минус"),
            voice_punctuation,
        );
        if tokens.get(end).is_some_and(|next| {
            fraction_denominator(&next.word).is_some() && next_to(text, &tokens[end - 1], next)
        }) {
            end += 1;
        }
        let operand = &tokens[start..end];
        let value = parse_number(operand).or_else(|| spoken_fraction(operand))?;
        (end, value)
    };
    let last = &tokens[end - 1];
    if (attached_right(text, last) && !text[last.span.end..].starts_with('−'))
        || unsupported_fraction(text, tokens, end)
        || following_unit(text, tokens, end).is_some()
    {
        return None;
    }
    value.insert_str(0, sign);
    Some((end, value))
}

fn formula_operator(
    text: &str,
    tokens: &[Token],
    start: usize,
    in_chain: bool,
) -> Option<(char, usize)> {
    let operator = tokens.get(start)?;
    let gap = &text[tokens[start - 1].span.end..operator.span.start];
    if matches!(operator.word.as_str(), "+" | "−" | "×" | "÷" | "=")
        && gap.chars().all(horizontal_whitespace)
    {
        let right = tokens.get(start + 1)?;
        let after = &text[operator.span.end..right.span.start];
        return after
            .chars()
            .all(horizontal_whitespace)
            .then_some((operator.word.chars().next()?, start + 1));
    }
    let word = operator.word.as_str();
    let takes_na = matches!(word, "умножить" | "делить" | "поделить" | "разделить");
    let accepts_pause = takes_na || in_chain && matches!(word, "равно" | "получается");
    if !(horizontal_space(gap) || accepts_pause && comma_pause(gap)) {
        return None;
    }
    let symbol = match word {
        "плюс" => '+',
        "минус" => '−',
        "на" => '×',
        "равно" => '=',
        "получается" if in_chain => '=',
        "умножить" => '×',
        "делить" | "поделить" | "разделить" => '÷',
        _ => return None,
    };
    let next = if takes_na {
        let preposition = tokens.get(start + 1)?;
        if preposition.word != "на" || !next_to(text, operator, preposition) {
            return None;
        }
        start + 2
    } else {
        start + 1
    };
    let right = tokens.get(next)?;
    axis_starts_after(text, &tokens[next - 1], right).then_some((symbol, next))
}

fn written_fraction(text: &str) -> bool {
    let text = text.strip_prefix(['+', '−', '-']).unwrap_or(text);
    text.split_once('/')
        .is_some_and(|(numerator, denominator)| {
            !numerator.is_empty()
                && numerator.bytes().all(|byte| byte.is_ascii_digit())
                && denominator.bytes().all(|byte| byte.is_ascii_digit())
                && denominator.bytes().any(|byte| byte != b'0')
        })
}

fn fraction_denominator(word: &str) -> Option<u8> {
    Some(match word {
        "вторая" | "вторых" => 2,
        "третья" | "третьих" | "треть" | "трети" | "третей" => 3,
        "четвёртая" | "четвертая" | "четвёртых" | "четвертых" | "четверть" | "четверти"
        | "четвертей" => 4,
        "пятая" | "пятых" => 5,
        "шестая" | "шестых" => 6,
        "седьмая" | "седьмых" => 7,
        "восьмая" | "восьмых" => 8,
        "девятая" | "девятых" => 9,
        _ => return None,
    })
}

fn spoken_fraction(tokens: &[Token]) -> Option<String> {
    let (ending, numerator) = tokens.split_last()?;
    let denominator = fraction_denominator(&ending.word)?;
    let numerator = parse_number(numerator)?;
    let magnitude = numerator.parse::<i64>().ok()?.unsigned_abs();
    let last_digit = if (11..=14).contains(&(magnitude % 100)) {
        0
    } else {
        magnitude % 10
    };
    let agrees = match ending.word.as_str() {
        "трети" | "четверти" => (2..=4).contains(&last_digit),
        "третей" | "четвертей" => last_digit != 1 && !(2..=4).contains(&last_digit),
        word => (word.ends_with(['я', 'ь'])) == (last_digit == 1),
    };
    agrees.then(|| format!("{numerator}/{denominator}"))
}

fn dimension_cue(text: &str, tokens: &[Token], start: usize) -> bool {
    start.checked_sub(1).is_some_and(|previous| {
        matches!(
            tokens[previous].word.as_str(),
            "размер" | "размеры" | "размером" | "размерами"
        ) && dimension_cue_gap(text, &tokens[previous], &tokens[start])
    })
}

fn dimension_cue_gap(text: &str, left: &Token, right: &Token) -> bool {
    text[left.span.end..right.span.start]
        .chars()
        .all(|c| c == ':' || horizontal_whitespace(c))
}

fn dimension_cue_with_descriptor(text: &str, tokens: &[Token], start: usize) -> bool {
    dimension_cue(text, tokens, start)
        || start.checked_sub(1).is_some_and(|previous| {
            let descriptor = &tokens[previous];
            descriptor.word.chars().count() > 2
                && descriptor.word.chars().all(char::is_alphabetic)
                && !number_word(&descriptor.word)
                && dimension_cue(text, tokens, previous)
                && dimension_cue_gap(text, descriptor, &tokens[start])
        })
}

pub(crate) fn has_size_cue_before_transition(prefix: &str) -> bool {
    let tokens = tokenize(prefix, false);
    tokens.last().is_some_and(|preposition| {
        matches!(preposition.word.as_str(), "с" | "со")
            && horizontal_space(&prefix[preposition.span.end..])
            && dimension_cue_with_descriptor(prefix, &tokens, tokens.len() - 1)
    })
}

fn dimension(
    text: &str,
    tokens: &[Token],
    start: usize,
    voice_punctuation: bool,
) -> Option<(usize, String)> {
    // The recognizer can detach a unary minus from the first axis.
    if text[..tokens[start].span.start]
        .trim_end_matches(horizontal_whitespace)
        .ends_with(['-', '−', '–'])
    {
        return None;
    }
    // A rejected longer or mixed-unit chain must not become a valid suffix.
    if start >= 2
        && dimension_separator(&tokens[start - 1].word)
        && (axis_starts_after(text, &tokens[start - 1], &tokens[start])
            || comma_pause(&text[tokens[start - 1].span.end..tokens[start].span.start]))
        && (next_to(text, &tokens[start - 2], &tokens[start - 1])
            || comma_pause(&text[tokens[start - 2].span.end..tokens[start - 1].span.start]))
        && (number_word(&tokens[start - 2].word)
            || unit(&tokens[start - 2].word).is_some()
            || fraction_word(&tokens[start - 2].word))
    {
        return None;
    }
    let mut cursor = start;
    let mut values = Vec::with_capacity(3);
    let mut common_unit = None;
    let mut has_joined_axis = false;
    let mut from_to = false;
    let mut first_separator_is_spoken = false;
    let mut first_axis_has_unit = false;
    let mut comma_pause_in_chain = false;
    let mut pause_before_first_separator = false;
    let mut last_has_unit;
    loop {
        let end = operand_end(text, tokens, cursor, number_word, voice_punctuation);
        let last = &tokens[end - 1];
        let joined_start = cursor > start && joined_axis(&tokens[cursor - 1], &tokens[cursor]);
        let joined_fraction = end - cursor >= 2 && joined_decimal(&tokens[end - 2], last);
        has_joined_axis |= joined_start;
        if unsupported_fraction(text, tokens, end)
            || attached_right(text, last)
            || (!joined_start && !joined_fraction && attached_left(text, last))
        {
            return None;
        }
        let value = parse_number(&tokens[cursor..end])?;
        if value.starts_with(['-', '+']) {
            return None;
        }
        values.push(value);
        cursor = end;
        last_has_unit = false;
        if let Some((end, next_unit, paused)) =
            following_dimension_unit(text, tokens, cursor, values.len() >= 2)
        {
            if !next_unit.length
                || common_unit.is_some_and(|unit: Unit| unit.symbol != next_unit.symbol)
            {
                return None;
            }
            comma_pause_in_chain |= paused;
            common_unit = Some(next_unit);
            last_has_unit = true;
            cursor = end;
        }
        if let Some(separator) = tokens
            .get(cursor)
            .filter(|token| dimension_separator(&token.word))
        {
            let gap = &text[tokens[cursor - 1].span.end..separator.span.start];
            if !horizontal_space(gap) {
                // A pause comma before «на» is accepted only when the chain
                // ends in a single explicit length unit and is not a delta or
                // range phrase («узел 5, на 2 мм меньше», «до 5, на 2 мм»).
                let comma_allowed = separator.word == "на"
                    && !from_to
                    && common_unit.is_none()
                    && comma_pause(gap)
                    && !preceded_by_range_preposition(text, tokens, start)
                    && (values.len() == 1 || (values.len() == 2 && first_separator_is_spoken));
                if !comma_allowed {
                    // A fourth axis or a paused continuation after a unit
                    // invalidates the whole chain, including the parsed prefix.
                    if comma_pause(gap)
                        && tokens.get(cursor + 1).is_some_and(|next| {
                            number_word(&next.word)
                                && (axis_starts_after(text, separator, next)
                                    || comma_pause(&text[separator.span.end..next.span.start]))
                        })
                    {
                        return None;
                    }
                    break;
                }
                pause_before_first_separator |= values.len() == 1;
                comma_pause_in_chain = true;
            }
            if values.len() == 3 {
                return None;
            }
            if values.len() == 1 {
                first_axis_has_unit = last_has_unit;
                first_separator_is_spoken = separator.word == "на";
                from_to = first_separator_is_spoken
                    && start.checked_sub(1).is_some_and(|previous| {
                        matches!(tokens[previous].word.as_str(), "с" | "со")
                            && next_to(text, &tokens[previous], &tokens[start])
                    });
            }
            let next = tokens.get(cursor + 1)?;
            let after_sep_gap = &text[separator.span.end..next.span.start];
            let starts_after = axis_starts_after(text, separator, next)
                || (separator.word == "на"
                    && !from_to
                    && common_unit.is_none()
                    && comma_pause(after_sep_gap)
                    && !preceded_by_range_preposition(text, tokens, start));
            if !number_word(&next.word) || !starts_after {
                return None;
            }
            if !axis_starts_after(text, separator, next) {
                comma_pause_in_chain = true;
            }
            cursor += 1;
        } else {
            break;
        }
    }
    let size_cue = if from_to {
        dimension_cue_with_descriptor(text, tokens, start - 1)
    } else {
        dimension_cue(text, tokens, start)
    };
    // A pause can separate two clauses («датчик 35, на 7 мм приподняли…»).
    let possible_clause = pause_before_first_separator
        && start > 0
        && !matches!(
            tokens[start - 1].word.as_str(),
            "площадь" | "площади" | "площадью"
        )
        && tokens
            .get(cursor)
            .is_some_and(|next| next_to(text, &tokens[cursor - 1], next));
    let ambiguous_pair = last_has_unit
        && first_separator_is_spoken
        && values.len() == 2
        && !first_axis_has_unit
        && {
            let cue = dimension_cue_with_descriptor(text, tokens, start);
            (possible_clause && !cue)
                || delta_or_offset_follows(text, tokens, cursor, comma_pause_in_chain, cue)
        };
    if values.len() < 2
        || ambiguous_pair
        || (from_to && (values.len() == 2 || !size_cue))
        || (comma_pause_in_chain && (!last_has_unit || preceded_by_range_preposition(text, tokens, start)))
        || (common_unit.is_some() && !last_has_unit)
        // A joined token needs an explicit length unit in the same chain.
        || (common_unit.is_none() && (has_joined_axis || !size_cue))
    {
        return None;
    }
    let mut result = values.join(" х ");
    if let Some(unit) = common_unit {
        result.push(' ');
        result.push_str(unit.symbol);
    }
    Some((cursor, result))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(numbers: bool, dimensions: bool) -> RussianNumbers {
        RussianNumbers {
            enabled: true,
            voice_punctuation: false,
            normalize_numbers: numbers,
            normalize_dimensions: dimensions,
            normalize_formulas: false,
            separate_formulas: false,
            language: Some("ru".into()),
        }
    }

    fn assert_cases(step: &RussianNumbers, cases: &[(&str, &str)]) {
        for (input, expected) in cases {
            let output = step.apply(input);
            assert_eq!(&output, expected, "{input}");
            assert_eq!(step.apply(&output), output, "idempotence: {input}");
        }
    }

    #[test]
    fn formats_strict_cardinals_and_signed_values() {
        assert_cases(
            &step(true, false),
            &[
                ("тридцать пять", "35"),
                ("Сто двадцать три узла", "123 узла"),
                ("одна тысяча двести тридцать четыре", "1234"),
                ("два миллиона три тысячи семь", "2003007"),
                ("тысяча один", "1001"),
                ("миллиард двести миллионов", "1200000000"),
                ("ноль и нуль", "0 и 0"),
                ("минус сорок два", "-42"),
                ("плюс пять", "+5"),
                ("два образца, затем три", "2 образца, затем 3"),
                ("пятно пять миллиметров", "пятно 5 мм"),
                ("вторник, пятница: двадцать", "вторник, пятница: 20"),
            ],
        );
    }

    #[test]
    fn decimal_literals_require_digits_on_both_sides_of_a_single_separator() {
        for word in ["12", "0.5", "10,25"] {
            assert!(literal(word), "{word}");
        }
        for word in ["", ".5", "5,", "1..2", "1,2.3", "1a2", "1х2"] {
            assert!(!literal(word), "{word}");
        }
    }

    #[test]
    fn voice_commands_leave_the_same_decimal_digits_after_cleanup() {
        use crate::formatter::format_transcription_with_config_value;

        for remove_duplicates in [true, false] {
            let config = serde_json::json!({"language": "ru", "text_formatting": {
                "voice_punctuation": true, "normalize_russian_numbers": true,
                "remove_duplicates": remove_duplicates, "punctuation_mode": "none",
                "capitalize_sentences": false
            }});
            for (input, expected) in [
                ("ноль запятая ноль ноль пять запятая далее", "0,005, далее"),
                ("минус один запятая пять пять запятая далее", "-1,55, далее"),
                ("запятая один запятая пять пять", ", 1,55"),
                (
                    "ноль запятая ноль пять ноль пять ноль пять запятая",
                    "0,050505,",
                ),
                ("один запятая два запятая три", "один, два, три"),
            ] {
                assert_eq!(
                    format_transcription_with_config_value(&config, input),
                    expected,
                    "{input}, dedupe={remove_duplicates}"
                );
            }
        }
    }

    #[test]
    fn voice_spoken_comma_after_formula_keeps_the_first_operands_precision() {
        let config = serde_json::json!({"language": "ru", "text_formatting": {
            "voice_punctuation": true, "normalize_formulas": true,
            "punctuation_mode": "none", "capitalize_sentences": false
        }});
        for (input, expected) in [
            (
                "ноль запятая ноль ноль пять плюс два запятая далее",
                "0,005 + 2, далее",
            ),
            (
                "ноль запятая ноль ноль пять плюс два запятая пять запятая далее",
                "0,005 + 2,5, далее",
            ),
        ] {
            assert_eq!(
                crate::formatter::format_transcription_with_config_value(&config, input),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn voice_commands_bound_dimensions_and_explicit_formula_operands() {
        let dimensions = RussianNumbers {
            voice_punctuation: true,
            ..step(false, true)
        };
        let formulas = RussianNumbers {
            voice_punctuation: true,
            normalize_formulas: true,
            ..step(false, false)
        };
        assert_cases(
            &dimensions,
            &[
                (
                    "размер два на три запятая далее",
                    "размер 2 х 3 запятая далее",
                ),
                (
                    "размер два на три запятая пять запятая далее",
                    "размер 2 х 3,5 запятая далее",
                ),
                (
                    "минус два на три мм запятая далее",
                    "минус два на три мм запятая далее",
                ),
                ("- 5 на 7 мм", "- 5 на 7 мм"),
                ("− 5 на 7 мм", "− 5 на 7 мм"),
            ],
        );
        assert_cases(
            &formulas,
            &[
                ("два плюс три запятая далее", "2 + 3 запятая далее"),
                (
                    "два плюс три запятая пять запятая далее",
                    "2 + 3,5 запятая далее",
                ),
                ("два на три точка", "2 × 3 точка"),
                ("два на три точка зрения", "два на три точка зрения"),
                ("два на три дня", "два на три дня"),
            ],
        );
        let input = "размер два на три запятая далее";
        assert_eq!(step(false, true).apply(input), input);
        assert_eq!(
            step(true, false).apply("ноль запятая пять запятая"),
            "ноль запятая пять запятая"
        );
    }

    #[test]
    fn explicit_decimal_grammar_preserves_place_value() {
        assert_cases(
            &step(true, false),
            &[
                ("восемь целых пять десятых", "8,5"),
                ("одна целая пять сотых", "1,05"),
                ("ноль целых семь тысячных", "0,007"),
                ("тридцать пять сотых", "0,35"),
                ("ноль запятая восемь", "0,8"),
                ("ноль запятая ноль пять", "0,05"),
                ("минус две целых двадцать пять сотых", "-2,25"),
                ("восемь запятая двадцать пять", "8,25"),
                ("ноль запятая 05", "0,05"),
                ("минус ноль запятая пять", "-0,5"),
                ("8,8 мм", "8,8 мм"),
                ("8.8 миллиметров", "8.8 мм"),
            ],
        );
    }

    #[test]
    fn measurements_preserve_place_value_across_scale_and_unit_changes() {
        assert_cases(
            &step(true, false),
            &[
                ("триста пятьдесят шесть микрометров", "356 мкм"),
                ("четыреста шестьдесят девять граммов", "469 г"),
                ("пятьсот семьдесят литров", "570 л"),
                ("шестьсот восемьдесят тысяч семьсот девяносто", "680790"),
                ("восемьсот одиннадцать тысяч девятьсот двенадцать", "811912"),
                ("тринадцать тысяч четырнадцать", "13014"),
                ("пятнадцать тысяч шестнадцать", "15016"),
                (
                    "семнадцать миллионов восемнадцать тысяч девятнадцать",
                    "17018019",
                ),
                ("ноль запятая десять", "0,10"),
                ("тысяча ноль", "тысяча ноль"),
                ("пять\nлитров", "5\nлитров"),
                ("пять граммов-сил", "5 граммов-сил"),
            ],
        );
    }

    #[test]
    fn explicit_decimals_keep_leading_zeroes_signs_and_precision_limits() {
        assert_cases(
            &step(true, false),
            &[
                ("-2 запятая пять", "-2,5"),
                ("-два", "-два"),
                ("(−2 запятая ноль три)", "(−2,03)"),
                ("метка А-2 запятая пять", "метка А-2 запятая пять"),
                ("ноль, запятая ноль, ноль, семь", "0,007"),
                ("два запятая, ноль, три", "2,03"),
                ("два запятая, три, четыре", "2,3, 4"),
                ("один запятая 012345678", "1,012345678"),
                ("один запятая 0123456789", "один запятая 0123456789"),
            ],
        );
    }

    #[test]
    fn formula_fractions_require_grammatical_agreement_and_expression_context() {
        let formulas = RussianNumbers {
            normalize_formulas: true,
            ..step(false, false)
        };
        assert_cases(
            &formulas,
            &[
                ("одна вторая плюс две трети", "1/2 + 2/3"),
                ("1/2 плюс две трети", "1/2 + 2/3"),
                ("три четверти минус две пятых", "3/4 − 2/5"),
                ("одна шестая плюс три седьмых", "1/6 + 3/7"),
                ("пять восьмых минус две девятых", "5/8 − 2/9"),
                ("две третья", "две третья"),
                ("одна четвертых", "одна четвертых"),
                ("осталась одна треть пути", "осталась одна треть пути"),
                ("три пятых метра", "три пятых метра"),
            ],
        );
    }

    #[test]
    fn dimension_chains_never_salvage_a_suffix_or_cross_a_clause() {
        let dimensions = step(false, true);
        for input in [
            "толщина от 4 см на 3 на 5 мм",
            "длина одна четверть на 5 на 7 мм",
            "длина блока сейчас одна четверть на 5 на 7 мм",
            "размер 2 на 3 с половиной мм",
            "размер 2 на 3-летнего ребёнка",
            "размер 8 на9а мм",
            "размер 8 нах9 мм",
            "до 2 на 3, мм",
            "8, x 9 мм",
            "8 x, 9 мм",
            "изменили толщину с 2 на 3 на 4 мм",
        ] {
            assert_eq!(dimensions.apply(input), input, "{input}");
        }
        assert_cases(
            &dimensions,
            &[
                (
                    "размер блока с 2 на 3 на 4 мм",
                    "размер блока с 2 х 3 х 4 мм",
                ),
                ("8 на 9 мм, на столе", "8 х 9 мм, на столе"),
                ("8 на 9 мм. На 2 мм больше", "8 х 9 мм. На 2 мм больше"),
                ("8, на 9 мм проверено", "8 х 9 мм проверено"),
                ("8 x 9 мм меньше", "8 х 9 мм меньше"),
                ("8 мм на 9 мм меньше", "8 х 9 мм меньше"),
                ("8 на 9 на 10 мм меньше", "8 х 9 х 10 мм меньше"),
            ],
        );
    }

    #[test]
    fn formula_and_dimension_controls_do_not_override_each_other() {
        let mut formulas = RussianNumbers {
            normalize_formulas: true,
            ..step(false, false)
        };
        let input = "два плюс три. четыре плюс пять";
        assert_eq!(formulas.apply(input), "2 + 3. 4 + 5");
        assert_eq!(formulas.apply("два на три мм"), "два на три мм");
        formulas.separate_formulas = true;
        assert_eq!(formulas.apply(input), "2 + 3\n4 + 5");
        formulas.normalize_formulas = false;
        formulas.normalize_numbers = true;
        assert_eq!(formulas.apply("2 + 3. 4 + 5"), "2 + 3. 4 + 5");

        let spoken = "два плюс три";
        assert!(repetition_spans(spoken, false, false).is_empty());
        assert!(repetition_spans("стол на два места", true, true).is_empty());
        let spans = repetition_spans(spoken, false, true);
        assert_eq!(
            crate::text_protection::apply(spoken, spans, |s| s.replace("два", "2")),
            spoken
        );
        assert_eq!(step(true, false).apply("один запятая0, пять"), "1,0, 5");
    }

    #[test]
    fn size_transition_requires_an_actual_descriptor_and_word_boundary() {
        for prefix in ["размер с ", "размер блока со ", "размеры узла с\t"]
        {
            assert!(has_size_cue_before_transition(prefix), "{prefix}");
        }
        for prefix in [
            "год с ",
            "размер с",
            "размеры из ",
            "размер на с ",
            "размер три с ",
            "размер A12 с ",
            "размер\nблока с ",
        ] {
            assert!(!has_size_cue_before_transition(prefix), "{prefix}");
        }
    }

    #[test]
    fn size_cues_distinguish_joined_axes_from_transitions_and_offsets() {
        let dimensions = step(false, true);
        assert_cases(
            &dimensions,
            &[
                ("размер 8 на9 мм", "размер 8 х 9 мм"),
                (
                    "размер блока 35, на 7 мм проверен",
                    "размер блока 35 х 7 мм проверен",
                ),
                ("8 на 9, на 10 мм", "8 х 9 х 10 мм"),
                (
                    "площадь 35, на 7 мм проверена",
                    "площадь 35 х 7 мм проверена",
                ),
            ],
        );
        for input in [
            "размер 8 на9 на 10",
            "датчик 35, на 7 мм приподняли",
            "датчик 35 на 7 мм ниже",
            "с 35 на 7 мм",
            "от 35 на, 7 мм",
            "35 на 7. Миллиметров",
            "35 на 7, мм-сек",
            "размер 8 мм на 9 мм, на 10 мм",
            "размер 8 мм на, 9 мм",
            "размер 8 на 9 мм, на 10 см",
            "размер 8 x 9, на 10 мм",
        ] {
            assert_eq!(dimensions.apply(input), input, "{input}");
        }
    }

    #[test]
    fn abbreviates_units_without_converting_values() {
        assert_cases(
            &step(true, false),
            &[
                ("пять миллиграммов", "5 мг"),
                ("одна целая пять десятых миллилитра", "1,5 мл"),
                ("двадцать процентов", "20 %"),
                ("сорок два микрограмма", "42 мкг"),
                ("два килограмма", "2 кг"),
            ],
        );
    }

    #[test]
    fn dimensions_work_independently_of_general_numbers() {
        assert_cases(
            &step(false, true),
            &[
                (
                    "размерами тридцать пять на тридцать пять миллиметров",
                    "размерами 35 х 35 мм",
                ),
                ("узел восемь на восемь миллиметров", "узел 8 х 8 мм"),
                ("35 на 35 мм", "35 х 35 мм"),
                ("размер 0 запятая007 на 2 мм", "размер 0,007 х 2 мм"),
                ("размер 2 на 0 запятая007 мм", "размер 2 х 0,007 мм"),
                ("8,8 на 9,1 на 10 мм", "8,8 х 9,1 х 10 мм"),
                (
                    "одна целая пять десятых на две целых пять десятых сантиметра",
                    "1,5 х 2,5 см",
                ),
                ("размер: восемь на восемь", "размер: 8 х 8"),
                ("три миллиметра на четыре миллиметра", "3 х 4 мм"),
                ("35 x 35 см", "35 х 35 см"),
                ("35 × 35 см", "35 х 35 см"),
                (
                    "пять и шесть, размером два на три метра",
                    "пять и шесть, размером 2 х 3 м",
                ),
                ("на площади 47 на 35 мм", "на площади 47 х 35 мм"),
                ("на площади 47, на 35 мм", "на площади 47 х 35 мм"),
                ("на площади 47 на 35, мм", "на площади 47 х 35 мм"),
                ("на площади 47 на, 35 мм", "на площади 47 х 35 мм"),
                ("на площади 47, на 35, миллиметров", "на площади 47 х 35 мм"),
            ],
        );
    }

    #[test]
    fn pause_commas_in_dimensions_preserve_deltas_and_ranges() {
        for input in [
            "узел 5, на 2 мм меньше",
            "участок 12, на 3 см шире",
            "снизился до 5, на 2 мм",
            "вырос от 5, на 2 мм",
            "размер 47, на 35",
            "узел 5, мм",
            "8 на, 8 на 8 на 8 мм",
            "8, на 8 на 8 на 8 мм",
        ] {
            assert_eq!(step(false, true).apply(input), input, "{input}");
        }
    }

    #[test]
    fn never_invents_dimensions_from_decimals_or_other_uses_of_na() {
        for input in [
            "8,8 мм",
            "восемь целых восемь десятых миллиметра",
            "три на четыре этаже",
            "пять на пять",
            "два на три процента",
            "два на три миллилитра",
            "восемь на восемь на восемь на восемь мм",
            "восемь мм на два см",
            "минус восемь на восемь мм",
            "-8 на 8 мм",
            "два на три дня",
            "версия 1.2.3 на четыре мм",
            "10:35 на пять мм",
            "два см на три образца",
            "восемь с половиной на три на четыре мм",
            "один и четверть на три на четыре мм",
            "размер 1 запятая007abc на 2 мм",
        ] {
            assert_eq!(step(false, true).apply(input), input, "{input}");
        }
    }

    #[test]
    fn ambiguous_or_unsupported_numeric_phrases_are_preserved_whole() {
        for input in [
            "один два три",
            "двадцать тридцать",
            "сто сто",
            "двадцать третьего ноября",
            "две тысячи двадцать первого года",
            "ноль пять",
            "тысячи",
            "две тысячи миллион",
            "два с половиной",
            "пять целых",
            "одна целая пятнадцать десятых",
            "двадцать пять сотен",
            "пять-шесть",
            "двадцать пять-тридцать",
            "8...9 мм",
            "1 000 миллиметров",
            "версия 1.2.3",
            "пять/шесть",
            "код восемь восемь",
            "сто ноль",
        ] {
            assert_eq!(step(true, true).apply(input), input, "{input}");
        }
    }

    #[test]
    fn preserves_technical_text_and_statement_boundaries() {
        assert_cases(
            &step(true, true),
            &[
                (
                    "`тридцать пять на тридцать пять мм` и пять мм",
                    "`тридцать пять на тридцать пять мм` и 5 мм",
                ),
                (
                    "https://test/пять файл_пять a@пять.рф",
                    "https://test/пять файл_пять a@пять.рф",
                ),
                ("двадцать\nпять", "20\n5"),
                ("двадцать\u{2028}пять", "20\u{2028}5"),
                ("двадцать\u{2029}пять", "20\u{2029}5"),
                ("0, запятая,\u{2028}5", "0, запятая,\u{2028}5"),
                ("двадцать. Пять", "20. 5"),
                ("модель T2 пять", "модель T2 5"),
            ],
        );
    }

    #[test]
    fn opt_in_and_language_gate_are_obeyed() {
        let input = "восемь на восемь миллиметров";
        let mut disabled = step(true, true);
        disabled.enabled = false;
        assert_eq!(disabled.apply(input), input);
        assert_eq!(step(false, false).apply(input), input);
        for language in [None, Some("en"), Some("uk"), Some("ru-RU")] {
            let mut step = step(true, true);
            step.language = language.map(str::to_owned);
            assert_eq!(step.apply(input), input);
        }
        let mut auto = step(true, true);
        auto.language = Some("auto".into());
        assert_eq!(auto.apply(input), "8 х 8 мм");
    }

    #[test]
    fn spoken_measurements_keep_their_abbreviated_unit() {
        for text in [
            "тридцать пять ",
            "ПЯТЬ\t",
            "полторы тысячи ",
            "семь десятых ",
            "8,8 ",
        ] {
            assert!(preceded_by_number(text), "{text}");
        }
        for text in [
            "",
            " ",
            "думаю ",
            "пять. ",
            "пять, ",
            "данные_5 ",
            "пять-шесть ",
        ] {
            assert!(!preceded_by_number(text), "{text}");
        }
    }

    #[test]
    fn dimension_protection_keeps_repeated_axes_and_mixed_units() {
        for chain in [
            "тридцать пять на тридцать пять на тридцать пять миллиметров",
            "восемь на восемь на восемь на восемь мм",
            "два миллиметра на три сантиметра",
            "два на два на два",
            "8 на9 мм",
            "8,8 x 8,8 × 8,8 мм",
        ] {
            let text = format!("размеры {chain}, проверено");
            let spans = repetition_spans(&text, true, false);
            assert_eq!(spans.len(), 1, "{text}");
            assert_eq!(&text[spans[0].clone()], chain, "{text}");
        }
        for text in [
            "я думаю что я думаю что",
            "на столе на столе на столе",
            "пять миллиметров и пять миллиметров",
            "два на столе и три на столе",
        ] {
            assert!(repetition_spans(text, true, false).is_empty(), "{text}");
        }
    }
}
