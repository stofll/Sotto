import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import type { ConfigResult, HistoryEntry, HistoryQuery, ModelInfo, StatsResult } from '../../../desktop/src/bridge/types';

const config: ConfigResult = {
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
const models: ModelInfo[] = [
  { id: 'tiny', label: 'Whisper Tiny', size: '75 MB', ram: '400 MB', downloaded: true, selected: true, loaded: true, engine: 'whisper.cpp', family: 'Whisper' },
  { id: 'base', label: 'Whisper Base', size: '142 MB', ram: '500 MB', downloaded: false, selected: false, engine: 'whisper.cpp', family: 'Whisper' },
  { id: 'gigaam', label: 'GigaAM Test', size: '240 MB', ram: '1 GB', downloaded: true, selected: false, engine: 'sherpa-onnx', family: 'GigaAM', languages: ['ru'], cpu_only: true },
];
const stats: StatsResult = {
  total_transcriptions: 0, total_characters: 0, total_time_saved_seconds: 0,
  total_audio_seconds: 0, total_processing_seconds: 0, total_whisper_seconds: 0,
  total_format_seconds: 0, total_llm_seconds: 0, total_llm_attempts: 0,
  total_llm_used: 0, total_llm_fallbacks: 0, total_llm_input_tokens: 0,
  total_llm_output_tokens: 0, total_llm_tokens: 0, daily_history: [],
};

// A saved recording as the backend sends it: 16 kHz mono PCM16 WAV bytes.
function silentWav(seconds: number): ArrayBuffer {
  const samples = 16000 * seconds;
  const view = new DataView(new ArrayBuffer(44 + samples * 2));
  const ascii = (offset: number, text: string) => [...text].forEach((c, i) => view.setUint8(offset + i, c.charCodeAt(0)));
  ascii(0, 'RIFF'); view.setUint32(4, 36 + samples * 2, true); ascii(8, 'WAVEfmt ');
  view.setUint32(16, 16, true); view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, 16000, true); view.setUint32(28, 32000, true); view.setUint16(32, 2, true);
  view.setUint16(34, 16, true); ascii(36, 'data'); view.setUint32(40, samples * 2, true);
  return view.buffer;
}

// Only the test runner injects this bundle; application entry points never import it.
export function install(seed: any = {}) {
  // Playwright accumulates init scripts, so a test that opens a second window
  // runs both of them in the new document. A second pass would re-wrap invoke
  // and double every subscription count, and its seed would lose to the first
  // one anyway, so the first harness keeps the page. conftest refuses the
  // second open_app outright; this is the guard behind that contract.
  if ((window as any).__sottoTest) return;
  const saved = sessionStorage.getItem('sotto-test-state');
  const state = saved ? JSON.parse(saved) : {
    config: { ...config, ...seed.config, text_formatting: { ...config.text_formatting, ...seed.config?.text_formatting }, ai_processing: seed.config?.ai_processing === null ? undefined : { ...config.ai_processing, ...seed.config?.ai_processing } },
    whats_new: seed.whats_new ?? null,
    unsavedDictations: seed.unsavedDictations ?? [],
    models: seed.models ?? models, stats: { ...stats, ...seed.stats }, history: seed.history ?? [],
    keys: seed.keys ?? {}, assessments: seed.assessments ?? [], runtime: { model_loaded: true, loaded_model: 'tiny', model: 'tiny', device: 'cpu', engine: 'whisper.cpp', recording: false, state: 'idle', os: 'windows', ...seed.runtime },
  };
  let micTest = { active: false, monitor: false };
  const calls: Array<{ command: string; args: any }> = [];
  const unknown: string[] = JSON.parse(sessionStorage.getItem('sotto-test-unknown') ?? '[]');
  const queues: Record<string, any[]> = structuredClone(seed.responses ?? {});
  const pending = new Map<string, { resolve: (value: any) => void; reject: (error: Error) => void }>();
  const subscriptions: Record<string, number> = {};
  const persist = () => sessionStorage.setItem('sotto-test-state', JSON.stringify(state));
  mockWindows(location.pathname.includes('overlay') ? 'overlay' : 'main');
  mockIPC(async (command, args: any = {}) => {
    calls.push({ command, args });
    const answer = queues[command]?.shift();
    if (answer) {
      if (answer.error) throw new Error(answer.error);
      if (answer.hold) return new Promise((resolve, reject) => pending.set(command, { resolve, reject }));
      return structuredClone(answer.result);
    }
    switch (command) {
      case 'get_whats_new': return args.manual || !state.whats_new_seen ? state.whats_new ?? null : null;
      case 'dismiss_whats_new': state.whats_new_seen = true; persist(); return null;
      case 'list_unsaved_dictations': return structuredClone(state.unsavedDictations);
      case 'dismiss_unsaved_dictation':
        state.unsavedDictations = state.unsavedDictations.filter((entry: { session_id: number }) => entry.session_id !== args.sessionId);
        persist(); await emit('dictation-recovery'); return null;
      case 'app_version': return { version: '0.0.5-test' };
      case 'check_accessibility': return true;
      case 'get_config': return structuredClone(state.config);
      case 'save_config':
        state.config = {
          ...state.config, ...args.patch,
          overlay: { ...state.config.overlay, ...args.patch.overlay },
          text_formatting: { ...state.config.text_formatting, ...args.patch.text_formatting },
          sound_cues: Object.fromEntries(
            [...new Set([...Object.keys(state.config.sound_cues ?? {}), ...Object.keys(args.patch.sound_cues ?? {})])]
              .map((cue) => [cue, { ...state.config.sound_cues?.[cue], ...args.patch.sound_cues?.[cue] }]),
          ),
          // Like Rust's merge patch, a write that omits the section keeps it absent.
          ai_processing: state.config.ai_processing || args.patch.ai_processing
            ? { ...state.config.ai_processing, ...args.patch.ai_processing }
            : undefined,
        };
        state.models.forEach((m: ModelInfo) => { m.selected = m.id === state.config.model; });
        persist(); return structuredClone(state.config);
      case 'list_models': return structuredClone(state.models);
      case 'list_microphones': return [{ id: 'test-mic', name: 'Synthetic microphone' }];
      case 'set_wayland_paste':
        state.runtime.linux_input.paste_granted = args.enabled;
        await emit('linux-input-changed');
        return null;
      case 'get_runtime_status': return structuredClone(state.runtime);
      case 'get_stats': return structuredClone(state.stats);
      case 'list_history': {
        // Seeds describe the already-retained database. Filtering/paging here
        // exercises the IPC contract; Rust tests own actual retention and SQL.
        const query: HistoryQuery = args.query ?? {};
        const retained: HistoryEntry[] = [...state.history].sort((a, b) => b.timestamp - a.timestamp || b.id - a.id);
        const needle = (query.query ?? '').trim().toLowerCase();
        const rows = retained.filter((entry) => {
          if (query.ids && !query.ids.includes(entry.id)) return false;
          if (query.since !== undefined && entry.timestamp < query.since) return false;
          const ai = entry.ai_processing;
          const status = ai?.attempted && ai.used ? 'processed' : ai?.attempted && ai.fallback ? 'fallback' : 'skipped';
          if (query.status && query.status !== 'all' && query.status !== status) return false;
          return !needle || [entry.text, entry.formatted_text, entry.raw_text, entry.system_prompt, entry.transcription_model]
            .filter(Boolean).join('\n').toLowerCase().includes(needle);
        });
        const size = Math.min(100, Math.max(1, query.page_size ?? 50));
        let page = Math.min(query.page ?? 0, Math.max(0, Math.ceil(rows.length / size) - 1));
        const focused = rows.findIndex((entry) => entry.id === query.focus_id);
        if (focused >= 0) page = Math.floor(focused / size);
        return {
          entries: structuredClone(rows.slice(page * size, (page + 1) * size)),
          max_age_seconds: (state.config.history_retention_days ?? 30) * 86400,
          max_entries: state.config.history_max_entries ?? 1000,
          total_count: retained.length, filtered_count: rows.length, page, page_size: size,
          known_ids: retained.filter((entry) => query.known_ids?.includes(entry.id)).map((entry) => entry.id),
        };
      }
      case 'delete_history_entry': state.history = state.history.filter((e: any) => e.id !== args.id); persist(); return { deleted: true };
      case 'clear_history': { const count = state.history.length; state.history = []; persist(); return { deleted: count }; }
      case 'history_recording': return silentWav(2);
      case 'copy_history_entry': case 'open_history_entry': return null;
      case 'recordings_size': return 3 * 1024 * 1024;
      case 'has_api_key': return state.keys[args.key_id] ?? { available: false, label: '', masked: '' };
      case 'save_api_key': state.keys[args.key_id] = { available: true, label: args.label, masked: 'test-***' }; persist(); return { saved: true, ...state.keys[args.key_id] };
      case 'delete_api_key': delete state.keys[args.key_id]; persist(); return { deleted: true };
      // Scores come from the seed: the harness does not reproduce the Rust
      // scoring, and a reset drops the model's row back to «no assessment».
      case 'model_assessments': return structuredClone(state.assessments);
      case 'reset_model_assessment':
        state.assessments = state.assessments.filter((a: { id: string }) => a.id !== args.id);
        persist(); return null;
      case 'dictionary_presets': return [['Test terms', ['Sotto', 'Playwright']]];
      // Synthetic sets, not a copy of the Rust constants: what the interface
      // must get right is showing whatever the backend sends, switching a set
      // on and an entry off. A second copy of the real lists would only drift.
      case 'parasite_sets': return [
        { id: 'ru', language: 'ru', words: ['ну', 'типа', 'короче'], default_on: true },
        { id: 'en', language: 'en', words: ['basically', 'like'], default_on: false },
      ];
      case 'check_dictionary_text': return args.words.includes('Sotto') && args.text.trim().toLowerCase() === 'сотто' ? [{ exact: true, from: 'сотто', to: 'Sotto', count: 1 }] : [];
      case 'term_matching': return args.words.map((term: string) => ({ term, variants: term === 'Sotto' ? ['сотто'] : [], fuzzy: !args.builtin }));
      case 'analyze_dictionary': return { effective_count: 0, conflicts: [], unsupported_words: [] };
      case 'validate_replacement_rules': return [];
      case 'export_dictionary_set': return true;
      // Processing outputs are fixtures, not a second implementation of the Rust engines.
      // A dictionary correction is reported for one synthetic spelling only, so
      // a test can show the preview naming it.
      case 'preview_format': return { original: args.text, formatted: args.text, dictionary_matches: args.text.includes('гидхап') ? [{ exact: true, from: 'гидхап', to: 'GitHub', count: 1 }] : [] };
      case 'preview_replacements': return { original: args.text, result: args.text, applied_count: 0, matched_rules: [] };
      case 'fetch_provider_models': return ['synthetic-model'];
      case 'check_update': return { available: false, current_version: '0.0.5-test' };
      case 'logs_size': return 1024;
      case 'clear_logs': return 0;
      case 'get_diagnostics': return 'Synthetic diagnostics';
      case 'get_public_diagnostics': return 'Sotto: 0.0.5-test\nOS: synthetic\nModel: tiny';
      case 'get_public_logs': return 'Public diagnostic log\n2026-09-14T12:00:00Z INFO app: [message omitted]';
      case 'save_public_logs': return true;
      case 'current_state': return seed.overlay_state ?? null;
      case 'cancel_recording': await emit('whisper-cancelled', args.sessionId); return true;
      case 'pick_audio_file': case 'import_sound_cue': return null;
      case 'set_model': return null;
      case 'model_cache_action': {
        const model = state.models.find((m: ModelInfo) => m.id === args.model);
        if (!model?.load_cache) throw new Error('CACHE_UNSUPPORTED');
        model.load_cache.state = args.action === 'prepare' ? 'ready' : 'absent';
        persist();
        return null;
      }
      case 'delete_model': state.models.forEach((m: ModelInfo) => { if (m.id === args.model) m.downloaded = false; }); persist(); return null;
      case 'plugin:window|is_maximized': return false;
      case 'plugin:window|is_visible': return seed.window_visible ?? true;
      case 'plugin:window|is_minimized': return seed.window_minimized ?? false;
      case 'plugin:window|is_focused': return seed.window_focused ?? true;
      case 'plugin:window|minimize': case 'plugin:window|toggle_maximize': case 'plugin:window|close':
      case 'plugin:window|start_dragging': case 'overlay_ready': case 'hide': case 'paste_target_name': case 'overlay_notch':
      case 'set_overlay_presentation': case 'open_url':
      case 'preview_sound_cue': case 'preview_output_duck': case 'open_diagnostics_folder':
      case 'open_recordings_folder':
      case 'validate_hotkey': return null;
      case 'start_microphone_test': return { active: true, monitor: args.monitor ?? micTest.monitor };
      case 'stop_microphone_test': return { active: false, monitor: false };
      case 'set_microphone_test_monitor': return { active: micTest.active, monitor: micTest.active && args.enabled === true };
      case 'set_hotkey_capture': case 'cancel_audio_file':
      case 'track_ui_event': return null;
      default:
        unknown.push(command);
        sessionStorage.setItem('sotto-test-unknown', JSON.stringify(unknown));
        throw new Error(`Unhandled test IPC: ${command}`);
    }
  }, { shouldMockEvents: true });
  // Observe subscription readiness rather than sleeping before sending events.
  const internals = (window as any).__TAURI_INTERNALS__;
  const invoke = internals.invoke;
  internals.invoke = async (command: string, args: any) => {
    const result = await invoke(command, args);
    // Queued recovery responses replace the stream just like default responses.
    if (command === 'start_microphone_test' || command === 'set_microphone_test_monitor' || command === 'stop_microphone_test') {
      const active = result?.active === true;
      micTest = { active, monitor: active && result.monitor === true };
    }
    if (command === 'apply_history_ai_processing' && result?.updated && result.entry) {
      state.history = state.history.map((entry: HistoryEntry) => entry.id === result.entry.id ? structuredClone(result.entry) : entry);
      persist();
    }
    if (command === 'plugin:event|listen') subscriptions[args.event] = (subscriptions[args.event] ?? 0) + 1;
    // An unlisten for an event that was never counted must not poison the
    // counter with NaN: emit() waits on `> 0` and would then never proceed.
    if (command === 'plugin:event|unlisten') subscriptions[args.event] = (subscriptions[args.event] ?? 0) - 1;
    return result;
  };
  (window as any).__sottoTest = {
    state, calls, unknown, subscriptions,
    emit(event: string, payload?: unknown) {
      if (event === 'microphone-test-stopped') micTest = { active: false, monitor: false };
      return emit(event, payload);
    },
    queue(command: string, answers: any[]) { (queues[command] ??= []).push(...answers); },
    pending: (command: string) => pending.has(command),
    settle(command: string, answer: any) {
      const request = pending.get(command);
      if (!request) throw new Error(`No pending command: ${command}`);
      pending.delete(command);
      if (answer.error) request.reject(new Error(answer.error)); else request.resolve(answer.result);
    },
  };
}
