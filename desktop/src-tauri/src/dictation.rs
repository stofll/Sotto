//! Hotkey capture lifecycle; IPC can only cancel a session. Reservations and
//! worker submission are ordered together; native device operations never run
//! on the caller's thread. Start and stop report their outcome through events.

use crate::{
    config::Config,
    state::{AppFsm, AppState},
    telemetry,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

pub fn finish(state: &AppState, session_id: u64) {
    if state.owns_dictation(session_id) {
        crate::clipboard::clear_target();
    }
    // A delivered dictation has already taken its recording for History;
    // every other ending decides here, before the cancel marker is dropped.
    state
        .pending_recordings
        .release(session_id, state.is_cancelled(session_id));
    state.finish_session(session_id);
}

/// Snapshot the original reporting context before releasing the session.
pub(crate) fn finish_with_config(state: &AppState, session_id: u64) -> Option<Config> {
    let config = state.session_config(session_id);
    finish(state, session_id);
    config
}

fn failed(app: &AppHandle, state: &AppState, session_id: u64, message: &str) {
    report_failure(app, state, session_id, message, false)
}

fn report_failure(
    app: &AppHandle,
    state: &AppState,
    session_id: u64,
    message: &str,
    start_failed: bool,
) {
    crate::on_recording_stopped(app, session_id, None);
    let _ = app.emit(
        "whisper-failed",
        serde_json::json!({
            "session_id": session_id, "message": message,"start_failed":start_failed,
        }),
    );
    finish(state, session_id);
}

fn cloud_route_changed(app: &AppHandle, state: &AppState, session_id: u64) {
    let message = crate::cloud_route_revoked_message();
    crate::sounds::play(app, crate::sounds::Cue::Error);
    let _ = app.emit(
        "whisper-failed",
        serde_json::json!({
            "session_id": session_id,
            "message": message,
            "start_failed": false,
        }),
    );
    let _ = app.emit_to("main", "submit-warning", &message);
    let config = finish_with_config(state, session_id);
    app.state::<telemetry::Telemetry>()
        .record_cancelled_with_context(
            telemetry::Source::Microphone,
            &crate::telemetry_pipeline_mode(config.as_ref()),
            crate::telemetry_pre_engine_failure_context(
                config.as_ref(),
                telemetry::Source::Microphone,
            ),
        );
}

fn cancelled(app: &AppHandle, state: &AppState, session_id: u64) {
    state.recorder.detach_live_tap();
    crate::output_volume::restore();
    let _ = app.emit("whisper-cancelled", session_id);
    let config = state.session_config(session_id);
    app.state::<telemetry::Telemetry>()
        .record_cancelled_with_context(
            telemetry::Source::Microphone,
            &crate::telemetry_pipeline_mode(config.as_ref()),
            crate::telemetry_pre_engine_failure_context(
                config.as_ref(),
                telemetry::Source::Microphone,
            ),
        );
    finish(state, session_id);
}

fn native_call<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(crate::panic_msg)?
}

pub fn start(app: &AppHandle, state: &AppState) -> Result<u64, String> {
    start_with_config(app, state, Config::load(app)?)
}

pub(crate) fn start_with_config(
    app: &AppHandle,
    state: &AppState,
    config: Config,
) -> Result<u64, String> {
    let requested = Instant::now();
    if let Some(refusal) = crate::refuse_dictation_start(app, state) {
        return Err(refusal.message);
    }
    let selected = crate::config::microphone_selection(config.get("microphone"));
    let _commands = crate::mutex_recover::lock(&state.capture_commands);
    let session_id = state
        .try_begin_dictation()
        .ok_or_else(crate::engine_busy_message)?;
    state.pin_session_config(session_id, &config);
    crate::clipboard::clear_target();
    crate::clipboard::capture_target();
    state.toggle_armed.store(
        config.get_string("recording_mode").as_deref() != Some("push_to_talk"),
        Ordering::Release,
    );
    let worker_app = app.clone();
    let worker_state = state.clone();
    if let Err(error) = state.audio.submit(move || {
        let app = worker_app;
        let state = worker_state;
        if state.is_cancelled(session_id) {
            // The queued cancel owns terminal cleanup, including a start that
            // was cancelled before the device had even opened.
            return;
        }
        let queued_ms = requested.elapsed().as_millis();
        let restore = crate::begin_capture_restore(&state, session_id, config.as_value());
        let mut stage = crate::audio::StartStage::Start;
        let result = native_call(|| state.recorder.start_tracked(selected.as_deref(), &mut stage));
        match result {
            Ok(()) => {
                let ready_ms = requested.elapsed().as_millis();
                log::info!(
                    "capture timing: session={session_id} queue_ms={queued_ms} stream_ready_ms={ready_ms}"
                );
                crate::spawn_level_emitter(&app, Arc::clone(&state.recorder));
                crate::state::set_app_fsm(&state.app_fsm, AppFsm::Recording);
                crate::on_recording_started(&app, restore);
                app.state::<telemetry::Telemetry>()
                    .begin_usage_session(telemetry::SessionTrigger::Microphone);
                let _ = app.emit("recording-started", session_id);
            }
            Err(error) => {
                drop(restore);
                // A panic may leave a partially opened stream. Teardown stays
                // on this same worker, before the reservation is released.
                let _ = native_call(|| state.recorder.stop());
                crate::record_recorder_start_failure(&app, stage);
                report_failure(&app, &state, session_id, &error, true);
            }
        }
    }) {
        report_failure(app, state, session_id, &error, true);
        return Err(error);
    }
    Ok(session_id)
}

pub fn stop(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let _commands = crate::mutex_recover::lock(&state.capture_commands);
    let session_id = state.current_session_id.swap(0, Ordering::AcqRel);
    state.toggle_armed.store(false, Ordering::Release);
    submit_stop(app, state, session_id)
}

/// Stop `session_id` only while it is still the live recording, so a decision
/// made about one recording cannot stop the one started after it.
pub fn stop_if_current(app: &AppHandle, state: &AppState, session_id: u64) -> Result<(), String> {
    let _commands = crate::mutex_recover::lock(&state.capture_commands);
    let claimed = state.claim_live_session(session_id);
    if claimed {
        state.toggle_armed.store(false, Ordering::Release);
    }
    submit_stop(app, state, if claimed { session_id } else { 0 })
}

/// Queue the stop of a session already taken from `current_session_id`; 0
/// means there is nothing to stop. The caller holds `capture_commands`.
fn submit_stop(app: &AppHandle, state: &AppState, session_id: u64) -> Result<(), String> {
    if session_id == 0 {
        return Ok(());
    }
    let requested = Instant::now();
    state.mark_stop(session_id, requested);
    let worker_app = app.clone();
    let worker_state = state.clone();
    if let Err(error) = state.audio.submit(move || {
        stop_on_worker(&worker_app, &worker_state, session_id, requested);
    }) {
        failed(app, state, session_id, &error);
        return Err(error);
    }
    Ok(())
}

/// Every failure is reported through `failed`, which emits the terminal event.
fn stop_on_worker(app: &AppHandle, state: &AppState, session_id: u64, requested: Instant) {
    // A failed start already emitted its terminal event. Its queued stop must
    // not stop a later recording or produce a second failure.
    if !state.is_session_active(session_id) {
        return;
    }
    let queue_ms = requested.elapsed().as_millis();
    let native_stop_started = Instant::now();
    let stopped = native_call(|| state.recorder.stop());
    let native_stop_ms = native_stop_started.elapsed().as_millis();
    if state.is_cancelled(session_id) {
        cancelled(app, state, session_id);
        return;
    }
    let audio = match stopped {
        Ok(Some(audio)) if !audio.is_empty() => audio,
        Ok(_) => {
            crate::abandon_dictation(app, state, session_id, telemetry::FailureReason::NoAudio);
            let _ = app.emit("whisper-empty", session_id);
            finish(state, session_id);
            return;
        }
        Err(error) => {
            let config = state
                .session_config(session_id)
                .or_else(|| crate::config::Config::load(app).ok());
            app.state::<telemetry::Telemetry>()
                .record_failed_with_context(
                    telemetry::Source::Microphone,
                    &crate::telemetry_pipeline_mode(config.as_ref()),
                    telemetry::FailureStage::Capture,
                    telemetry::FailureReason::RecorderStop,
                    crate::telemetry_pre_engine_failure_context(
                        config.as_ref(),
                        telemetry::Source::Microphone,
                    ),
                );
            failed(app, state, session_id, &error);
            return;
        }
    };
    let flag = Arc::new(AtomicBool::new(false));
    state.register_cancel_flag(session_id, flag.clone());
    if flag.load(Ordering::Acquire) {
        cancelled(app, state, session_id);
        return;
    }
    // Capture has stopped. Saving and speech analysis may take time, but the
    // UI can already show Processing and cancel the still-owned session.
    crate::state::set_app_fsm(&state.app_fsm, AppFsm::Processing);
    let _ = app.emit("recording-stopped", session_id);
    let processing_notice_ms = requested.elapsed().as_millis();
    let prepare_started = Instant::now();
    crate::on_recording_stopped(app, session_id, Some(&audio));
    let (reply, _rx) = oneshot::channel();
    let config = state.session_config(session_id);
    let command =
        crate::build_dictation_command(app, config.as_ref(), session_id, audio, flag, reply);
    log::info!(
        "stop timing: session={session_id} queue_ms={queue_ms} native_stop_ms={native_stop_ms} processing_notice_ms={processing_notice_ms} prepare_ms={}",
        prepare_started.elapsed().as_millis()
    );
    if state.is_cancelled(session_id) {
        drop(command);
        cancelled(app, state, session_id);
        return;
    }
    let command = match command {
        Ok(crate::DictationCommand::Ready(command)) => command,
        Ok(crate::DictationCommand::Cancelled) => {
            cancelled(app, state, session_id);
            return;
        }
        Ok(crate::DictationCommand::CloudRouteChanged) => {
            cloud_route_changed(app, state, session_id);
            return;
        }
        Err(error) => {
            failed(app, state, session_id, &error);
            return;
        }
    };
    if let Err(error) = state.engine_cmd_tx.try_send(command) {
        if state.is_cancelled(session_id) {
            cancelled(app, state, session_id);
            return;
        }
        crate::record_engine_queue_failure(app, config.as_ref());
        let message = format!("engine: {error}");
        failed(app, state, session_id, &message);
    }
}

pub async fn cancel(app: &AppHandle, state: &AppState, session_id: u64) -> Result<bool, String> {
    let reply = {
        let _commands = crate::mutex_recover::lock(&state.capture_commands);
        if !state.request_cancel(session_id) {
            return Ok(false);
        }
        if !state.claim_live_session(session_id) {
            // Stop/engine/LLM owns completion and observes the marker.
            return Ok(true);
        }
        let (tx, rx) = oneshot::channel();
        let worker_app = app.clone();
        let worker_state = state.clone();
        if let Err(error) = state.audio.submit(move || {
            let _ = native_call(|| worker_state.recorder.stop());
            if worker_state.is_session_active(session_id) {
                cancelled(&worker_app, &worker_state, session_id);
            }
            let _ = tx.send(());
        }) {
            failed(app, state, session_id, &error);
            return Err(error);
        }
        rx
    };
    reply
        .await
        .map_err(|_| "audio worker dropped cancellation".to_string())?;
    Ok(true)
}

/// Cancel an in-flight recording / transcription session.
///
/// Marks the session as cancelled in `AppState` (the dispatcher checks
/// this BEFORE pasting — see `setup()` in `lib.rs`). If a recording is
/// still active (user pressed hotkey then cancelled before releasing),
/// the cpal stream is dropped so the audio buffer is discarded.
///
/// The frontend must capture the session_id from `recording-started` and
/// pass it here. If it loses the id (refresh, etc.), passing a wrong id is
/// a no-op: the session is not cancellable, and the call returns `false`.
#[tauri::command]
pub(crate) async fn cancel_recording(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    session_id: u64,
) -> Result<bool, String> {
    cancel(&app, &state, session_id).await
}
