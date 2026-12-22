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
  await assert.rejects(exportProfiles('auto', root, entries), /Expected cpu or directml/);
});
