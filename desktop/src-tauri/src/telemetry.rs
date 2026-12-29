//! Privacy-preserving product telemetry.
//!
//! Feature code can only construct the typed events in this module.  The
//! serde/JSON boundary is private to the module, after the allowlist has been
//! applied. Producers use a bounded, non-blocking channel; SQLite and HTTP
//! work run on the telemetry worker and never on audio, hotkey, whisper, or
//! paste critical paths.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::config::Config;
use crate::ui_text::{supported_locale, system_language_wire};

mod decisions;
use decisions::DecisionPayload;
pub(crate) use decisions::TelemetryDecision;

pub const POSTHOG_CAPTURE_URL: &str = "https://eu.i.posthog.com/capture/";

const TELEMETRY_ENABLED_KEY: &str = "telemetry_enabled";
const SESSION_TIMEOUT_KEY: &str = "telemetry_session_timeout_minutes";
const META_INSTALLATION_ID: &str = "installation_id";
const CHANNEL_CAPACITY: usize = 256;
const FLUSH_INTERVAL: Duration = Duration::from_secs(5);
const SESSION_WATCH_INTERVAL: Duration = Duration::from_secs(15);
const BATCH_SIZE: i64 = 20;
const MAX_OUTBOX_ROWS: i64 = 1_000;
const OUTBOX_TTL_SECONDS: f64 = 7.0 * 24.0 * 3600.0;
const MAX_ATTEMPTS: i64 = 8;
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
const SCHEMA_VERSION: u64 = 4;

/// The only authority on the usage-session inactivity range. Every writer
/// clamps to it: a hand-edited config must not make the app refuse unrelated
/// saves, and the UI's own min/max is a convenience, not a second contract.
pub const SESSION_TIMEOUT_MINUTES: std::ops::RangeInclusive<u64> = 5..=120;
pub const DEFAULT_SESSION_TIMEOUT_MINUTES: u64 = 30;

fn clamp_session_timeout(minutes: u64) -> u64 {
    minutes.clamp(
        *SESSION_TIMEOUT_MINUTES.start(),
        *SESSION_TIMEOUT_MINUTES.end(),
    )
}

/// Product policy: enabled by default until the user explicitly opts out.
///
/// A missing config file loads as `Ok({})`, so first-run telemetry still starts
/// enabled through [`enabled_from_value`]. `None` means the configuration could
/// not be read or parsed at all, and an opt-out stored in it is unknowable:
/// fail closed rather than deliver events for a user who disabled telemetry.
pub fn enabled_from_config(config: Option<&Config>) -> bool {
    config
        .map(|cfg| enabled_from_value(cfg.as_value()))
        .unwrap_or(false)
}

pub fn enabled_from_value(value: &Value) -> bool {
    value
        .get(TELEMETRY_ENABLED_KEY)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Return the configured session timeout, clamped to the supported range.
pub fn session_timeout_minutes_from_config(config: Option<&Config>) -> u64 {
    config
        .map(|cfg| session_timeout_minutes_from_value(cfg.as_value()))
        .unwrap_or(DEFAULT_SESSION_TIMEOUT_MINUTES)
}

pub fn session_timeout_minutes_from_value(value: &Value) -> u64 {
    clamp_session_timeout(
        value
            .get(SESSION_TIMEOUT_KEY)
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_SESSION_TIMEOUT_MINUTES),
    )
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

fn random_id() -> String {
    Uuid::new_v4().to_string()
}

fn build_api_key() -> Option<&'static str> {
    // This is the public PostHog ingest token, not a user/provider secret. A
    // missing build key is a supported dev/test configuration and makes the
    // entire path a no-op.
    let key = if cfg!(debug_assertions) {
        option_env!("SOTTO_POSTHOG_DEV_API_KEY")
    } else {
        option_env!("SOTTO_POSTHOG_API_KEY").or(option_env!("POSTHOG_API_KEY"))
    }
    .map(str::trim)?;
    (!key.is_empty()).then_some(key)
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionTrigger {
    Microphone,
    File,
    /// Any explicit LLM utility action (manual run, prompt test, history
    /// retry). They are session activity but never an in-flight transcription.
    Llm,
}

impl SessionTrigger {
    /// Only microphone/file work can straddle the inactivity timeout, so only
    /// those hold the session open against the idle watcher.
    fn is_transcription(self) -> bool {
        matches!(self, Self::Microphone | Self::File)
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureStage {
    Start,
    Capture,
    Queue,
    Decode,
    Stt,
    PostProcess,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    EngineBusy,
    NoTranscriptionRoute,
    RecorderStart,
    InputSelection,
    InputConfig,
    StreamBuild,
    StreamPlay,
    NoAudio,
    RecorderStop,
    CloudConfiguration,
    EngineQueue,
    EngineError,
    Decode,
    EmptyTranscript,
    EmptySilent,
    EmptyWithSpeech,
    EmptyAfterProcessing,
    UserCancelled,
}

impl FailureReason {
    pub(crate) fn empty(inference: &crate::whisper::InferenceResult) -> Self {
        if inference.silent_pcm {
            Self::EmptySilent
        } else if inference
            .speech_seconds
            .is_some_and(|seconds| seconds > 0.0)
        {
            Self::EmptyWithSpeech
        } else {
            // Missing VAD timing does not establish silence.
            Self::EmptyTranscript
        }
    }

    fn terminal(self) -> TerminalKind {
        TerminalKind::Summary(match self {
            Self::EngineBusy => SessionCounter::Busy,
            Self::NoTranscriptionRoute => SessionCounter::MissingModel,
            Self::CloudConfiguration => SessionCounter::CloudSetup,
            Self::EmptySilent => SessionCounter::EmptySilent,
            Self::EmptyWithSpeech => SessionCounter::EmptyWithSpeech,
            Self::EmptyTranscript => SessionCounter::EmptyUnknown,
            Self::EmptyAfterProcessing => SessionCounter::EmptyAfterProcessing,
            Self::UserCancelled => return TerminalKind::Cancelled,
            Self::RecorderStart
            | Self::InputSelection
            | Self::InputConfig
            | Self::StreamBuild
            | Self::StreamPlay => return TerminalKind::StartFailed,
            Self::NoAudio
            | Self::RecorderStop
            | Self::EngineQueue
            | Self::EngineError
            | Self::Decode => return TerminalKind::Failed,
        })
    }

    fn wire(self) -> &'static str {
        match self {
            Self::NoAudio => "no_audio",
            Self::RecorderStart
            | Self::InputSelection
            | Self::InputConfig
            | Self::StreamBuild
            | Self::StreamPlay => "recorder_start",
            Self::NoTranscriptionRoute | Self::CloudConfiguration => "model_unavailable",
            Self::UserCancelled => "cancelled",
            Self::EngineBusy => "other",
            Self::RecorderStop | Self::Decode => "other",
            Self::EngineQueue | Self::EngineError => "provider_unavailable",
            Self::EmptySilent
            | Self::EmptyWithSpeech
            | Self::EmptyTranscript
            | Self::EmptyAfterProcessing => "empty",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum PasteResult {
    Success,
    ClipboardOnly,
    Failed,
    NotApplicable,
}

impl PasteResult {
    fn wire(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::ClipboardOnly => "clipboard_only",
            Self::Failed => "failed",
            Self::NotApplicable => "not_applicable",
        }
    }
}

/// Which entry point produced the audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Microphone,
    File,
}

/// Fixed service labels; endpoints are inspected locally and never retained.
///
/// The list tracks the provider presets the app itself ships
/// (`desktop/src/pages/aiShared.ts`): a preset the allowlist does not know
/// lands in `Custom` next to genuinely self-hosted endpoints, which is
/// exactly the distinction these fields exist to make. Add the host here
/// when adding a preset there.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderService {
    Openai,
    Anthropic,
    Gemini,
    Groq,
    Mistral,
    Openrouter,
    Deepseek,
    Together,
    Fireworks,
    Opencode,
    Cerebras,
    Moonshot,
    Minimax,
    Xai,
    Elevenlabs,
    /// Azure Speech, named by the cloud STT adapter rather than by host: every
    /// resource has a hostname of its own.
    Azure,
    Custom,
}

pub fn provider_service(base_url: &str) -> ProviderService {
    use ProviderService::*;
    let Ok(url) = reqwest::Url::parse(base_url) else {
        return Custom;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Custom;
    }
    match url.host_str() {
        Some("api.openai.com") => Openai,
        Some("api.anthropic.com") => Anthropic,
        Some("generativelanguage.googleapis.com") => Gemini,
        Some("api.groq.com") => Groq,
        Some("api.mistral.ai") => Mistral,
        Some("openrouter.ai") => Openrouter,
        Some("api.deepseek.com") => Deepseek,
        Some("api.together.xyz" | "api.together.ai") => Together,
        Some("api.fireworks.ai") => Fireworks,
        Some("opencode.ai") => Opencode,
        Some("api.cerebras.ai") => Cerebras,
        // Moonshot ships the Kimi models under two regional domains.
        Some("api.moonshot.cn" | "api.moonshot.ai") => Moonshot,
        Some("api.minimax.io") => Minimax,
        Some("api.x.ai") => Xai,
        Some("api.elevenlabs.io") => Elevenlabs,
        _ => Custom,
    }
}

impl Source {
    fn wire(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::File => "file",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TerminalKind {
    Completed,
    Failed,
    StartFailed,
    Cancelled,
    Summary(SessionCounter),
}

// Flatten only these fixed keys into the session event. Zero counts are absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum SessionCounter {
    #[serde(rename = "busy_count")]
    Busy,
    #[serde(rename = "missing_model_count")]
    MissingModel,
    #[serde(rename = "cloud_setup_count")]
    CloudSetup,
    #[serde(rename = "empty_silent_count")]
    EmptySilent,
    #[serde(rename = "empty_with_speech_count")]
    EmptyWithSpeech,
    #[serde(rename = "empty_unknown_count")]
    EmptyUnknown,
    #[serde(rename = "empty_after_processing_count")]
    EmptyAfterProcessing,
}

type SessionCounts = std::collections::BTreeMap<SessionCounter, u64>;

pub use crate::whisper::Compute;

#[derive(Debug, Clone, Copy)]
pub enum RecordingMode {
    PushToTalk,
    Toggle,
    NotApplicable,
}

impl RecordingMode {
    fn wire(self) -> &'static str {
        match self {
            Self::PushToTalk => "push_to_talk",
            Self::Toggle => "toggle",
            Self::NotApplicable => "not_applicable",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadSource {
    Onboarding,
    Catalog,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadFailureReason {
    Network,
    DiskSpace,
    Checksum,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HistoryCopyVariant {
    Final,
    Raw,
    Formatted,
    Rejected,
    Bulk,
}

/// Strictly typed UI telemetry events accepted over IPC. Every string field is
/// normalized through a fixed allowlist inside `telemetry.rs` before queuing.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiTelemetryEvent {
    TelemetryNoticeShown,
    TelemetryNoticeDismissed,
    TelemetryDetailsOpened,
    OnboardingStepViewed {
        step: u8,
        is_replay: bool,
    },
    OnboardingCompleted {
        selected_model: Option<String>,
        #[serde(default)]
        enabled_presets: Vec<String>,
        download_started: bool,
        is_replay: bool,
    },
    OnboardingSkipped {
        step: u8,
        is_replay: bool,
    },
    HistoryCopied {
        variant: HistoryCopyVariant,
    },
}

/// Context known at the moment a transcription fails or is cancelled.
#[derive(Debug, Clone, Default)]
pub struct FailureContext<'a> {
    pub recording_mode: Option<RecordingMode>,
    pub stt_model: Option<&'a str>,
    pub compute: Option<Compute>,
}

/// Everything a terminal transcription reports. Grouped because the five
/// former entry points had grown to fourteen positional arguments each, and
/// the duplicated argument lists had already drifted apart.
pub struct Outcome<'a> {
    pub source: Source,
    pub pipeline_mode: &'a str,
    pub recording_mode: RecordingMode,
    pub stt_model: Option<&'a str>,
    /// Set only by a completed cloud request.
    pub cloud_stt: Option<crate::cloud_stt::CloudSttRoute>,
    pub audio_seconds: f64,
    pub stt_millis: u64,
    pub chars: usize,
    pub ai_status: Option<&'a crate::ai::step::AiStatus>,
    /// `None` where the route never got far enough to know — a failure before
    /// the engine ran reports `other`, not a guess.
    pub compute: Option<Compute>,
    pub formatting_enabled: bool,
    pub replacements_applied: usize,
    pub dictionary_corrections: usize,
    pub paste_result: PasteResult,
}

impl<'a> Outcome<'a> {
    /// The shape a failure or a cancellation can honestly fill in.
    fn bare(source: Source, pipeline_mode: &'a str, ctx: FailureContext<'a>) -> Self {
        Self {
            source,
            pipeline_mode,
            recording_mode: ctx.recording_mode.unwrap_or(RecordingMode::NotApplicable),
            stt_model: ctx.stt_model,
            cloud_stt: None,
            audio_seconds: 0.0,
            stt_millis: 0,
            chars: 0,
            ai_status: None,
            compute: ctx.compute,
            formatting_enabled: false,
            replacements_applied: 0,
            dictionary_corrections: 0,
            paste_result: PasteResult::NotApplicable,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct AppStartedPayload {
    start_mode: &'static str,
    ui_language: &'static str,
    system_language: &'static str,
    ui_language_source: &'static str,
    ui_language_supported: bool,
    onboarding_completed: bool,
    configured_model: String,
    model_downloaded: bool,
    speech_language: &'static str,
    pipeline_mode: &'static str,
    recording_mode: &'static str,
    enabled_presets: Vec<&'static str>,
    has_custom_dictionary: bool,
    configured_replacements_bucket: &'static str,
    llm_profiles_bucket: &'static str,
    auto_paste: bool,
    preserve_clipboard: bool,
    save_recordings: bool,
    sound_feedback: bool,
    auto_start: bool,
    theme: &'static str,
    overlay_shell: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    accessibility_granted: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
struct UsageFinishedPayload {
    duration_seconds: u64,
    transcription_count: u64,
    success_count: u64,
    failure_count: u64,
    cancel_count: u64,
    #[serde(flatten)]
    counts: SessionCounts,
    audio_seconds: u64,
    time_saved_seconds: u64,
    dominant_pipeline_mode: &'static str,
    timeout_minutes: u64,
}

#[derive(Debug, Clone, Serialize)]
struct OutcomePayload {
    source: &'static str,
    pipeline_mode: &'static str,
    recording_mode: &'static str,
    stt_engine: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    stt_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stt_service: Option<ProviderService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stt_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stt_model_name: Option<&'static str>,
    compute: &'static str,
    audio_seconds: u64,
    processing_seconds: u64,
    processing_ms: u64,
    time_saved_seconds: u64,
    output_length_bucket: &'static str,
    llm_attempted: bool,
    llm_used: bool,
    llm_fallback: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_service: Option<ProviderService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_fallback_reason: Option<&'static str>,
    paste_result: &'static str,
    formatting_enabled: bool,
    replacements_applied_bucket: &'static str,
    dictionary_corrections_bucket: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason_detail: Option<FailureReason>,
}

#[derive(Debug, Clone, Serialize)]
struct OnboardingStepPayload {
    step: u8,
    is_replay: bool,
}

#[derive(Debug, Clone, Serialize)]
struct OnboardingCompletedPayload {
    selected_model: String,
    enabled_presets: Vec<&'static str>,
    download_started: bool,
    is_replay: bool,
}

#[derive(Debug, Clone, Serialize)]
struct ModelDownloadStartedPayload {
    model_id: String,
    engine: &'static str,
    source: DownloadSource,
}

#[derive(Debug, Clone, Serialize)]
struct ModelDownloadCompletedPayload {
    model_id: String,
    engine: &'static str,
    duration_seconds: u64,
}

#[derive(Debug, Clone, Serialize)]
struct ModelDownloadFailedPayload {
    model_id: String,
    engine: &'static str,
    reason: DownloadFailureReason,
}

#[derive(Debug, Clone, Serialize)]
struct ModelLifecyclePayload {
    model_id: String,
    engine: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct HistoryReprocessedPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_service: Option<ProviderService>,
    #[serde(skip_serializing_if = "Option::is_none")]
    llm_model: Option<String>,
    success: bool,
}

#[derive(Debug, Clone, Serialize)]
struct HistoryCopiedPayload {
    variant: HistoryCopyVariant,
}

#[derive(Debug, Clone, Serialize)]
struct EmptyPayload {}

#[derive(Debug, Clone)]
enum TelemetryEvent {
    NoticeShown,
    NoticeDismissed,
    DetailsOpened,
    KeptEnabled(DecisionPayload),
    Enabled(DecisionPayload),
    AppStarted(AppStartedPayload),
    UsageSessionFinished(UsageFinishedPayload),
    TranscriptionCompleted(OutcomePayload),
    TranscriptionFailed(OutcomePayload),
    TranscriptionCancelled(OutcomePayload),
    OnboardingStepViewed(OnboardingStepPayload),
    OnboardingCompleted(OnboardingCompletedPayload),
    OnboardingSkipped(OnboardingStepPayload),
    ModelDownloadStarted(ModelDownloadStartedPayload),
    ModelDownloadCompleted(ModelDownloadCompletedPayload),
    ModelDownloadFailed(ModelDownloadFailedPayload),
    ModelDownloadCancelled(ModelLifecyclePayload),
    ModelDeleted(ModelLifecyclePayload),
    HistoryReprocessed(HistoryReprocessedPayload),
    HistoryCopied(HistoryCopiedPayload),
    MicTestStarted(EmptyPayload),
}

impl TelemetryEvent {
    fn name(&self) -> &'static str {
        match self {
            Self::AppStarted(_) => "app.started",
            Self::NoticeShown => "telemetry.notice_shown",
            Self::NoticeDismissed => "telemetry.notice_dismissed",
            Self::DetailsOpened => "telemetry.details_opened",
            Self::KeptEnabled(_) => "telemetry.kept_enabled",
            Self::Enabled(_) => "telemetry.enabled",
            Self::UsageSessionFinished(_) => "usage_session.finished",
            Self::TranscriptionCompleted(_) => "transcription.completed",
            Self::TranscriptionFailed(_) => "transcription.failed",
            Self::TranscriptionCancelled(_) => "transcription.cancelled",
            Self::OnboardingStepViewed(_) => "onboarding.step_viewed",
            Self::OnboardingCompleted(_) => "onboarding.completed",
            Self::OnboardingSkipped(_) => "onboarding.skipped",
            Self::ModelDownloadStarted(_) => "model.download_started",
            Self::ModelDownloadCompleted(_) => "model.download_completed",
            Self::ModelDownloadFailed(_) => "model.download_failed",
            Self::ModelDownloadCancelled(_) => "model.download_cancelled",
            Self::ModelDeleted(_) => "model.deleted",
            Self::HistoryReprocessed(_) => "history.reprocessed",
            Self::HistoryCopied(_) => "history.copied",
            Self::MicTestStarted(_) => "mic_test.started",
        }
    }

    fn properties(&self) -> Result<Map<String, Value>, serde_json::Error> {
        let value = match self {
            Self::AppStarted(payload) => serde_json::to_value(payload)?,
            Self::NoticeShown | Self::NoticeDismissed | Self::DetailsOpened => {
                return Ok(Map::new())
            }
            Self::KeptEnabled(payload) | Self::Enabled(payload) => serde_json::to_value(payload)?,
            Self::UsageSessionFinished(payload) => serde_json::to_value(payload)?,
            Self::TranscriptionCompleted(payload) => serde_json::to_value(payload)?,
            Self::TranscriptionFailed(payload) => serde_json::to_value(payload)?,
            Self::TranscriptionCancelled(payload) => serde_json::to_value(payload)?,
            Self::OnboardingStepViewed(payload) => serde_json::to_value(payload)?,
            Self::OnboardingCompleted(payload) => serde_json::to_value(payload)?,
            Self::OnboardingSkipped(payload) => serde_json::to_value(payload)?,
            Self::ModelDownloadStarted(payload) => serde_json::to_value(payload)?,
            Self::ModelDownloadCompleted(payload) => serde_json::to_value(payload)?,
            Self::ModelDownloadFailed(payload) => serde_json::to_value(payload)?,
            Self::ModelDownloadCancelled(payload) => serde_json::to_value(payload)?,
            Self::ModelDeleted(payload) => serde_json::to_value(payload)?,
            Self::HistoryReprocessed(payload) => serde_json::to_value(payload)?,
            Self::HistoryCopied(payload) => serde_json::to_value(payload)?,
            Self::MicTestStarted(payload) => serde_json::to_value(payload)?,
        };
        Ok(value.as_object().cloned().unwrap_or_default())
    }
}

#[derive(Debug, Clone)]
struct QueuedEvent {
    event_id: String,
    event_name: &'static str,
    properties_json: String,
    created_at: f64,
}

#[derive(Debug, Clone)]
struct OutboxRow {
    event_id: String,
    event_name: String,
    payload_json: String,
    attempts: i64,
    timestamp: String,
}

#[derive(Debug, Clone)]
struct UsageAccumulator {
    id: String,
    started_at: Instant,
    last_activity: Instant,
    transcription_count: u64,
    success_count: u64,
    failure_count: u64,
    cancel_count: u64,
    counts: SessionCounts,
    audio_seconds: f64,
    time_saved_seconds: f64,
    mode_counts: [u64; MODES.len()],
    /// Prevent the idle watcher from splitting one long transcription.
    /// Explicit LLM utility actions are instantaneous session activity and
    /// therefore do not increment this counter.
    active_transcriptions: u64,
}

impl UsageAccumulator {
    fn record(
        &mut self,
        now: Instant,
        mode: &'static str,
        kind: TerminalKind,
        outcome: &Outcome<'_>,
    ) {
        self.last_activity = now;
        self.transcription_count += 1;
        match kind {
            TerminalKind::Completed => self.success_count += 1,
            TerminalKind::Failed | TerminalKind::StartFailed => self.failure_count += 1,
            TerminalKind::Cancelled => self.cancel_count += 1,
            TerminalKind::Summary(counter) => *self.counts.entry(counter).or_default() += 1,
        }
        self.audio_seconds += finite_nonnegative(outcome.audio_seconds);
        self.time_saved_seconds += estimated_time_saved(outcome.chars);
        // Microphone refusals precede begin_usage_session. File jobs begin before claiming the engine.
        if !(outcome.source == Source::Microphone
            && matches!(
                kind,
                TerminalKind::StartFailed
                    | TerminalKind::Summary(SessionCounter::Busy | SessionCounter::MissingModel)
            ))
        {
            self.active_transcriptions = self.active_transcriptions.saturating_sub(1);
        }
        if let Some(index) = mode_index(mode) {
            self.mode_counts[index] += 1;
        }
    }

    fn started(now: Instant) -> Self {
        Self {
            id: random_id(),
            started_at: now,
            last_activity: now,
            transcription_count: 0,
            success_count: 0,
            failure_count: 0,
            counts: SessionCounts::new(),
            cancel_count: 0,
            audio_seconds: 0.0,
            time_saved_seconds: 0.0,
            mode_counts: [0; MODES.len()],
            active_transcriptions: 0,
        }
    }
}

/// `mode_counts` is positional; this is the one place the order is defined.
const MODES: [&str; 3] = ["local", "hybrid", "cloud"];

fn mode_index(mode: &str) -> Option<usize> {
    MODES.iter().position(|known| *known == mode)
}

/// A session ends only once it has been idle for the whole timeout *and* has
/// no transcription still running — a long file job must stay one session.
fn take_expired(
    usage: &mut UsageState,
    now: Instant,
    timeout: Duration,
) -> Option<UsageAccumulator> {
    let expired = usage.current.as_ref().is_some_and(|current| {
        current.active_transcriptions == 0 && now.duration_since(current.last_activity) >= timeout
    });
    expired.then(|| usage.current.take()).flatten()
}

#[derive(Debug, Default)]
struct UsageState {
    current: Option<UsageAccumulator>,
}

/// Cloneable handle used by Tauri commands and all pipeline entry points.
#[derive(Clone)]
pub struct Telemetry {
    enabled: Arc<AtomicBool>,
    timeout_seconds: Arc<AtomicU64>,
    installation_id: Arc<String>,
    usage: Arc<Mutex<UsageState>>,
    tx: tokio::sync::mpsc::Sender<QueuedEvent>,
}

impl Telemetry {
    pub fn new(db: Arc<Mutex<Connection>>, config: Option<&Config>) -> Self {
        let installation_id = {
            let conn = crate::mutex_recover::lock(&db);
            match ensure_installation_id(&conn) {
                Ok(value) => value,
                Err(error) => {
                    // Product telemetry must never make startup fail. This
                    // fallback is only used if SQLite itself is unavailable.
                    log::warn!("telemetry installation id unavailable: {error}");
                    random_id()
                }
            }
        };
        let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_CAPACITY);
        let telemetry = Self {
            enabled: Arc::new(AtomicBool::new(enabled_from_config(config))),
            timeout_seconds: Arc::new(AtomicU64::new(
                session_timeout_minutes_from_config(config) * 60,
            )),
            installation_id: Arc::new(installation_id),
            usage: Arc::new(Mutex::new(UsageState::default())),
            tx,
        };
        // Without a build key nothing can ever be enqueued or sent, so the
        // flush ticker and the idle watcher would be two timers waking up
        // forever to take the shared DB mutex and find nothing. Dev and test
        // builds are exactly that case.
        if build_api_key().is_some() {
            let client = crate::http_client::builder()
                .timeout(HTTP_TIMEOUT)
                .build()
                .unwrap_or_else(|_| crate::http_client::client());
            let worker = Worker {
                db,
                enabled: Arc::clone(&telemetry.enabled),
                installation_id: Arc::clone(&telemetry.installation_id),
                client,
            };
            tauri::async_runtime::spawn(worker.run(rx));
            // Closing a session must not depend on another user action.  The
            // watcher only touches the in-memory accumulator and uses the
            // same bounded channel as terminal events, so it cannot block a
            // pipeline.
            tauri::async_runtime::spawn(telemetry.clone().run_session_watcher());
        }
        telemetry
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
        if !enabled {
            // A session that was active before opt-out must never be resumed
            // or reported after opt-in.  This deliberately drops only the
            // in-memory accumulator; durable outbox rows remain untouched.
            crate::mutex_recover::lock(&self.usage).current = None;
        }
    }

    pub fn session_timeout_minutes(&self) -> u64 {
        self.timeout_seconds.load(Ordering::Acquire) / 60
    }

    pub fn set_session_timeout_minutes(&self, minutes: u64) {
        self.timeout_seconds
            .store(clamp_session_timeout(minutes) * 60, Ordering::Release);
    }

    pub fn is_configured(&self) -> bool {
        build_api_key().is_some()
    }

    /// Mark product activity. The session starts at the first real user
    /// action (microphone/file/explicit LLM), not at app launch. When a new
    /// action arrives after the timeout, the old session is closed using the
    /// last activity instant, so idle time is never counted in its duration.
    pub fn begin_usage_session(&self, trigger: SessionTrigger) {
        if !self.accepting() {
            return;
        }
        let now = Instant::now();
        let timeout = self.session_timeout();
        let finished = {
            let mut usage = crate::mutex_recover::lock(&self.usage);
            let finished = take_expired(&mut usage, now, timeout);
            let current = usage
                .current
                .get_or_insert_with(|| UsageAccumulator::started(now));
            current.last_activity = now;
            if trigger.is_transcription() {
                current.active_transcriptions = current.active_transcriptions.saturating_add(1);
            }
            finished
        };
        self.emit_finished(finished, timeout_minutes(timeout));
    }

    async fn run_session_watcher(self) {
        let mut ticker = tokio::time::interval(SESSION_WATCH_INTERVAL);
        loop {
            ticker.tick().await;
            self.finish_expired_session();
        }
    }

    fn finish_expired_session(&self) {
        if !self.accepting() {
            return;
        }
        let timeout = self.session_timeout();
        let finished = take_expired(
            &mut crate::mutex_recover::lock(&self.usage),
            Instant::now(),
            timeout,
        );
        self.emit_finished(finished, timeout_minutes(timeout));
    }

    /// Close the current session during an orderly app exit. This is
    /// best-effort and does not wait for network delivery.
    pub fn finish_usage_session(&self) {
        if !self.accepting() {
            return;
        }
        let finished = crate::mutex_recover::lock(&self.usage).current.take();
        self.emit_finished(finished, self.session_timeout_minutes());
    }

    fn session_timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds.load(Ordering::Acquire))
    }

    fn emit_finished(&self, session: Option<UsageAccumulator>, timeout_minutes: u64) {
        let Some(session) = session else {
            return;
        };
        self.enqueue_for(
            TelemetryEvent::UsageSessionFinished(usage_payload(&session, timeout_minutes)),
            Some(session.id),
        );
    }

    pub fn record_app_started(&self, autostart: bool, config: Option<&Config>) {
        self.enqueue(TelemetryEvent::AppStarted(app_started_payload(
            autostart, config,
        )));
    }

    /// One terminal event for a transcription that produced text, whether it
    /// reached the focused window, the clipboard, or only the file panel.
    pub fn record_completed(&self, outcome: Outcome<'_>) {
        let mode = mode_wire(outcome.pipeline_mode);
        self.touch_terminal(mode, TerminalKind::Completed, &outcome);
        self.enqueue(TelemetryEvent::TranscriptionCompleted(outcome_payload(
            mode, &outcome, None, None,
        )));
    }

    /// Refusals and empty results only contribute to the session summary.
    pub fn record_failed_with_context(
        &self,
        source: Source,
        pipeline_mode: &str,
        stage: FailureStage,
        reason: FailureReason,
        ctx: FailureContext<'_>,
    ) {
        self.record_terminal(source, pipeline_mode, stage, reason, ctx);
    }

    pub fn record_cancelled_with_context(
        &self,
        source: Source,
        pipeline_mode: &str,
        ctx: FailureContext<'_>,
    ) {
        self.record_terminal(
            source,
            pipeline_mode,
            FailureStage::Stt,
            FailureReason::UserCancelled,
            ctx,
        );
    }

    fn record_terminal(
        &self,
        source: Source,
        pipeline_mode: &str,
        stage: FailureStage,
        reason: FailureReason,
        ctx: FailureContext<'_>,
    ) {
        let mode = mode_wire(pipeline_mode);
        let kind = reason.terminal();
        let outcome = Outcome::bare(source, pipeline_mode, ctx);
        self.touch_terminal(mode, kind, &outcome);
        if matches!(kind, TerminalKind::Summary(_)) {
            return;
        }
        let payload = outcome_payload(mode, &outcome, Some(stage), Some(reason));
        self.enqueue(match kind {
            TerminalKind::Cancelled => TelemetryEvent::TranscriptionCancelled(payload),
            _ => TelemetryEvent::TranscriptionFailed(payload),
        });
    }

    pub fn record_ui_event(&self, event: UiTelemetryEvent) {
        // UI events never start a dictation usage session.
        let mapped = match event {
            UiTelemetryEvent::TelemetryNoticeShown => TelemetryEvent::NoticeShown,
            UiTelemetryEvent::TelemetryNoticeDismissed => TelemetryEvent::NoticeDismissed,
            UiTelemetryEvent::TelemetryDetailsOpened => TelemetryEvent::DetailsOpened,
            UiTelemetryEvent::OnboardingStepViewed { step, is_replay } => {
                TelemetryEvent::OnboardingStepViewed(OnboardingStepPayload {
                    step: step.min(3),
                    is_replay,
                })
            }
            UiTelemetryEvent::OnboardingCompleted {
                selected_model,
                enabled_presets,
                download_started,
                is_replay,
            } => TelemetryEvent::OnboardingCompleted(OnboardingCompletedPayload {
                selected_model: local_stt_model_wire(selected_model.as_deref())
                    .unwrap_or_else(|| "none".to_string()),
                enabled_presets: allowlisted_presets(&enabled_presets),
                download_started,
                is_replay,
            }),
            UiTelemetryEvent::OnboardingSkipped { step, is_replay } => {
                TelemetryEvent::OnboardingSkipped(OnboardingStepPayload {
                    step: step.min(3),
                    is_replay,
                })
            }
            UiTelemetryEvent::HistoryCopied { variant } => {
                TelemetryEvent::HistoryCopied(HistoryCopiedPayload { variant })
            }
        };
        self.enqueue(mapped);
    }

    pub fn record_model_download_started(&self, model_id: &str, source: DownloadSource) {
        let (id, engine) = model_lifecycle_wire(model_id);
        self.enqueue(TelemetryEvent::ModelDownloadStarted(
            ModelDownloadStartedPayload {
                model_id: id,
                engine,
                source,
            },
        ));
    }

    pub fn record_model_download_completed(&self, model_id: &str, duration: Duration) {
        let (id, engine) = model_lifecycle_wire(model_id);
        self.enqueue(TelemetryEvent::ModelDownloadCompleted(
            ModelDownloadCompletedPayload {
                model_id: id,
                engine,
                duration_seconds: duration.as_secs().min(86_400),
            },
        ));
    }

    pub fn record_model_download_failed(&self, model_id: &str, reason: DownloadFailureReason) {
        let (id, engine) = model_lifecycle_wire(model_id);
        self.enqueue(TelemetryEvent::ModelDownloadFailed(
            ModelDownloadFailedPayload {
                model_id: id,
                engine,
                reason,
            },
        ));
    }

    pub fn record_model_download_cancelled(&self, model_id: &str) {
        let (id, engine) = model_lifecycle_wire(model_id);
        self.enqueue(TelemetryEvent::ModelDownloadCancelled(
            ModelLifecyclePayload {
                model_id: id,
                engine,
            },
        ));
    }

    pub fn record_model_deleted(&self, model_id: &str) {
        let (id, engine) = model_lifecycle_wire(model_id);
        self.enqueue(TelemetryEvent::ModelDeleted(ModelLifecyclePayload {
            model_id: id,
            engine,
        }));
    }

    pub fn record_history_reprocessed(&self, status: &crate::ai::step::AiStatus) {
        let actual_operation = status.attempted || status.used || status.fallback;
        self.enqueue(TelemetryEvent::HistoryReprocessed(
            HistoryReprocessedPayload {
                llm_provider: actual_operation
                    .then(|| provider_wire(&status.provider).map(str::to_string))
                    .flatten(),
                llm_service: actual_operation
                    .then_some(status.telemetry_service)
                    .flatten(),
                llm_model: llm_model_was_accepted(status)
                    .then(|| external_model_wire(Some(&status.model), "custom_llm"))
                    .flatten(),
                success: status.used && !status.fallback,
            },
        ));
    }

    pub fn record_mic_test_started(&self) {
        self.enqueue(TelemetryEvent::MicTestStarted(EmptyPayload {}));
    }

    fn accepting(&self) -> bool {
        self.is_enabled() && self.is_configured()
    }

    fn touch_terminal(&self, mode: &'static str, kind: TerminalKind, outcome: &Outcome<'_>) {
        if !self.accepting() {
            return;
        }
        let now = Instant::now();
        let mut usage = crate::mutex_recover::lock(&self.usage);
        // Terminal failures can happen before the normal start hook (for
        // example a missing model or recorder permission). They still count
        // as a real product action. Do not call `begin_usage_session` here:
        // a single file operation may legitimately outlive the inactivity
        // timeout and must remain one session until its terminal outcome.
        let current = usage
            .current
            .get_or_insert_with(|| UsageAccumulator::started(now));
        current.record(now, mode, kind, outcome);
    }

    fn current_session_id(&self) -> Option<String> {
        crate::mutex_recover::lock(&self.usage)
            .current
            .as_ref()
            .map(|session| session.id.clone())
    }

    fn enqueue(&self, event: TelemetryEvent) {
        self.enqueue_for(event, self.current_session_id());
    }

    fn enqueue_for(&self, event: TelemetryEvent, usage_session_id: Option<String>) {
        if !self.accepting() {
            return;
        }
        let mut properties = match event.properties() {
            Ok(value) => value,
            Err(error) => {
                log::warn!("telemetry event serialization failed: {error}");
                return;
            }
        };
        add_common_properties(&mut properties);
        if let Some(session_id) = usage_session_id {
            properties.insert("usage_session_id".to_string(), Value::String(session_id));
        }
        let properties_json = match serde_json::to_string(&properties) {
            Ok(value) => value,
            Err(error) => {
                log::warn!("telemetry properties serialization failed: {error}");
                return;
            }
        };
        let queued = QueuedEvent {
            event_id: random_id(),
            event_name: event.name(),
            properties_json,
            created_at: now_seconds(),
        };
        // A telemetry outage must never add backpressure to dictation.
        let _ = self.tx.try_send(queued);
    }
}

static OS_MAJOR: OnceLock<String> = OnceLock::new();

fn os_major() -> &'static str {
    OS_MAJOR
        .get_or_init(|| {
            let raw = sysinfo::System::os_version();
            parse_os_major(std::env::consts::OS, raw.as_deref())
        })
        .as_str()
}

fn parse_os_major(os: &str, raw: Option<&str>) -> String {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return "unknown".to_string();
    };
    let major: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if major.is_empty() {
        return "unknown".to_string();
    }
    if os == "windows" && major == "10" {
        if let Some(open) = trimmed.find('(') {
            let build: String = trimmed[open + 1..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if build.parse::<u32>().is_ok_and(|n| n >= 22_000) {
                return "11".to_string();
            }
        }
    }
    major
}

fn add_common_properties(properties: &mut Map<String, Value>) {
    properties.insert("schema_version".to_string(), Value::from(SCHEMA_VERSION));
    properties.insert(
        "app_version".to_string(),
        Value::String(env!("CARGO_PKG_VERSION").to_string()),
    );
    properties.insert(
        "os".to_string(),
        Value::String(std::env::consts::OS.to_string()),
    );
    properties.insert(
        "os_major".to_string(),
        Value::String(os_major().to_string()),
    );
    properties.insert(
        "arch".to_string(),
        Value::String(std::env::consts::ARCH.to_string()),
    );
    properties.insert("$process_person_profile".to_string(), Value::Bool(false));
    properties.insert(
        "release_channel".to_string(),
        Value::String(
            release_channel(env!("CARGO_PKG_VERSION"), cfg!(debug_assertions)).to_string(),
        ),
    );
}

fn release_channel(version: &str, debug: bool) -> &'static str {
    if debug {
        "dev"
    } else if version.split('+').next().unwrap_or(version).contains('-') {
        "beta"
    } else {
        "stable"
    }
}

fn mode_wire(mode: &str) -> &'static str {
    match mode {
        "local" => "local",
        "hybrid" => "hybrid",
        "cloud" => "cloud",
        _ => "other",
    }
}

fn provider_wire(provider: &str) -> Option<&'static str> {
    match provider.trim().to_lowercase().as_str() {
        "openai" => Some("openai"),
        "anthropic" => Some("anthropic"),
        "gemini" => Some("gemini"),
        "opencode-go" => Some("opencode-go"),
        "compatible" => Some("compatible"),
        _ => None,
    }
}

const MAX_EXTERNAL_MODEL_CHARS: usize = 64;

/// Normalize a model supplied by a cloud/LLM provider without ever forwarding
/// paths, URLs, keys, error text, or arbitrary Unicode. A bounded ASCII label
/// is enough for dashboards; suspicious values collapse to a stable bucket.
fn external_model_wire(value: Option<&str>, fallback: &'static str) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if crate::redaction::suspicious_model(&lower) {
        return Some(fallback.to_string());
    }
    let mut normalized = String::with_capacity(lower.len());
    for byte in lower.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':' | b'@') {
            normalized.push(byte as char);
        } else if byte == b'/' {
            // Namespaced model IDs such as `org/model` are common. Keep the
            // namespace while removing the path separator itself.
            normalized.push('_');
        } else {
            return Some(fallback.to_string());
        }
    }
    if normalized.len() > MAX_EXTERNAL_MODEL_CHARS {
        normalized.truncate(MAX_EXTERNAL_MODEL_CHARS);
    }
    Some(normalized)
}

/// Bundled local model IDs are a closed allowlist. Models discovered in the
/// cache (including filenames and fine-tunes) are intentionally coalesced so
/// no local path/model name leaves the device.
fn local_stt_model_wire(value: Option<&str>) -> Option<String> {
    Some(
        crate::model::normalize_model_id(value?)
            .unwrap_or("custom_local")
            .to_string(),
    )
}

fn stt_model_wire(mode: &'static str, value: Option<&str>) -> Option<String> {
    if mode == "cloud" {
        external_model_wire(value, "custom_cloud")
    } else {
        local_stt_model_wire(value)
    }
}

fn stt_provider_wire(
    mode: &'static str,
    completed_operation: bool,
    cloud: Option<crate::cloud_stt::CloudSttRoute>,
) -> Option<String> {
    if mode == "cloud" {
        // The adapter's fixed label, never the endpoint or profile name.
        completed_operation
            .then_some(cloud)
            .flatten()
            .map(|route| route.provider.wire().to_string())
    } else {
        // Local is a fixed product route, not a user/provider label, so it is
        // safe to retain it even when a local setup/capture failure occurs.
        Some("local".to_string())
    }
}

fn llm_reason_wire(status: &crate::ai::step::AiStatus) -> Option<&'static str> {
    match status
        .error_type
        .as_deref()
        .or_else(|| (!status.skipped_reason.is_empty()).then_some(status.skipped_reason.as_str()))
    {
        Some("auth_error") | Some("missing_api_key") => Some("auth"),
        Some("rate_limit") | Some("provider_quota_or_rate_limit") => Some("rate_limit"),
        Some("timeout") | Some("provider_timeout") => Some("timeout"),
        Some("connection_error") | Some("provider_connection_error") => Some("connection"),
        Some("bad_response") | Some("provider_bad_response") => Some("bad_response"),
        Some(_) => Some("other"),
        None => None,
    }
}

/// Exact model labels are emitted only after the provider returned a usable
/// response. Transport/auth/model errors prove only that a string was sent,
/// not that the provider recognizes it as a model ID.
fn llm_model_was_accepted(status: &crate::ai::step::AiStatus) -> bool {
    status.used
        || matches!(
            status.error_type.as_deref(),
            Some("empty_response" | "meta_response" | "summarised_response" | "altered_response")
        )
}

fn stt_engine_wire(mode: &'static str, model: Option<&str>) -> &'static str {
    if mode == "cloud" {
        return "cloud_stt";
    }
    match model.and_then(crate::model::catalog_model) {
        Some(model) if model.engine.is_sherpa() => "sherpa",
        Some(model) if model.engine == crate::model::ModelEngine::TinyAsr => "tinyasr",
        Some(model) if model.engine == crate::model::ModelEngine::Whisper => "whisper",
        _ => "other",
    }
}

fn compute_wire(mode: &'static str, compute: Option<Compute>) -> &'static str {
    if mode == "cloud" {
        return "cloud";
    }
    compute.map_or("other", Compute::device)
}

fn outcome_payload(
    mode: &'static str,
    outcome: &Outcome<'_>,
    stage: Option<FailureStage>,
    reason: Option<FailureReason>,
) -> OutcomePayload {
    let (llm_attempted, llm_used, llm_fallback, llm_provider, llm_model, llm_reason) =
        match outcome.ai_status {
            Some(status) => {
                let actual_operation = status.attempted || status.used || status.fallback;
                (
                    status.attempted,
                    status.used,
                    status.fallback,
                    actual_operation
                        .then(|| provider_wire(&status.provider).map(str::to_string))
                        .flatten(),
                    llm_model_was_accepted(status)
                        .then(|| external_model_wire(Some(&status.model), "custom_llm"))
                        .flatten(),
                    llm_reason_wire(status),
                )
            }
            None => (false, false, false, None, None, None),
        };
    OutcomePayload {
        source: outcome.source.wire(),
        pipeline_mode: mode,
        recording_mode: outcome.recording_mode.wire(),
        stt_engine: stt_engine_wire(mode, outcome.stt_model),
        stt_provider: stt_provider_wire(mode, stage.is_none(), outcome.cloud_stt),
        stt_service: (mode == "cloud")
            .then_some(outcome.cloud_stt)
            .flatten()
            .map(|route| route.service),
        stt_model: if mode == "cloud" && stage.is_some() {
            // Never transmit an unvalidated user-entered cloud model string on failures.
            None
        } else {
            stt_model_wire(mode, outcome.stt_model)
        },
        stt_model_name: (mode != "cloud")
            .then(|| outcome.stt_model.and_then(crate::model::catalog_model))
            .flatten()
            .map(|model| model.label),
        compute: compute_wire(mode, outcome.compute),
        audio_seconds: round_audio_seconds(outcome.audio_seconds),
        processing_seconds: round_processing_seconds(outcome.stt_millis, outcome.ai_status),
        processing_ms: round_processing_ms(outcome.stt_millis, outcome.ai_status),
        time_saved_seconds: round_time_saved(outcome.chars),
        output_length_bucket: output_length_bucket(outcome.chars),
        llm_attempted,
        llm_used,
        llm_fallback,
        llm_provider,
        llm_service: outcome
            .ai_status
            .filter(|status| status.attempted || status.used || status.fallback)
            .and_then(|status| status.telemetry_service),
        llm_model,
        llm_fallback_reason: if llm_fallback { llm_reason } else { None },
        paste_result: outcome.paste_result.wire(),
        formatting_enabled: outcome.formatting_enabled,
        replacements_applied_bucket: applied_bucket(outcome.replacements_applied),
        dictionary_corrections_bucket: applied_bucket(outcome.dictionary_corrections),
        stage: stage.map(stage_wire),
        reason: reason.map(FailureReason::wire),
        reason_detail: reason,
    }
}

fn stage_wire(stage: FailureStage) -> &'static str {
    match stage {
        FailureStage::Start | FailureStage::Capture => "capture",
        FailureStage::Queue | FailureStage::Decode => "stt_setup",
        FailureStage::Stt => "stt",
        FailureStage::PostProcess => "format",
    }
}

fn applied_bucket(count: usize) -> &'static str {
    match count {
        0 => "0",
        1 => "1",
        2..=5 => "2_5",
        _ => "gte_6",
    }
}

fn configured_replacements_bucket(count: usize) -> &'static str {
    match count {
        0 => "0",
        1..=5 => "1_5",
        6..=20 => "6_20",
        _ => "gte_21",
    }
}

fn llm_profiles_bucket(count: usize) -> &'static str {
    match count {
        0 => "0",
        1 => "1",
        2..=5 => "2_5",
        _ => "gte_6",
    }
}

fn allowlisted_presets(presets: &[String]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for preset in presets {
        let matched = match preset.as_str() {
            "development" => Some("development"),
            "ai_voice" => Some("ai_voice"),
            "work_apps" => Some("work_apps"),
            _ => None,
        };
        if let Some(id) = matched {
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

fn model_lifecycle_wire(model_id: &str) -> (String, &'static str) {
    let id = local_stt_model_wire(Some(model_id)).unwrap_or_else(|| "custom_local".to_string());
    let engine = stt_engine_wire("local", Some(model_id));
    (id, engine)
}

fn speech_language_wire(language: Option<&str>) -> &'static str {
    match language.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("") | Some("auto") => "auto",
        Some("ru") => "ru",
        Some("en") => "en",
        Some(_) => "other",
    }
}

fn app_started_payload(autostart: bool, config: Option<&Config>) -> AppStartedPayload {
    app_started_payload_from_value(autostart, config.map(Config::as_value))
}

fn app_started_payload_from_value(autostart: bool, value: Option<&Value>) -> AppStartedPayload {
    let get_str = |key: &str| {
        value
            .and_then(|v| v.get(key))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let config = value.unwrap_or(&Value::Null);
    let ui_language = crate::ui_text::interface_language(config);
    let manual = config
        .get(crate::ui_text::CONFIG_KEY)
        .and_then(Value::as_str)
        .and_then(supported_locale)
        .is_some();
    #[cfg(target_os = "macos")]
    let system = objc2_foundation::NSLocale::preferredLanguages()
        .to_vec()
        .first()
        .map(|tag| tag.to_string());
    #[cfg(not(target_os = "macos"))]
    let system = crate::ui_text::system_locale();
    let system_language = system_language_wire(system.as_deref().unwrap_or_default());
    let onboarding_completed = value
        .and_then(|v| v.get("onboarding_completed"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let pipeline_mode = mode_wire(
        value
            .and_then(|v| v.get("ai_processing"))
            .and_then(|ai| ai.get("pipeline_mode"))
            .and_then(Value::as_str)
            .unwrap_or("local"),
    );
    let raw_model = get_str("model");
    let configured_model = if pipeline_mode == "cloud" {
        "none".to_string()
    } else {
        local_stt_model_wire(raw_model.as_deref()).unwrap_or_else(|| "none".to_string())
    };
    let model_downloaded = if pipeline_mode == "cloud" {
        false
    } else {
        raw_model
            .as_deref()
            .is_some_and(crate::model::is_downloaded)
    };
    let speech_language = speech_language_wire(get_str("language").as_deref());
    let recording_mode = match get_str("recording_mode").as_deref() {
        Some("push_to_talk") => "push_to_talk",
        _ => "toggle",
    };
    let text_fmt: crate::formatter::TextFormattingConfig = value
        .and_then(|v| v.get("text_formatting"))
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let enabled_presets = allowlisted_presets(&text_fmt.enabled_presets);
    let has_custom_dictionary = !text_fmt.custom_words.is_empty()
        || text_fmt
            .dictionary_sets
            .iter()
            .any(|set| set.enabled && !set.words.is_empty());
    let configured_rules = crate::formatter::normalize_replacement_rules(value)
        .iter()
        .filter(|rule| rule.enabled)
        .count();
    let llm_profiles = value
        .and_then(|v| v.get("ai_processing"))
        .and_then(|ai| ai.get("profiles"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let auto_paste = value
        .and_then(|v| v.get("auto_paste"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let preserve_clipboard = value
        .and_then(|v| v.get("preserve_clipboard"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let save_recordings = value
        .and_then(|v| v.get("debug_save_recordings"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let sound_feedback = value
        .and_then(|v| v.get("sound_feedback"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let auto_start = value
        .and_then(|v| v.get("auto_start"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let theme = match get_str("theme").as_deref() {
        Some("light") => "light",
        _ => "dark",
    };
    let overlay = value
        .map(crate::overlay_preferences::OverlayPreferences::from_config)
        .unwrap_or_else(|| {
            crate::overlay_preferences::OverlayPreferences::from_config(&Value::Null)
        });
    #[cfg(target_os = "macos")]
    let accessibility_granted = Some(crate::accessibility::is_accessibility_granted());
    #[cfg(not(target_os = "macos"))]
    let accessibility_granted = None;

    AppStartedPayload {
        start_mode: if autostart {
            "autostart"
        } else {
            "interactive"
        },
        ui_language,
        system_language,
        ui_language_source: if manual { "manual" } else { "auto" },
        ui_language_supported: supported_locale(system_language).is_some(),
        onboarding_completed,
        configured_model,
        model_downloaded,
        speech_language,
        pipeline_mode,
        recording_mode,
        enabled_presets,
        has_custom_dictionary,
        configured_replacements_bucket: configured_replacements_bucket(configured_rules),
        llm_profiles_bucket: llm_profiles_bucket(llm_profiles),
        auto_paste,
        preserve_clipboard,
        save_recordings,
        sound_feedback,
        auto_start,
        theme,
        overlay_shell: overlay.shell.unwrap_or(overlay.form),
        accessibility_granted,
    }
}

#[tauri::command]
pub fn track_ui_event(telemetry: tauri::State<'_, Telemetry>, event: UiTelemetryEvent) {
    telemetry.record_ui_event(event);
}

fn output_length_bucket(value: usize) -> &'static str {
    match value {
        0 => "0",
        1..=80 => "1_80",
        81..=500 => "81_500",
        501..=2_000 => "501_2000",
        2_001..=10_000 => "2001_10000",
        _ => "gte_10001",
    }
}

fn finite_nonnegative(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn round_audio_seconds(value: f64) -> u64 {
    let clamped = finite_nonnegative(value).min(86_400.0);
    if clamped == 0.0 {
        0
    } else {
        (clamped.round() as u64).max(1)
    }
}

fn round_processing_seconds(stt_millis: u64, ai_status: Option<&crate::ai::step::AiStatus>) -> u64 {
    let llm = ai_status
        .map(|status| finite_nonnegative(status.elapsed_seconds))
        .unwrap_or(0.0);
    ((stt_millis as f64 / 1000.0 + llm).min(86_400.0)).round() as u64
}

fn round_processing_ms(stt_millis: u64, ai_status: Option<&crate::ai::step::AiStatus>) -> u64 {
    let llm_ms = ai_status
        .map(|status| finite_nonnegative(status.elapsed_seconds) * 1000.0)
        .unwrap_or(0.0);
    let total_ms = (stt_millis as f64 + llm_ms).min(86_400_000.0);
    ((total_ms / 50.0).round() as u64) * 50
}

/// Deliberately the flat fallback rate rather than the user's configured
/// typing speed: a per-user rate would make the aggregate incomparable
/// across installations. Shares the constant with the statistics writer so
/// the two cannot drift.
fn estimated_time_saved(chars: usize) -> f64 {
    chars as f64 * 60.0 / crate::stats::TIME_SAVED_CPM_FALLBACK
}

fn round_time_saved(chars: usize) -> u64 {
    estimated_time_saved(chars).min(86_400.0).round() as u64
}

fn usage_payload(session: &UsageAccumulator, timeout_minutes: u64) -> UsageFinishedPayload {
    let elapsed = session
        .last_activity
        .saturating_duration_since(session.started_at)
        .as_secs_f64()
        .min(86_400.0);
    let dominant = session
        .mode_counts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .max_by_key(|(_, count)| *count)
        .and_then(|(index, _)| MODES.get(index).copied())
        .unwrap_or("other");
    UsageFinishedPayload {
        duration_seconds: elapsed.round() as u64,
        transcription_count: session.transcription_count,
        success_count: session.success_count,
        failure_count: session.failure_count,
        counts: session.counts.clone(),
        cancel_count: session.cancel_count,
        audio_seconds: round_audio_seconds(session.audio_seconds),
        time_saved_seconds: session.time_saved_seconds.min(86_400.0).round() as u64,
        dominant_pipeline_mode: dominant,
        timeout_minutes,
    }
}

fn timeout_minutes(timeout: Duration) -> u64 {
    clamp_session_timeout(timeout.as_secs() / 60)
}

fn ensure_installation_id(conn: &Connection) -> Result<String, rusqlite::Error> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT value FROM telemetry_meta WHERE key = ?1",
            [META_INSTALLATION_ID],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(value) = existing {
        if Uuid::parse_str(&value).is_ok() {
            return Ok(value);
        }
    }
    let value = random_id();
    conn.execute(
        "INSERT INTO telemetry_meta(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![META_INSTALLATION_ID, value],
    )?;
    Ok(value)
}

struct Worker {
    db: Arc<Mutex<Connection>>,
    enabled: Arc<AtomicBool>,
    installation_id: Arc<String>,
    client: reqwest::Client,
}

impl Worker {
    async fn run(self, mut rx: tokio::sync::mpsc::Receiver<QueuedEvent>) {
        let mut ticker = tokio::time::interval(FLUSH_INTERVAL);
        loop {
            tokio::select! {
                event = rx.recv() => {
                    match event {
                        Some(event) if self.enabled.load(Ordering::Acquire) => self.persist(event).await,
                        Some(_) => {},
                        None => break,
                    }
                }
                _ = ticker.tick() => self.flush().await,
            }
        }
        self.flush().await;
    }

    async fn persist(&self, event: QueuedEvent) {
        let db = Arc::clone(&self.db);
        let _ = tokio::task::spawn_blocking(move || {
            let conn = crate::mutex_recover::lock(&db);
            insert_outbox(&conn, &event)
        })
        .await;
    }

    async fn flush(&self) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let db = Arc::clone(&self.db);
        let rows = match tokio::task::spawn_blocking(move || {
            let conn = crate::mutex_recover::lock(&db);
            let _ = prune_outbox(&conn);
            pending_outbox(&conn, BATCH_SIZE, now_seconds())
        })
        .await
        {
            Ok(Ok(rows)) => rows,
            _ => return,
        };
        for row in rows {
            if !self.enabled.load(Ordering::Acquire) {
                return;
            }
            match send_capture(&row, &self.installation_id, &self.client).await {
                Delivery::Success => self.delete(&row.event_id).await,
                Delivery::Drop(category) => {
                    log::debug!("telemetry event dropped ({category})");
                    self.delete(&row.event_id).await;
                }
                Delivery::Retry(category) => self.retry(&row, category).await,
            }
        }
    }

    async fn delete(&self, event_id: &str) {
        let db = Arc::clone(&self.db);
        let event_id = event_id.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            let conn = crate::mutex_recover::lock(&db);
            conn.execute(
                "DELETE FROM telemetry_outbox WHERE event_id = ?1",
                [event_id],
            )
        })
        .await;
    }

    async fn retry(&self, row: &OutboxRow, category: &'static str) {
        let db = Arc::clone(&self.db);
        let id = row.event_id.clone();
        let attempts = row.attempts + 1;
        let next = now_seconds() + retry_delay_seconds(attempts, &id);
        let _ = tokio::task::spawn_blocking(move || {
            let conn = crate::mutex_recover::lock(&db);
            if attempts >= MAX_ATTEMPTS {
                conn.execute("DELETE FROM telemetry_outbox WHERE event_id = ?1", [id])
            } else {
                conn.execute(
                    "UPDATE telemetry_outbox SET attempts = ?1, next_attempt_at = ?2, last_error = ?3 WHERE event_id = ?4",
                    params![attempts, next, category, id],
                )
            }
        })
        .await;
    }
}

fn insert_outbox(conn: &Connection, event: &QueuedEvent) -> Result<(), rusqlite::Error> {
    conn.execute(
        "INSERT OR IGNORE INTO telemetry_outbox
         (event_id, event_name, payload_json, created_at, attempts, next_attempt_at, last_error)
         VALUES (?1, ?2, ?3, ?4, 0, 0, '')",
        params![
            event.event_id,
            event.event_name,
            event.properties_json,
            event.created_at
        ],
    )
    .map(|_| ())
}

/// Enforce the age and size bounds. Amortized onto the flush tick rather than
/// run per insert: both statements scan the table, and a bound that is a few
/// seconds late costs nothing.
fn prune_outbox(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute(
        "DELETE FROM telemetry_outbox WHERE created_at < ?1",
        [now_seconds() - OUTBOX_TTL_SECONDS],
    )?;
    conn.execute(
        "DELETE FROM telemetry_outbox WHERE event_id NOT IN
         (SELECT event_id FROM telemetry_outbox ORDER BY created_at DESC LIMIT ?1)",
        [MAX_OUTBOX_ROWS],
    )?;
    Ok(())
}

fn pending_outbox(
    conn: &Connection,
    limit: i64,
    now: f64,
) -> Result<Vec<OutboxRow>, rusqlite::Error> {
    let mut stmt = conn.prepare(
        "SELECT event_id, event_name, payload_json, attempts,
                strftime('%Y-%m-%dT%H:%M:%fZ', created_at, 'unixepoch')
         FROM telemetry_outbox
         WHERE next_attempt_at <= ?1
         ORDER BY created_at ASC LIMIT ?2",
    )?;
    let rows = stmt.query_map(params![now, limit], |row| {
        Ok(OutboxRow {
            event_id: row.get(0)?,
            event_name: row.get(1)?,
            payload_json: row.get(2)?,
            attempts: row.get(3)?,
            timestamp: row.get(4)?,
        })
    })?;
    rows.collect()
}

fn retry_delay_seconds(attempts: i64, event_id: &str) -> f64 {
    let exponent = attempts.clamp(0, 10) as u32;
    let base = (5.0 * 2_f64.powi(exponent as i32)).min(3_600.0);
    // Small deterministic jitter avoids synchronized retries without adding
    // another random source or making tests flaky.
    let jitter = event_id.as_bytes().first().copied().unwrap_or(0) as f64 / 255.0 * 0.2;
    (base * (0.9 + jitter)).min(3_600.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delivery {
    Success,
    Retry(&'static str),
    Drop(&'static str),
}

#[derive(Serialize)]
struct CaptureRequest<'a> {
    api_key: &'a str,
    event: &'a str,
    timestamp: &'a str,
    properties: Map<String, Value>,
}

fn capture_request<'a>(
    row: &'a OutboxRow,
    installation_id: &str,
    api_key: &'a str,
) -> Result<CaptureRequest<'a>, Delivery> {
    let mut properties: Map<String, Value> = match serde_json::from_str(&row.payload_json) {
        Ok(value) => value,
        Err(_) => return Err(Delivery::Drop("invalid_payload")),
    };
    properties.insert(
        "$insert_id".to_string(),
        Value::String(row.event_id.clone()),
    );
    properties.insert(
        "distinct_id".to_string(),
        Value::String(installation_id.to_string()),
    );
    properties.insert("$process_person_profile".to_string(), Value::Bool(false));
    properties.insert("$geoip_disable".to_string(), Value::Bool(true));
    Ok(CaptureRequest {
        api_key,
        event: &row.event_name,
        timestamp: &row.timestamp,
        properties,
    })
}

async fn send_capture(
    row: &OutboxRow,
    installation_id: &str,
    client: &reqwest::Client,
) -> Delivery {
    let Some(api_key) = build_api_key() else {
        return Delivery::Drop("missing_api_key");
    };
    let body = match capture_request(row, installation_id, api_key) {
        Ok(body) => body,
        Err(delivery) => return delivery,
    };
    let response = match client.post(POSTHOG_CAPTURE_URL).json(&body).send().await {
        Ok(response) => response,
        Err(_) => return Delivery::Retry("transport"),
    };
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        Delivery::Success
    } else if status == 429 || status >= 500 {
        Delivery::Retry(if status == 429 {
            "http_429"
        } else {
            "http_5xx"
        })
    } else if (400..500).contains(&status) {
        Delivery::Drop("http_4xx")
    } else {
        Delivery::Retry("http_other")
    }
}

pub const fn enabled_config_key() -> &'static str {
    TELEMETRY_ENABLED_KEY
}

pub const fn session_timeout_config_key() -> &'static str {
    SESSION_TIMEOUT_KEY
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn startup_reports_the_resolved_interface_instead_of_an_empty_preference() {
        let payload = app_started_payload_from_value(false, Some(&json!({})));
        assert_eq!(
            payload.ui_language,
            crate::ui_text::interface_language(&json!({}))
        );
        assert_eq!(payload.ui_language_source, "auto");
        let manual = app_started_payload_from_value(false, Some(&json!({"ui_language":"en"})));
        assert_eq!(manual.ui_language_source, "manual");
        assert_eq!(manual.ui_language, "en");
        assert_eq!(
            manual.ui_language_supported,
            supported_locale(manual.system_language).is_some()
        );
    }

    #[test]
    fn system_language_drops_private_subtags_and_unknown_values() {
        for (tag, expected) in [
            ("de_DE.UTF-8", "de"),
            ("fr-CA", "fr"),
            ("en-US-x-private", "en"),
            ("pt_BR", "pt-BR"),
            ("pt-PT", "pt-PT"),
            ("pt-AO", "pt"),
            ("zh-Hant-HK", "zh-Hant"),
            ("zh_TW", "zh-Hant"),
            ("zh-CN", "zh-Hans"),
            ("zh-Hans-SG", "zh-Hans"),
            ("private-data", "other"),
            ("", "other"),
        ] {
            assert_eq!(system_language_wire(tag), expected);
        }
        assert!(
            serde_json::from_str::<UiTelemetryEvent>(r#"{"type":"telemetry_disabled"}"#).is_err()
        );
    }

    /// A completed outcome with the fields a test cares about filled in.
    fn completed<'a>(
        mode: &'a str,
        stt_model: Option<&'a str>,
        ai_status: Option<&'a crate::ai::step::AiStatus>,
    ) -> Outcome<'a> {
        Outcome {
            recording_mode: RecordingMode::NotApplicable,
            stt_model,
            audio_seconds: 1.0,
            stt_millis: 100,
            chars: 10,
            ai_status,
            compute: Some(Compute::Cpu),
            paste_result: PasteResult::Success,
            ..Outcome::bare(Source::Microphone, mode, FailureContext::default())
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn development_builds_never_fall_back_to_the_production_ingest_key() {
        let expected = option_env!("SOTTO_POSTHOG_DEV_API_KEY")
            .map(str::trim)
            .filter(|value| !value.is_empty());
        assert!(build_api_key() == expected);
    }

    #[test]
    fn config_defaults_to_enabled_and_thirty_minutes() {
        let config = json!({});
        assert!(enabled_from_value(&config));
        assert_eq!(
            session_timeout_minutes_from_value(&config),
            DEFAULT_SESSION_TIMEOUT_MINUTES
        );
        assert!(enabled_from_value(&json!({ TELEMETRY_ENABLED_KEY: true })));
        assert!(!enabled_from_value(
            &json!({ TELEMETRY_ENABLED_KEY: false })
        ));
    }

    /// An unreadable config cannot prove the user left telemetry on: the
    /// stored opt-out may simply not have parsed. A missing file is different
    /// and still loads as an empty, opt-out-defaulted config.
    #[test]
    fn unavailable_config_keeps_telemetry_disabled() {
        assert!(!enabled_from_config(None));
        let mut cfg = Config::from_json(json!({ SESSION_TIMEOUT_KEY: 45 }));
        assert!(enabled_from_config(Some(&cfg)));
        assert_eq!(session_timeout_minutes_from_config(Some(&cfg)), 45);
        cfg.set(TELEMETRY_ENABLED_KEY, json!(false)).unwrap();
        assert!(!enabled_from_config(Some(&cfg)));
    }

    #[test]
    fn timeout_is_clamped_to_product_range() {
        let low = json!({ SESSION_TIMEOUT_KEY: 1 });
        let high = json!({ SESSION_TIMEOUT_KEY: 999 });
        assert_eq!(
            session_timeout_minutes_from_value(&low),
            *SESSION_TIMEOUT_MINUTES.start()
        );
        assert_eq!(
            session_timeout_minutes_from_value(&high),
            *SESSION_TIMEOUT_MINUTES.end()
        );
    }

    #[test]
    fn provider_and_engine_values_are_strictly_allowlisted() {
        assert_eq!(provider_wire("OpenAI"), Some("openai"));
        assert_eq!(provider_wire("https://example.test"), None);
        assert_eq!(stt_engine_wire("local", Some("tiny")), "whisper");
        assert_eq!(stt_engine_wire("local", Some("custom-model")), "other");
    }

    #[test]
    fn stt_model_ids_are_known_or_coalesced_without_local_names() {
        assert_eq!(
            stt_model_wire("local", Some("turbo")),
            Some("turbo".to_string())
        );
        assert_eq!(
            stt_model_wire("local", Some("ggml-my-finetune-q5_0.bin")),
            Some("custom_local".to_string())
        );
        assert_eq!(
            stt_model_wire("cloud", Some(" Whisper-1 ")),
            Some("whisper-1".to_string())
        );
        assert_eq!(
            stt_model_wire("cloud", Some("org/Whisper-1")),
            Some("org_whisper-1".to_string())
        );
        assert_eq!(
            stt_model_wire("cloud", Some("https://provider.test/model")),
            Some("custom_cloud".to_string())
        );
        assert!(
            external_model_wire(Some(&"m".repeat(100)), "custom_cloud")
                .unwrap()
                .len()
                <= MAX_EXTERNAL_MODEL_CHARS
        );
    }

    #[test]
    fn all_catalog_models_reach_microphone_and_file_events() {
        let models = crate::model::MODEL_MANIFEST
            .iter()
            .map(|model| {
                (
                    model.public_id,
                    format!("Whisper {}", model.public_id),
                    "whisper",
                )
            })
            .chain(crate::model::BUNDLE_MODEL_MANIFEST.iter().map(|model| {
                let engine = if model.engine == crate::model::ModelEngine::TinyAsr {
                    "tinyasr"
                } else {
                    "sherpa"
                };
                (model.public_id, model.label.to_string(), engine)
            }));
        for (id, label, engine) in models {
            for source in [Source::Microphone, Source::File] {
                for mode in ["local", "hybrid"] {
                    let outcome = Outcome {
                        source,
                        ..completed(mode, Some(id), None)
                    };
                    let event = TelemetryEvent::TranscriptionCompleted(outcome_payload(
                        mode, &outcome, None, None,
                    ));
                    let properties = event.properties().unwrap();
                    assert_eq!(properties["stt_model"], id);
                    assert_eq!(properties["stt_model_name"], label);
                    assert_eq!(properties["stt_engine"], engine);
                    assert_eq!(properties["stt_provider"], "local");
                    assert_eq!(properties["source"], source.wire());
                }
            }
        }
    }

    #[test]
    fn catalog_aliases_keep_the_same_analytics_identity() {
        for input in ["turbo", "large-v3-turbo", " LARGE-V3-TURBO "] {
            let properties = TelemetryEvent::TranscriptionCompleted(outcome_payload(
                "local",
                &completed("local", Some(input), None),
                None,
                None,
            ))
            .properties()
            .unwrap();
            assert_eq!(properties["stt_model"], "turbo");
            assert_eq!(properties["stt_model_name"], "Whisper turbo");
            assert_eq!(properties["stt_engine"], "whisper");
        }
    }

    #[test]
    fn model_display_names_never_come_from_user_input() {
        for mode in ["local", "hybrid", "cloud"] {
            for input in [
                None,
                Some("private-finetune.bin"),
                Some("C:\\Users\\private\\model.bin"),
                Some("https://private.test/model"),
            ] {
                let properties = TelemetryEvent::TranscriptionCompleted(outcome_payload(
                    mode,
                    &completed(mode, input, None),
                    None,
                    None,
                ))
                .properties()
                .unwrap();
                assert!(properties.get("stt_model_name").is_none());
                if mode != "cloud" {
                    assert_eq!(properties["stt_engine"], "other");
                    if input.is_some() {
                        assert_eq!(properties["stt_model"], "custom_local");
                    } else {
                        assert!(properties.get("stt_model").is_none());
                    }
                    assert!(!serde_json::to_string(&properties)
                        .unwrap()
                        .contains("private"));
                }
            }
        }
        // A cloud model may share a local ID without using the local catalogue.
        let properties = TelemetryEvent::TranscriptionCompleted(outcome_payload(
            "cloud",
            &completed("cloud", Some("turbo"), None),
            None,
            None,
        ))
        .properties()
        .unwrap();
        assert_eq!(properties["stt_model"], "turbo");
        assert_eq!(properties["stt_engine"], "cloud_stt");
        assert!(properties.get("stt_model_name").is_none());
    }

    #[test]
    fn llm_provider_and_model_are_normalized_only_after_a_response() {
        let mut status = crate::ai::step::AiStatus {
            provider: " OpenAI ".to_string(),
            model: "Org/GPT-4O-Mini".to_string(),
            ..Default::default()
        };
        let skipped = serde_json::to_value(outcome_payload(
            "hybrid",
            &completed("hybrid", Some("tiny"), Some(&status)),
            None,
            None,
        ))
        .unwrap();
        assert!(skipped.get("llm_provider").is_none());
        assert!(skipped.get("llm_model").is_none());

        status.attempted = true;
        status.used = true;
        let attempted = serde_json::to_value(outcome_payload(
            "hybrid",
            &completed("hybrid", Some("tiny"), Some(&status)),
            None,
            None,
        ))
        .unwrap();
        assert_eq!(attempted["llm_provider"], "openai");
        assert_eq!(attempted["llm_model"], "org_gpt-4o-mini");
        assert_eq!(attempted["stt_provider"], "local");
        assert_eq!(attempted["stt_model"], "tiny");
    }

    #[test]
    fn suspicious_external_models_never_reach_event_properties() {
        let status = crate::ai::step::AiStatus {
            attempted: true,
            used: true,
            provider: "compatible".to_string(),
            model: "https://example.test/sk-live-secret/path".to_string(),
            ..Default::default()
        };
        let outcome = Outcome {
            source: Source::File,
            compute: None,
            cloud_stt: Some(crate::cloud_stt::CloudSttRoute {
                provider: crate::cloud_stt::CloudSttProvider::Compatible,
                service: ProviderService::Custom,
            }),
            ..completed("cloud", Some("C:\\Users\\me\\secret-key"), Some(&status))
        };
        let event =
            TelemetryEvent::TranscriptionCompleted(outcome_payload("cloud", &outcome, None, None));
        let properties = event.properties().unwrap();
        assert_eq!(properties["source"], "file");
        assert_eq!(properties["stt_provider"], "compatible");
        assert_eq!(properties["stt_model"], "custom_cloud");
        assert_eq!(properties["llm_model"], "custom_llm");
        let serialized = serde_json::to_string(&properties).unwrap();
        assert!(!serialized.contains("example.test"));
        assert!(!serialized.contains("secret-key"));
        assert!(!serialized.contains("sk-live-secret"));
    }

    #[test]
    fn rejected_llm_request_does_not_publish_unvalidated_model_name() {
        let status = crate::ai::step::AiStatus {
            attempted: true,
            provider: "openai".to_string(),
            model: "possibly-not-a-real-model".to_string(),
            error_type: Some("bad_response".to_string()),
            ..Default::default()
        };
        let properties = serde_json::to_value(outcome_payload(
            "hybrid",
            &completed("hybrid", Some("tiny"), Some(&status)),
            None,
            None,
        ))
        .unwrap();
        assert_eq!(properties["llm_provider"], "openai");
        assert!(properties.get("llm_model").is_none());
    }

    #[test]
    fn typed_event_contains_only_non_sensitive_fields() {
        let outcome = Outcome::bare(Source::Microphone, "hybrid", FailureContext::default());
        let event = TelemetryEvent::TranscriptionFailed(outcome_payload(
            "hybrid",
            &outcome,
            Some(FailureStage::Stt),
            Some(FailureReason::EngineError),
        ));
        let properties = event.properties().unwrap();
        assert!(!properties.contains_key("text"));
        assert!(!properties.contains_key("prompt"));
        assert!(!properties.contains_key("path"));
        assert!(!properties.contains_key("api_key"));
        assert_eq!(properties["stt_provider"], "local");
        assert_eq!(properties["stage"], "stt");
        assert_eq!(event.name(), "transcription.failed");
    }

    /// A route that never reached the engine cannot claim a device. Both
    /// sources must say so the same way — they used to disagree.
    #[test]
    fn a_failure_reports_unknown_compute_for_both_sources() {
        for source in [Source::Microphone, Source::File] {
            let properties = serde_json::to_value(outcome_payload(
                "local",
                &Outcome::bare(source, "local", FailureContext::default()),
                Some(FailureStage::Start),
                Some(FailureReason::EngineBusy),
            ))
            .unwrap();
            assert_eq!(properties["compute"], "other");
        }
    }

    #[test]
    fn cloud_pipeline_overrides_the_local_device_reading() {
        let outcome = completed("cloud", Some("whisper-1"), None);
        let properties =
            serde_json::to_value(outcome_payload("cloud", &outcome, None, None)).unwrap();
        assert_eq!(properties["compute"], "cloud");
    }

    #[test]
    fn replacement_counts_collapse_into_stable_buckets() {
        assert_eq!(configured_replacements_bucket(0), "0");
        assert_eq!(configured_replacements_bucket(5), "1_5");
        assert_eq!(configured_replacements_bucket(6), "6_20");
        assert_eq!(configured_replacements_bucket(21), "gte_21");
        assert_eq!(applied_bucket(0), "0");
        assert_eq!(applied_bucket(1), "1");
        assert_eq!(applied_bucket(5), "2_5");
        assert_eq!(applied_bucket(6), "gte_6");
    }

    #[test]
    fn os_major_parses_macos_windows_and_linux_versions() {
        assert_eq!(parse_os_major("macos", Some("14.6.1")), "14");
        assert_eq!(parse_os_major("macos", Some("10.15 (22631)")), "10");
        assert_eq!(parse_os_major("macos", Some("26.0")), "26");
        assert_eq!(parse_os_major("windows", Some("10 (19045)")), "10");
        assert_eq!(parse_os_major("windows", Some("10 (22631)")), "11");
        assert_eq!(parse_os_major("windows", Some("11 (26100)")), "11");
        assert_eq!(parse_os_major("linux", Some("6.8.0-45-generic")), "6");
        assert_eq!(parse_os_major("macos", None), "unknown");
        assert_eq!(parse_os_major("macos", Some("   ")), "unknown");
    }

    #[test]
    fn audio_and_processing_durations_preserve_short_dictation_precision() {
        assert_eq!(round_audio_seconds(0.0), 0);
        assert_eq!(round_audio_seconds(0.3), 1);
        assert_eq!(round_audio_seconds(4.4), 4);
        assert_eq!(round_audio_seconds(12.6), 13);
        assert_eq!(round_processing_ms(320, None), 300);
        assert_eq!(round_processing_ms(330, None), 350);
        let mut status = crate::ai::step::AiStatus {
            elapsed_seconds: 1.25,
            ..Default::default()
        };
        let mut outcome = completed("hybrid", Some("tiny"), Some(&status));
        outcome.stt_millis = 1320;
        let payload = outcome_payload("hybrid", &outcome, None, None);
        assert_eq!(payload.processing_seconds, 3);
        assert_eq!(payload.processing_ms, 2550);
        for invalid in [-1.0, f64::INFINITY, f64::NAN] {
            status.elapsed_seconds = invalid;
            assert_eq!(round_processing_ms(320, Some(&status)), 300);
        }
    }

    #[test]
    fn completed_dictations_report_delivery_and_only_bucketed_lengths() {
        for (result, wire, length, bucket) in [
            (PasteResult::Success, "success", 80, "1_80"),
            (PasteResult::ClipboardOnly, "clipboard_only", 81, "81_500"),
            (PasteResult::Failed, "failed", 501, "501_2000"),
            (PasteResult::NotApplicable, "not_applicable", 0, "0"),
            (PasteResult::Success, "success", 10_000, "2001_10000"),
            (PasteResult::Success, "success", 10_001, "gte_10001"),
        ] {
            let mut outcome = completed("local", Some("tiny"), None);
            outcome.paste_result = result;
            outcome.chars = length;
            let payload = outcome_payload("local", &outcome, None, None);
            assert_eq!(payload.paste_result, wire);
            assert_eq!(payload.output_length_bucket, bucket);
        }
    }

    #[test]
    fn fallback_reports_only_allowlisted_provider_and_reason_categories() {
        for (provider, reason, expected) in [
            ("anthropic", "provider_timeout", Some("timeout")),
            ("gemini", "missing_api_key", Some("auth")),
            ("opencode-go", "synthetic private detail", Some("other")),
            ("compatible", "", None),
        ] {
            let status = crate::ai::step::AiStatus {
                provider: provider.into(),
                fallback: true,
                skipped_reason: reason.into(),
                telemetry_service: Some(ProviderService::Custom),
                ..Default::default()
            };
            let outcome = completed("hybrid", None, Some(&status));
            let payload = outcome_payload("hybrid", &outcome, None, None);
            assert_eq!(payload.llm_provider.as_deref(), Some(provider));
            assert_eq!(payload.llm_service, Some(ProviderService::Custom));
            assert_eq!(payload.llm_fallback_reason, expected);
            assert!(!serde_json::to_string(&payload)
                .unwrap()
                .contains("synthetic private detail"));
        }
    }

    #[test]
    fn cloud_failures_never_emit_unvalidated_cloud_model_strings() {
        let outcome = Outcome::bare(
            Source::Microphone,
            "cloud",
            FailureContext {
                recording_mode: Some(RecordingMode::PushToTalk),
                stt_model: Some("secret-user-model"),
                compute: Some(Compute::Cpu),
            },
        );
        let payload = outcome_payload(
            "cloud",
            &outcome,
            Some(FailureStage::Queue),
            Some(FailureReason::CloudConfiguration),
        );
        assert!(payload.stt_model.is_none());
        assert!(payload.stt_provider.is_none());
        assert!(payload.stt_service.is_none());
        assert_eq!(payload.recording_mode, "push_to_talk");
    }

    #[test]
    fn app_started_snapshot_allowlists_presets_and_maps_config_keys() {
        // A Whisper ID is in every target's catalog, so this config-key check
        // does not depend on a bundle that only ships with the Sherpa runtime.
        let cfg = json!({
            "ui_language": "ru",
            "onboarding_completed": false,
            "model": "turbo",
            "language": "ru",
            "recording_mode": "push_to_talk",
            "auto_paste": false,
            "preserve_clipboard": true,
            "debug_save_recordings": true,
            "sound_feedback": false,
            "auto_start": true,
            "theme": "light",
            "text_formatting": {
                "enabled_presets": ["development", "unknown-user-preset", "ai_voice", "development"],
                "dictionary_sets": [{"id": "u1", "name": "My", "enabled": true, "words": ["Sotto"]}]
            },
            "ai_processing": {
                "pipeline_mode": "hybrid",
                "profiles": [{"id": "p1"}, {"id": "p2"}]
            }
        });
        let payload = app_started_payload_from_value(true, Some(&cfg));
        assert_eq!(payload.start_mode, "autostart");
        assert_eq!(payload.ui_language, "ru");
        assert!(!payload.onboarding_completed);
        assert_eq!(payload.configured_model, "turbo");
        assert_eq!(payload.speech_language, "ru");
        assert_eq!(payload.pipeline_mode, "hybrid");
        assert_eq!(payload.recording_mode, "push_to_talk");
        assert_eq!(payload.enabled_presets, vec!["development", "ai_voice"]);
        assert!(payload.has_custom_dictionary);
        assert_eq!(payload.llm_profiles_bucket, "2_5");
        assert!(!payload.auto_paste);
        assert!(payload.preserve_clipboard);
        assert!(payload.save_recordings);
        assert!(!payload.sound_feedback);
        assert!(payload.auto_start);
        assert_eq!(payload.theme, "light");
    }

    #[test]
    fn startup_reports_a_downloaded_model_only_for_local_recognition() {
        let root = tempfile::tempdir().unwrap();
        let _guard = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        std::fs::File::create(root.path().join("ggml-tiny.bin"))
            .unwrap()
            .set_len(10 * 1024 * 1024)
            .unwrap();
        for mode in ["local", "hybrid", "cloud"] {
            let config = json!({"model":"tiny", "ai_processing":{"pipeline_mode":mode}});
            let payload = app_started_payload_from_value(false, Some(&config));
            assert_eq!(payload.model_downloaded, mode != "cloud", "{mode}");
        }
    }

    #[test]
    fn startup_excludes_inactive_dictionaries_and_local_models_in_cloud_mode() {
        let cfg = json!({
            "ui_language": "en",
            "model": "tiny",
            "ai_processing": {"pipeline_mode": "cloud", "profiles": [{"id": "p1"}]},
            "text_formatting": {
                "enabled_presets": ["work_apps"],
                "dictionary_sets": [
                    {"id":"u1", "name":"Disabled", "enabled":false, "words":["Sotto"]},
                    {"id":"u2", "name":"Empty", "enabled":true, "words":[]}
                ]
            }
        });
        let payload = app_started_payload_from_value(false, Some(&cfg));
        assert_eq!(payload.ui_language, "en");
        assert_eq!(payload.pipeline_mode, "cloud");
        assert_eq!(payload.configured_model, "none");
        assert!(!payload.model_downloaded);
        assert!(!payload.has_custom_dictionary);
        assert_eq!(payload.enabled_presets, ["work_apps"]);
        assert_eq!(payload.llm_profiles_bucket, "1");
        let defaults = app_started_payload_from_value(false, None);
        assert_eq!(defaults.llm_profiles_bucket, "0");
        assert_eq!(defaults.pipeline_mode, "local");
    }

    /// The estimate must track the statistics writer's rate, not a literal
    /// copy of it that can drift.
    #[test]
    fn time_saved_uses_the_statistics_fallback_rate() {
        let chars = crate::stats::TIME_SAVED_CPM_FALLBACK as usize;
        assert_eq!(round_time_saved(chars), 60);
    }

    #[test]
    fn session_separates_repeated_refusals_empty_results_and_faults() {
        use FailureReason::*;
        let now = Instant::now();
        let mut session = UsageAccumulator::started(now);
        session.active_transcriptions = 1;
        let mic = Outcome::bare(Source::Microphone, "local", FailureContext::default());
        for reason in [
            EngineBusy,
            NoTranscriptionRoute,
            NoTranscriptionRoute,
            InputSelection,
        ] {
            session.record(now, "local", reason.terminal(), &mic);
        }
        assert_eq!(session.active_transcriptions, 1);
        for reason in [
            EmptySilent,
            EmptyWithSpeech,
            EmptyTranscript,
            EmptyAfterProcessing,
            CloudConfiguration,
            EngineError,
            UserCancelled,
        ] {
            session.record(now, "local", reason.terminal(), &mic);
        }
        assert_eq!(session.active_transcriptions, 0);
        let props = TelemetryEvent::UsageSessionFinished(usage_payload(&session, 30))
            .properties()
            .unwrap();
        assert_eq!(props["transcription_count"], 11);
        assert_eq!(props["failure_count"], 2);
        assert_eq!(props["cancel_count"], 1);
        assert_eq!(props["missing_model_count"], 2);
        for key in [
            "busy_count",
            "empty_silent_count",
            "empty_with_speech_count",
            "empty_unknown_count",
            "empty_after_processing_count",
            "cloud_setup_count",
        ] {
            assert_eq!(props[key], 1);
        }
    }

    #[test]
    fn file_busy_closes_its_own_attempt_and_omits_unused_counters() {
        let now = Instant::now();
        let mut session = UsageAccumulator::started(now);
        session.active_transcriptions = 2;
        let file = Outcome::bare(Source::File, "local", FailureContext::default());
        session.record(now, "local", FailureReason::EngineBusy.terminal(), &file);
        assert_eq!(session.active_transcriptions, 1);
        let props = serde_json::to_value(usage_payload(&session, 30)).unwrap();
        assert_eq!(props["busy_count"], 1);
        assert_eq!(props["failure_count"], 0);
        assert!(props.get("missing_model_count").is_none());
    }

    #[test]
    fn session_duration_excludes_idle_gap_and_is_rounded() {
        let now = Instant::now();
        let session = UsageAccumulator {
            started_at: now - Duration::from_secs(125),
            last_activity: now - Duration::from_secs(65),
            transcription_count: 1,
            success_count: 1,
            audio_seconds: 12.0,
            time_saved_seconds: 71.0,
            mode_counts: [1, 0, 0],
            ..UsageAccumulator::started(now)
        };
        let payload = usage_payload(&session, 30);
        assert_eq!(payload.duration_seconds, 60);
        assert_eq!(payload.audio_seconds, 12);
        assert_eq!(payload.dominant_pipeline_mode, "local");
        assert_eq!(payload.timeout_minutes, 30);
    }

    #[test]
    fn sessions_without_a_known_transcription_mode_do_not_claim_cloud_usage() {
        // LLM utility actions open sessions without incrementing mode counts.
        for transcription_count in [0, 1] {
            let session = UsageAccumulator {
                transcription_count,
                ..UsageAccumulator::started(Instant::now())
            };
            assert_eq!(usage_payload(&session, 30).dominant_pipeline_mode, "other");
        }
    }

    #[test]
    fn session_dominant_mode_requires_observed_usage() {
        for (mode_counts, expected) in [
            ([2, 1, 0], "local"),
            ([0, 2, 1], "hybrid"),
            ([0, 0, 1], "cloud"),
        ] {
            let session = UsageAccumulator {
                mode_counts,
                transcription_count: mode_counts.iter().sum(),
                ..UsageAccumulator::started(Instant::now())
            };
            assert_eq!(usage_payload(&session, 30).dominant_pipeline_mode, expected);
        }
    }

    /// A file job can legitimately run longer than the whole inactivity
    /// timeout; splitting it in two would invent a session.
    #[test]
    fn an_in_flight_transcription_holds_the_session_open() {
        let now = Instant::now();
        let mut usage = UsageState {
            current: Some(UsageAccumulator {
                last_activity: now - Duration::from_secs(3_600),
                active_transcriptions: 1,
                ..UsageAccumulator::started(now)
            }),
        };
        let timeout = Duration::from_secs(60);
        assert!(take_expired(&mut usage, now, timeout).is_none());

        usage.current.as_mut().unwrap().active_transcriptions = 0;
        assert!(take_expired(&mut usage, now, timeout).is_some());
        assert!(usage.current.is_none());
    }

    #[test]
    fn delivery_preserves_event_time_identity_and_deduplication_after_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(include_str!("migrations/v5.sql"))
            .unwrap();
        let installation = ensure_installation_id(&conn).unwrap();
        let event = QueuedEvent {
            event_id: "persisted-event".into(),
            event_name: "app.started",
            properties_json: r#"{"app_version":"1.2.3"}"#.into(),
            created_at: 1_700_000_000.125,
        };
        insert_outbox(&conn, &event).unwrap();
        let first = pending_outbox(&conn, 1, event.created_at + 60.0).unwrap();
        let first =
            serde_json::to_value(capture_request(&first[0], &installation, "test-token").unwrap())
                .unwrap();
        conn.execute(
            "UPDATE telemetry_outbox SET attempts = 3, next_attempt_at = ?1",
            [event.created_at + 3600.0],
        )
        .unwrap();
        drop(conn);
        let conn = Connection::open(&path).unwrap();
        assert_eq!(ensure_installation_id(&conn).unwrap(), installation);
        assert!(pending_outbox(&conn, 1, event.created_at + 300.0)
            .unwrap()
            .is_empty());
        let retried = pending_outbox(&conn, 1, event.created_at + 86400.0).unwrap();
        let retried = serde_json::to_value(
            capture_request(&retried[0], &installation, "test-token").unwrap(),
        )
        .unwrap();
        assert_eq!(first, retried);
        assert_eq!(retried["timestamp"], "2023-11-14T22:13:20.125Z");
        assert_eq!(retried["properties"]["distinct_id"], installation);
        assert_eq!(retried["properties"]["$insert_id"], "persisted-event");
        assert_eq!(retried["properties"]["app_version"], "1.2.3");
        assert_eq!(retried["properties"]["$process_person_profile"], false);
    }

    #[test]
    fn failure_details_distinguish_causes_without_raw_errors() {
        for (reason, expected) in [
            (FailureReason::EngineBusy, "engine_busy"),
            (FailureReason::RecorderStop, "recorder_stop"),
            (FailureReason::Decode, "decode"),
        ] {
            let payload = outcome_payload(
                "local",
                &Outcome::bare(Source::File, "local", FailureContext::default()),
                Some(FailureStage::Stt),
                Some(reason),
            );
            let properties = serde_json::to_value(payload).unwrap();
            assert_eq!(properties["reason"], "other");
            assert_eq!(properties["reason_detail"], expected);
        }
    }

    #[test]
    fn release_channels_keep_debug_and_prerelease_out_of_stable() {
        assert_eq!(release_channel("1.2.3", true), "dev");
        assert_eq!(release_channel("1.2.3-rc.1", true), "dev");
        assert_eq!(release_channel("1.2.3-rc.1", false), "beta");
        assert_eq!(release_channel("1.2.3+build-with-dash", false), "stable");
    }

    #[test]
    fn service_allowlist_does_not_leak_or_trust_lookalike_hosts() {
        assert_eq!(
            provider_service("https://api.groq.com/openai/v1"),
            ProviderService::Groq
        );
        assert_eq!(
            provider_service("https://API.OPENAI.COM/v1"),
            ProviderService::Openai
        );
        // Every base URL the shipped provider presets use resolves to a
        // named service; see `aiShared.ts`. A local server stays `custom`.
        for (endpoint, expected) in [
            (
                "https://generativelanguage.googleapis.com/v1beta",
                ProviderService::Gemini,
            ),
            ("https://openrouter.ai/api/v1", ProviderService::Openrouter),
            ("https://opencode.ai/zen/v1", ProviderService::Opencode),
            ("https://opencode.ai/zen/go/v1", ProviderService::Opencode),
            ("https://api.deepseek.com/v1", ProviderService::Deepseek),
            ("https://api.cerebras.ai/v1", ProviderService::Cerebras),
            ("https://api.moonshot.cn/v1", ProviderService::Moonshot),
            ("https://api.moonshot.ai/v1", ProviderService::Moonshot),
            ("https://api.minimax.io/v1", ProviderService::Minimax),
            ("https://api.together.xyz/v1", ProviderService::Together),
            (
                "https://api.fireworks.ai/inference/v1",
                ProviderService::Fireworks,
            ),
            ("https://api.mistral.ai/v1", ProviderService::Mistral),
            ("https://api.x.ai/v1", ProviderService::Xai),
            ("http://localhost:11434/v1", ProviderService::Custom),
        ] {
            assert_eq!(provider_service(endpoint), expected, "{endpoint}");
        }
        for endpoint in [
            "https://api.openai.com.evil.test/v1",
            "https://api.openai.com@evil.test/v1",
            "http://localhost:1234/v1",
            "file:///api.openai.com",
            "private-host/key-secret",
        ] {
            assert_eq!(provider_service(endpoint), ProviderService::Custom);
        }
    }

    #[test]
    fn service_labels_follow_actual_operations_and_stay_out_of_ipc() {
        let mut status = crate::ai::step::AiStatus {
            provider: "compatible".into(),
            telemetry_service: Some(ProviderService::Openrouter),
            ..Default::default()
        };
        let skipped = outcome_payload(
            "hybrid",
            &completed("hybrid", Some("tiny"), Some(&status)),
            None,
            None,
        );
        assert!(skipped.llm_service.is_none());
        status.attempted = true;
        let pending = outcome_payload(
            "hybrid",
            &completed("hybrid", None, Some(&status)),
            None,
            None,
        );
        assert_eq!(pending.llm_provider.as_deref(), Some("compatible"));
        assert_eq!(pending.llm_service, Some(ProviderService::Openrouter));
        assert!(pending.llm_model.is_none());

        status.fallback = true;
        let attempted = outcome_payload(
            "hybrid",
            &completed("hybrid", Some("tiny"), Some(&status)),
            None,
            None,
        );
        assert_eq!(attempted.llm_service, Some(ProviderService::Openrouter));
        assert!(attempted.llm_model.is_none());
        assert!(serde_json::to_value(&status)
            .unwrap()
            .get("telemetry_service")
            .is_none());
        use crate::cloud_stt::{CloudSttProvider, CloudSttRoute};
        let routes = [
            (
                CloudSttProvider::Compatible,
                ProviderService::Groq,
                "compatible",
            ),
            (
                CloudSttProvider::ElevenLabs,
                ProviderService::Elevenlabs,
                "elevenlabs",
            ),
            (
                CloudSttProvider::AzureSpeech,
                ProviderService::Azure,
                "azure_speech",
            ),
            (CloudSttProvider::Gemini, ProviderService::Gemini, "gemini"),
        ];
        for source in [Source::Microphone, Source::File] {
            for (provider, service, label) in routes {
                let mut outcome = completed("cloud", Some("whisper-1"), None);
                outcome.source = source;
                outcome.cloud_stt = Some(CloudSttRoute { provider, service });
                let payload = outcome_payload("cloud", &outcome, None, None);
                assert_eq!(payload.stt_service, Some(service));
                assert_eq!(payload.stt_provider.as_deref(), Some(label));
                assert!(outcome_payload("local", &outcome, None, None)
                    .stt_service
                    .is_none());
            }
        }
    }

    #[test]
    fn installation_identity_is_a_persistent_uuid_scoped_to_one_database() {
        let installation = || {
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch(include_str!("migrations/v5.sql"))
                .unwrap();
            let id = ensure_installation_id(&conn).unwrap();
            Uuid::parse_str(&id).unwrap();
            assert_eq!(ensure_installation_id(&conn).unwrap(), id);
            id
        };
        assert_ne!(installation(), installation());
    }

    #[test]
    fn outbox_insert_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("migrations/v5.sql"))
            .unwrap();
        let event = QueuedEvent {
            event_id: "same".to_string(),
            event_name: "app.started",
            properties_json: "{}".to_string(),
            created_at: now_seconds(),
        };
        insert_outbox(&conn, &event).unwrap();
        insert_outbox(&conn, &event).unwrap();
        assert_eq!(outbox_len(&conn), 1);
    }

    /// The cap is enforced on the flush tick rather than per insert, so it
    /// has to survive a burst that overshoots it.
    #[test]
    fn outbox_expiry_applies_even_below_the_size_limit() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("migrations/v5.sql"))
            .unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        for (id, age_days) in [("expired", 8.0), ("recent", 6.0)] {
            insert_outbox(
                &conn,
                &QueuedEvent {
                    event_id: id.into(),
                    event_name: "app.started",
                    properties_json: "{}".into(),
                    created_at: now - age_days * 86_400.0,
                },
            )
            .unwrap();
        }
        prune_outbox(&conn).unwrap();
        assert_eq!(outbox_len(&conn), 1);
        let id: String = conn
            .query_row("SELECT event_id FROM telemetry_outbox", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(id, "recent");
    }

    #[test]
    fn pruning_keeps_the_newest_rows_within_the_cap() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("migrations/v5.sql"))
            .unwrap();
        let now = now_seconds();
        for index in 0..(MAX_OUTBOX_ROWS + 25) {
            insert_outbox(
                &conn,
                &QueuedEvent {
                    event_id: format!("event-{index}"),
                    event_name: "app.started",
                    properties_json: "{}".to_string(),
                    created_at: now + index as f64,
                },
            )
            .unwrap();
        }
        // One row is older than the TTL and must go regardless of the cap.
        insert_outbox(
            &conn,
            &QueuedEvent {
                event_id: "ancient".to_string(),
                event_name: "app.started",
                properties_json: "{}".to_string(),
                created_at: now - OUTBOX_TTL_SECONDS - 1.0,
            },
        )
        .unwrap();

        prune_outbox(&conn).unwrap();

        assert_eq!(outbox_len(&conn), MAX_OUTBOX_ROWS);
        let survives: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM telemetry_outbox WHERE event_id IN ('ancient', 'event-0')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(survives, 0);
    }

    #[test]
    fn disabling_drops_active_session_but_preserves_outbox() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(include_str!("migrations/v5.sql"))
            .unwrap();
        let db = Arc::new(Mutex::new(conn));
        let telemetry = Telemetry::new(db.clone(), None);
        crate::mutex_recover::lock(&telemetry.usage).current =
            Some(UsageAccumulator::started(Instant::now()));
        insert_outbox(
            &crate::mutex_recover::lock(&db),
            &QueuedEvent {
                event_id: "pending".to_string(),
                event_name: "app.started",
                properties_json: "{}".to_string(),
                created_at: now_seconds(),
            },
        )
        .unwrap();

        telemetry.set_enabled(false);

        assert!(crate::mutex_recover::lock(&telemetry.usage)
            .current
            .is_none());
        assert_eq!(outbox_len(&crate::mutex_recover::lock(&db)), 1);
    }

    #[test]
    fn retry_delay_is_bounded() {
        for (attempt, base) in [(0, 5.0), (1, 10.0), (4, 80.0)] {
            let delay = retry_delay_seconds(attempt, "abc");
            assert!((base * 0.9..=base * 1.1).contains(&delay));
        }
        assert!(retry_delay_seconds(1, "0ab") < retry_delay_seconds(1, "f01"));
        assert!(retry_delay_seconds(20, "abc") <= 3_600.0);
    }

    fn outbox_len(conn: &Connection) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM telemetry_outbox", [], |row| {
            row.get(0)
        })
        .unwrap()
    }
}
