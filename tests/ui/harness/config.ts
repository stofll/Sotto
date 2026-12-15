import type { ConfigResult } from '../../../desktop/src/bridge/types';

export const config: ConfigResult = {
  theme: 'dark', ui_language: 'ru', language: 'ru', model: 'tiny', device: 'cpu',
  hotkey: 'Ctrl+Shift+Space', auto_paste: true, paste_trailing_space: false,
  paste_auto_submit: false, auto_start: false, sound_feedback: true, sound_volume: 0.35,
  duck_output_while_recording: false, duck_output_level: 0.2, trim_silence: true,
  history_retention_days: 30, history_max_entries: 1000, model_unload_after_minutes: 5,
  log_level: 'info', telemetry_enabled: false, debug_save_recordings: false,
  debug_overlay_diag: false, replacements_paused: false, recording_mode: 'toggle',
  microphone: null, typing_speed_cpm: 200, replacements: {}, replacement_rules: [],
  text_formatting: {
    enabled: true, remove_hallucinations: true, remove_fillers: true,
    remove_parasites: true, remove_duplicates: true, collapse_phrase_loops: true,
    normalize_ellipsis: false, correct_spelling: true,
    normalize_russian_numbers: false, normalize_dimensions: false, normalize_formulas: false,
    voice_punctuation: false,
    punctuation_mode: 'automatic',
    split_sentences: true,
    split_paragraphs: true,
    capitalize_sentences: true, final_punctuation: true, custom_parasite_words: [],
    disabled_parasite_words: [],
    custom_words: [], enabled_presets: [], dictionary_sets: [], dictionary_spellings: [],
  },
  ai_processing: {
    pipeline_mode: 'local', provider: 'openai', model: 'test-model',
    prompt_preset: 'default', spend_limit_usd: 5, system_prompt: '',
    profiles: [], key_slots: [],
  },
};
