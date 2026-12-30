import { readFileSync } from 'node:fs';
import { models } from './product';

/** The deployment builds main with the latest stable tag's manifest. Offline
 * previews keep the last confirmed feature set, even on a newer branch. */
export function publishedModels(source?: string) {
  if (source === undefined) return models;
  const streaming = source.match(/fn is_streaming\(self\) -> bool \{([^}]+)\}/)?.[1];
  if (!streaming?.includes('Self::SherpaStreamingTransducer')) {
    throw new Error('Review streaming support in the stable model manifest');
  }
  return models.map((model) => model.engine === 'tinyasr'
    ? { ...model, streaming: streaming.includes('Self::TinyAsr') }
    : model);
}

const path = process.env.SOTTO_STABLE_MODEL_RS;
export const catalog = publishedModels(path ? readFileSync(path, 'utf8') : undefined);
