import { filenames } from './platforms.ts';
import { RELEASES_API } from './product.ts';

/**
 * Release metadata is resolved at build time to keep GitHub requests out of page loads.
 */
export interface Release {
  version: string;
  published: string;
}

const parseRelease = (data: unknown): Release | null => {
  if (!data || typeof data !== 'object') return null;

  const { tag_name: tag, published_at: published } = data as Record<string, unknown>;
  if (typeof tag !== 'string' || tag.length === 0 || tag.length > 40) return null;

  return { version: tag, published: typeof published === 'string' ? published : '' };
};

const resolveRelease = async (): Promise<Release | null> => {
  const metadata = process.env.SOTTO_RELEASE_METADATA;
  if (metadata !== undefined) {
    const data = JSON.parse(metadata);
    const release = parseRelease(data);
    if (!release) throw new Error('Invalid SOTTO_RELEASE_METADATA');
    if (data.asset_names !== undefined) {
      for (const name of Object.values(filenames(release.version.replace(/^v/, '')))) {
        if (!Array.isArray(data.asset_names) || !data.asset_names.includes(name)) {
          throw new Error(`Missing stable release download: ${name}`);
        }
      }
    }
    return release;
  }

  try {
    const response = await fetch(RELEASES_API, {
      headers: { Accept: 'application/vnd.github+json' },
      signal: AbortSignal.timeout(6000),
    });
    if (!response.ok) throw new Error(`GitHub returned ${response.status}`);

    return parseRelease(await response.json());
  } catch (error) {
    console.warn(`[release] could not resolve the latest version: ${(error as Error).message}`);
    return null;
  }
};

let cached: Promise<Release | null> | undefined;

export const latestRelease = (): Promise<Release | null> => (cached ??= resolveRelease());
