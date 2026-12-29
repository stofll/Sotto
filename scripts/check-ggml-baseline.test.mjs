import { strict as assert } from 'node:assert';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { onTestFinished, test } from 'bun:test';

const checker = fileURLToPath(new URL('./check-ggml-baseline.mjs', import.meta.url));
const toolchain = fileURLToPath(new URL('./ggml-baseline.cmake', import.meta.url));
const check = (root) => spawnSync(process.execPath, [checker, root], { encoding: 'utf8' });
// The flags cmake-rs passes for the Visual Studio generator: cc's, without /O.
const stripped = '-nologo -MD -Brepro -W0';

test('Turbo Vulkan selection is independent of GPU marketing names', () => {
  for (const path of ['../desktop/src-tauri/native/whisper/turbo-vulkan.hpp', './whisper-vulkan.cmake']) {
    const source = readFileSync(new URL(path, import.meta.url), 'utf8');
    assert.doesNotMatch(source, /\b(?:ggml_backend_dev_description|deviceName)\b/,
      `${path} must select optimizations by backend capabilities`);
  }
});

test('CMake replaces stale native flags and the checker rejects incompatible artifacts', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-baseline-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const source = join(root, 'source');
  const target = join(root, 'target');
  // Exercise an explicit Cargo target triple as used by release builds.
  const build = join(target, 'x86_64-pc-windows-msvc', 'release', 'build', 'whisper-rs-sys-test', 'out', 'build');
  mkdirSync(source, { recursive: true });
  writeFileSync(join(source, 'CMakeLists.txt'),
    'cmake_minimum_required(VERSION 3.14)\nproject(BaselineProbe NONE)\n');
  const configured = spawnSync('cmake', [
    '-S', source, '-B', build, `-DCMAKE_TOOLCHAIN_FILE=${toolchain}`,
    '-DGGML_NATIVE:BOOL=ON', '-DGGML_AVX512:BOOL=ON', '-DGGML_AVX2:BOOL=OFF',
    '-DGGML_CPU_ARM_ARCH:STRING=armv8.6-a',
    // As cmake-rs passes them for the Visual Studio generator; inert elsewhere.
    '-DCMAKE_BUILD_TYPE=Release',
    `-DCMAKE_C_FLAGS_RELEASE=${stripped}`, `-DCMAKE_CXX_FLAGS_RELEASE=${stripped}`,
  ], { encoding: 'utf8' });
  assert.equal(configured.status, 0, configured.error?.message ?? configured.stdout + configured.stderr);
  const valid = check(target);
  assert.equal(valid.status, 0, valid.stderr);
  assert.match(valid.stdout, /Verified Whisper CPU baseline/);

  const generated = join(build, 'sotto-whisper.cpp');
  writeFileSync(generated, '#include "D:/a/Sotto/Sotto/scripts/../desktop/src-tauri/native/whisper/constant-tail.hpp"\n');
  const leaked = check(target);
  assert.notEqual(leaked.status, 0);
  assert.match(leaked.stderr, /absolute include/);
  writeFileSync(generated, '#include "constant-tail.hpp"\n');
  assert.equal(check(target).status, 0);

  const cache = join(build, 'CMakeCache.txt');
  const original = readFileSync(cache, 'utf8');
  for (const flag of ['GGML_NATIVE', 'GGML_AVX512']) {
    writeFileSync(cache, original.replace(`${flag}:BOOL=OFF`, `${flag}:BOOL=ON`));
    const invalid = check(target);
    assert.notEqual(invalid.status, 0);
    assert.match(invalid.stderr, new RegExp(`expected ${flag}=OFF, got ON`));
  }
});

test('Visual Studio builds keep optimisation flags that cmake-rs strips', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-baseline-msvc-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const source = join(root, 'source');
  const build = join(root, 'target', 'release', 'build', 'whisper-rs-sys-test', 'out', 'build');
  mkdirSync(source, { recursive: true });
  writeFileSync(join(source, 'CMakeLists.txt'),
    'cmake_minimum_required(VERSION 3.14)\nproject(BaselineProbe NONE)\n');
  const configured = spawnSync('cmake', [
    '-S', source, '-B', build, `-DCMAKE_TOOLCHAIN_FILE=${toolchain}`,
    '-DCMAKE_BUILD_TYPE=Release',
    `-DCMAKE_C_FLAGS_RELEASE=${stripped}`, `-DCMAKE_CXX_FLAGS_RELEASE=${stripped}`,
  ], { encoding: 'utf8' });
  assert.equal(configured.status, 0, configured.error?.message ?? configured.stdout + configured.stderr);
  const cache = join(build, 'CMakeCache.txt');
  const text = readFileSync(cache, 'utf8');
  const visualStudio = /^CMAKE_GENERATOR:INTERNAL=Visual Studio/m.test(text);
  if (visualStudio) {
    assert.match(text, /^CMAKE_C_FLAGS_RELEASE:STRING=.* \/O2 \/Ob2 \/DNDEBUG\r?$/m);
  }
  assert.equal(check(join(root, 'target')).status, 0);

  // Whatever generator this host has, a Visual Studio cache without /O2 must fail.
  const generator = visualStudio ? text : text.replace(/^CMAKE_GENERATOR:INTERNAL=.*$/m,
    'CMAKE_GENERATOR:INTERNAL=Visual Studio 17 2022');
  writeFileSync(cache, generator.replace(/^(CMAKE_C_FLAGS_RELEASE:STRING=).*$/m, `$1${stripped}`));
  const invalid = check(join(root, 'target'));
  assert.notEqual(invalid.status, 0);
  assert.match(invalid.stderr, /expected \/O2 in CMAKE_C_FLAGS_RELEASE/);
});

test('unknown Whisper, CPU and Vulkan revisions keep the original build inputs', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-whisper-source-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const build = join(root, 'build');
  writeFileSync(join(root, 'whisper.cpp'), '// unrecognized revision\n');
  writeFileSync(join(root, 'ggml-vulkan.cpp'), '// unrecognized Vulkan revision\n');
  mkdirSync(join(root, 'ggml-cpu'));
  const cpuInputs = ['ggml-cpu/ggml-cpu.c', 'ggml-cpu/ggml-cpu-quants.c'];
  for (const input of cpuInputs) writeFileSync(join(root, input), '// unrecognized CPU revision\n');
  writeFileSync(join(root, 'CMakeLists.txt'), [
    'cmake_minimum_required(VERSION 3.14)',
    'project(whisper.cpp NONE)',
    'set(CMAKE_C_COMPILER_ID MSVC)',
    `add_custom_target(ggml-cpu SOURCES ${cpuInputs.join(' ')})`,
    'file(GENERATE OUTPUT "${CMAKE_BINARY_DIR}/cpu.txt" CONTENT "$<TARGET_PROPERTY:ggml-cpu,SOURCES>")',
    'add_custom_target(whisper SOURCES whisper.cpp)',
    'add_custom_target(ggml-vulkan SOURCES ggml-vulkan.cpp)',
    'file(GENERATE OUTPUT "${CMAKE_BINARY_DIR}/vk.txt" CONTENT "$<TARGET_PROPERTY:ggml-vulkan,SOURCES>")',
    'file(GENERATE OUTPUT "${CMAKE_BINARY_DIR}/inputs.txt" CONTENT "$<TARGET_PROPERTY:whisper,SOURCES>")',
  ].join('\n'));
  const result = spawnSync('cmake', [
    '-S', root, '-B', build, `-DCMAKE_TOOLCHAIN_FILE=${toolchain}`,
  ], { encoding: 'utf8' });
  assert.equal(result.status, 0, result.error?.message ?? result.stdout + result.stderr);
  assert.equal(readFileSync(join(build, 'inputs.txt'), 'utf8'), 'whisper.cpp');
  assert.equal(readFileSync(join(build, 'vk.txt'), 'utf8'), 'ggml-vulkan.cpp');
  assert.equal(readFileSync(join(build, 'cpu.txt'), 'utf8'), cpuInputs.join(';'));
});

test('missing build artifacts cannot silently pass', () => {
  const root = mkdtempSync(join(tmpdir(), 'sotto-baseline-empty-'));
  onTestFinished(() => rmSync(root, { recursive: true, force: true }));
  const result = check(root);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /No compiled Whisper CMake cache found/);
});
