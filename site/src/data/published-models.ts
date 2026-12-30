import { readFileSync } from 'node:fs';
import {
  englishWhisper, models, multilingualWhisper, punctuatingModels, tinyAsr, type LanguageGroup, type Model,
} from './product';

const sherpaEngines: Record<string, string> = {
  SherpaNemoCtc: 'NeMo CTC',
  SherpaTransducer: 'transducer',
  SherpaNemoTransducer: 'transducer',
  SherpaStreamingTransducer: 'transducer',
  SherpaCanary: 'Canary',
  SherpaMoonshine: 'Moonshine',
  SherpaSenseVoice: 'SenseVoice',
  SherpaOmnilingualCtc: 'Omnilingual CTC',
  SherpaQwen3Asr: 'Qwen3 ASR',
  SherpaGigaamRnnt: 'RNN-T',
};

// A removed card has no presentation hints on main. Keep its filters usable
// from the release's inline or named language list.
function bundleLanguages(source: string, entry: string): Pick<Model, 'groups' | 'languages'> {
  const match = entry.match(/\blanguages: (None|Some\(([\s\S]*?)\)),/);
  if (match?.[1] === 'None' && entry.includes('ModelEngine::SherpaOmnilingualCtc')) {
    return { languages: ['1600+'], groups: ['ru', 'en', 'cjk'] };
  }
  const list = match?.[2];
  if (!list) throw new Error('Missing bundle languages in the stable model manifest');
  const values = list.startsWith('&[') ? list : source.split(`const ${list}: &[&str] = &[`)[1]?.split('];')[0];
  const codes = [...(values ?? '').matchAll(/"([^"]+)"/g)].map(([, code]) => code!);
  if (!codes.length) throw new Error(`Unknown bundle language list: ${list}`);
  const groups: LanguageGroup[] = [];
  if (codes.includes('ru')) groups.push('ru');
  if (codes.includes('en')) groups.push('en');
  if (codes.some((code) => ['zh', 'ja', 'ko'].includes(code))) groups.push('cjk');
  return { groups, languages: codes.length > 5 ? [...codes.slice(0, 5), '+'] : codes };
}

/**
 * The deployment builds main with the latest stable tag's manifest so
 * unreleased models, size changes, or streaming flags on main do not leak onto
 * the site before a stable release ships. Offline previews keep the last
 * confirmed feature set without needing the stable tag's file.
 */
export function publishedModels(source?: string, base: readonly Model[] = models): Model[] {
  if (source === undefined) return [...base];

  const streaming = source.match(/fn is_streaming\(self\) -> bool \{([^}]+)\}/)?.[1];
  if (!streaming?.includes('Self::SherpaStreamingTransducer')) {
    throw new Error('Review streaming support in the stable model manifest');
  }

  const whisperManifest = source.split('pub const MODEL_MANIFEST:')[1]?.split('\n];')[0];
  if (!whisperManifest) {
    throw new Error('Missing Whisper manifest in the stable model manifest');
  }
  const whisperSizes = new Map(
    [...source.matchAll(/label: "(Whisper [^"]+)",\s*size: "([^"]+)"/g)].map(([, name, size]) => [name, size]),
  );

  const cards = new Map(base.map((model) => [model.name, model]));
  const stable = new Map<string, Model>();
  for (const [, id] of whisperManifest.matchAll(/public_id: "([^"]+)"/g)) {
    const name = `Whisper ${id}`;
    const size = whisperSizes.get(name);
    if (!size) throw new Error(`Missing Whisper size for ${name} in the stable model manifest`);
    const whisper = name.endsWith('.en') ? englishWhisper : multilingualWhisper;
    stable.set(name, whisper(name, `≈${size}`));
  }

  const bundleManifest = source.split('pub const BUNDLE_MODEL_MANIFEST:')[1]?.split('\n];')[0];
  if (!bundleManifest) {
    throw new Error('Missing bundle manifest in the stable model manifest');
  }
  for (const entry of bundleManifest.split('BundleModelManifestEntry {').slice(1)) {
    const label = entry.match(/\blabel: "([^"]+)",/)?.[1];
    const size = entry.match(/\bsize: "([^"]+)",/)?.[1];
    const engine = entry.match(/\bengine: ModelEngine::(\w+),/)?.[1];
    if (!label || !size || !engine) {
      throw new Error('Unrecognized bundle entry in the stable model manifest');
    }
    const card = cards.get(label) ?? {
      name: label,
      engine: sherpaEngines[engine] ? `sherpa-onnx · ${sherpaEngines[engine]}` : 'sherpa-onnx',
      punctuation: punctuatingModels.has(label),
      ...bundleLanguages(source, entry),
    };
    stable.set(label, { ...card, size, streaming: engine === 'SherpaStreamingTransducer' });
  }

  const shared = source.split('pub const TINYASR_SHARED:')[1]?.split('\n];')[0];
  const packs = bundleManifest.split('tinyasr_pack!(').slice(1);
  if (packs.length > 0) {
    if (!shared) throw new Error('Missing shared TinyASR files in the stable model manifest');
    const bytes = (value: string) => Number(value.replaceAll('_', ''));
    const sharedBytes = [...shared.matchAll(/expected_bytes: ([\d_]+)/g)]
      .reduce((sum, match) => sum + bytes(match[1] ?? '0'), 0);
    const sizes = packs.map((pack) => {
      const weight = pack.split(')')[0]?.match(/\],\s*"[^"]*",\s*([\d_]+),/)?.[1];
      if (!weight) throw new Error('Missing TinyASR model bytes in the stable model manifest');
      return Math.round((bytes(weight) + sharedBytes) / 1e6);
    });
    stable.set('TinyASR', {
      ...tinyAsr(packs.length, `${Math.min(...sizes)}–${Math.max(...sizes)} MB`),
      streaming: streaming.includes('Self::TinyAsr'),
    });
  }

  // Keep the site's preferred order, then append any release-only models.
  const ordered: Model[] = [];
  for (const name of cards.keys()) {
    const model = stable.get(name);
    if (model) ordered.push(model);
    stable.delete(name);
  }
  return [...ordered, ...stable.values()];
}

const path = process.env.SOTTO_STABLE_MODEL_RS;
export const catalog = publishedModels(path ? readFileSync(path, 'utf8') : undefined);

// A preferred model may have been retired on main or may not have shipped yet.
export function featuredModels(names: readonly string[]): Model[] {
  const preferred = names.flatMap((name) => catalog.find((model) => model.name === name) ?? []);
  return [...new Set([...preferred, ...catalog])].slice(0, names.length);
}
