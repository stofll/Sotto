//! Engine event dispatcher: `EngineEvent` → Tauri events, and the delivery of
//! a finished dictation — post-processing, stats and history, paste.
//!
//! CRITICAL: cancellation is checked before every step with side effects. A
//! cancelled session's text must not be pasted or recorded, and a session
//! that has claimed final delivery can no longer turn into a cancel.

use std::sync::atomic::Ordering;
use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;
use crate::telemetry::{self, Telemetry};
use crate::whisper::{EngineEvent, EngineEventRx, InferenceResult};
use crate::{
    dictation, dictation_delivery, is_deliverable, post_process_transcription,
    telemetry_formatting_enabled, telemetry_pipeline_mode, telemetry_post_engine_failure_context,
    telemetry_recording_mode, DictationDelivery, ProcessedTranscription,
};

/// Start the dispatcher on the async runtime. `events` is single-consumer,
/// so it is consumed here. Needs `AppState` and `Telemetry` already managed.
pub(crate) fn spawn(app: AppHandle, events: EngineEventRx) {
    let dispatcher = Dispatcher {
        state: app.state::<AppState>().inner().clone(),
        telemetry: app.state::<Telemetry>().inner().clone(),
        app,
    };
    tauri::async_runtime::spawn(dispatcher.run(events));
}

#[derive(Clone)]
struct Dispatcher {
    app: AppHandle,
    state: AppState,
    telemetry: Telemetry,
}

impl Dispatcher {
    async fn run(self, mut events: EngineEventRx) {
        while let Some(event) = events.recv().await {
            self.handle(event);
        }
        log::info!("whisper event dispatcher exiting");
    }

    fn handle(&self, event: EngineEvent) {
        match event {
            EngineEvent::ModelLoading { name } => {
                let _ = self.app.emit("whisper-loading", name);
            }
            EngineEvent::ModelReady { name } => {
                let _ = self.app.emit("whisper-ready", name);
            }
            EngineEvent::ModelUnloaded { name } => {
                // The same event as an unload before deleting a model: the
                // lists and the status refresh the same way, and they have no
                // need to know exactly how the memory was freed.
                let _ = self.app.emit("model-unloaded", name);
            }
            EngineEvent::ModelRestored { name } => {
                let _ = self.app.emit("model-restored", name);
            }
            EngineEvent::ModelLoadFailed { name, error } => {
                // Same contract as `whisper-failed`: the frontend reads
                // `message`, not `error`.
                let _ = self.app.emit(
                    "whisper-load-failed",
                    serde_json::json!({ "name": name, "message": error }),
                );
            }
            EngineEvent::PreviewText { session_id, text } => {
                // The previous dictation's hypothesis must not be appended to
                // the current one's overlay: while the event travelled the
                // channel, the recording could have changed.
                if self.state.current_session_id.load(Ordering::Acquire) != session_id {
                    return;
                }
                let _ = self.app.emit(
                    "transcription-delta",
                    serde_json::json!({ "session_id": session_id, "text": text }),
                );
            }
            EngineEvent::InferenceStarted { session_id } => {
                // File jobs and retired sessions must not raise the dictation
                // overlay, even if their events arrive late.
                if self.state.owns_dictation(session_id) {
                    let _ = self.app.emit("whisper-started", session_id);
                }
            }
            // Delivery waits on formatting, an LLM and the paste; on its own
            // task it holds up neither model events nor the next dictation's.
            EngineEvent::InferenceCompleted { session_id, result } => {
                let dispatcher = self.clone();
                tauri::async_runtime::spawn(async move {
                    dispatcher.complete(session_id, result).await;
                });
            }
        }
    }

    async fn complete(&self, session_id: u64, result: Result<InferenceResult, String>) {
        // Read the cancel flag only for a live dictation. A file job and a
        // retired session leave before that lookup, so a shared id cannot
        // turn a file reply into a cancelled dictation.
        let dispatch_skipped = self.state.is_dispatch_skipped(session_id);
        let owns_dictation = self.state.owns_dictation(session_id);
        let cancelled = owns_dictation && !dispatch_skipped && self.state.is_cancelled(session_id);
        match dictation_delivery(dispatch_skipped, owns_dictation, cancelled, result) {
            DictationDelivery::IgnoredFile => {
                log::info!("session {session_id} dispatch skipped (file job)");
            }
            DictationDelivery::IgnoredForeign => {}
            DictationDelivery::Cancelled => {
                log::info!("session {session_id} cancelled, skipping paste");
                self.report_cancelled(session_id);
            }
            DictationDelivery::CloudRouteChanged => {
                log::info!("session {session_id} cloud route changed before upload");
                let message = crate::cloud_route_revoked_message();
                crate::sounds::play(&self.app, crate::sounds::Cue::Error);
                let _ = self.app.emit(
                    "whisper-failed",
                    serde_json::json!({ "session_id": session_id, "message": message }),
                );
                let _ = self.app.emit_to("main", "submit-warning", &message);
                let config = dictation::finish_with_config(&self.state, session_id);
                self.telemetry.record_cancelled_with_context(
                    telemetry::Source::Microphone,
                    &telemetry_pipeline_mode(config.as_ref()),
                    telemetry_post_engine_failure_context(
                        config.as_ref(),
                        telemetry::Source::Microphone,
                    ),
                );
            }
            DictationDelivery::Empty(reason) => {
                log::info!("session {session_id} empty transcription");
                let _ = self.app.emit("whisper-empty", session_id);
                crate::sounds::play(&self.app, crate::sounds::Cue::Error);
                self.finish_failed(session_id, telemetry::FailureStage::Stt, reason);
            }
            DictationDelivery::Failed(message) => {
                crate::sounds::play(&self.app, crate::sounds::Cue::Error);
                // The overlay's ErrorPayload is `{ message?: string }`; the
                // real cause goes under that key instead of its fallback.
                let _ = self.app.emit(
                    "whisper-failed",
                    serde_json::json!({ "session_id": session_id, "message": message }),
                );
                self.finish_failed(
                    session_id,
                    telemetry::FailureStage::Stt,
                    telemetry::FailureReason::EngineError,
                );
            }
            DictationDelivery::Ready(inference) => self.deliver(session_id, inference).await,
        }
    }

    /// Every branch that ends a dictation as cancelled does so in this order:
    /// tell the UI, release the session, then record it.
    fn report_cancelled(&self, session_id: u64) {
        let _ = self.app.emit("whisper-cancelled", session_id);
        let config = dictation::finish_with_config(&self.state, session_id);
        self.telemetry.record_cancelled_with_context(
            telemetry::Source::Microphone,
            &telemetry_pipeline_mode(config.as_ref()),
            telemetry_post_engine_failure_context(config.as_ref(), telemetry::Source::Microphone),
        );
    }

    fn finish_failed(
        &self,
        session_id: u64,
        stage: telemetry::FailureStage,
        reason: telemetry::FailureReason,
    ) {
        let config = dictation::finish_with_config(&self.state, session_id);
        self.telemetry.record_failed_with_context(
            telemetry::Source::Microphone,
            &telemetry_pipeline_mode(config.as_ref()),
            stage,
            reason,
            telemetry_post_engine_failure_context(config.as_ref(), telemetry::Source::Microphone),
        );
    }

    async fn deliver(&self, session_id: u64, inference: InferenceResult) {
        let recognized = Instant::now();
        // The engine completion and the overlay cancel are independent async
        // events. Do not even enter formatting/LLM when the cancel won the race.
        if self.state.is_cancelled(session_id) {
            self.report_cancelled(session_id);
            return;
        }
        let _ = self.app.emit("whisper-done", &inference);

        // Local formatting + optional LLM cleanup: the final text to paste and
        // the raw/formatted stages + AI status the history diff needs. In
        // hybrid mode the paste is intentionally delayed by the LLM round-trip.
        let session_config = self.state.session_config(session_id);
        let processed = tokio::select! {
            biased;
            _ = self.state.wait_cancelled(session_id) => None,
            result = post_process_transcription(&self.app, session_config.as_ref(), &inference, false) => Some(result),
        };
        if self.state.is_cancelled(session_id) {
            self.report_cancelled(session_id);
            return;
        }
        let Some(mut processed) = processed else {
            return;
        };
        let late_answer = processed.late_answer.take();

        // The post-processor emptied the text — the whole transcription was a
        // Whisper silence hallucination. Treat it exactly like an empty
        // transcription: no paste, no history entry, no stats. `whisper-done`
        // already fired above, so `whisper-empty` is what corrects the overlay
        // from "Текст готов" back to idle.
        if !is_deliverable(&processed.final_text) {
            log::info!("session {session_id} produced only hallucinations, skipping paste");
            let _ = self.app.emit("whisper-empty", session_id);
            crate::sounds::play(&self.app, crate::sounds::Cue::Error);
            self.finish_failed(
                session_id,
                telemetry::FailureStage::PostProcess,
                telemetry::FailureReason::EmptyAfterProcessing,
            );
            return;
        }

        // Atomically claim final delivery before any stats/history write. A
        // cancel that arrives first keeps this session out of all successful
        // side effects; a cancel after this point is too late to turn a
        // committed session into a false success.
        if !self.state.begin_commit(session_id) {
            if self.state.is_cancelled(session_id) {
                let _ = self.app.emit("whisper-cancelled", session_id);
                self.telemetry.record_cancelled_with_context(
                    telemetry::Source::Microphone,
                    &telemetry_pipeline_mode(session_config.as_ref()),
                    telemetry_post_engine_failure_context(
                        session_config.as_ref(),
                        telemetry::Source::Microphone,
                    ),
                );
            }
            dictation::finish(&self.state, session_id);
            return;
        }

        let ready = Instant::now();
        let config = crate::config::Config::load(&self.app).ok();
        let paste = PendingPaste {
            session_id,
            recognized,
            ready,
            inference_ms: inference.inference_time_ms,
            text: processed.final_text.clone(),
            // Whether the LLM fell back to the local text is only known now,
            // so the overlay's warning rides along with the paste rather than
            // with `whisper-done`.
            ai: processed.ai_status.as_ref().map(|status| {
                serde_json::json!({
                    "fallback": status.fallback,
                    "skipped_reason": status.skipped_reason,
                    // The request is still running: its answer goes to history.
                    "late_pending": late_answer.is_some(),
                })
            }),
            telemetry: DictationTelemetry::capture(
                session_config.as_ref(),
                &telemetry_pipeline_mode(session_config.as_ref()),
                &inference,
                processed.ai_status.clone(),
                processed.format_counts,
            ),
        };
        // Claimed before the paste, whose `dictation::finish` would otherwise
        // let the recording go without its history entry.
        let recording_file = self.state.pending_recordings.take(inference.session_id);
        let delivery = config
            .as_ref()
            .map(|cfg| crate::clipboard::DeliveryOptions::from_config(cfg.as_value()))
            .unwrap_or_default();
        // Without Wayland keyboard permission, use the existing copy/history
        // policy. Do not claim a paste or ask for control over a focused app.
        #[cfg(target_os = "linux")]
        let grant = crate::linux_input::paste_grant();
        #[cfg(target_os = "linux")]
        let delivery = crate::clipboard::DeliveryOptions {
            grant,
            auto_paste: delivery.auto_paste && grant.is_some(),
            ..delivery
        };
        let entry_id = if delivery.waits_for_history() {
            // The history may be the only copy of this text: deliver it only
            // once the write is known, so a failure can say where the text is.
            let entry_id = self
                .record(session_id, &inference, processed, recording_file)
                .await;
            let history = entry_id.map_or(History::Unsaved, History::Saved);
            self.paste(paste, delivery, history, None);
            entry_id
        } else {
            // The text goes in first; the database write does not hold it up.
            let (delivered, outcome) = tokio::sync::oneshot::channel();
            let backup = paste.text.clone();
            self.paste(paste, delivery, History::NotAwaited, Some(delivered));
            let entry = self
                .record(session_id, &inference, processed, recording_file)
                .await;
            if entry.is_none() {
                let app = self.app.clone();
                tauri::async_runtime::spawn(async move {
                    // A rejected job drops its sender just like a failed write.
                    if outcome.await.is_err() {
                        crate::dictation_recovery::keep(&app, session_id, backup);
                    }
                });
            }
            entry
        };
        // History and statistics re-fetch on this.
        let _ = self.app.emit(
            "history-updated",
            serde_json::json!({ "session_id": session_id }),
        );
        self.prune_history();
        // Without a history entry there is nowhere to put a late answer, and
        // dropping it cancels the request.
        if let (Some(late), Some(entry_id)) = (late_answer, entry_id) {
            crate::late_answer::follow(self.app.clone(), self.state.db.clone(), entry_id, late);
        }
    }

    /// Delete the entries the retention settings no longer keep. Scheduled
    /// after the paste: it is housekeeping, and the listing already hides
    /// those entries. The settings are read when the prune runs, not now: a
    /// save in between would otherwise be overruled by the older policy.
    fn prune_history(&self) {
        let app = self.app.clone();
        let db = self.state.db.clone();
        tauri::async_runtime::spawn_blocking(move || crate::history::prune_to_settings(&app, &db));
    }

    /// Stats and history on a blocking worker: the connection guard must not
    /// be held across an `.await`. Failures are logged here; the caller
    /// decides what a missing entry means for the delivery. Returns the new
    /// history entry.
    async fn record(
        &self,
        session_id: u64,
        inference: &InferenceResult,
        processed: ProcessedTranscription,
        recording_file: impl std::future::Future<Output = Option<String>>,
    ) -> Option<u64> {
        let started = std::time::Instant::now();
        let db = self.state.db.clone();
        let record = DictationRecord {
            processed,
            language: inference.language.clone(),
            transcription_model: inference.model_id.clone(),
            inference_ms: inference.inference_time_ms,
            audio_seconds: inference.audio_seconds,
            speech_seconds: inference.speech_seconds,
            session: inference.session_id,
            recording_file: recording_file.await,
        };
        let written = tokio::task::spawn_blocking(move || persist_dictation(&db, record)).await;
        let entry_id = match written {
            Ok(Ok(id)) => Some(id),
            Ok(Err(e)) => {
                log::warn!("history write failed: {e}");
                None
            }
            Err(_) => {
                log::warn!("stats/history worker channel closed");
                None
            }
        };
        log::info!(
            "delivery timing: session={session_id} database_ms={}",
            started.elapsed().as_millis()
        );
        entry_id
    }

    /// Paste (or copy) the final text on the delivery thread. The cue and
    /// `paste-done` follow the paste result: the overlay waits for it before
    /// claiming anything was inserted, which keeps it quiet while a slow LLM
    /// is still working.
    ///
    /// `history`: what is known about the history entry. When the text was
    /// meant for the history alone and could not be saved there, `delivery`
    /// copies it instead. That is reported as a failure carrying the way to
    /// recover the text, not as success.
    fn paste(
        &self,
        paste: PendingPaste,
        delivery: crate::clipboard::DeliveryOptions,
        history: History,
        delivered: Option<tokio::sync::oneshot::Sender<()>>,
    ) {
        let history_unsaved = history == History::Unsaved;
        let history_only_unsaved = delivery.history_only() && history_unsaved;
        // Scheduling may fail before the job can use the transcript it owns.
        let unsaved_if_rejected = history_unsaved.then(|| paste.text.clone());
        let history_id = history.saved_id();
        let delivery = delivery.after_history_write(history != History::Unsaved);
        let (destination, success) = delivery_result(delivery);
        let session_id = paste.session_id;
        let (app, state, recorder) = (self.app.clone(), self.state.clone(), self.telemetry.clone());
        let queued = std::time::Instant::now();
        let job = move || {
            let started = std::time::Instant::now();
            let queue_ms = queued.elapsed().as_millis();
            // Measured on the text that is actually going in: `whisper-done`
            // counted the pre-cleanup draft.
            let length = paste.text.chars().count();
            let mut replaced = false;
            let mut restore_pending = false;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                crate::clipboard::deliver(
                    app.clone(),
                    &paste.text,
                    delivery,
                    history_id.is_some(),
                    &mut replaced,
                    &mut restore_pending,
                )
            }))
            .unwrap_or_else(|_| {
                Err(crate::ui_text::t(
                    "Не удалось вставить текст в активное окно.",
                ))
            });
            let delivered_at = Instant::now();
            if let Some(stop) = state.stop_requested(session_id) {
                let mode = if delivery.auto_paste {
                    "paste"
                } else if delivery.history_only() {
                    "history"
                } else {
                    "copy"
                };
                log::info!(
                    "dictation timing: session={session_id} recognized_ms={} inference_ms={} ready_ms={} delivered_ms={} mode={mode} ok={}",
                    paste.recognized.duration_since(stop).as_millis(),
                    paste.inference_ms,
                    paste.ready.duration_since(stop).as_millis(),
                    delivered_at.duration_since(stop).as_millis(),
                    result.is_ok(),
                );
            }
            match result {
                Ok(()) if history_only_unsaved => {
                    crate::sounds::play(&app, crate::sounds::Cue::Error);
                    let _ = app.emit(
                        "paste-failed",
                        serde_json::json!({
                            "session_id": session_id,
                            "emergency_copy":true,
                            "message": crate::ui_text::t(
                                "Не удалось сохранить текст в историю. Он скопирован в буфер обмена."
                            ),
                        }),
                    );
                    paste.telemetry.record(&recorder, length, success);
                }
                Ok(()) => {
                    if let Some(tx) = delivered {
                        let _ = tx.send(());
                    }
                    crate::sounds::play(&app, crate::sounds::Cue::Done);
                    let _ = app.emit(
                        "paste-done",
                        serde_json::json!({
                            "session_id": session_id,
                            "destination": destination,
                            "length": delivery.auto_paste.then_some(length),
                            "ai_processing": paste.ai,
                        }),
                    );
                    paste.telemetry.record(&recorder, length, success);
                }
                Err(e) => {
                    log::error!("paste failed: {e}");
                    crate::sounds::play(&app, crate::sounds::Cue::Error);
                    let recovery = history_unsaved
                        .then(|| crate::dictation_recovery::keep(&app, session_id, paste.text));
                    let emergency_copy = history_unsaved && replaced;
                    let message = if emergency_copy {
                        crate::ui_text::t("Не удалось сохранить диктовку. Текст мог остаться в буфере обмена. Проверьте активное окно и откройте Sotto.")
                    } else if restore_pending {
                        e
                    } else if delivery.preserve_clipboard && !replaced {
                        // Before dispatch, clipboard preparation and permission errors are localized.
                        let action = recovery.unwrap_or_else(|| {
                            crate::ui_text::t("Скопируйте диктовку из истории.")
                        });
                        format!("{e} {action}")
                    } else if let Some(recovery) = recovery {
                        format!(
                            "{} {recovery}",
                            crate::ui_text::t(
                                "Проверьте текст в активном окне перед повторной вставкой."
                            )
                        )
                    } else if history_id.is_some() {
                        crate::ui_text::t("Проверьте текст в активном окне. При необходимости скопируйте диктовку из истории.")
                    } else if cfg!(target_os = "linux") {
                        crate::ui_text::t("Не удалось подтвердить доставку. Проверьте активное окно и откройте Sotto для восстановления текста.")
                    } else {
                        e
                    };
                    let _ = app.emit(
                        "app-error",
                        serde_json::json!({ "kind": "paste", "message": message }),
                    );
                    // The overlay is waiting in "распознано" for a paste that is
                    // never coming. Without this it sits there until the
                    // stuck-overlay timeout — three minutes of pretending to work.
                    let _ = app.emit(
                        "paste-failed",
                        serde_json::json!({ "session_id": session_id, "message": message, "emergency_copy": emergency_copy, "history_id": history_id }),
                    );
                    paste
                        .telemetry
                        .record(&recorder, length, telemetry::PasteResult::Failed);
                }
            }
            log::info!(
                "delivery timing: session={session_id} queue_ms={queue_ms} paste_ms={}",
                delivered_at.duration_since(started).as_millis()
            );
            dictation::finish(&state, session_id);
        };
        // Saved in the history, nothing to paste or copy: no clipboard, focus
        // or keystroke is involved, so nothing has to wait for the delivery
        // thread — or fail because it is gone.
        if delivery.history_only() {
            job();
            return;
        }
        if crate::clipboard::run_delivery(&self.app, job).is_err() {
            let message = if let Some(text) = unsaved_if_rejected {
                crate::dictation_recovery::keep(&self.app, session_id, text)
            } else {
                crate::ui_text::t("Не удалось вставить текст в активное окно.")
            };
            let _ = self.app.emit(
                "paste-failed",
                serde_json::json!({ "session_id": session_id, "message": message, "history_id": history_id }),
            );
            dictation::finish(&self.state, session_id);
        }
    }
}

/// What the delivery thread needs once the text is final.
struct PendingPaste {
    session_id: u64,
    recognized: Instant,
    ready: Instant,
    inference_ms: u64,
    text: String,
    ai: Option<serde_json::Value>,
    telemetry: DictationTelemetry,
}

// Use the final policy, including permission and history-write fallbacks.
fn delivery_result(
    delivery: crate::clipboard::DeliveryOptions,
) -> (&'static str, telemetry::PasteResult) {
    if delivery.auto_paste {
        ("paste", telemetry::PasteResult::Success)
    } else if delivery.history_only() {
        ("history", telemetry::PasteResult::NotApplicable)
    } else {
        ("clipboard", telemetry::PasteResult::ClipboardOnly)
    }
}

/// The history entry as the delivery sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum History {
    /// Written after the delivery: the delivery does not depend on it.
    NotAwaited,
    Saved(u64),
    Unsaved,
}

impl History {
    fn saved_id(self) -> Option<u64> {
        match self {
            Self::Saved(id) => Some(id),
            Self::Unsaved | Self::NotAwaited => None,
        }
    }
}

/// The completed-dictation telemetry, captured before the paste so the
/// delivery thread does not read the config.
struct DictationTelemetry {
    cloud_stt: Option<crate::cloud_stt::CloudSttRoute>,
    pipeline_mode: String,
    stt_model: Option<String>,
    audio_seconds: f64,
    stt_millis: u64,
    ai_status: Option<crate::ai::step::AiStatus>,
    recording_mode: telemetry::RecordingMode,
    compute: Option<telemetry::Compute>,
    formatting_enabled: bool,
    format_counts: crate::formatter::FormatCountsSnapshot,
}

impl DictationTelemetry {
    fn capture(
        config: Option<&crate::config::Config>,
        pipeline_mode: &str,
        inference: &InferenceResult,
        ai_status: Option<crate::ai::step::AiStatus>,
        format_counts: crate::formatter::FormatCountsSnapshot,
    ) -> Self {
        let formatting_enabled = config.is_some_and(telemetry_formatting_enabled);
        Self {
            cloud_stt: inference.cloud_stt,
            pipeline_mode: pipeline_mode.to_string(),
            recording_mode: config
                .map(telemetry_recording_mode)
                .unwrap_or(telemetry::RecordingMode::NotApplicable),
            compute: inference.compute,
            stt_model: inference.model_id.clone(),
            audio_seconds: inference.audio_seconds,
            stt_millis: inference.inference_time_ms,
            ai_status,
            formatting_enabled,
            format_counts,
        }
    }

    fn record(&self, telemetry: &Telemetry, chars: usize, paste_result: telemetry::PasteResult) {
        telemetry.record_completed(telemetry::Outcome {
            source: telemetry::Source::Microphone,
            pipeline_mode: &self.pipeline_mode,
            recording_mode: self.recording_mode,
            stt_model: self.stt_model.as_deref(),
            cloud_stt: self.cloud_stt,
            audio_seconds: self.audio_seconds,
            stt_millis: self.stt_millis,
            chars,
            ai_status: self.ai_status.as_ref(),
            compute: self.compute,
            formatting_enabled: self.formatting_enabled,
            replacements_applied: self.format_counts.replacements_applied,
            dictionary_corrections: self.format_counts.dictionary_corrections,
            paste_result,
        });
    }
}

/// A finished dictation as the database receives it.
struct DictationRecord {
    processed: ProcessedTranscription,
    language: Option<String>,
    transcription_model: Option<String>,
    inference_ms: u64,
    audio_seconds: f64,
    speech_seconds: Option<f64>,
    session: u64,
    recording_file: Option<String>,
}

/// Save `record` to statistics and history. Returns the history entry.
///
/// The history entry is the transcript itself, so only its failure is an
/// error. Statistics are aggregates: a failed write is logged and must not
/// keep the text from being saved.
fn persist_dictation(
    db: &std::sync::Mutex<rusqlite::Connection>,
    record: DictationRecord,
) -> Result<u64, String> {
    let DictationRecord {
        processed,
        language,
        transcription_model,
        inference_ms,
        audio_seconds,
        speech_seconds,
        session,
        recording_file,
    } = record;
    let ProcessedTranscription {
        raw_text,
        formatted_text,
        final_text,
        ai_json,
        ai_status,
        timings,
        system_prompt,
        late_answer: _,
        format_counts: _,
    } = processed;
    let stats_json = timings.history_json(audio_seconds, speech_seconds);
    // LLM outcome first: it is the one aggregate that survives history
    // pruning, so it must not be skipped when a later write fails.
    if let Some(status) = &ai_status {
        if let Err(e) = crate::stats::record_ai_outcome(db, status) {
            log::warn!("llm stats write failed (non-fatal): {e}");
        }
    }
    if let Err(e) = crate::stats::record_transcription(
        db,
        &final_text,
        language.as_deref(),
        timings,
        audio_seconds,
        crate::stats::TIME_SAVED_CPM_FALLBACK,
        speech_seconds,
    ) {
        log::warn!("stats write failed (non-fatal): {e}");
    }
    crate::history::append_entry(
        db,
        &crate::history::NewEntry {
            text: &final_text,
            raw_text: &raw_text,
            formatted_text: &formatted_text,
            session_id: Some(session),
            language: language.as_deref(),
            inference_time_ms: inference_ms,
            ai_processing_json: ai_json.as_deref(),
            processing_stats_json: Some(&stats_json),
            system_prompt: system_prompt.as_deref(),
            transcription_model: transcription_model.as_deref(),
            recording_file: recording_file.as_deref(),
        },
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod persist_tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn dictation_timing_keeps_the_retry_backend_despite_the_gpu_preference() {
        let config = crate::config::Config::from_json(serde_json::json!({"device":"gpu"}));
        let inference = InferenceResult {
            session_id: 1,
            text: "test".into(),
            language: None,
            model_id: Some("tiny".into()),
            compute: Some(telemetry::Compute::Cpu),
            cloud_stt: None,
            inference_time_ms: 500,
            audio_seconds: 4.0,
            speech_seconds: None,
            silent_pcm: false,
        };
        let event = DictationTelemetry::capture(
            Some(&config),
            "local",
            &inference,
            None,
            Default::default(),
        );
        assert!(matches!(event.compute, Some(telemetry::Compute::Cpu)));
        assert_eq!(event.stt_millis, 500);
    }

    #[test]
    fn completion_reports_where_the_transcript_went() {
        use crate::clipboard::DeliveryOptions;
        let mut delivery = DeliveryOptions::default();
        assert_eq!(delivery_result(delivery).0, "paste");
        delivery.auto_paste = false;
        assert_eq!(delivery_result(delivery).0, "clipboard");
        delivery.preserve_clipboard = true;
        assert_eq!(
            delivery_result(delivery.after_history_write(true)).0,
            "history"
        );
        assert_eq!(
            delivery_result(delivery.after_history_write(false)).0,
            "clipboard"
        );
    }

    fn database() -> Mutex<rusqlite::Connection> {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::run_migrations(&conn).unwrap();
        Mutex::new(conn)
    }

    fn record(text: &str) -> DictationRecord {
        DictationRecord {
            processed: ProcessedTranscription {
                raw_text: text.into(),
                formatted_text: text.into(),
                final_text: text.into(),
                format_counts: Default::default(),
                ai_json: None,
                ai_status: None,
                timings: crate::stats::ProcessingTimings::new(100, std::time::Duration::ZERO, 0.0),
                system_prompt: None,
                late_answer: None,
            },
            language: Some("ru".into()),
            transcription_model: Some("gigaam-v3".into()),
            inference_ms: 100,
            audio_seconds: 2.0,
            speech_seconds: Some(1.5),
            session: 7,
            recording_file: None,
        }
    }

    fn history_texts(db: &Mutex<rusqlite::Connection>) -> Vec<String> {
        let conn = db.lock().unwrap();
        let mut statement = conn.prepare("SELECT text FROM history").unwrap();
        let rows = statement.query_map([], |row| row.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    #[test]
    fn a_dictation_is_saved_to_history() {
        let db = database();
        assert!(persist_dictation(&db, record("диктовка")).is_ok());
        assert_eq!(history_texts(&db), ["диктовка"]);
    }

    #[test]
    fn a_statistics_failure_does_not_keep_the_text_out_of_history() {
        let db = database();
        db.lock()
            .unwrap()
            .execute_batch("DROP TABLE stats_daily")
            .unwrap();
        assert!(persist_dictation(&db, record("диктовка")).is_ok());
        assert_eq!(history_texts(&db), ["диктовка"]);
    }

    #[test]
    fn a_failed_history_write_is_reported() {
        // What a full disk or a broken database looks like to the delivery:
        // the history-only mode must not report success after this.
        let db = database();
        db.lock()
            .unwrap()
            .execute_batch("DROP TABLE history")
            .unwrap();
        assert!(persist_dictation(&db, record("диктовка")).is_err());
    }
}
