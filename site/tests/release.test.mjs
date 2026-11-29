import assert from 'node:assert/strict';
import test from 'node:test';

const releaseMetadata = { tag_name: 'v0.4.3', published_at: '2026-11-19T21:31:02Z' };

test('a deployment build uses its resolved release even when an anonymous request would fail', async (t) => {
  t.mock.property(process, 'env', { ...process.env, SOTTO_RELEASE_METADATA: JSON.stringify(releaseMetadata) });
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, { status: 403 }));
  t.mock.method(console, 'warn', () => {});
  const { latestRelease } = await import('../src/data/release.ts?deployment');

  assert.deepEqual(await latestRelease(), { version: 'v0.4.3', published: releaseMetadata.published_at });
  assert.equal(fetch.mock.callCount(), 0);
});

test('a deployment build rejects metadata without a release tag', async (t) => {
  t.mock.property(process, 'env', { ...process.env, SOTTO_RELEASE_METADATA: '{}' });
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, { status: 403 }));
  t.mock.method(console, 'warn', () => {});
  const { latestRelease } = await import('../src/data/release.ts?invalid-deployment');

  await assert.rejects(latestRelease(), /Invalid SOTTO_RELEASE_METADATA/);
  assert.equal(fetch.mock.callCount(), 0);
});

test('a build with no deployment metadata shares a failed lookup', async (t) => {
  const env = { ...process.env };
  delete env.SOTTO_RELEASE_METADATA;
  t.mock.property(process, 'env', env);
  const fetch = t.mock.method(globalThis, 'fetch', async () => new Response(null, { status: 403 }));
  t.mock.method(console, 'warn', () => {});
  const { latestRelease } = await import('../src/data/release.ts?local');

  assert.deepEqual(await Promise.all([latestRelease(), latestRelease()]), [null, null]);
  assert.equal(fetch.mock.callCount(), 1);
});
