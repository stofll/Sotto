import assert from 'node:assert/strict';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'bun:test';
import { nativeInventory } from './generate-native-inventory.mjs';

const cargo = readFileSync(new URL('../desktop/src-tauri/Cargo.lock', import.meta.url), 'utf8');
const runtime = readFileSync(new URL('./sherpa-runtime.lock', import.meta.url), 'utf8');
const components = JSON.parse(readFileSync(new URL('./native-components.json', import.meta.url), 'utf8'));

test('Apple Silicon inventory pins a cpuinfo-enabled static ONNX Runtime of the same version', () => {
  const apple = nativeInventory(cargo, runtime, components).archives
    .find((a) => a.target === 'osx-arm64-static').components[1];
  assert.ok(apple.cpuInfo, 'missing separately verified ARM64 ORT');
  assert.match(apple.cpuInfo.sha256, /^[a-f0-9]{64}$/);
  assert.match(apple.cpuInfo.librarySha256, /^[a-f0-9]{64}$/);
  assert.equal(apple.cpuInfo.file, 'onnxruntime-osx-arm64-static_lib-' + apple.version + '.zip');
  for (const field of ['sha256', 'librarySha256', 'file']) {
    const changed = structuredClone(components);
    changed.onnxruntime['osx-arm64-static'].cpuInfo[field] = 'unreviewed';
    assert.throws(() => nativeInventory(cargo, runtime, changed), /Apple Silicon/);
  }
});

test('macOS release selects cpuinfo for both Cargo preparation and Tauri packaging', () => {
  const yaml = readFileSync(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8');
  const job = Bun.YAML.parse(yaml).jobs.release;
  const prepare = job.steps.find(step => step.run?.includes('fetch-sherpa-runtime.sh osx-arm64-static'));
  const bundle = job.steps.find(step => step.uses?.startsWith('tauri-apps/tauri-action@'));
  for (const step of [prepare, bundle]) {
    assert.ok(step);
    assert.equal(step.env?.SOTTO_MAC_CPUINFO ?? job.env.SOTTO_MAC_CPUINFO, '1', step.name);
  }
});

test.skipIf(process.platform !== 'darwin')('Apple Silicon preparation checks both archives and the installed library', () => {
  const tmp = mkdtempSync(join(tmpdir(), 'sotto-apple-test-'));
  const sha = (p) => createHash('sha256').update(readFileSync(p)).digest('hex');
  try {
    const script = join(tmp, 'fetch-sherpa-runtime.sh');
    copyFileSync(new URL('./fetch-sherpa-runtime.sh', import.meta.url), script);
    const sherpa = 'sherpa-onnx-v1.13.8-osx-arm64-static-lib';
    const ort = 'onnxruntime-osx-arm64-static_lib-1.28.2';
    const lib = 'libonnxruntime.a';
    const dir = join(tmp, 'inputs');
    for (const name of [sherpa, ort]) {
      mkdirSync(join(dir, name, 'lib'), { recursive: true });
      writeFileSync(join(dir, name, 'lib', lib), name);
    }
    writeFileSync(join(dir, sherpa, 'lib', 'libsherpa-onnx-core.a'), 'sherpa');
    const zip = join(tmp, ort + '.zip');
    const tar = join(tmp, sherpa + '.tar.bz2');
    execFileSync('tar', ['-cjf', tar, sherpa], { cwd: dir });
    execFileSync('zip', ['-qr', zip, ort], { cwd: dir });
    const data = structuredClone(components);
    data.onnxruntime['osx-arm64-static'].cpuInfo = {
      file: ort + '.zip', sha256: sha(zip), librarySha256: sha(join(dir, ort, 'lib', lib)),
    };
    writeFileSync(join(tmp, 'native-components.json'), JSON.stringify(data));
    writeFileSync(join(tmp, 'sherpa-runtime.lock'), ['version 1.13.8', 'osx-arm64-static ' + sherpa + '.tar.bz2 ' + sha(tar)].join('\n') + '\n');
    const invoke = (enabled = '1') => spawnSync('sh', [script, 'osx-arm64-static', tmp], {
      encoding: 'utf8', env: { PATH: '/usr/bin:/bin', SOTTO_MAC_CPUINFO: enabled },
    });
    const built = invoke();
    assert.equal(built.status, 0, built.stderr);
    const libDir = built.stdout.trim();
    assert.equal(readFileSync(join(libDir, lib), 'utf8'), ort);
    assert.equal(readFileSync(join(libDir, 'libsherpa-onnx-core.a'), 'utf8'), 'sherpa');
    const standard = invoke('0');
    assert.equal(standard.status, 0, standard.stderr);
    assert.notEqual(standard.stdout, built.stdout);
    assert.equal(readFileSync(join(standard.stdout.trim(), lib), 'utf8'), sherpa);
    writeFileSync(join(libDir, lib), 'damaged');
    const repaired = invoke();
    assert.equal(repaired.status, 0, repaired.stderr);
    assert.equal(readFileSync(join(libDir, lib), 'utf8'), ort);
    const pin = data.onnxruntime['osx-arm64-static'].cpuInfo;
    const validHash = pin.librarySha256;
    pin.librarySha256 = '0'.repeat(64);
    writeFileSync(join(tmp, 'native-components.json'), JSON.stringify(data));
    assert.notEqual(invoke().status, 0);
    pin.librarySha256 = validHash;
    writeFileSync(join(tmp, 'native-components.json'), JSON.stringify(data));
    writeFileSync(zip, 'damaged');
    assert.match(invoke().stderr, /Checksum mismatch for onnxruntime/);
    assert.equal(existsSync(zip), false);
    writeFileSync(tar, 'damaged');
    assert.match(invoke().stderr, /Checksum mismatch for sherpa/);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
});

test('inventory includes each pinned archive and its platform-specific ONNX Runtime', () => {
  const inventory = nativeInventory(cargo, runtime, components);
  assert.equal(inventory.vendored[0].name, 'whisper.cpp');
  assert.equal(inventory.vendored[1].revision, components.gigaam.revision);
  assert.equal(inventory.archives.length, 3);
  for (const archive of inventory.archives) {
    assert.equal(archive.url, `https://github.com/k2-fsa/sherpa-onnx/releases/download/v${components.sherpaVersion}/${archive.file}`);
  }
  assert.equal(inventory.archives.find((a) => a.target === 'linux-x64-shared').components[1].version, '1.28.2');
  assert.equal(inventory.archives.find((a) => a.target === 'win-x64-shared').components[1].version, '1.28.2');
  assert.equal(inventory.archives.find((a) => a.target === 'osx-arm64-static').components[1].version, '1.28.2');
  assert.match(inventory.lockfiles['scripts/sherpa-runtime.lock'], /^[a-f0-9]{64}$/);
});

test('dependency updates require a reviewed native inventory', () => {
  const changed = structuredClone(components);
  changed.whisper.crateVersion = '999.0.0';
  assert.throws(() => nativeInventory(cargo, runtime, changed), /locked Whisper source/);
  changed.whisper.crateVersion = components.whisper.crateVersion;
  changed.sherpaVersion = '999.0.0';
  assert.throws(() => nativeInventory(cargo, runtime, changed), /versions disagree/);
  changed.sherpaVersion = components.sherpaVersion;
  changed.gigaam.revision = 'master';
  assert.throws(() => nativeInventory(cargo, runtime, changed), /Invalid GigaAM runtime source pin/);
});

test('missing target metadata and malformed hashes fail rather than emit an incomplete inventory', () => {
  const changed = structuredClone(components);
  delete changed.onnxruntime['win-x64-shared'];
  assert.throws(() => nativeInventory(cargo, runtime, changed), /Missing ONNX Runtime/);
  assert.throws(() => nativeInventory(cargo, runtime.replace(/[a-f0-9]{64}/, 'bad-hash'), components), /Invalid pinned/);
});
