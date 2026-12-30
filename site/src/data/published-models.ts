import { readFileSync } from 'node:fs';
import { models, type Model } from './product';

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
  const whisperIds = new Set([...whisperManifest.matchAll(/public_id: "([^"]+)"/g)].map(([, id]) => id));
  const whisperSizes = new Map(
    [...source.matchAll(/label: "(Whisper [^"]+)",\s*size: "([^"]+)"/g)].map(([, name, size]) => [name, size]),
  );

  const bundleManifest = source.split('pub const BUNDLE_MODEL_MANIFEST:')[1]?.split('\n];')[0];
  if (!bundleManifest) {
    throw new Error('Missing bundle manifest in the stable model manifest');
  }
  const bundles = new Map<string, { size: string; streaming: boolean }>();
  for (const entry of bundleManifest.split('BundleModelManifestEntry {').slice(1)) {
    const label = entry.match(/\blabel: "([^"]+)",/)?.[1];
    const size = entry.match(/\bsize: "([^"]+)",/)?.[1];
    const engine = entry.match(/\bengine: ([^,\n]+),/)?.[1];
    if (!label || !size || !engine) {
      throw new Error('Unrecognized bundle entry in the stable model manifest');
    }
    bundles.set(label, { size, streaming: engine === 'ModelEngine::SherpaStreamingTransducer' });
  }

  const shared = source.split('pub const TINYASR_SHARED:')[1]?.split('\n];')[0];
  const packs = source.split('tinyasr_pack!(').slice(1);
  let tinyasr: { packCount: number; size: string; streaming: boolean } | null = null;
  if (shared && packs.length > 0) {
    const bytes = (value: string) => Number(value.replaceAll('_', ''));
    const sharedBytes = [...shared.matchAll(/expected_bytes: ([\d_]+)/g)]
      .reduce((sum, match) => sum + bytes(match[1] ?? '0'), 0);
    const sizes = packs.map((pack) => {
      const weight = pack.split(')')[0]?.match(/\],\s*"[^"]*",\s*([\d_]+),/)?.[1];
      if (!weight) throw new Error('Missing TinyASR model bytes in the stable model manifest');
      return Math.round((bytes(weight) + sharedBytes) / 1e6);
    });
    tinyasr = {
      packCount: packs.length,
      size: `${Math.min(...sizes)}–${Math.max(...sizes)} MB`,
      streaming: streaming.includes('Self::TinyAsr'),
    };
  }

  const result: Model[] = [];
  for (const model of base) {
    if (model.engine === 'whisper.cpp') {
      const id = model.name.replace('Whisper ', '');
      if (!whisperIds.has(id)) continue;
      const size = whisperSizes.get(model.name);
      if (!size) throw new Error(`Missing Whisper size for ${model.name} in the stable model manifest`);
      result.push({ ...model, size: `≈${size}` });
    } else if (model.engine.startsWith('sherpa-onnx')) {
      const bundle = bundles.get(model.name);
      if (!bundle) continue;
      result.push({ ...model, size: bundle.size, streaming: bundle.streaming });
    } else if (model.engine === 'tinyasr') {
      if (!tinyasr) continue;
      result.push({ ...model, ...tinyasr });
    } else {
      result.push(model);
    }
  }
  return result;
}

const path = process.env.SOTTO_STABLE_MODEL_RS;
export const catalog = publishedModels(path ? readFileSync(path, 'utf8') : undefined);
