import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { onTestFinished, test } from 'bun:test';
import { nativeCacheKey } from './native-cache-key.mjs';

test('restore across Cargo aliases but invalidate native build inputs', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-native-key-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  for (const dir of ['.cargo', 'scripts', 'desktop/src-tauri/native/whisper']) {
    mkdirSync(join(root, dir), { recursive: true });
  }
  const config = join(root, '.cargo/config.toml');
  const env = '[env]\nCMAKE_TOOLCHAIN_FILE = { value = "baseline.cmake", relative = true }\n';
  writeFileSync(config, env);
  const baseline = join(root, 'scripts/ggml-baseline.cmake');
  writeFileSync(baseline, 'set(GGML_NATIVE OFF)');
  const key = nativeCacheKey(root);
  writeFileSync(config, '[alias]\nxtask = "run --manifest-path xtask/Cargo.toml --"\n' + env);
  assert.equal(nativeCacheKey(root), key);
  writeFileSync(config, env.replace('relative = true', 'relative = false'));
  assert.notEqual(nativeCacheKey(root), key);
  writeFileSync(config, env + '[build]\nrustflags = ["-Ctarget-cpu=native"]\n');
  assert.notEqual(nativeCacheKey(root), key);
  writeFileSync(config, env);
  for (const file of [baseline, join(root, 'scripts/whisper-test.cmake'),
    join(root, 'desktop/src-tauri/native/whisper/check.cpp')]) {
    const before = nativeCacheKey(root);
    writeFileSync(file, 'changed');
    assert.notEqual(nativeCacheKey(root), before);
  }
  writeFileSync(config, '[env');
  assert.throws(() => nativeCacheKey(root));
});
