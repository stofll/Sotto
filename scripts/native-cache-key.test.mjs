import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { onTestFinished, test } from 'bun:test';
import { gigaamCacheKey, nativeCacheKey } from './native-cache-key.mjs';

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

test('GigaAM cache follows the runner image, adapter sources and pinned runtimes', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-gigaam-key-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  for (const dir of ['.cargo', '.github/workflows', 'scripts', 'desktop/src-tauri/native/gigaam']) {
    mkdirSync(join(root, dir), { recursive: true });
  }
  const inputs = [
    '.cargo/config.toml', 'desktop/src-tauri/build.rs',
    'scripts/build-gigaam-runtime.mjs', 'scripts/native-components.json', 'scripts/sherpa-runtime.lock',
    'scripts/linux-runtime.sha256', 'desktop/src-tauri/native/gigaam/bridge.cc',
    'desktop/src-tauri/native/gigaam/target.cmake', 'desktop/src-tauri/native/gigaam/compact.h',
  ];
  for (const file of inputs) writeFileSync(join(root, file), 'original');
  const env = { RUNNER_OS: 'Linux', RUNNER_ARCH: 'X64', ImageOS: 'ubuntu24', ImageVersion: '1' };
  const key = gigaamCacheKey(root, env);
  for (const field of Object.keys(env)) {
    assert.notEqual(gigaamCacheKey(root, { ...env, [field]: 'changed' }), key);
  }
  writeFileSync(join(root, 'desktop/src-tauri/Cargo.lock'), 'unrelated');
  writeFileSync(join(root, '.github/workflows/rust-ci.yml'), 'unrelated');
  assert.equal(gigaamCacheKey(root, env), key);
  for (const file of [...inputs, 'desktop/src-tauri/native/gigaam/new.cc']) {
    const before = gigaamCacheKey(root, env);
    writeFileSync(join(root, file), 'changed');
    assert.notEqual(gigaamCacheKey(root, env), before, file);
  }
});

test('only an intact debug CI adapter can be staged without the CMake tree', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-gigaam-stage-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const scripts = join(root, 'scripts');
  const staging = join(root, 'desktop/src-tauri/.tauri-native/gigaam');
  const profile = join(root, 'debug');
  mkdirSync(scripts);
  mkdirSync(staging, { recursive: true });
  for (const name of ['build-gigaam-runtime.mjs', 'native-components.json']) {
    copyFileSync(new URL(name, import.meta.url), join(scripts, name));
  }
  // Block the source build before it can fetch anything.
  writeFileSync(join(root, 'gigaam-runtime'), 'unavailable');
  const [target, file] = {
    win32: ['x86_64-pc-windows-msvc', 'sotto-gigaam-runtime.dll'],
    linux: ['x86_64-unknown-linux-gnu', 'libsotto-gigaam-runtime.so'],
    darwin: ['aarch64-apple-darwin', 'libsotto-gigaam-runtime.dylib'],
  }[process.platform];
  const license = 'GIGAAM-RUNTIME-LICENSE.txt';
  const libraries = ['libsherpa-onnx-c-api.so', 'libonnxruntime.so'];
  for (const name of libraries) writeFileSync(join(root, name), name);
  writeFileSync(join(scripts, 'linux-runtime.sha256'),
    libraries.map(name => `${Bun.SHA256.hash(name, 'hex')}  ${name}`).join('\n'));
  const run = (env = {}) => spawnSync(process.execPath, [join(scripts, 'build-gigaam-runtime.mjs')], {
    encoding: 'utf8',
    env: {
      ...process.env, GITHUB_ACTIONS: 'true', PROFILE: 'debug', SOTTO_CI_GIGAAM_KEY: 'key',
      OUT_DIR: join(profile, 'build/pkg/out'), TARGET: target, SHERPA_ONNX_LIB_DIR: root, ...env,
    },
  });
  writeFileSync(join(staging, file), 'binary');
  writeFileSync(join(staging, license), 'notices');
  assert.notEqual(run().status, 0);
  writeFileSync(join(staging, 'runtime.sha256'), Bun.SHA256.hash(`key:${target}:6:binarynotices`, 'hex'));
  const hit = run();
  assert.equal(hit.status, 0, hit.stderr);
  for (const dir of ['', 'deps', 'examples']) {
    assert.equal(readFileSync(join(profile, dir, file), 'utf8'), 'binary');
  }
  assert.equal(readFileSync(join(profile, license), 'utf8'), 'notices');
  for (const env of [{ PROFILE: 'release' }, { GITHUB_ACTIONS: 'false' }, { SOTTO_CI_GIGAAM_KEY: 'other' }]) {
    assert.notEqual(run(env).status, 0);
  }
  if (process.platform === 'linux') {
    writeFileSync(join(root, libraries[0]), 'changed');
    assert.match(run().stderr, /Invalid Linux runtime checksum/);
    writeFileSync(join(root, libraries[0]), libraries[0]);
  }
  writeFileSync(join(staging, file), 'broken');
  assert.notEqual(run().status, 0);
  writeFileSync(join(staging, file), 'binary');
  writeFileSync(join(staging, license), 'broken');
  assert.notEqual(run().status, 0);
});
