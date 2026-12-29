export interface PasteFailure {
  session_id: number;
  message: string;
  emergency_copy?: boolean;
  history_id?: number | null;
}

export interface UnsavedDictation {
  session_id: number;
  text: string;
}

/** What happens to an LLM answer that misses the timeout (`llm_late_answer`). */
export type LateAnswerMode = "notify" | "silent" | "off";
/** How much a reasoning model may think; see `ReasoningMode` in ai/model_params.rs. */
export type ReasoningMode = "minimal" | "model";
/** The cap on one LLM answer; see `OutputLimit` in ai/model_params.rs. */
export type OutputLimit = "auto" | "unlimited" | number;

export interface ReleaseNotes {
  version: string;
  notes: string;
  url: string;
}

export interface AppVersionResult {
  version: string;
}

/** Response from `check_update`. `available: false` means the version is current, not an error. */
export interface UpdateInfo {
  available: boolean;
  current_version: string;
  version?: string | null;
  /** RFC 3339 from the release manifest. */
  date?: string | null;
  /** The "what's new" text from the release notes. */
  notes?: string | null;
}

/** The `update-download-progress` event. `total` is absent without Content-Length. */
export interface UpdateDownloadProgress {
  downloaded: number;
  total?: number | null;
}

export interface DictionarySet {
  id: string;
  name: string;
  description: string;
  enabled: boolean;
  words: string[];
}

export interface DictionaryAnalysis {
  effective_count: number;
  conflicts: { key: string; variants: string[]; selected: string | null }[];
  unsupported_words: string[];
}

export interface TextFormattingConfig {
  dictionary_sets?: DictionarySet[];
  dictionary_spellings?: string[];
  enabled: boolean;
  remove_hallucinations: boolean;
  remove_fillers: boolean;
  remove_parasites: boolean;
  remove_duplicates: boolean;
  collapse_phrase_loops: boolean;
  normalize_ellipsis: boolean;
  normalize_russian_numbers: boolean;
  normalize_dimensions: boolean;
  normalize_formulas: boolean;
  punctuation_mode: "automatic" | "no_sentence_breaks" | "none";
  voice_punctuation?: boolean;
  correct_spelling: boolean;
  split_sentences: boolean;
  split_paragraphs: boolean;
  capitalize_sentences: boolean;
  final_punctuation: boolean;
  custom_parasite_words: string[];
  /// Built-in parasite words the user switched off, stored as the words
  /// themselves. Holds what is OFF, not what is on, so a word added to the
  /// built-in list later starts working instead of being frozen out.
  disabled_parasite_words: string[];
  /// Ids of the built-in sets that are switched on. Absent means nobody has
  /// chosen, and each set then applies by its own default; an empty array is a
  /// choice — no built-in set at all.
  parasite_sets?: string[] | null;
  /// Names, brands and terms the engine cannot know. On Whisper it goes into
  /// initial_prompt; on any engine it corrects the result.
  custom_words: string[];
  /// Identifiers of the enabled ready-made sets. A list of ids, not a copy of
  /// the words: a set is removed in one motion and does not touch your own words.
  enabled_presets: string[];
}

/** A moment of the dictation cycle marked by a sound. */
export type SoundCue = "start" | "stop" | "done" | "error";
export type SoundTheme = "wood" | "chord" | "sonar" | "classic";

export interface SoundCueSetting {
  /** `theme` plays the theme's sound, `custom` the imported file, `mute` nothing. */
  source: "theme" | "custom" | "mute";
  /** The theme a `theme` source plays; `null` follows `sound_theme`. */
  theme: SoundTheme | null;
  /** Scales `sound_volume`, a linear amplitude 0..1. Default 1. */
  volume: number;
  /** Name of the imported file, shown to tell it apart. */
  file_name: string;
}

export interface ConfigResult {
  /** Initialized by Rust before any startup settings writes. */
  onboarding_completed?: boolean;
  onboarding_step?: number;
  /** Whether the unfinished introduction was opened through “Repeat introduction”. */
  onboarding_replay?: boolean;
  /** The pending choice must not replace a working model before download/load succeeds. */
  onboarding_model?: string;
  overlay?: Partial<import("../overlay/overlayPreferences").OverlayPreferences>;
  ui_accent?: import("../accent").AccentValue;
  theme: "dark" | "light";
  /** UI language. Empty or missing — take the system language. Not to be confused with `language`: that one is about speech. */
  ui_language?: import("../i18n").Locale;
  language: string;
  model: string;
  /** "cuda" — a legacy value from old configs, read as "gpu". */
  device: "cpu" | "gpu" | "cuda";
  hotkey: string;
  auto_paste: boolean;
  /** Append a space at the end of the insertion. */
  paste_trailing_space: boolean;
  /** Press Enter after inserting. */
  paste_auto_submit: boolean;
  /** Put the user's clipboard back after a paste; never copy in copy-only
   *  mode. Disabled by default. */
  preserve_clipboard?: boolean;
  auto_start: boolean;
  /** Sound cues for the dictation cycle. Enabled by default. */
  sound_feedback: boolean;
  /** Overall cue volume, a linear amplitude 0..1. Default 0.35. */
  sound_volume: number;
  /** Synthesised sound family for every cue. Default `wood`. */
  sound_theme?: SoundTheme;
  /** Per-cue overrides; a missing cue or field keeps its default. */
  sound_cues?: Partial<Record<SoundCue, Partial<SoundCueSetting>>>;
  /** Lower the overall volume while recording. Disabled by default. */
  duck_output_while_recording: boolean;
  /** How far to lower it, 0..1. Default 0.2. */
  duck_output_level: number;
  /** Trim silence at the start and end of a recording. Enabled by default. */
  trim_silence: boolean;
  /** How many days to keep history. 0 — no age limit. Default 30. */
  history_retention_days: number;
  /** Cap on the number of history entries. 0 — no limit. Default 1000. */
  history_max_entries: number;
  /** After how many idle minutes the model is unloaded from RAM.
   *  0 — never unload. No field — five minutes: unloading is on by default,
   *  and old configs get it along with the update. */
  model_unload_after_minutes?: number;
  /** After how many minutes a recording stops by itself and is transcribed.
   *  0 — no limit. No field — 15 minutes. */
  recording_limit_minutes?: number;
  /** Log verbosity. Default "info". */
  log_level: "error" | "warn" | "info" | "debug" | "trace";
  /** Allow collecting and sending product telemetry. Absent means off and not yet answered. */
  telemetry_enabled?: boolean;
  /** Include published beta updates. Absent means false, even in a beta build. */
  receive_beta_updates?: boolean;
  /** Last update reminder shown, in Unix milliseconds. Absent means never shown. */
  update_reminder_shown_at?: number;
  /** Product session inactivity timeout, in minutes. Default 30.
   *  It has no control in the UI: the value is managed by Rust, and the field is
   *  described here so that `save_config` does not drop it when saving. */
  telemetry_session_timeout_minutes?: number;
  /** Keep the audio of every dictation in the recordings folder, playable
   *  from History. Disabled by default; the key predates the move from Help. */
  debug_save_recordings: boolean;
  /** How many recordings to keep. 0 — no limit. No field — 50. */
  debug_max_recordings?: number;
  /** Issue #24: verbose log of styles and windows around showing/hiding the overlay. */
  debug_overlay_diag: boolean;
  replacements_paused: boolean;
  recording_mode: "push_to_talk" | "toggle";
  microphone: string | number | null;
  typing_speed_cpm: number;
  replacements: Record<string, string>;
  replacement_rules: ReplacementRule[];
  text_formatting: TextFormattingConfig;
  ai_processing: {
    pipeline_mode: "local" | "hybrid" | "cloud";
    /** Profile for dictation: voice → whisper → LLM. */
    active_profile_id?: string;
    /**
     * Profile for text pasted by hand on the LLM processing page.
     * Empty or absent means "same as for voice"; old configs land here
     * automatically, which is why there is no migration.
     */
    text_profile_id?: string;
    provider: string;
    model: string;
    api_key_ref?: string;
    profile_id?: string;
    profile_name?: string;
    provider_models?: Record<string, string>;
    prompt_preset: string;
    spend_limit_usd: number;
    llm_min_duration_seconds?: number;
    llm_timeout_seconds?: number;
    llm_reasoning?: ReasoningMode;
    llm_output_limit?: OutputLimit;
    /** What to do with an answer that misses the timeout; see `LateAnswerMode` in ai/step.rs. */
    llm_late_answer?: LateAnswerMode;
    cloud_stt_timeout_seconds?: number;
    system_prompt: string;
    base_url?: string;
    stt_model?: string;
    profiles?: Array<{
      id: string;
      name: string;
      provider: string;
      model: string;
      api_key_ref?: string;
      prompt_preset?: string;
      system_prompt?: string;
      base_url?: string;
      llm_min_duration_seconds?: number;
      llm_timeout_seconds?: number;
      llm_reasoning?: ReasoningMode;
      llm_output_limit?: OutputLimit;
    }>;
    /**
     * Key slots not bound to any profile — what the «Добавить ключ» button
     * creates.
     *
     * They are stored here because the key itself lives in the OS store, and
     * that store cannot be enumerated: `has_api_key` can only answer about a
     * known ref. Without this list nobody would query an arbitrary ref after a
     * restart, and the key would vanish from the UI while remaining in
     * Credential Manager.
     */
    key_slots?: Array<{
      ref: string;
      label: string;
      provider: string;
    }>;
  };
}

/** The backend merges nested settings objects; callers can send a single field. */
export type ConfigPatch = Partial<Omit<ConfigResult, "ai_processing">> & {
  ai_processing?: Partial<ConfigResult["ai_processing"]>;
};

/** Evaluated when the preceding settings write has completed. */
export type ConfigChange = ConfigPatch | ((current: ConfigResult) => ConfigPatch);

export type ReplacementMatchMode = "word" | "phrase" | "contains" | "regex";
export type ReplacementKind = "rule" | "template";

export interface ReplacementRule {
  id: string;
  find: string;
  replace: string;
  enabled: boolean;
  match: ReplacementMatchMode;
  case_sensitive: boolean;
  preserve_case: boolean;
  split_variants?: boolean;
  usage_count: number;
  kind?: ReplacementKind;
}

export interface ReplacementRuleValidationError {
  /** Zero-based index in the submitted rule list. */
  index: number;
  message: string;
}

export interface ReplacementRuleMatch {
  id?: string;
  find?: string;
  replace?: string;
  count: number;
}

export interface LinuxInput {
  wayland: boolean;
  shortcut: string | null;
  shortcut_failed: boolean;
  paste_granted: boolean;
}

export interface RuntimeStatusResult {
  linux_input?: LinuxInput;
  model_loaded: boolean;
  /** The model is not in memory, but it is selected and downloaded: it will
   *  come back on its own at the next dictation. This is not the same as
   *  "nothing to transcribe with". */
  model_loads_on_demand?: boolean;
  /** Running as a portable copy (a `portable.flag` next to the executable).
   *  Autostart is deliberately not managed in this mode — the installed copy's
   *  entry belongs to the installed copy. */
  portable?: boolean;
  /** Build-target OS (`std::env::consts::OS` on the Rust side). Calls to a
   *  command registered under `#[cfg(...)]` must be guarded by it. */
  os?: string;
  model?: string | null;
  /** Model actually loaded by the engine thread; differs from `model` when a switch failed. */
  loaded_model?: string | null;
  /** Effective STT model for the next recording; in cloud mode this is the remote request model. */
  active_model?: string | null;
  /** Effective STT engine for the next recording (`cloud-stt` for cloud mode). */
  active_engine?: string | null;
  /** Effective compute location for the next recording (`cloud`, `cpu`, or `gpu`). */
  active_device?: string | null;
  device: string | null;
  engine?: string | null;
  cpu_only?: boolean;
  recording: boolean;
  state: string;
}

export interface StatsResult {
  total_transcriptions: number;
  total_characters: number;
  total_time_saved_seconds: number;
  total_audio_seconds: number;
  /** Absent on older backends; their estimates retain the full audio duration. */
  total_excluded_silence_seconds?: number;
  total_speech_timed_transcriptions?: number;
  total_processing_seconds: number;
  total_whisper_seconds: number;
  total_format_seconds: number;
  total_llm_seconds: number;
  total_llm_attempts: number;
  total_llm_used: number;
  total_llm_fallbacks: number;
  total_llm_input_tokens: number;
  total_llm_output_tokens: number;
  total_llm_tokens: number;
  total_replacement_applications?: number;
  /** Breakdown of LLM fallbacks by reason, most frequent first. */
  llm_fallback_reasons?: Array<{
    error_type: string;
    /** 0 — the provider did not answer at all (timeout, dropped connection). */
    http_status: number;
    count: number;
    last_error: string;
    /** YYYY-MM-DD of the most recent occurrence. */
    last_seen: string;
  }>;
  daily_history: Array<{
    date: string;
    count: number;
    chars: number;
    time_saved_seconds?: number;
    audio_seconds?: number;
    excluded_silence_seconds?: number;
    speech_timed_count?: number;
    processing_seconds?: number;
    whisper_seconds?: number;
    format_seconds?: number;
    llm_seconds?: number;
    llm_attempts?: number;
    llm_used?: number;
    llm_fallbacks?: number;
    llm_input_tokens?: number;
    llm_output_tokens?: number;
    llm_tokens?: number;
    replacement_applications?: number;
  }>;
}

export interface MicrophoneResult {
  id?: string | number;
  index?: number;
  name?: string;
  label?: string;
}

export interface ModelInfo {
  id: string;
  label: string;
  size: string;
  ram: string;
  /** Approximate working RAM in bytes; unknown for user-supplied files. */
  ram_bytes?: number | null;
  recommended?: boolean;
  downloaded: boolean;
  selected: boolean;
  loaded?: boolean;
  /** The file was found in the models folder rather than downloaded from the catalog: there is nothing to download and nothing to delete. */
  local?: boolean;
  /** Inference engine (`whisper.cpp`, `sherpa-onnx` or `tinyasr`). */
  engine?: string;
  /** Actual compute backend reported by the engine registry. */
  compute_backend?: string;
  cpu_only?: boolean;
  /** Model family ("Whisper", "GigaAM", …); absent for your own files. */
  family?: string | null;
  /** The model's closed list of languages; absent for multilingual ones. */
  languages?: string[] | null;
  /** Whether the model shows text as the dictation goes. */
  streaming?: boolean;
  /** Weight quantisation: `q8_0`, `int8`, `f16`. Empty for a foreign file. */
  quantization?: string | null;
  /** Only installed bundles with a supported local graph expose cache actions. */
  load_cache?: {
    state: "absent" | "preparing" | "ready" | "invalid";
    bytes: number;
    insufficient: boolean;
    preparation_id?: number;
  };
}

export interface ApiKeyInfo {
  available: boolean;
  label: string;
  masked: string;
}

export type ApiKeyStatus = Record<string, ApiKeyInfo>;

/** One dictionary correction in the preview: `from` became `to`, `count` times. */
export interface DictionaryMatch {
  exact: boolean;
  from: string;
  to: string;
  count: number;
}

export interface PreviewFormatResult {
  original: string;
  formatted: string;
  dictionary_matches?: DictionaryMatch[];
}

/** How the corrector treats one dictionary term. */
export interface TermMatching {
  term: string;
  /** Reviewed recognition spellings that always become the term. */
  variants: string[];
  /** Whether similar-sounding spellings are corrected too. */
  fuzzy: boolean;
}

export interface HistoryEntry {
  id: number;
  /** The dictation's saved recording is on disk and can be played. */
  has_recording?: boolean;
  timestamp: number;
  text: string;
  raw_text?: string;
  formatted_text?: string;
  ai_processing?: {
    mode?: string;
    provider?: string;
    model?: string;
    profile_id?: string;
    profile_name?: string;
    api_key_ref?: string;
    enabled?: boolean;
    attempted?: boolean;
    used?: boolean;
    /** The answer arrived after the paste and was stored afterwards. */
    late?: boolean;
    /** A long text tidied in parts: how many, and how many the model returned. */
    parts?: { total: number; used: number };
    fallback?: boolean;
    skipped_reason?: string;
    error_type?: string;
    provider_error?: string;
    http_status?: number;
    response_snippet?: string;
    audio_duration_seconds?: number;
    min_duration_seconds?: number;
    timeout_seconds?: number;
    attempt_timeout_seconds?: number;
    attempts?: number;
    elapsed_seconds?: number;
    provider_attempts?: Array<{
      attempt?: number;
      elapsed_seconds?: number;
      error_type?: string;
      provider_error?: string;
      http_status?: number;
    }>;
    output_length?: number;
    /** The answer a check turned down, kept for the history to offer. */
    rejected_text?: string;
    /** The check that turned `rejected_text` down. */
    rejected_reason?: string;
    /** Set once the user took that answer: the check that objected. */
    accepted_reason?: string;
    usage?: {
      input_tokens?: number;
      output_tokens?: number;
      total_tokens?: number;
    };
  };
  processing_stats?: {
    audio_seconds?: number;
    total_seconds?: number;
    whisper_seconds?: number;
    format_seconds?: number;
    llm_seconds?: number;
    replacement_stats?: {
      total?: number;
      pre_llm?: { total?: number; rules?: ReplacementRuleMatch[] };
      post_llm?: { total?: number; rules?: ReplacementRuleMatch[] };
    };
  };
  system_prompt?: string;
  /** Exact primary STT model captured by the engine thread; null for legacy rows. */
  transcription_model?: string | null;
  length: number;
}

export interface HistoryListResult {
  entries: HistoryEntry[];
  max_age_seconds: number;
  max_entries: number;
  total_count: number;
  filtered_count: number;
  page: number;
  page_size: number;
  known_ids: number[];
}

export interface HistoryQuery {
  page?: number;
  page_size?: number;
  query?: string;
  status?: "all" | "processed" | "fallback" | "skipped";
  /** Epoch cutoff computed by the UI, independent of the backend timezone. */
  since?: number;
  focus_id?: number;
  /** Explicit bulk-copy only; normal browsing does not fetch selected rows. */
  ids?: number[];
  /** Selection / playback ids to check against retention even off this page. */
  known_ids?: number[];
}

export interface HistoryRetryAiResult {
  updated: boolean;
  entry?: HistoryEntry;
  reason?: string;
}

/**
 * A dry run of LLM processing over a history entry: the text is produced but
 * not stored, so the panel can show it next to the current one.
 *
 * `ai_json` / `stats_json` are the two DB columns the write needs. They are
 * opaque here on purpose — they are handed back to `applyHistoryAiProcessing`
 * unchanged so the stored status describes the run that was accepted.
 */
export interface HistoryAiPreview {
  ok: boolean;
  text: string;
  reason?: string;
  detail?: string;
  /** The answer a check turned down; `text` is then the source. */
  rejected_text?: string | null;
  provider: string;
  model: string;
  profile_name: string;
  elapsed_seconds: number;
  ai_json: string;
  stats_json: string;
}

export interface PreviewReplacementsResult {
  original: string;
  result: string;
  applied_count?: number;
  matched_rules?: ReplacementRuleMatch[];
}
