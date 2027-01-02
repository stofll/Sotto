//! Whisper engine — owning-thread pattern.
//!
//! The WhisperContext and WhisperState are NOT Send (they contain FFI raw
//! pointers). Therefore they live inside a dedicated `std::thread::spawn`
//! thread, NOT in `tauri::State`. Commands come in via `mpsc::Receiver`,
//! results go out via `mpsc::Sender`.

pub use crate::vad::{SpeechFrames, SpeechTiming};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use tokio::sync::{mpsc as tmpsc, oneshot};

/// Who is asking for the model to load — and therefore who should know.
///
/// A load started by the user is shown: they are waiting for it. Bringing back
/// a model unloaded on idle happens in parallel with recording, and the same
/// events would overwrite "Идёт запись" with "Загружаю модель" — about a
/// dictation that is being recorded perfectly well at that very moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelLoadReason {
    /// The user explicitly picked a model.
    Requested,
    /// Automatic startup work yields to a later mode or model selection.
    Startup,
    /// Reload the resident model after a compute-device change.
    DeviceChanged,
    /// The model was brought back into memory after an idle unload.
    Restore,
}

impl ModelLoadReason {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::Startup => "startup",
            Self::DeviceChanged => "device",
            Self::Restore => "restore",
        }
    }

    pub(crate) fn verifies_on_engine(self) -> bool {
        self == Self::Restore
            || (self == Self::Startup
                && cfg!(all(
                    sotto_sherpa,
                    target_os = "macos",
                    target_arch = "aarch64"
                )))
    }

    fn shows_status(self) -> bool {
        self != Self::Restore
    }
}

pub(crate) fn log_model_timing(
    stage: &'static str,
    reason: &'static str,
    started: std::time::Instant,
    ok: bool,
) {
    log::info!(
        "model timing: stage={stage} reason={reason} elapsed_ms={:.3} ok={ok}",
        started.elapsed().as_secs_f64() * 1000.0
    );
}

#[derive(Debug)]
pub enum EngineCommand {
    Transcribe {
        session_id: u64,
        audio: Arc<Vec<f32>>,
        /// Where `audio` starts in the recording, past the silence trimmed off
        /// its front. Lines it up with the live preview's chunks.
        audio_offset: usize,
        speech_frames: Option<SpeechFrames>,
        speech_timing: SpeechTiming,
        cancel_flag: Arc<AtomicBool>,
        /// Target language (e.g. `"ru"`). `None` or `"auto"` auto-detects.
        /// whisper.cpp defaults to `"en"` when unset, which mis-decodes
        /// non-English speech, so the caller passes the configured language.
        language: Option<String>,
        /// The user's custom vocabulary, as a prompt for the decoder.
        ///
        /// Whisper conditions on this before it starts decoding, so names,
        /// brands and jargon come out right instead of being repaired
        /// afterwards by a fuzzy match that can only guess. Ignored by the
        /// sherpa engine: an offline NemoCtc recognizer has no equivalent
        /// input (hotwords in sherpa-onnx exist for transducer models only).
        initial_prompt: Option<String>,
        reply: oneshot::Sender<Result<InferenceResult, String>>,
    },
    /// Upload to an OpenAI-compatible provider, with the same result/error
    /// contract as local inference for both dictation and file callers.
    TranscribeCloud {
        session_id: u64,
        audio: Arc<Vec<f32>>,
        speech_timing: SpeechTiming,
        cancel_flag: Arc<AtomicBool>,
        request: crate::cloud_stt::CloudSttRequest,
        reply: oneshot::Sender<Result<InferenceResult, String>>,
    },
    SetModel {
        name: String,
        spec: crate::model::ModelLoadSpec,
        /// Whether to surface the load. See [`ModelLoadReason`].
        reason: ModelLoadReason,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// Bundle verification may overlap microphone startup. Native model
    /// creation still requires a successful capture for this session.
    PrepareRestore {
        session_id: u64,
        name: String,
        ready: oneshot::Receiver<()>,
    },
    /// Best effort only. The final pass always has the entire recording.
    PrepareFragment {
        session_id: u64,
        trim: bool,
        model: String,
        language: Option<String>,
    },
    /// A chunk of audio for the live preview.
    ///
    /// A separate command rather than a side effect of `Transcribe`: the
    /// preview runs while recording, when there is nothing to transcribe yet. A
    /// non-streaming model swallows this command silently.
    PreviewChunk {
        session_id: u64,
        /// Where the chunk starts in the recording.
        offset: usize,
        samples: Vec<f32>,
    },
    /// Forget the accumulated hypothesis before a new dictation.
    PreviewReset {
        session_id: u64,
        language: Option<String>,
    },
    PreviewEnd {
        session_id: u64,
    },
    /// Drop the loaded model and free its memory. The reply fires only after
    /// the contexts are gone, so a caller about to delete the model files
    /// knows nothing is holding them open any more.
    UnloadModel {
        reply: oneshot::Sender<()>,
    },
    /// Unload the model if the engine has been idle for longer than `after`.
    ///
    /// The engine decides for itself rather than whoever sent the command:
    /// between the decision and its execution the queue has time to accept a
    /// dictation, and an unchecked "unload" would drop the model right before it
    /// is needed. Idleness is measured here too — by the last command, not by
    /// external signs of being busy.
    UnloadIdle {
        after: std::time::Duration,
    },
    /// Retry a deferred cloud-mode release, including with idle unloading off.
    CheckModelResidency,
    Shutdown,
}

/// `EngineEvent` channel MUST be `tokio::sync::mpsc`, NOT `std::sync::mpsc`.
/// Reason: dispatcher in `lib.rs::setup()` is an async tokio task that
/// uses `.recv().await`. `std::sync::mpsc::Receiver::recv()` is sync (no
/// `.await`), and holding `std::sync::Mutex` across `.await` is a deadlock
/// risk + clippy warning. Engine thread (in `std::thread::spawn`) uses
/// `event_tx.blocking_send()`, which is the documented interop API for
/// non-tokio producers.
pub type EngineEventTx = tmpsc::Sender<EngineEvent>;
pub type EngineEventRx = tmpsc::Receiver<EngineEvent>;

#[derive(Debug, Clone)]
pub enum EngineEvent {
    ModelLoading {
        name: String,
    },
    ModelReady {
        name: String,
    },
    /// The model was unloaded from memory on idle.
    ModelUnloaded {
        name: String,
    },
    /// The model came back into memory after an idle unload.
    ///
    /// Separate from `ModelReady`: that one drives the UI state machine
    /// ("loading" → "ready"), while here only the lists need refreshing — at
    /// that moment the dictation state belongs to the dictation itself.
    ModelRestored {
        name: String,
    },
    ModelLoadFailed {
        name: String,
        error: String,
    },
    InferenceStarted {
        session_id: u64,
    },
    InferenceCompleted {
        session_id: u64,
        result: Result<InferenceResult, String>,
    },
    /// The growing hypothesis during a dictation. It may be displayed but not
    /// inserted: the next chunk of audio is free to rewrite what was shown.
    PreviewText {
        session_id: u64,
        text: String,
    },
}

/// Publish the model and its current backend together, independently of the
/// preference used for the next load.
#[derive(Debug, Clone)]
pub struct LoadedModel {
    pub id: String,
    pub compute: Compute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compute {
    Cpu,
    Gpu,
}

impl Compute {
    fn for_spec(spec: &crate::model::ModelLoadSpec) -> Self {
        match spec {
            crate::model::ModelLoadSpec::Whisper { use_gpu, .. }
                if crate::hardware_profile::compute(false, *use_gpu) != "cpu" =>
            {
                Self::Gpu
            }
            _ => Self::Cpu,
        }
    }

    pub(crate) fn device(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct InferenceResult {
    /// Captured after decoding, since a failed GPU graph can retry on CPU.
    #[serde(skip)]
    pub compute: Option<Compute>,
    #[serde(skip)]
    pub cloud_stt: Option<crate::cloud_stt::CloudSttRoute>,
    pub session_id: u64,
    pub text: String,
    pub language: Option<String>,
    /// Model captured by the engine thread at the start of this inference.
    /// Do not derive this later from config or the shared runtime slot: a
    /// queued model switch may complete before the dispatcher writes history.
    #[serde(default)]
    pub model_id: Option<String>,
    pub inference_time_ms: u64,
    /// Duration of the captured audio in seconds (samples / 16 kHz). Carried
    /// back so the dispatcher can record it in per-entry history + daily
    /// stats. Failed inference travels as `Err` instead of an empty result.
    #[serde(default)]
    pub audio_seconds: f64,
    /// Estimated speech time with short pauses; internal statistics only.
    #[serde(skip)]
    pub speech_seconds: Option<f64>,
    /// Independent evidence for silence filtering. Never persisted or sent to the UI.
    #[serde(skip)]
    pub silent_pcm: bool,
}

/// What to do with a live-preview chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewAction {
    /// A chunk from a dictation that arrived too late — drop it.
    Skip,
    /// The first chunk of a new dictation — forget the previous hypothesis and
    /// start from scratch.
    Restart,
    /// A continuation of the current one.
    Continue,
}

/// Which dictation a preview chunk belongs to.
///
/// The audio tap is detached on stop, but up to a second of already-recorded
/// audio remains in its queue, and the forwarding thread honestly drains it —
/// sometimes after the next dictation has already begun. Without this check such
/// a chunk feeds the recognizer the tail of the previous phrase, and the first
/// hypothesis of the new one starts with someone else's words.
///
/// Session numbers only grow, so a smaller number is always the past.
pub fn preview_action(current: Option<u64>, incoming: u64) -> PreviewAction {
    match current {
        Some(active) if active == incoming => PreviewAction::Continue,
        Some(active) if active > incoming => PreviewAction::Skip,
        _ => PreviewAction::Restart,
    }
}

/// Engine thread entry point. Owns the WhisperContext lifecycle.
/// All channels use `tokio::sync::mpsc` so engine thread (std::thread)
/// uses `blocking_recv()`/`blocking_send()` and dispatcher (async task)
/// uses `.recv().await`.
pub fn engine_thread_main(
    mut cmd_rx: tokio::sync::mpsc::Receiver<EngineCommand>,
    event_tx: tokio::sync::mpsc::Sender<EngineEvent>,
    app_handle: AppHandle,
    engine_current_model: Arc<std::sync::Mutex<Option<LoadedModel>>>,
) {
    let mut engine = Engine {
        whisper_state: None,
        whisper_ctx: None,
        sherpa: None,
        tinyasr: None,
        last_preview: String::new(),
        preview_session: None,
        preview_fed: None,
        preview_gap_count: 0,
        preview_fallback_count: 0,
        loaded_spec: None,
        last_activity: std::time::Instant::now(),
        events: event_tx,
        app: app_handle,
        current_model: engine_current_model,
    };
    while let Some(cmd) = cmd_rx.blocking_recv() {
        // The mark is set when a command arrives; transcriptions that run
        // longer than the idle timeout set it again when they finish — by the
        // next check their start is already too old.
        //
        // The idle check itself does not count as work: otherwise the engine
        // would push its own timer forward on every tick and never reach it.
        if !matches!(
            cmd,
            EngineCommand::UnloadIdle { .. }
                | EngineCommand::CheckModelResidency
                | EngineCommand::PrepareFragment { .. }
        ) {
            engine.last_activity = std::time::Instant::now();
        }
        match cmd {
            EngineCommand::PrepareFragment {
                session_id,
                trim,
                model,
                language,
            } => {
                let fragments =
                    engine.prepare_fragment(session_id, trim, &model, language.as_deref());
                engine
                    .app
                    .state::<crate::state::AppState>()
                    .finish_fragment(session_id, fragments);
            }
            EngineCommand::Transcribe {
                session_id,
                audio,
                audio_offset,
                speech_frames,
                speech_timing,
                cancel_flag,
                language,
                initial_prompt,
                reply,
            } => engine.transcribe(
                Job {
                    session_id,
                    fragments: engine
                        .app
                        .state::<crate::state::AppState>()
                        .take_fragments(session_id)
                        .filter(|early| early.matches_offset(audio_offset)),
                    speech_frames,
                    speech_timing,
                    cancel_flag,
                    reply,
                },
                &audio,
                audio_offset,
                language.as_deref(),
                initial_prompt.as_deref(),
            ),
            EngineCommand::TranscribeCloud {
                session_id,
                audio,
                speech_timing,
                cancel_flag,
                request,
                reply,
            } => engine.transcribe_cloud(
                Job {
                    session_id,
                    fragments: None,
                    speech_frames: None,
                    speech_timing,
                    cancel_flag,
                    reply,
                },
                audio.len(),
                request,
            ),
            EngineCommand::SetModel {
                name,
                spec,
                reason,
                reply,
            } => engine.set_model(name, spec, reason, reply, || true),
            EngineCommand::PrepareRestore {
                session_id,
                name,
                ready,
            } => {
                engine.prepare_restore(session_id, name, ready);
            }
            EngineCommand::PreviewChunk {
                session_id,
                offset,
                samples,
            } => engine.preview_chunk(session_id, offset, &samples),
            EngineCommand::PreviewReset {
                session_id,
                language,
            } => engine.preview_reset(session_id, language.as_deref()),
            EngineCommand::PreviewEnd { session_id } => {
                if engine.preview_session == Some(session_id) {
                    if let Some(asr) = &mut engine.tinyasr {
                        asr.stop_preview();
                    }
                }
            }
            EngineCommand::UnloadModel { reply } => {
                engine.unload("delete");
                let _ = reply.send(());
            }
            EngineCommand::UnloadIdle { after } => engine.unload_idle(after),
            EngineCommand::CheckModelResidency => {}
            EngineCommand::Shutdown => break,
        }
        engine.release_cloud_model();
    }
    log::info!("whisper engine thread exiting");
}

/// What both transcription commands carry besides their input.
struct Job {
    session_id: u64,
    fragments: Option<Box<crate::sherpa::EarlyFragments>>,
    speech_frames: Option<SpeechFrames>,
    speech_timing: SpeechTiming,
    cancel_flag: Arc<AtomicBool>,
    reply: oneshot::Sender<Result<InferenceResult, String>>,
}

impl Job {
    fn cancelled(&self) -> bool {
        self.cancel_flag.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Text and reported language of a finished local transcription.
type Decoded = Result<(String, Option<String>), String>;

/// Both decoders can return no tokens when speech starts immediately.
/// Supply left context only on an empty final pass. Padding the first pass
/// also changes correctly recognized words and measurements.
fn decode_with_command_retry(
    model: Option<&str>,
    language: Option<&str>,
    audio: &[f32],
    settings: impl FnOnce() -> Option<crate::config::Config>,
    cancelled: impl Fn() -> bool,
    mut decode: impl FnMut(&[f32]) -> Decoded,
) -> Decoded {
    let first = decode(audio)?;
    const RATE: usize = 16_000;
    let lead_ms = match model {
        Some("tinyasr-en-ru-uk") => 600,
        Some("nemotron-streaming") => 400,
        _ => return Ok(first),
    };
    if !first.0.is_empty()
        || !matches!(language, None | Some("" | "auto" | "ru"))
        || audio.is_empty()
        || audio.len() > RATE * 2
        || silent_pcm(audio)
    {
        return Ok(first);
    }
    if cancelled() {
        return Err("transcribe cancelled before short speech retry".into());
    }
    let Some(config) = settings() else {
        return Ok(first);
    };
    let fmt = &config.as_value()["text_formatting"];
    if fmt["voice_punctuation"] != true || fmt["enabled"] == false {
        return Ok(first);
    }
    let effective = crate::config::with_effective_language(config.as_value());
    if !matches!(effective["language"].as_str(), Some("ru" | "auto")) {
        return Ok(first);
    }
    let start = RATE * lead_ms / 1000;
    let mut padded = vec![0.0; start + audio.len()];
    padded[start..].copy_from_slice(audio);
    let retry = decode(&padded)?;
    if cancelled() {
        return Err("transcribe cancelled during short speech retry".into());
    }
    // A shifted decode can turn «сто пять» into «15». Only recover a command
    // that the normal formatter accepts, including the user's replacement rules.
    if !retry.0.is_empty()
        && crate::formatter::format_for_delivery(&effective, &retry.0)
            .0
            .standalone_command
    {
        Ok(retry)
    } else {
        Ok(first)
    }
}

fn open_whisper(
    path: &std::path::Path,
    use_gpu: bool,
) -> Result<whisper_rs::WhisperContext, String> {
    let path = path.to_str().ok_or("invalid model path encoding")?;
    let params = whisper_rs::WhisperContextParameters {
        use_gpu,
        ..Default::default()
    };
    whisper_rs::WhisperContext::new_with_params(path, params)
        .map_err(|e| format!("model load: {e}"))
}

#[cfg(any(feature = "gpu-vulkan", test))]
fn cpu_retry_path<'a>(
    spec: Option<&'a crate::model::ModelLoadSpec>,
    error: &whisper_rs::WhisperError,
    cancelled: bool,
) -> Option<&'a std::path::Path> {
    // whisper.cpp 1.7.4 reports failed graphs during language detection,
    // encoding and both decoder passes via negative return codes.
    match (spec, error) {
        (
            Some(crate::model::ModelLoadSpec::Whisper {
                path,
                use_gpu: true,
            }),
            whisper_rs::WhisperError::GenericError(-3 | -6 | -8 | -9),
        ) if !cancelled => Some(path),
        _ => None,
    }
}

/// Everything the engine thread owns.
///
/// Field order is drop order, and it matters: the Whisper state holds raw
/// pointers into the context, so dropping the context first would leave them
/// dangling. Every explicit unload drops them in the same order.
struct Engine {
    whisper_state: Option<whisper_rs::WhisperState>,
    whisper_ctx: Option<whisper_rs::WhisperContext>,
    /// Sherpa's C recognizer is !Send/!Sync and stays on this engine thread.
    sherpa: Option<crate::sherpa::SherpaRecognizer>,
    tinyasr: Option<Box<crate::tinyasr::Recognizer>>,
    /// The last hypothesis sent. Chunks arrive several dozen times a second
    /// while the text changes far more rarely: without this memory the overlay
    /// would receive fifty identical events per second.
    last_preview: String,
    preview_session: Option<u64>,
    /// How much of `preview_session`'s recording the streaming preview has
    /// fed, while it holds exactly that prefix. A dropped chunk, a failed feed
    /// or a model change clears it, and the final pass then decodes the whole
    /// recording again.
    preview_fed: Option<usize>,
    /// Gaps and final full-pass fallbacks in this preview session. No audio/text.
    preview_gap_count: u64,
    preview_fallback_count: u64,
    /// How the model in memory was loaded, to recognise a request for the same.
    loaded_spec: Option<crate::model::ModelLoadSpec>,
    /// When the engine last did work. Idleness is measured from here, and it
    /// is what takes the model out of memory (`UnloadIdle`).
    last_activity: std::time::Instant,
    events: EngineEventTx,
    app: AppHandle,
    current_model: Arc<std::sync::Mutex<Option<LoadedModel>>>,
}

/// Require every sample to be below half a 16-bit PCM quantization step.
pub(crate) fn silent_pcm(audio: &[f32]) -> bool {
    !audio.is_empty() && audio.iter().all(|sample| sample.abs() < 0.5 / 32768.0)
}

impl Engine {
    fn loaded_id(&self) -> Option<String> {
        crate::mutex_recover::lock(&self.current_model)
            .as_ref()
            .map(|m| m.id.clone())
    }

    fn publish_model(&self, name: &str) {
        *crate::mutex_recover::lock(&self.current_model) =
            self.loaded_spec.as_ref().map(|spec| LoadedModel {
                id: name.to_owned(),
                compute: Compute::for_spec(spec),
            });
    }

    fn prepare_fragment(
        &mut self,
        session_id: u64,
        trim: bool,
        queued_model: &str,
        language: Option<&str>,
    ) -> Option<Box<crate::sherpa::EarlyFragments>> {
        let state = self.app.state::<crate::state::AppState>();
        let stopped = || {
            state
                .current_session_id
                .load(std::sync::atomic::Ordering::Acquire)
                != session_id
        };
        if stopped() || !state.owns_dictation(session_id) {
            return None;
        }
        let model = self.loaded_id()?;
        if model != queued_model {
            return None;
        }
        let multilingual = match crate::model::model_engine(&model).ok()? {
            crate::model::ModelEngine::SherpaNemoCtc => false,
            crate::model::ModelEngine::SherpaGigaamRnnt => true,
            _ => return None,
        };
        let recognizer = self.sherpa.as_mut()?;
        let mut fragments = state.take_fragments(session_id).unwrap_or_else(|| {
            let empty = crate::sherpa::EarlyFragments::new(model.clone());
            Box::new(if multilingual {
                empty.with_multilingual_hint(language)
            } else {
                empty
            })
        });
        if !fragments.matches_hint(language) {
            return Some(fragments);
        }
        if let Some(start) = fragments.next_start(&model) {
            if let Some(window) = state.recorder.fragment_window(start) {
                fragments.prepare(start, &window, trim, stopped, |samples| {
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        recognizer.decode_offline_fragment(samples, language, None)
                    }))
                    .map_err(crate::panic_msg)?
                });
            }
        }
        Some(fragments)
    }

    fn transcribe(
        &mut self,
        job: Job,
        audio: &[f32],
        audio_offset: usize,
        language: Option<&str>,
        initial_prompt: Option<&str>,
    ) {
        let session_id = job.session_id;
        // The tap may still be draining. Refine the complete recording independently.
        if let Some(asr) = &mut self.tinyasr {
            asr.stop_preview();
        }
        // Taken in any case: whichever way the final pass goes, it ends the
        // preview's stream.
        let preview_fed = self
            .preview_fed
            .take()
            .filter(|_| self.preview_session == Some(session_id));
        let mut rest = preview_fed.and_then(|fed| preview_rest(fed, audio, audio_offset));
        if self
            .sherpa
            .as_ref()
            .is_some_and(|model| model.is_streaming())
            && self.preview_session == Some(session_id)
            && !job.cancelled()
        {
            if rest.is_none() {
                self.preview_fallback_count = self.preview_fallback_count.saturating_add(1);
            }
            log::info!(
                "preview timing: session={session_id} gap_count={} fallback_count={} reused={} pending_samples={}",
                self.preview_gap_count,
                self.preview_fallback_count,
                rest.is_some(),
                rest.map_or(audio.len(), <[f32]>::len),
            );
        }
        let _ = self
            .events
            .blocking_send(EngineEvent::InferenceStarted { session_id });
        let started = std::time::Instant::now();
        let audio_seconds = audio.len() as f64 / 16000.0;
        let model_id = self.loaded_id();
        log::info!(
            "session {session_id}: transcribe start — {} samples ({:.2}s @16k), lang={:?}",
            audio.len(),
            audio_seconds,
            language
        );

        // A `cancel_recording` that arrived after this command was queued has
        // already flipped the flag. Bail before the expensive decode; the
        // dispatcher still gets `InferenceCompleted` and clears the registry.
        let decoded = if job.cancelled() {
            Err("transcribe cancelled before .full()".to_string())
        } else {
            let app = self.app.clone();
            decode_with_command_retry(
                model_id.as_deref(),
                language,
                audio,
                || {
                    app.try_state::<crate::state::AppState>()?
                        .session_config(session_id)
                },
                || job.cancelled(),
                |samples| {
                    if let Some(recognizer) = &self.tinyasr {
                        recognizer.transcribe(samples, language, || job.cancelled())
                    } else if let Some(recognizer) = self.sherpa.as_mut() {
                        // A retry starts a fresh stream from the entire padded recording.
                        decode_sherpa(
                            recognizer,
                            &job,
                            samples,
                            rest.take(),
                            language,
                            model_id.as_deref(),
                            initial_prompt,
                        )
                    } else {
                        self.decode_whisper(&job, samples, language, initial_prompt, started)
                    }
                },
            )
        };
        let Job {
            speech_timing,
            reply,
            ..
        } = job;
        let result = decoded.map(|(text, language)| InferenceResult {
            compute: self.loaded_spec.as_ref().map(Compute::for_spec),
            session_id,
            text,
            language,
            model_id,
            cloud_stt: None,
            inference_time_ms: started.elapsed().as_millis() as u64,
            audio_seconds,
            silent_pcm: silent_pcm(audio),
            speech_seconds: speech_timing.resolve(),
        });
        // Both completion channels retain errors: file callers consume the
        // reply while dictation uses the event dispatcher.
        complete_inference(session_id, result, &self.events, reply);
        self.last_activity = std::time::Instant::now();
    }

    fn decode_whisper(
        &mut self,
        job: &Job,
        audio: &[f32],
        language: Option<&str>,
        initial_prompt: Option<&str>,
        started: std::time::Instant,
    ) -> Decoded {
        use std::panic::AssertUnwindSafe;
        let session_id = job.session_id;
        // Lazy create_state on first Transcribe after SetModel. WhisperState
        // is a thin handle into WhisperContext; creating it on demand avoids
        // paying the cost upfront in SetModel.
        if self.whisper_state.is_none() {
            let Some(ctx) = self.whisper_ctx.as_ref() else {
                // Translators: keep this message self-contained — it surfaces
                // in the recording overlay verbatim when the user presses the
                // hotkey before downloading a model. Tell them WHAT is
                // missing, WHERE to get it, and HOW.
                return Err(crate::ui_text::t(
                    "Модель не загружена. Откройте раздел «Модели» и выберите модель.",
                ));
            };
            let started = std::time::Instant::now();
            let state = ctx.create_state().map_err(|e| format!("create_state: {e}"));
            log_model_timing("state", "first_inference", started, state.is_ok());
            self.whisper_state = Some(state?);
        }

        let multilingual = self
            .whisper_ctx
            .as_ref()
            .is_none_or(|ctx| ctx.is_multilingual());
        let n_threads = decode_threads();
        let mut params = decode_params(
            whisper_rs::SamplingStrategy::Greedy { best_of: 1 },
            language,
            multilingual,
            n_threads,
            initial_prompt,
        );
        // SAFETY: `job` holds the flag's Arc for the whole `full()` call below.
        unsafe { abort_when(&mut params, &job.cancel_flag) };

        // catch_unwind protects against Rust panics. C++ ggml SIGSEGV from
        // malformed input would still abort the process — that is mitigated
        // by the SHA-256 model check + PCM finite-32 guard elsewhere.
        log::info!("session {session_id}: calling whisper .full() on {n_threads} threads");
        let state = self.whisper_state.as_mut().expect("state created above");
        let panic_result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            run_whisper(state, params, audio, || job.cancelled())
        }));
        log::info!(
            "session {session_id}: whisper .full() returned in {}ms (ok={})",
            started.elapsed().as_millis(),
            panic_result.is_ok()
        );
        match panic_result {
            Ok(Ok(text)) => Ok((text, None)),
            Ok(Err(_)) if job.cancelled() => Err("whisper transcribe cancelled".to_string()),
            Ok(Err(e)) => {
                #[cfg(feature = "gpu-vulkan")]
                if let Some(path) = cpu_retry_path(self.loaded_spec.as_ref(), &e, job.cancelled()) {
                    log::warn!("Whisper Vulkan graph failed, retrying on CPU");
                    // Keep the existing context if reopening the file fails.
                    let cpu = open_whisper(path, false)?;
                    let spec = crate::model::ModelLoadSpec::Whisper {
                        path: path.to_owned(),
                        use_gpu: false,
                    };
                    self.whisper_state = None;
                    self.whisper_ctx = Some(cpu);
                    // The CPU spec prevents a second retry and leaves settings intact.
                    self.loaded_spec = Some(spec);
                    if let Some(name) = self.loaded_id() {
                        self.publish_model(&name);
                        // Refresh runtime status without changing the recording state.
                        let _ = self
                            .events
                            .blocking_send(EngineEvent::ModelRestored { name });
                    }
                    if job.cancelled() {
                        return Err("whisper transcribe cancelled".into());
                    }
                    return self.decode_whisper(job, audio, language, initial_prompt, started);
                }
                Err(format!("whisper error: {e}"))
            }
            Err(_) => {
                // After a panic the FFI state is half-broken — drop it so the
                // next Transcribe recreates it via ctx.create_state().
                self.whisper_state = None;
                Err("whisper panicked".to_string())
            }
        }
    }

    fn transcribe_cloud(
        &mut self,
        job: Job,
        samples: usize,
        request: crate::cloud_stt::CloudSttRequest,
    ) {
        // Bypasses the local engine entirely, but the engine thread still owns
        // the lifecycle (InferenceStarted / InferenceCompleted), so the
        // dispatcher needs no separate branch.
        let session_id = job.session_id;
        let _ = self
            .events
            .blocking_send(EngineEvent::InferenceStarted { session_id });
        let started = std::time::Instant::now();
        let audio_seconds = samples as f64 / 16000.0;
        let silent_pcm = silent_pcm(&request.audio);
        let model_id = Some(request.model.clone());
        // The credential lookup and the engine queue both outlive settings
        // changes. Recheck immediately before the first upload without marking
        // the session user-cancelled so any opted-in WAV stays recoverable.
        let state = self.app.state::<crate::state::AppState>();
        let route_changed = !job.cancelled()
            && !crate::cloud_route_is_current(&self.app, state.session_config(session_id).as_ref());
        let outcome = if job.cancelled() {
            Err("cloud transcribe cancelled before request".to_string())
        } else if route_changed {
            Err(crate::CLOUD_ROUTE_REVOKED_ERROR.to_string())
        } else {
            match crate::cloud_stt::transcribe_blocking(request, Arc::clone(&job.cancel_flag)) {
                Ok(_) if job.cancelled() => {
                    Err("cloud transcribe cancelled after response".to_string())
                }
                outcome => outcome,
            }
        };
        let Job {
            speech_timing,
            reply,
            ..
        } = job;
        let result = outcome.map(|cloud| InferenceResult {
            compute: None,
            session_id,
            text: cloud.text,
            language: None,
            model_id,
            cloud_stt: Some(cloud.route),
            inference_time_ms: started.elapsed().as_millis() as u64,
            audio_seconds,
            silent_pcm,
            speech_seconds: speech_timing.resolve(),
        });
        complete_inference(session_id, result, &self.events, reply);
        self.last_activity = std::time::Instant::now();
    }

    fn prepare_restore(&mut self, session_id: u64, name: String, ready: oneshot::Receiver<()>) {
        let app = self.app.clone();
        let state = app.state::<crate::state::AppState>();
        let current = || state.owns_dictation(session_id) && !state.is_cancelled(session_id);
        if self.loaded_spec.is_some() || !current() || !crate::model::is_downloaded(&name) {
            return;
        }
        let Ok(
            spec @ (crate::model::ModelLoadSpec::Sherpa { .. }
            | crate::model::ModelLoadSpec::TinyAsr { .. }),
        ) = crate::model::model_load_spec(&name, false)
        else {
            return;
        };
        let (reply, _) = oneshot::channel();
        self.set_model(name, spec, ModelLoadReason::Restore, reply, || {
            capture_confirmed(ready) && current()
        });
    }

    fn set_model(
        &mut self,
        name: String,
        spec: crate::model::ModelLoadSpec,
        reason: ModelLoadReason,
        reply: oneshot::Sender<Result<(), String>>,
        can_open: impl FnOnce() -> bool,
    ) {
        // Verification can finish after the person switches to cloud or
        // chooses another model. Automatic work must not undo that choice.
        if !crate::model_load_is_current(&self.app, &name, reason, Some(&spec)) {
            let _ = reply.send(Ok(()));
            return;
        }
        // A restore of what is already in memory is a restore that arrived
        // too late. Capture queues one whenever nothing is loaded, and
        // "loaded" only becomes true when the load finishes — so a second
        // dictation started while the first restore was still reading
        // gigabytes off disk queues its own. Honouring it would drop a
        // working model and rebuild it from scratch, re-hashing the bundle on
        // the way, while the transcription it was meant to serve waits behind
        // that in the queue. The queue is ordered, so by the time a duplicate
        // is read the original has either succeeded — and this is it — or
        // failed, leaving the slot empty for a genuine retry.
        //
        // Startup and the first dictation can also race for the same slot.
        let loaded = crate::mutex_recover::lock(&self.current_model)
            .as_ref()
            .is_some_and(|m| m.id == name);
        if already_loaded(loaded, reason, self.loaded_spec.as_ref(), &spec) {
            log::debug!("model {name} is already in memory, skipping {reason:?} load");
            let _ = reply.send(Ok(()));
            if reason.shows_status() {
                let _ = self.events.blocking_send(EngineEvent::ModelReady { name });
            }
            return;
        }
        // A replacement discards the live session. Keep the same decoder through
        // the final pass, including the gap between stopping and queuing audio.
        if self.tinyasr.is_some()
            && reason == ModelLoadReason::Requested
            && self.app.state::<crate::state::AppState>().dictation_id() != 0
        {
            let _ = reply.send(Err(crate::engine_busy_message()));
            return;
        }
        // Queue before hashing so a concurrent restore cannot start a second
        // read. Keep the resident model until the files and route are checked.
        #[cfg(sotto_sherpa)]
        let mut opening = if reason == ModelLoadReason::Startup
            && reason.verifies_on_engine()
            && !matches!(spec, crate::model::ModelLoadSpec::Whisper { .. })
        {
            let result = crate::model_cache::check_open(&name, reason);
            if !crate::model_load_is_current(&self.app, &name, reason, Some(&spec)) {
                let _ = reply.send(Ok(()));
                return;
            }
            match result {
                Ok(checked) => Some(checked),
                Err(message) => {
                    let _ = reply.send(Err(message));
                    return;
                }
            }
        } else {
            None
        };
        if reason.shows_status() {
            let _ = self
                .events
                .blocking_send(EngineEvent::ModelLoading { name: name.clone() });
        }
        log::info!("loading model {name} ({spec:?}, {reason:?})");
        let result = self.load(
            &name,
            spec,
            reason,
            can_open,
            #[cfg(sotto_sherpa)]
            &mut opening,
        );
        self.publish_model(&name);
        // Only now can deletion see the new slot and queue an unload.
        #[cfg(sotto_sherpa)]
        drop(opening);
        match result {
            Ok(()) => {
                let _ = reply.send(Ok(()));
                let _ = self.events.blocking_send(match reason {
                    ModelLoadReason::Requested
                    | ModelLoadReason::Startup
                    | ModelLoadReason::DeviceChanged => EngineEvent::ModelReady { name },
                    ModelLoadReason::Restore => EngineEvent::ModelRestored { name },
                });
            }
            Err(err_msg) => {
                // A failed restore stays silent here not because it does not
                // matter, but because the transcription that follows will
                // report it: it will hit an empty engine and show exactly the
                // same trouble in words about the model. A "failed to load"
                // pill in the middle of a recording would explain it too early
                // and to the wrong person.
                if reason.shows_status() {
                    let _ = self.events.blocking_send(EngineEvent::ModelLoadFailed {
                        name,
                        error: err_msg.clone(),
                    });
                } else {
                    log::warn!("restoring model {name} into memory failed: {err_msg}");
                }
                let _ = reply.send(Err(err_msg));
            }
        }
    }

    /// Replace whatever is loaded. A failed load leaves nothing loaded: the
    /// shared model slot is cleared on error, so keeping the previous Whisper
    /// context would transcribe with a model the UI no longer considers
    /// loaded.
    fn load(
        &mut self,
        name: &str,
        spec: crate::model::ModelLoadSpec,
        reason: ModelLoadReason,
        can_open: impl FnOnce() -> bool,
        #[cfg(sotto_sherpa)] opening: &mut Option<crate::model_cache::CheckedOpen>,
    ) -> Result<(), String> {
        self.drop_models("replace");
        let loaded_spec = spec.clone();
        match spec {
            crate::model::ModelLoadSpec::Whisper { path, use_gpu } => {
                let started = std::time::Instant::now();
                let ctx = open_whisper(&path, use_gpu);
                log_model_timing("context", reason.label(), started, ctx.is_ok());
                self.whisper_ctx = Some(ctx?);
            }
            crate::model::ModelLoadSpec::TinyAsr { files } => {
                #[cfg(sotto_sherpa)]
                if opening.is_none() {
                    *opening = Some(crate::model_cache::check_open(name, reason)?);
                }
                if !can_open() {
                    return Err("capture restore not confirmed".into());
                }
                self.tinyasr = Some(Box::new(crate::tinyasr::Recognizer::open(&files)?));
            }
            crate::model::ModelLoadSpec::Sherpa { engine, files } => {
                // Restores are queued synchronously at capture start. Hashing
                // here keeps slow disk I/O ahead of all audio commands without
                // blocking capture or the UI.
                let threads = crate::sherpa::inference_threads(name);
                #[cfg(sotto_sherpa)]
                let cached = {
                    let checked = match opening {
                        Some(checked) => checked,
                        None => opening.insert(crate::model_cache::check_open(name, reason)?),
                    };
                    checked.open(&files, threads, can_open)?
                };
                #[cfg(not(sotto_sherpa))]
                let cached = {
                    if reason == ModelLoadReason::Restore {
                        crate::model::verify_bundle_files(name)?;
                    }
                    if !can_open() {
                        return Err("capture restore not confirmed".into());
                    }
                    None
                };
                self.sherpa = Some(match cached {
                    Some(recognizer) => recognizer,
                    None => {
                        let started = std::time::Instant::now();
                        let recognizer =
                            crate::sherpa::SherpaRecognizer::open(engine, &files, threads);
                        log_model_timing("context", reason.label(), started, recognizer.is_ok());
                        recognizer?
                    }
                });
            }
        }
        self.loaded_spec = Some(loaded_spec);
        Ok(())
    }

    /// CRITICAL drop order: the Whisper state holds raw pointers into the
    /// context and must go first; dropping the context first leaves a
    /// use-after-free for the next `state.full()`.
    fn drop_models(&mut self, reason: &'static str) {
        let started = std::time::Instant::now();
        let had_model = self.loaded_spec.is_some();
        self.preview_fed = None;
        self.loaded_spec = None;
        self.whisper_state = None;
        self.sherpa = None;
        self.tinyasr = None;
        self.whisper_ctx = None;
        if had_model {
            log_model_timing("unload", reason, started, true);
        }
    }

    fn unload(&mut self, reason: &'static str) {
        *crate::mutex_recover::lock(&self.current_model) = None;
        self.drop_models(reason);
    }

    fn release_cloud_model(&mut self) {
        if self.loaded_spec.is_none() {
            return;
        }
        let claim = self
            .app
            .try_state::<crate::state::AppState>()
            .and_then(|state| state.claim_cloud_model_release());
        let Some(_claim) = claim else {
            return;
        };
        let Some(name) = self.loaded_id() else {
            return;
        };
        self.unload("cloud");
        let _ = self
            .events
            .blocking_send(EngineEvent::ModelUnloaded { name });
    }

    fn unload_idle(&mut self, after: std::time::Duration) {
        let Some(name) = self.loaded_id() else {
            return;
        };
        let idle = self.last_activity.elapsed();
        if idle < after || app_is_busy(&self.app) {
            return;
        }
        log::info!(
            "unloading model {name}: idle {} s, threshold {} s",
            idle.as_secs(),
            after.as_secs()
        );
        self.unload("idle");
        let _ = self
            .events
            .blocking_send(EngineEvent::ModelUnloaded { name });
    }

    fn preview_chunk(&mut self, session_id: u64, offset: usize, samples: &[f32]) {
        match preview_action(self.preview_session, session_id) {
            PreviewAction::Skip => return,
            // Without the reset we lack the language and must not reuse an old session.
            PreviewAction::Restart if self.tinyasr.is_some() => return,
            PreviewAction::Restart => self.preview_reset(session_id, None),
            PreviewAction::Continue => {}
        }
        let fed = self.preview_fed.take();
        if fed.is_some_and(|expected| expected != offset) {
            self.preview_gap_count = self.preview_gap_count.saturating_add(1);
        }
        let preview = if let Some(asr) = &mut self.tinyasr {
            // Pending draft work must not delay the independent final pass.
            let state = self.app.state::<crate::state::AppState>();
            if !state.owns_dictation(session_id) || !state.recorder.is_recording() {
                return;
            }
            asr.feed_preview(samples)
        } else if let Some(recognizer) = &mut self.sherpa {
            recognizer.feed_preview(16_000, samples)
        } else {
            return;
        };
        if fed == Some(offset) && preview.is_ok() {
            self.preview_fed = Some(offset + samples.len());
        }
        match preview {
            // Only an explicit empty update clears the previous hypothesis.
            Ok(None) => {}
            Ok(Some(text)) => {
                if text != self.last_preview {
                    self.last_preview.clone_from(&text);
                    let _ = self
                        .events
                        .blocking_send(EngineEvent::PreviewText { session_id, text });
                }
            }
            Err(error) => log::warn!("session {session_id}: live preview failed: {error}"),
        }
    }

    fn preview_reset(&mut self, session_id: u64, language: Option<&str>) {
        // The session is remembered even without a recognizer: it decides the
        // fate of late chunks, not just state cleanup.
        self.preview_session = Some(session_id);
        self.last_preview.clear();
        self.preview_fed = Some(0);
        self.preview_gap_count = 0;
        self.preview_fallback_count = 0;
        if let Some(asr) = &mut self.tinyasr {
            if let Err(error) = asr.start_preview(language) {
                log::warn!("session {session_id}: live preview failed: {error}");
            }
        } else if let Some(recognizer) = self.sherpa.as_mut() {
            recognizer.reset_preview();
        }
    }
}

/// Whether a `SetModel` asks for the model in memory as it already is. A
/// restore only needs the name to match; a request also the way it is
/// loaded, since a device change reloads the same model.
fn already_loaded(
    loaded: bool,
    reason: ModelLoadReason,
    loaded_spec: Option<&crate::model::ModelLoadSpec>,
    spec: &crate::model::ModelLoadSpec,
) -> bool {
    loaded && (reason == ModelLoadReason::Restore || loaded_spec == Some(spec))
}

/// Called only on the dedicated engine thread. A small bundle can finish
/// verification before the device opens. Give it a bounded head start without
/// holding the cache lock indefinitely on a microphone permission prompt.
pub(crate) fn capture_confirmed(mut ready: oneshot::Receiver<()>) -> bool {
    match ready.try_recv() {
        Ok(()) => true,
        Err(oneshot::error::TryRecvError::Closed) => false,
        Err(oneshot::error::TryRecvError::Empty) => {
            let result = tauri::async_runtime::block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(1), &mut ready).await
            });
            match result {
                Ok(opened) => opened.is_ok(),
                Err(_) => {
                    // A concurrent send either succeeds and is consumed here,
                    // or fails and makes capture queue the normal restore.
                    ready.close();
                    ready.try_recv().is_ok()
                }
            }
        }
    }
}

/// The recording after the `fed` samples the live preview has decoded, as a
/// slice of `audio`, which starts `audio_offset` samples into the recording.
/// `None` while the preview is behind that start: what it misses was trimmed.
fn preview_rest(fed: usize, audio: &[f32], audio_offset: usize) -> Option<&[f32]> {
    let skip = fed.checked_sub(audio_offset)?;
    Some(&audio[skip.min(audio.len())..])
}

/// Make `full()` stop once `flag` turns true. whisper.cpp asks between encoder
/// windows and decoder steps, so a cancelled long file frees the engine within
/// one window instead of after the whole recording.
///
/// The raw callback rather than whisper-rs's `set_abort_callback_safe`: in
/// 0.14.4 that one registers a trampoline for the closure's own type but hands
/// it a boxed trait object, which is undefined behaviour.
///
/// # Safety
/// `flag` must outlive every `full()` call made with `params`.
pub unsafe fn abort_when(params: &mut whisper_rs::FullParams, flag: &AtomicBool) {
    unsafe extern "C" fn requested(flag: *mut std::ffi::c_void) -> bool {
        // SAFETY: the caller of `abort_when` keeps the flag alive through `full()`.
        unsafe { &*(flag as *const AtomicBool) }.load(std::sync::atomic::Ordering::Relaxed)
    }
    unsafe {
        params.set_abort_callback(Some(requested));
        params.set_abort_callback_user_data(flag as *const AtomicBool as *mut std::ffi::c_void);
    }
}

/// Segmented models check cancellation between fragments. An in-flight native
/// decode cannot be interrupted safely; its result is discarded if cancelled.
fn decode_sherpa(
    recognizer: &mut crate::sherpa::SherpaRecognizer,
    job: &Job,
    audio: &[f32],
    preview_rest: Option<&[f32]>,
    language: Option<&str>,
    model_id: Option<&str>,
    initial_prompt: Option<&str>,
) -> Decoded {
    // Reject languages outside the bundle's declared list before native decode.
    // Qwen can condition decoding on the chosen language; other multilingual
    // bundles still detect it themselves.
    let languages = model_id.and_then(crate::model::model_languages);
    let requested = language.filter(|value| !value.is_empty() && *value != "auto");
    if let (Some(id), Some(asked)) = (model_id, requested) {
        if !crate::model::model_supports_language(id, asked) {
            return Err(crate::model::language_unsupported_message(
                languages.unwrap_or_default(),
            ));
        }
    }
    // A monolingual model knows its language better than the request does;
    // for the rest we report what was asked for.
    let reported_language = match languages {
        Some([single]) => Some((*single).to_string()),
        _ => requested.map(str::to_string),
    };
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let ctc = model_id.is_some_and(|id| {
            crate::model::model_engine(id).ok() == Some(crate::model::ModelEngine::SherpaNemoCtc)
        });
        let prepared = crate::sherpa::PreparedSegments {
            text: model_id
                .zip(job.fragments.as_ref())
                .map_or(&[][..], |(id, fragments)| {
                    fragments.for_request(id, if ctc { None } else { requested })
                }),
            frames: job.speech_frames.as_ref(),
        };
        if ctc {
            recognizer.finish_gigaam(audio, prepared, || job.cancelled())
        } else if !recognizer.is_streaming() {
            let fragment_seconds =
                model_id.map_or(crate::vad::FRAGMENT_SECONDS, crate::model::fragment_seconds);
            recognizer.finish_segmented(
                audio,
                fragment_seconds,
                prepared,
                requested,
                initial_prompt,
                || job.cancelled(),
            )
        } else if let Some(rest) = preview_rest {
            log::info!(
                "session {}: final pass continues the live preview, {} of {} samples left",
                job.session_id,
                rest.len(),
                audio.len()
            );
            recognizer.finish_preview(16_000, rest, || job.cancelled())
        } else {
            // A streaming model carries context across any length itself.
            recognizer.transcribe_unless(16_000, audio, || job.cancelled())
        }
    })) {
        Ok(Ok(_)) if job.cancelled() => {
            Err("sherpa transcribe cancelled after inference".to_string())
        }
        Ok(Ok(text)) => Ok((text, reported_language)),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("sherpa panicked".to_string()),
    }
}

/// Whether the app is busy right now — by human measure, not by its own.
///
/// While someone is dictating the command queue is empty: audio accumulates in
/// the recording and arrives as a single command at the very end. To the engine
/// that is indistinguishable from idling, and without this check the model would
/// leave memory right in the middle of a phrase. Transcribing a file holds the
/// engine the same way — long before `Transcribe`, already during decoding. Only
/// the application state knows about this, which is why this is the one place
/// where the engine thread looks outward.
pub(crate) fn app_is_busy(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<crate::state::AppState>() else {
        // The engine starts before the state is registered. So there is neither
        // a recording nor a file yet — and no busyness either.
        return false;
    };
    state.recorder.is_recording() || state.is_engine_busy()
}

fn complete_inference(
    session_id: u64,
    result: Result<InferenceResult, String>,
    event_tx: &EngineEventTx,
    reply: oneshot::Sender<Result<InferenceResult, String>>,
) {
    let _ = event_tx.blocking_send(EngineEvent::InferenceCompleted {
        session_id,
        result: result.clone(),
    });
    let _ = reply.send(result);
}

/// Append one whisper segment to the running transcript.
///
/// whisper.cpp prefixes most segments with a leading space (its tokenizer
/// emits `" word"` for word boundaries). The previous assembly pushed the
/// raw segment AND our own separator space, which left the final text with
/// a leading space on the first segment and a double space between
/// segments. We trim each segment and join with exactly one space so the
/// pasted text has no leading space and no internal double spaces.
/// Thread count for the CPU parts of the graph — which is all of it when the
/// context was built with `use_gpu = false`. whisper.cpp's default is
/// min(4, hw) — bump to available parallelism so turbo isn't needlessly slow
/// on many-core CPUs.
pub fn decode_threads() -> i32 {
    std::thread::available_parallelism()
        .map(|n| n.get().min(8) as i32)
        .unwrap_or(4)
}

/// Decoding parameters shared by the application and the offline evaluation
/// runner, so a measured run decodes exactly as dictation does.
pub fn decode_params<'a, 'b>(
    strategy: whisper_rs::SamplingStrategy,
    language: Option<&'a str>,
    multilingual: bool,
    n_threads: i32,
    initial_prompt: Option<&str>,
) -> whisper_rs::FullParams<'a, 'b> {
    let mut params = whisper_rs::FullParams::new(strategy);
    // Set the decode language explicitly. whisper.cpp's default is "en",
    // which produces garbage (or empty) output for other languages; an
    // empty/absent/"auto" value means auto-detect.
    // English-only (`.en`) models would still run the detection pass for
    // "auto", roughly doubling their time for a fixed answer.
    match language {
        _ if !multilingual => params.set_language(Some("en")),
        // Older profiles may still carry another decoder's regional tag.
        Some(lang) if crate::model::WHISPER_LANGUAGES.contains(&lang) => {
            params.set_language(Some(lang))
        }
        _ => params.set_language(Some("auto")),
    }
    params.set_n_threads(n_threads);
    // Custom vocabulary, if any. `set_initial_prompt` panics on an interior
    // null byte (it builds a CString), and config JSON can carry one, so the
    // string is sanitised first.
    if let Some(prompt) = initial_prompt {
        let sanitized: String = prompt.chars().filter(|c| *c != '\0').collect();
        if !sanitized.trim().is_empty() {
            params.set_initial_prompt(&sanitized);
        }
    }
    // Silence whisper.cpp's own stdout/stderr chatter — in a windowed app
    // there is no console and it only adds noise.
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params
}

/// whisper.cpp 1.7.4 reflect-pads the input by 200 samples on each side and
/// reads past the end of a shorter buffer. It returns no segments for input
/// under one second anyway, so such input is not passed in.
const MIN_WHISPER_SAMPLES: usize = 201;

/// One Whisper pass over `audio`, its segments joined into text.
pub fn run_whisper(
    state: &mut whisper_rs::WhisperState,
    params: whisper_rs::FullParams<'_, '_>,
    audio: &[f32],
    cancelled: impl Fn() -> bool,
) -> Result<String, whisper_rs::WhisperError> {
    let mut text = String::new();
    if audio.len() < MIN_WHISPER_SAMPLES {
        // The state still holds the previous pass's segments.
        return Ok(text);
    }
    state.full(params, audio)?;
    for i in 0..state.full_n_segments()? {
        // Per-interval cancellation, best-effort: a long .full() call cannot
        // be interrupted mid-C++ execution without engine redesign, but the
        // tail can be skipped.
        if cancelled() {
            break;
        }
        match state.full_get_segment_text(i) {
            Ok(seg) => push_segment(&mut text, &seg),
            Err(e) => log::warn!("segment {i} read failed: {e}"),
        }
    }
    Ok(text)
}

pub fn push_segment(text: &mut String, segment: &str) {
    let seg = segment.trim();
    if seg.is_empty() {
        return;
    }
    if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(seg);
}

use std::path::PathBuf;

/// Resolve the on-disk path for a model by name.
///
/// Convention: `<cache_dir>/sotto/models/ggml-<name>.bin`. The directory
/// itself is decided by [`crate::model::models_dir`], so the path is spelled
/// out in one place only.
pub fn resolve_model_path(model_name: &str) -> Result<PathBuf, String> {
    let models_dir = crate::model::models_dir()?;
    std::fs::create_dir_all(&models_dir).map_err(|e| format!("create models dir: {e}"))?;
    Ok(models_dir.join(format!("ggml-{model_name}.bin")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command_settings() -> Option<crate::config::Config> {
        Some(crate::config::Config::from_json(serde_json::json!({
            "language":"ru","text_formatting":{"voice_punctuation":true}
        })))
    }

    #[test]
    fn short_speech_retries_only_the_empty_final_pass_once() {
        let audio = vec![0.1; 16_000];
        for id in ["tinyasr-en-ru-uk", "nemotron-streaming"] {
            let mut attempts = 0;
            let result = decode_with_command_retry(
                Some(id),
                Some("ru"),
                &audio,
                command_settings,
                || false,
                |input| {
                    attempts += 1;
                    if attempts == 1 {
                        assert_eq!(input, audio);
                        return Ok((String::new(), None));
                    }
                    assert!(input.len() > audio.len());
                    assert!(input.ends_with(&audio));
                    assert!(input[..input.len() - audio.len()].iter().all(|s| *s == 0.));
                    Ok(("Запятая".into(), Some("ru".into())))
                },
            )
            .unwrap();
            assert_eq!(result, ("Запятая".into(), Some("ru".into())));
            assert_eq!(attempts, 2);
        }
    }

    #[test]
    fn short_speech_keeps_nonempty_results_errors_and_unrelated_models() {
        let audio = vec![0.1; 12_000];
        let model = Some("nemotron-streaming");
        for (id, lang, input, result) in [
            (model, "ru", audio.clone(), Ok(("15 мм".into(), None))),
            (model, "ru", audio.clone(), Err("failed".into())),
            (model, "ru", vec![0.; 8000], Ok((String::new(), None))),
            (model, "ru", Vec::new(), Ok((String::new(), None))),
            (model, "ru", vec![0.1; 32001], Ok((String::new(), None))),
            (model, "en", audio.clone(), Ok((String::new(), None))),
            (
                Some("zipformer-ru-streaming"),
                "ru",
                audio.clone(),
                Ok((String::new(), None)),
            ),
            (None, "ru", audio, Ok((String::new(), None))),
        ] {
            let mut attempts = 0;
            let actual = decode_with_command_retry(
                id,
                Some(lang),
                &input,
                command_settings,
                || false,
                |_| {
                    attempts += 1;
                    result.clone()
                },
            );
            assert_eq!(attempts, 1);
            assert_eq!(actual, result);
        }
    }

    #[test]
    fn short_speech_does_not_invent_values_or_unrequested_words() {
        for text in ["15", "Pra", "Дочка.", "Двоеточий.", "запятая пять", ""]
        {
            let mut attempts = 0;
            let result = decode_with_command_retry(
                Some("nemotron-streaming"),
                Some("ru"),
                &[0.2; 8000],
                command_settings,
                || false,
                |_| {
                    attempts += 1;
                    Ok((
                        if attempts == 1 {
                            String::new()
                        } else {
                            text.to_owned()
                        },
                        None,
                    ))
                },
            )
            .unwrap();
            assert_eq!(attempts, 2);
            assert_eq!(result, (String::new(), None));
        }
    }

    #[test]
    fn short_speech_respects_session_settings_and_replacements() {
        for config in [
            None,
            Some(serde_json::json!({"text_formatting":{"voice_punctuation":false}})),
            Some(serde_json::json!({"text_formatting":{"voice_punctuation":true,"enabled":false}})),
        ] {
            let mut attempts = 0;
            let result = decode_with_command_retry(
                Some("tinyasr-en-ru-uk"),
                None,
                &[0.2; 6000],
                || config.map(crate::config::Config::from_json),
                || false,
                |_| {
                    attempts += 1;
                    Ok((String::new(), None))
                },
            )
            .unwrap();
            assert_eq!(attempts, 1);
            assert!(result.0.is_empty());
        }
        let config = crate::config::Config::from_json(serde_json::json!({
            "language":"auto","text_formatting":{"voice_punctuation":true},
            "replacement_rules":[{"find":"точка","replace":"термин"}]
        }));
        let mut attempts = 0;
        let result = decode_with_command_retry(
            Some("tinyasr-en-ru-uk"),
            None,
            &[0.2; 6000],
            || Some(config),
            || false,
            |_| {
                attempts += 1;
                Ok((
                    if attempts == 1 {
                        String::new()
                    } else {
                        "точка".into()
                    },
                    None,
                ))
            },
        )
        .unwrap();
        assert_eq!(attempts, 2);
        assert!(result.0.is_empty());

        // Profiles without an explicit `language` key follow the same
        // effective language resolution as post-processing.
        for (ui_language, model, expected_attempts, expected_text) in [
            ("ru", "nemotron-streaming", 2, "Точка."),
            ("de", "tinyasr-en-ru-uk", 2, "Точка."),
            ("en", "nemotron-streaming", 1, ""),
        ] {
            let cfg = crate::config::Config::from_json(serde_json::json!({
                "ui_language": ui_language,
                "model": model,
                "text_formatting": {"voice_punctuation": true}
            }));
            let mut attempts = 0;
            let result = decode_with_command_retry(
                Some(model),
                None,
                &[0.2; 6000],
                || Some(cfg),
                || false,
                |_| {
                    attempts += 1;
                    Ok((
                        if attempts == 1 {
                            String::new()
                        } else {
                            "Точка.".into()
                        },
                        None,
                    ))
                },
            )
            .unwrap();
            assert_eq!(attempts, expected_attempts, "{ui_language}/{model}");
            assert_eq!(result.0, expected_text, "{ui_language}/{model}");
        }
    }

    #[test]
    fn short_speech_does_not_restart_cancelled_jobs() {
        let stopped = std::cell::Cell::new(false);
        let result = decode_with_command_retry(
            Some("nemotron-streaming"),
            Some("ru"),
            &[0.2; 8000],
            command_settings,
            || stopped.get(),
            |_| {
                assert!(!stopped.replace(true));
                Ok((String::new(), None))
            },
        );
        assert!(result.is_err());
    }

    #[test]
    fn silence_ends_at_half_a_pcm16_step_in_either_direction() {
        assert!(!silent_pcm(&[]));
        for sample in [-0.5 / 32768.0, 0.5 / 32768.0] {
            assert!(silent_pcm(&[sample / 2.0]));
            assert!(!silent_pcm(&[0.0, sample]));
        }
    }

    #[test]
    fn cpu_retry_reports_the_reopened_context_without_changing_the_request() {
        use crate::model::ModelLoadSpec;
        let requested = ModelLoadSpec::Whisper {
            path: "tiny.bin".into(),
            use_gpu: true,
        };
        let path = cpu_retry_path(
            Some(&requested),
            &whisper_rs::WhisperError::GenericError(-6),
            false,
        )
        .unwrap();
        let retry = ModelLoadSpec::Whisper {
            path: path.into(),
            use_gpu: false,
        };
        assert_eq!(Compute::for_spec(&retry).device(), "cpu");
        assert!(!already_loaded(
            true,
            ModelLoadReason::Requested,
            Some(&retry),
            &requested
        ));
        if crate::hardware_profile::gpu_backend() != "none" {
            assert_eq!(Compute::for_spec(&requested).device(), "gpu");
        } else {
            assert_eq!(Compute::for_spec(&requested).device(), "cpu");
        }
    }

    #[test]
    fn only_a_live_gpu_graph_error_can_retry_on_cpu() {
        use whisper_rs::WhisperError::GenericError;
        let path = std::path::PathBuf::from("tiny.bin");
        let spec = |use_gpu| crate::model::ModelLoadSpec::Whisper {
            path: path.clone(),
            use_gpu,
        };
        for code in [-3, -6, -8, -9] {
            let err = GenericError(code);
            assert_eq!(
                cpu_retry_path(Some(&spec(true)), &err, false),
                Some(path.as_path())
            );
            assert!(cpu_retry_path(Some(&spec(true)), &err, true).is_none());
            assert!(cpu_retry_path(Some(&spec(false)), &err, false).is_none());
        }
        assert!(cpu_retry_path(Some(&spec(true)), &GenericError(-4), false).is_none());
    }

    #[test]
    fn inference_failures_reach_both_dictation_and_file_callers() {
        for message in [
            "model not loaded",
            "http 401",
            "timeout after 1s",
            "cancelled",
        ] {
            let (events, mut received_events) = tmpsc::channel(1);
            let (reply, received_reply) = oneshot::channel();
            complete_inference(42, Err(message.into()), &events, reply);
            assert_eq!(
                received_reply.blocking_recv().unwrap().unwrap_err(),
                message
            );
            match received_events.blocking_recv().unwrap() {
                EngineEvent::InferenceCompleted { session_id, result } => {
                    assert_eq!(session_id, 42);
                    assert_eq!(result.unwrap_err(), message);
                }
                event => panic!("unexpected event: {event:?}"),
            }
        }
    }

    #[test]
    fn an_empty_success_remains_distinct_from_an_inference_failure() {
        let (events, mut received_events) = tmpsc::channel(1);
        let (reply, received_reply) = oneshot::channel();
        complete_inference(
            42,
            Ok(InferenceResult {
                session_id: 42,
                text: String::new(),
                language: None,
                model_id: Some("tiny".into()),
                compute: Some(crate::whisper::Compute::Cpu),
                cloud_stt: None,
                inference_time_ms: 7,
                audio_seconds: 0.1,
                speech_seconds: None,
                silent_pcm: false,
            }),
            &events,
            reply,
        );
        let result = received_reply.blocking_recv().unwrap().unwrap();
        assert!(result.text.is_empty());
        assert_eq!(result.inference_time_ms, 7);
        assert!(matches!(
            received_events.blocking_recv(),
            Some(EngineEvent::InferenceCompleted { result: Ok(_), .. })
        ));
    }
    use std::thread;

    #[test]
    fn a_load_request_for_the_model_as_loaded_is_skipped() {
        use crate::model::ModelLoadSpec;
        let spec = |use_gpu| ModelLoadSpec::Whisper {
            path: "ggml-tiny.bin".into(),
            use_gpu,
        };
        let requested = ModelLoadReason::Requested;
        assert!(already_loaded(
            true,
            requested,
            Some(&spec(false)),
            &spec(false)
        ));
        // A device change must rebuild the context.
        assert!(!already_loaded(
            true,
            requested,
            Some(&spec(false)),
            &spec(true)
        ));
        assert!(already_loaded(
            true,
            ModelLoadReason::Restore,
            Some(&spec(false)),
            &spec(true)
        ));
        assert!(!already_loaded(false, requested, None, &spec(false)));
    }

    #[test]
    fn the_final_pass_takes_the_recording_after_the_preview() {
        let audio = [1.0, 2.0, 3.0, 4.0];
        // Trimmed audio starts 10 samples into the recording.
        assert_eq!(preview_rest(12, &audio, 10), Some(&audio[2..]));
        assert_eq!(preview_rest(10, &audio, 10), Some(&audio[..]));
        // The preview decoded past the trimmed end: nothing left to feed.
        assert_eq!(preview_rest(20, &audio, 10), Some(&audio[4..]));
        // It never reached the trimmed start: the gap is gone from `audio`.
        assert_eq!(preview_rest(5, &audio, 10), None);
    }

    #[test]
    fn a_late_chunk_of_the_previous_dictation_never_reaches_the_new_one() {
        // The audio tap is detached on stop, but up to a second of recorded
        // audio stays in its queue, and the forwarder drains it after the next
        // dictation has started. Without this rule the tail of the previous
        // phrase fed the recognizer, and the new one began with alien words.
        assert_eq!(preview_action(Some(7), 6), PreviewAction::Skip);

        // The first chunk of a new dictation signals to forget the previous
        // hypothesis.
        assert_eq!(preview_action(Some(6), 7), PreviewAction::Restart);
        assert_eq!(preview_action(None, 7), PreviewAction::Restart);

        // Our own we continue without resetting anything: a reset mid-phrase
        // would erase what has already been decoded.
        assert_eq!(preview_action(Some(7), 7), PreviewAction::Continue);
    }

    #[test]
    fn push_segment_trims_leading_and_double_spaces() {
        // whisper.cpp segments arrive with a leading space; the assembled
        // text must have no leading space and single spaces between words.
        let mut text = String::new();
        push_segment(&mut text, " Привет");
        push_segment(&mut text, " как дела");
        assert_eq!(text, "Привет как дела");
    }

    #[test]
    fn push_segment_skips_empty_and_whitespace_segments() {
        let mut text = String::new();
        push_segment(&mut text, "   ");
        assert_eq!(text, "");
        push_segment(&mut text, " Hello ");
        push_segment(&mut text, "");
        push_segment(&mut text, "  world");
        assert_eq!(text, "Hello world");
    }

    #[test]
    fn resolve_model_path_uses_the_models_directory_override() {
        let dir = tempfile::tempdir().unwrap();
        let _guard = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", dir.path());
        assert_eq!(
            resolve_model_path("large-v3-turbo").unwrap(),
            dir.path().join("ggml-large-v3-turbo.bin")
        );
    }

    #[test]
    fn resolve_model_path_creates_dir() {
        let dir = tempfile::tempdir().unwrap();
        let models = dir.path().join("models");
        let _guard = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", &models);
        assert!(!models.exists());
        let path = resolve_model_path("test-model-temp").unwrap();
        assert_eq!(path.parent(), Some(models.as_path()));
        assert!(models.is_dir());
    }

    #[test]
    fn engine_thread_handles_shutdown() {
        // The full engine_thread_main requires a real `tauri::AppHandle`,
        // which is non-trivial to construct outside the `tauri::test`
        // harness. We instead exercise the same `cmd_rx.blocking_recv()`
        // loop with a Shutdown command and verify the thread terminates
        // cleanly — this catches regressions in the channel-wiring contract
        // (e.g. accidental blocking vs. recv switch).
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::channel::<EngineCommand>(1);
        let (event_tx, _event_rx) = tokio::sync::mpsc::channel::<EngineEvent>(1);

        let handle = thread::spawn(move || {
            // Mirror the engine_thread_main loop body (minus the AppHandle
            // usage). The point of this test is to verify Shutdown cleanly
            // exits the blocking_recv loop and the thread joins.
            while let Some(cmd) = cmd_rx.blocking_recv() {
                if matches!(cmd, EngineCommand::Shutdown) {
                    break;
                }
            }
        });

        cmd_tx.blocking_send(EngineCommand::Shutdown).unwrap();
        handle.join().expect("thread should exit cleanly");
        drop(event_tx);
    }

    #[test]
    fn inference_result_serializes_empty_text_for_ipc() {
        // A no-audio / silent recording or a session that produced no
        // segments must serialize cleanly with empty text. The frontend
        // uses this struct verbatim in `whisper-done` events.
        let r = InferenceResult {
            session_id: 1,
            text: String::new(),
            language: None,
            model_id: None,
            compute: Some(crate::whisper::Compute::Cpu),
            cloud_stt: None,
            inference_time_ms: 0,
            audio_seconds: 0.0,
            speech_seconds: None,
            silent_pcm: false,
        };
        assert_eq!(
            serde_json::to_value(r).unwrap(),
            serde_json::json!({
                "session_id": 1,
                "text": "",
                "language": null,
                "model_id": null,
                "inference_time_ms": 0,
                "audio_seconds": 0.0,
            })
        );
    }
}
