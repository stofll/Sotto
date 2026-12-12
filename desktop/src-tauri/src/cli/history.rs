use super::{Profile, Result};
use crate::query::{self, RetentionPolicy};
use clap::{value_parser, Arg, ArgMatches, Command};
use rusqlite::{functions::FunctionFlags, params_from_iter, types::Value as SqlValue};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

pub(super) fn command() -> Command {
    Command::new("history")
        .about("Read retained dictations, newest first")
        .arg(
            Arg::new("since")
                .long("since")
                .help("Inclusive Unix seconds or lookback, e.g. 7d or 12h"),
        )
        .arg(
            Arg::new("until")
                .long("until")
                .help("Exclusive Unix seconds")
                .value_parser(value_parser!(u64)),
        )
        .arg(
            Arg::new("search")
                .long("search")
                .value_parser(super::non_blank)
                .help("Literal substring in any text stage"),
        )
        .arg(
            Arg::new("model")
                .long("model")
                .value_parser(super::non_blank)
                .help("Exact transcription model ID"),
        )
        .arg(
            Arg::new("limit")
                .long("limit")
                .help("Number of rows (1-100)")
                .default_value("20")
                .value_parser(value_parser!(u32).range(1..=100)),
        )
}

fn since(value: &str) -> Result<f64> {
    let (number, scale) = match value.as_bytes().last() {
        Some(b'd') => (&value[..value.len() - 1], query::SECONDS_PER_DAY),
        Some(b'h') => (&value[..value.len() - 1], 3600),
        _ => return value.parse::<u64>().map(|n| n as f64).map_err(|_| "usage"),
    };
    let seconds = number
        .parse::<i64>()
        .ok()
        .filter(|n| *n > 0)
        .and_then(|n| n.checked_mul(scale))
        .ok_or("usage")?;
    Ok(query::unix_now().map_err(|_| "history_unavailable")? - seconds as f64)
}

#[derive(Serialize)]
struct Entry {
    id: i64,
    timestamp: f64,
    language: Option<String>,
    transcription_model: Option<String>,
    raw_text: String,
    formatted_text: String,
    final_text: String,
    truncated: bool,
}

pub(super) fn list(dir: Option<&PathBuf>, args: &ArgMatches) -> Result<Value> {
    let start = args
        .get_one::<String>("since")
        .map(|s| since(s))
        .transpose()?
        .unwrap_or(f64::MIN);
    let end = args.get_one::<u64>("until").map_or(f64::MAX, |t| *t as f64);
    let model = args.get_one::<String>("model").cloned();
    let search = args.get_one::<String>("search").map(|s| s.to_lowercase());
    if start >= end {
        return Err("usage");
    }
    let limit = *args.get_one::<u32>("limit").unwrap();
    let profile = Profile::load(dir)?;
    let entries =
        read(&profile, start, end, model, search, limit).map_err(|_| "history_unavailable")?;
    Ok(json!({"version":1, "entries":entries}))
}

fn version_suffix(suffix: &str) -> bool {
    // Examples include qwen3-asr-0.6b and gpt-4.1-mini-transcribe.
    let version = suffix.split(['-', '_']).next().unwrap_or_default();
    let number = version.strip_suffix('b').unwrap_or(version);
    !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())
}

// A compatible provider can accept an arbitrary string as the model ID.
// Preserve safe IDs exactly so that --model works on the returned value.
fn safe_model(id: &str) -> bool {
    id.len() <= 128
        && id.matches('/').count() <= 1
        && id.split('/').all(|part| {
            let lower = part.to_ascii_lowercase();
            part.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
                // Allow version components and English Whisper IDs, but do
                // not mistake a relative file name for an org/model pair.
                && lower.split('.').skip(1).all(|suffix| suffix == "en" || version_suffix(suffix))
                && !crate::redaction::suspicious_model(&lower)
                && !["hf_", "ghp_", "github_pat_", "sk_", "pk_", "rk_"]
                    .iter()
                    .any(|prefix| lower.starts_with(prefix))
        })
        && !crate::redaction::REDACT_PATTERNS
            .iter()
            .any(|pattern| pattern.is_match(id))
}

pub(super) fn safe_language(tag: &str) -> bool {
    if tag == "auto" {
        return true;
    }
    let mut parts = tag.split(['-', '_']);
    let code = parts.next().unwrap_or_default();
    tag.len() <= 35
        && matches!(code.len(), 2 | 3)
        && code.bytes().all(|c| c.is_ascii_alphabetic())
        && parts.all(|part| {
            (matches!(part.len(), 2 | 4) && part.bytes().all(|c| c.is_ascii_alphabetic()))
                || (part.len() == 3 && part.bytes().all(|c| c.is_ascii_digit()))
        })
}

fn read(
    profile: &Profile,
    start: f64,
    end: f64,
    model: Option<String>,
    search: Option<String>,
    limit: u32,
) -> rusqlite::Result<Vec<Entry>> {
    let mut conn = query::open_reader(&profile.database)?;
    // The History window searches a joined string that also includes the prompt.
    // CLI searches must match inside a single returned stage.
    conn.create_scalar_function(
        "sotto_text_matches",
        4,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let needle = ctx.get_raw(0).as_str()?;
            for index in 1..4 {
                if ctx.get_raw(index).as_str()?.to_lowercase().contains(needle) {
                    return Ok(true);
                }
            }
            Ok(false)
        },
    )?;
    let snapshot = conn.transaction()?;
    let policy = RetentionPolicy::from_config(&profile.config);
    let (base, mut params) = query::retained_filter(&snapshot, policy)?;
    params.extend([
        SqlValue::Real(start),
        end.into(),
        model.into(),
        search.into(),
        limit.into(),
    ]);
    let mut stmt = snapshot.prepare(&format!(
        "SELECT id, timestamp, language, transcription_model, raw_text, formatted_text, text
         FROM history WHERE {base} AND timestamp >= ?4 AND timestamp < ?5
         AND (?6 IS NULL OR transcription_model = ?6)
         AND (?7 IS NULL OR sotto_text_matches(?7, text, formatted_text, raw_text))
         ORDER BY timestamp DESC, id DESC LIMIT ?8"
    ))?;
    let rows = stmt.query_map(params_from_iter(params), |row| {
        let mut truncated = false;
        let mut clip = |index: usize| -> rusqlite::Result<String> {
            let mut s: String = row.get(index)?;
            if let Some((at, _)) = s.char_indices().nth(4000) {
                truncated = true;
                s.truncate(at);
            }
            Ok(s)
        };
        Ok(Entry {
            id: row.get(0)?,
            timestamp: row.get(1)?,
            language: row
                .get::<_, Option<String>>(2)?
                .filter(|s| safe_language(s)),
            transcription_model: row.get::<_, Option<String>>(3)?.filter(|s| safe_model(s)),
            raw_text: clip(4)?,
            formatted_text: clip(5)?,
            final_text: clip(6)?,
            truncated,
        })
    })?;
    rows.collect()
}

/// Read only selected originals from one snapshot. Missing/expired rows and
/// legacy rows without a source cannot be substituted with final text.
pub(super) fn originals(profile: &Profile, ids: &[i64]) -> Result<Vec<(Option<i64>, String)>> {
    let unavailable = |_| "history_unavailable";
    let mut conn = query::open_reader(&profile.database).map_err(unavailable)?;
    let snapshot = conn.transaction().map_err(unavailable)?;
    let (base, params) =
        query::retained_filter(&snapshot, RetentionPolicy::from_config(&profile.config))
            .map_err(unavailable)?;
    let mut stmt = snapshot
        .prepare(&format!(
            "SELECT raw_text FROM history WHERE {base} AND id = ?4"
        ))
        .map_err(unavailable)?;
    ids.iter()
        .map(|&id| {
            let id_param = SqlValue::Integer(id);
            let bindings = params_from_iter(params.iter().chain([&id_param]));
            let raw: String = stmt
                .query_row(bindings, |row| row.get(0))
                .map_err(|error| match error {
                    rusqlite::Error::QueryReturnedNoRows => "source_unavailable",
                    _ => "history_unavailable",
                })?;
            if raw.trim().is_empty() {
                return Err("source_unavailable");
            }
            Ok((Some(id), raw))
        })
        .collect()
}
