import { strict as assert } from 'node:assert';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { onTestFinished, test } from 'bun:test';
import { exportProfiles } from './onnx-benchmark-profiles.mjs';

const hash = (s) => createHash('sha256').update(s).digest('hex');

test('exports only the requested backend after checking the source and all required graphs', async () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-onnx-profile-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, 'models', 'example');
  mkdirSync(dir, { recursive: true });
  const cpu = { graph: 'example' };
  const directml = { packet: 'delta', sha: hash('gpu'), single: true, advance: hash('head') };
  const entries = {
    example: { id: 'example', files: { weights: hash('original') }, cpuGraphs: { graph: hash('cpu') }, cpu, directml },
  };
  writeFileSync(join(dir, 'weights'), 'original');
  writeFileSync(join(root, 'graph'), 'cpu');
  assert.deepEqual(await exportProfiles('cpu', root, entries), { example: cpu });
  await assert.rejects(exportProfiles('directml', root, entries), /ENOENT/);
  writeFileSync(join(dir, 'delta'), 'gpu');
  writeFileSync(join(dir, 'lab-head.zst'), 'corrupt');
  await assert.rejects(exportProfiles('directml', root, entries), /Checksum mismatch/);
  writeFileSync(join(dir, 'lab-head.zst'), 'head');
  assert.deepEqual(await exportProfiles('directml', root, entries), { example: directml });
  writeFileSync(join(root, 'graph'), 'stale');
  await assert.rejects(exportProfiles('cpu', root, entries), /Checksum mismatch/);
  writeFileSync(join(dir, 'weights'), 'other');
  await assert.rejects(exportProfiles('directml', root, entries), /Checksum mismatch/);
  await assert.rejects(exportProfiles('auto', root, entries), /Expected cpu, directml/);
});

test('cold opens require the staged graph and the matching optional decoder', async () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-onnx-stages-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, 'models', 'example');
  mkdirSync(dir, { recursive: true });
  const staged = { bytes: 6, sha: hash('stages'), reconstructed: hash('graph'), poolMiB: 64 };
  const directml = { packet: 'old', sha: hash('old'), single: true, advance: hash('head') };
  const entries = { example: { id: 'example', files: { weights: hash('source') }, directml, staged } };
  const check = () => exportProfiles('directml-cold', root, entries);
  writeFileSync(join(dir, 'weights'), 'source');
  writeFileSync(join(dir, 'old'), 'old');
  await assert.rejects(check(), /ENOENT/);
  const packet = join(dir, 'lab-compactstages3.dlt');
  writeFileSync(packet, 'stages');
  await assert.rejects(check(), /ENOENT/);
  writeFileSync(join(dir, 'lab-head.zst'), 'head');
  const { example } = await check();
  assert.equal(example.env.B08_POOL_MB, '64');
  assert.equal(example.env.B08_DELTA, staged.sha);
  assert.equal(example.reconstructed, staged.reconstructed);
  writeFileSync(packet, 'stale');
  await assert.rejects(check(), /Checksum mismatch/);
  staged.poolMiB = 1;
  await assert.rejects(check(), /Unsupported DirectML workspace/);
});
