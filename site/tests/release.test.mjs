import assert from 'node:assert/strict';
import { afterEach, beforeEach, mock, spyOn, test } from 'bun:test';

const originalMetadata = process.env.SOTTO_RELEASE_METADATA;

beforeEach(() => {
  spyOn(globalThis, 'fetch').mockImplementation(async () => new Response(null, { status: 403 }));
  spyOn(console, 'warn').mockImplementation(() => {});
});

afterEach(() => {
  mock.restore();
  if (originalMetadata === undefined) delete process.env.SOTTO_RELEASE_METADATA;
  else process.env.SOTTO_RELEASE_METADATA = originalMetadata;
});

const releaseMetadata = { tag_name: 'v0.4.3', published_at: '2026-11-19T21:31:02Z' };

test('a deployment build uses its resolved release even when an anonymous request would fail', async () => {
  process.env.SOTTO_RELEASE_METADATA = JSON.stringify(releaseMetadata);
  const { latestRelease } = await import('../src/data/release.ts?deployment');

  assert.deepEqual(await latestRelease(), { version: 'v0.4.3', published: releaseMetadata.published_at });
  assert.equal(fetch.mock.calls.length, 0);
});

test('a deployment build rejects metadata without a release tag', async () => {
  process.env.SOTTO_RELEASE_METADATA = '{}';
  const { latestRelease } = await import('../src/data/release.ts?invalid-deployment');

  await assert.rejects(latestRelease(), /Invalid SOTTO_RELEASE_METADATA/);
  assert.equal(fetch.mock.calls.length, 0);
});

test('deployment metadata accepts a 40-character tag and rejects longer tags', async () => {
  const tag = 'v1.2.3-beta.'.padEnd(40, '1');
  process.env.SOTTO_RELEASE_METADATA = JSON.stringify({ tag_name: tag });
  const valid = await import('../src/data/release.ts?max-tag');
  assert.equal((await valid.latestRelease()).version, tag);

  process.env.SOTTO_RELEASE_METADATA = JSON.stringify({ tag_name: tag + '1' });
  const invalid = await import('../src/data/release.ts?oversized-tag');
  await assert.rejects(invalid.latestRelease(), /Invalid SOTTO_RELEASE_METADATA/);
  assert.equal(fetch.mock.calls.length, 0);
});

test('a build with no deployment metadata shares a failed lookup', async () => {
  delete process.env.SOTTO_RELEASE_METADATA;
  const { latestRelease } = await import('../src/data/release.ts?local');

  assert.deepEqual(await Promise.all([latestRelease(), latestRelease()]), [null, null]);
  assert.equal(fetch.mock.calls.length, 1);
});

test('deployment rejects incomplete platform downloads', async () => {
  const assets = ['Sotto-v0.5.2-windows-x64-setup.exe', 'Sotto-v0.5.2-windows-x64-portable.zip',
    'Sotto_0.5.2_aarch64.dmg', 'Sotto_0.5.2_amd64.deb'];
  process.env.SOTTO_RELEASE_METADATA = JSON.stringify({ tag_name: 'v0.5.2', asset_names: assets });
  const incomplete = await import('../src/data/release.ts?incomplete');
  await assert.rejects(incomplete.latestRelease(), /amd64\.AppImage/);
  assets.push('Sotto_0.5.2_amd64.AppImage');
  process.env.SOTTO_RELEASE_METADATA = JSON.stringify({ tag_name: 'v0.5.2', asset_names: assets });
  const complete = await import('../src/data/release.ts?complete');
  assert.equal((await complete.latestRelease()).version, 'v0.5.2');
});
