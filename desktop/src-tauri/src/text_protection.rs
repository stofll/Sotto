//! Text that automatic cleanup must preserve byte-for-byte.

use std::ops::Range;

use regex::Regex;
use std::sync::LazyLock;

// Protect ordinary email addresses, excluding surrounding prose punctuation.
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}\p{N}_%+\-]+(?:\.[\p{L}\p{N}_%+\-]+)*@[\p{L}\p{N}](?:[\p{L}\p{N}\-]*[\p{L}\p{N}])?(?:\.[\p{L}\p{N}](?:[\p{L}\p{N}\-]*[\p{L}\p{N}])?)*")
        .expect("valid email pattern")
});

// Speech language: numeric context separates the millimetre unit from hesitation.
static MILLIMETRES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b[0-9]+(?:/[0-9]+|(?:[.,][0-9]+)?(?:[–-][0-9]+(?:[.,][0-9]+)?)?)[ \t\u{00a0}\u{202f}]*(,[ \t\u{00a0}\u{202f}]*)?(мм)\b",
    )
    .expect("valid millimetre pattern")
});

// Speech language: the periods in these abbreviations belong to the expression.
static PUNCTUATED_ABBREVIATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:(?:до[ \t\u{00a0}\u{202f}]+)?н\.[ \t\u{00a0}\u{202f}]*э|т\.[ \t\u{00a0}\u{202f}]*[декнпч])\.",
    )
    .expect("valid abbreviation pattern")
});

// Ellipses between numbers can denote a range rather than a speech pause.
static NUMBER_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b[0-9]+(?:[.,][0-9]+)?[ \t]*(?:\.{3,}|…)[ \t]*[0-9]+(?:[.,][0-9]+)?\b")
        .expect("valid number range pattern")
});

/// Recognize backtick code spans/fences and whitespace-delimited technical tokens.
/// An unfinished code span is protected to the end while the user is typing.
pub(crate) fn code_spans(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != b'`' {
            cursor += 1;
            continue;
        }
        let escaped = bytes[..cursor]
            .iter()
            .rev()
            .take_while(|&&c| c == b'\\')
            .count()
            % 2
            == 1;
        let start = cursor;
        while cursor < bytes.len() && bytes[cursor] == b'`' {
            cursor += 1;
        }
        if escaped {
            continue;
        }
        let width = cursor - start;
        let line_start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let indent = &text[line_start..start];
        let fenced = width >= 3 && indent.len() <= 3 && indent.chars().all(|c| c == ' ');
        while cursor < bytes.len() {
            if bytes[cursor] != b'`' {
                cursor += 1;
                continue;
            }
            let close = cursor;
            while cursor < bytes.len() && bytes[cursor] == b'`' {
                cursor += 1;
            }
            let close_width = cursor - close;
            if fenced {
                let line_start = text[..close].rfind('\n').map_or(0, |i| i + 1);
                let indent = &text[line_start..close];
                let rest = text[cursor..].split('\n').next().unwrap_or_default();
                if close_width >= width
                    && indent.len() <= 3
                    && indent.chars().all(|c| c == ' ')
                    && rest.trim().is_empty()
                {
                    break;
                }
            } else if close_width == width {
                break;
            }
        }
        spans.push(start..cursor);
    }

    spans
}

pub(crate) fn technical_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = code_spans(text);
    spans.extend(EMAIL.find_iter(text).map(|m| m.range()));
    let mut offset = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        if part.contains(['/', '\\']) {
            protect_token(part, offset, &mut spans);
        } else {
            let mut component_offset = offset;
            for component in part.split_inclusive([',', ';', '!', '?', ':']) {
                protect_token(component, component_offset, &mut spans);
                component_offset += component.len();
            }
        }
        offset += part.len();
    }
    spans
}

pub(crate) fn cleanup_spans(text: &str) -> Vec<Range<usize>> {
    let mut spans = technical_spans(text);
    spans.extend(MILLIMETRES.captures_iter(text).map(|m| {
        // A pause comma remains subject to the punctuation setting.
        let group = if m.get(1).is_some() { 2 } else { 0 };
        m.get(group).expect("measurement capture").range()
    }));
    spans.extend(PUNCTUATED_ABBREVIATION.find_iter(text).map(|m| m.range()));
    spans.extend(NUMBER_RANGE.find_iter(text).map(|m| m.range()));
    spans
}

fn protect_token(part: &str, offset: usize, spans: &mut Vec<Range<usize>>) {
    let token = part.trim_matches(|c: char| c.is_whitespace() || ",;:!?()[]{}<>«»\"'".contains(c));
    let token = token.trim_end_matches('.');
    let path = token.contains(['/', '\\']);
    if token.contains('@') && !path {
        return;
    }
    let dotted = token.split_once('.').is_some_and(|(left, right)| {
        !left.is_empty()
            && !right.is_empty()
            && (token.chars().any(|c| c.is_ascii_alphabetic())
                || right.chars().all(|c| matches!(c, 'а'..='я' | 'ё' | '.')))
    });
    if !token.is_empty() && (path || token.contains('_') || dotted) {
        let start = offset + part.find(token).expect("trimmed substring");
        spans.push(start..start + token.len());
    }
}

/// Mask spans while running an existing whole-text step, preserving its sentence
/// context. Unique, uppercase word tokens survive case/space cleanup. If a step
/// damages a marker, discard that step's output instead of losing protected data.
pub(crate) fn apply(
    text: &str,
    spans: Vec<Range<usize>>,
    transform: impl FnOnce(&str) -> String,
) -> String {
    apply_tracking(text, spans, Vec::new(), transform).0
}

/// Like [`apply`], but also returns the updated byte ranges of `tracked` spans
/// after `transform` runs. Every non-empty range in `tracked` is protected
/// alongside `spans`, so its exact bytes survive untouched at its new offset.
pub(crate) fn apply_tracking(
    text: &str,
    spans: Vec<Range<usize>>,
    tracked: Vec<Range<usize>>,
    transform: impl FnOnce(&str) -> String,
) -> (String, Vec<Range<usize>>) {
    apply_with_offsets(text, spans, tracked, &mut Vec::new(), |s, _| transform(s))
}

/// Translate sorted positions emitted by a step back to the unmasked output.
/// A step must only report bytes it inserted outside protected markers.
pub(crate) fn apply_with_offsets(
    text: &str,
    mut spans: Vec<Range<usize>>,
    tracked: Vec<Range<usize>>,
    offsets: &mut Vec<usize>,
    transform: impl FnOnce(&str, &mut Vec<usize>) -> String,
) -> (String, Vec<Range<usize>>) {
    offsets.clear();
    spans.extend(tracked.iter().cloned());
    if spans.is_empty() {
        return (transform(text, offsets), tracked);
    }
    spans.sort_unstable_by_key(|span| span.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for span in spans.into_iter().filter(|span| !span.is_empty()) {
        if let Some(last) = merged.last_mut().filter(|last| last.end >= span.start) {
            last.end = last.end.max(span.end);
        } else {
            merged.push(span);
        }
    }
    if merged.is_empty() {
        return (transform(text, offsets), tracked);
    }
    let mut prefix = "\u{e000}SOTTO_PROTECTED_".to_string();
    while text.contains(&prefix) {
        prefix.push('_');
    }
    let mut masked = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut originals = Vec::with_capacity(merged.len());
    for (i, span) in merged.iter().enumerate() {
        let marker = format!("{prefix}{i}\u{e001}");
        masked.push_str(&text[cursor..span.start]);
        masked.push_str(&marker);
        originals.push((marker, &text[span.clone()]));
        cursor = span.end;
    }
    masked.push_str(&text[cursor..]);
    let result = transform(&masked, offsets);
    let mut placements = Vec::with_capacity(originals.len());
    for (idx, (marker, _)) in originals.iter().enumerate() {
        if result.matches(marker).count() != 1 {
            offsets.clear();
            return (text.to_string(), tracked);
        }
        let pos = result.find(marker).expect("checked single occurrence");
        placements.push((pos, idx));
    }
    placements.sort_unstable_by_key(|(pos, _)| *pos);
    let mut restored = String::with_capacity(result.len());
    let mut new_merged_starts = vec![0usize; merged.len()];
    let mut pos_cursor = 0;
    let mut pending = offsets.iter_mut().peekable();
    for (pos, idx) in placements {
        while let Some(offset) = pending.next_if(|offset| **offset < pos) {
            *offset = restored.len() + (*offset - pos_cursor);
        }
        restored.push_str(&result[pos_cursor..pos]);
        new_merged_starts[idx] = restored.len();
        let (marker, original) = &originals[idx];
        restored.push_str(original);
        pos_cursor = pos + marker.len();
    }
    for offset in pending {
        *offset = restored.len() + (*offset - pos_cursor);
    }
    restored.push_str(&result[pos_cursor..]);

    let updated_tracked = tracked
        .into_iter()
        .filter(|span| !span.is_empty())
        .filter_map(|span| {
            let idx = merged
                .iter()
                .position(|m| m.start <= span.start && span.end <= m.end)?;
            let rel = span.start - merged[idx].start;
            let new_start = new_merged_starts[idx] + rel;
            Some(new_start..(new_start + (span.end - span.start)))
        })
        .collect();
    (restored, updated_tracked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_nested_and_unfinished_code_without_losing_surrounding_context() {
        for text in [
            "до ``текст ` итогуу`` после",
            "до `код без закрытия",
            "```rs\nlet x = `данные`;\n````\nпосле",
        ] {
            let result = apply(text, technical_spans(text), |s| {
                s.replace("итогуу", "итогу")
            });
            assert_eq!(result, text);
        }
        let text = "до ``текст ` итогуу`` после итогуу";
        assert_eq!(
            apply(text, technical_spans(text), |s| s
                .replace("итогуу", "итогу")),
            "до ``текст ` итогуу`` после итогу"
        );
    }

    #[test]
    fn escaped_ticks_and_fences_only_protect_the_code_itself() {
        for (input, expected) in [
            (r"\`fix \`fix", r"\`ok \`ok"),
            (r"\\`fix` fix", r"\\`fix` ok"),
            ("fix `", "ok `"),
            (
                "fix\n   ```rs\nfix\n``\n    ```\nx```\n``` fix\nfix\n  ````\nfix",
                "ok\n   ```rs\nfix\n``\n    ```\nx```\n``` fix\nfix\n  ````\nok",
            ),
        ] {
            assert_eq!(
                apply(input, code_spans(input), |s| s.replace("fix", "ok")),
                expected,
                "{input:?}"
            );
        }
    }

    #[test]
    fn punctuation_and_unicode_offsets_do_not_hide_adjacent_prose() {
        let input = "тест:«тест.txt»,тест;тест_id!тест.Ещё тест";
        assert_eq!(
            apply(input, technical_spans(input), |s| s
                .replace("тест", "пример")),
            "пример:«тест.txt»,пример;тест_id!пример.Ещё пример"
        );
    }

    #[test]
    fn incomplete_fences_ignore_premature_closers_until_end_of_input() {
        for line in ["``", "    ```", "x```", "``` more"] {
            let text = format!("fix\n```rust\n{line}\nfix");
            let expected = format!("ok\n```rust\n{line}\nfix");
            assert_eq!(
                apply(&text, code_spans(&text), |s| s.replace("fix", "ok")),
                expected,
                "{line}"
            );
        }
        let text = "первое.затем .затем";
        assert_eq!(
            apply(text, technical_spans(text), |s| s.replace("затем", "потом")),
            "первое.затем .потом"
        );
    }

    #[test]
    fn markers_cannot_collide_with_input_or_disappear_silently() {
        let text = "\u{e000}SOTTO_PROTECTED_0\u{e001} `код`";
        assert_eq!(apply(text, technical_spans(text), str::to_string), text);
        assert_eq!(apply(text, technical_spans(text), |_| String::new()), text);
    }
}
