//! Consent metadata travels alongside a single settings write, never in config.
use super::{add_common_properties, random_id, send_capture, OutboxRow, Telemetry, TelemetryEvent};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    FirstDictation,
    Settings,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Interface(&'static str);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TelemetryDecision {
    source: Source,
    #[serde(deserialize_with = "interface")]
    ui_language: Interface,
}

fn interface<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Interface, D::Error> {
    let code = String::deserialize(input)?;
    crate::ui_text::LOCALES
        .iter()
        .copied()
        .find(|&tag| tag == code)
        .map(Interface)
        .ok_or_else(|| serde::de::Error::custom("unsupported interface language"))
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct DecisionPayload {
    source: Source,
    ui_language: Interface,
    transcription_count_bucket: &'static str,
    days_since_first_use_bucket: &'static str,
}

#[derive(Debug, PartialEq)]
enum Action {
    Keep,
    Enable,
    ReportOnce,
}

impl TelemetryDecision {
    fn action(&self, previous: Option<bool>, enabled: bool) -> Option<Action> {
        match (previous, enabled) {
            (None, true) => Some(Action::Keep),
            (Some(false), true) => Some(Action::Enable),
            (None | Some(true), false) => Some(Action::ReportOnce),
            _ => None,
        }
    }

    fn payload(&self, db: &Connection) -> rusqlite::Result<DecisionPayload> {
        // Daily rows expire after a year. A larger lifetime total means the
        // first dictation predates the retained window.
        let (count, retained, days): (i64, i64, Option<i64>) = db.query_row(
            "SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM stats_totals
                      WHERE key = 'total_transcriptions'), 0),
                    COALESCE(SUM(count), 0),
                    CAST(julianday('now','localtime','start of day') - julianday(MIN(date)) AS INTEGER)
             FROM stats_daily WHERE count > 0",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        Ok(DecisionPayload {
            source: self.source,
            ui_language: self.ui_language,
            transcription_count_bucket: match count.max(retained) {
                0 => "0",
                1 => "1",
                2..=5 => "2-5",
                6..=20 => "6-20",
                _ => "21+",
            },
            days_since_first_use_bucket: match days {
                _ if count > retained => "31+",
                Some(0) => "0",
                Some(1..=7) => "1-7",
                Some(8..=30) => "8-30",
                Some(31..) => "31+",
                _ => "unknown",
            },
        })
    }
}

impl Telemetry {
    /// Called by the serialized config writer after the gate has changed.
    pub(crate) fn record_decision(
        &self,
        decision: TelemetryDecision,
        previous: Option<bool>,
        enabled: bool,
        db: &Arc<Mutex<Connection>>,
    ) {
        let Some(action) = decision.action(previous, enabled) else {
            return;
        };
        if !self.is_configured() || self.is_enabled() != enabled {
            return;
        }
        match action {
            Action::Keep | Action::Enable => {
                let Ok(conn) = db.try_lock() else { return };
                let Ok(payload) = decision.payload(&conn) else {
                    return;
                };
                self.enqueue(if action == Action::Keep {
                    TelemetryEvent::KeptEnabled(payload)
                } else {
                    TelemetryEvent::Enabled(payload)
                });
            }
            Action::ReportOnce => {
                let db = Arc::clone(db);
                let at = super::now_seconds();
                let installation_id = self.installation_id.clone();
                // The final report never enters the outbox or reopens delivery.
                tauri::async_runtime::spawn(async move {
                    let Ok(Ok(row)) = tokio::task::spawn_blocking(move || {
                        let conn = crate::mutex_recover::lock(&db);
                        opt_out_report(&conn, decision.payload(&conn)?, at)
                    })
                    .await
                    else {
                        return;
                    };
                    let Ok(client) = crate::http_client::builder()
                        .timeout(Duration::from_secs(5))
                        .redirect(reqwest::redirect::Policy::none())
                        .retry(reqwest::retry::never())
                        .build()
                    else {
                        return;
                    };
                    let _ = send_capture(&row, &installation_id, &client).await;
                });
            }
        }
    }
}

fn opt_out_report(
    conn: &Connection,
    payload: DecisionPayload,
    at: f64,
) -> rusqlite::Result<OutboxRow> {
    let mut properties = serde_json::json!(payload);
    add_common_properties(properties.as_object_mut().expect("decision is a struct"));
    Ok(OutboxRow {
        event_id: random_id(),
        event_name: "telemetry.disabled".into(),
        payload_json: properties.to_string(),
        attempts: 0,
        timestamp: conn.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1,'unixepoch')",
            [at],
            |row| row.get(0),
        )?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decisions_only_accept_installed_interface_codes() {
        for &tag in crate::ui_text::LOCALES {
            let decision: TelemetryDecision = serde_json::from_value(serde_json::json!({
                "source": "settings", "ui_language": tag
            }))
            .unwrap();
            assert_eq!(decision.ui_language.0, tag);
        }
        assert!(serde_json::from_str::<TelemetryDecision>(
            r#"{"source":"settings","ui_language":"en-US-private"}"#
        )
        .is_err());
    }

    #[test]
    fn only_a_new_opt_out_can_send_once() {
        let decision: TelemetryDecision =
            serde_json::from_str(r#"{"source":"settings","ui_language":"en"}"#).unwrap();
        assert_eq!(decision.action(None, true), Some(Action::Keep));
        assert_eq!(decision.action(Some(false), true), Some(Action::Enable));
        assert_eq!(decision.action(None, false), Some(Action::ReportOnce));
        assert_eq!(decision.action(Some(true), false), Some(Action::ReportOnce));
        assert_eq!(decision.action(Some(false), false), None);
        assert_eq!(decision.action(Some(true), true), None);
        assert!(serde_json::from_str::<TelemetryDecision>(
            r#"{"source":"secret","ui_language":"en"}"#
        )
        .is_err());
    }

    #[test]
    fn report_uses_only_buckets_and_never_needs_an_outbox() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE stats_totals(key TEXT, value REAL);
            CREATE TABLE stats_daily(date TEXT, count INTEGER);
            INSERT INTO stats_daily VALUES (date('now','localtime','-8 days'), 6);",
        )
        .unwrap();
        let decision = TelemetryDecision {
            source: Source::FirstDictation,
            ui_language: Interface("ru"),
        };
        let row = opt_out_report(&conn, decision.payload(&conn).unwrap(), 1.5).unwrap();
        assert_eq!(row.timestamp, "1970-01-01T00:00:01.500Z");
        let body = super::super::capture_request(&row, "synthetic", "test").unwrap();
        assert_eq!(body.event, "telemetry.disabled");
        assert_eq!(body.properties["source"], "first_dictation");
        assert_eq!(body.properties["transcription_count_bucket"], "6-20");
        assert_eq!(body.properties["days_since_first_use_bucket"], "8-30");
        assert_eq!(body.properties["distinct_id"], "synthetic");
        assert_eq!(body.properties["$geoip_disable"], true);
        assert!(!body.properties.contains_key("usage_session_id"));
    }
}
