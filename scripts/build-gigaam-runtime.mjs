import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const crate = join(root, 'desktop/src-tauri');
const { url, revision } = JSON.parse(
  readFileSync(join(root, 'scripts/native-components.json'), 'utf8'),
).gigaam;
if (!/^[a-f0-9]{40}$/.test(revision)) throw new Error('GigaAM runtime needs a pinned revision');

const windows = process.platform === 'win32';
const target = process.env.TARGET;
const linux = process.platform === 'linux';
const targets = { win32: 'x86_64-pc-windows-msvc', darwin: 'aarch64-apple-darwin', linux: 'x86_64-unknown-linux-gnu' };
if (!target || target !== targets[process.platform]) {
  throw new Error(`Unsupported GigaAM runtime build for ${process.platform}/${target}`);
}

// Cargo's OUT_DIR is <profile>/build/<package>/out, including with --target.
const profile = resolve(process.env.OUT_DIR, '../../..');
const cache = join(dirname(profile), 'gigaam-runtime');
const source = join(cache, 'sherpa-onnx');
const build = join(cache, 'build');
const filename = windows ? 'sotto-gigaam-runtime.dll'
  : linux ? 'libsotto-gigaam-runtime.so' : 'libsotto-gigaam-runtime.dylib';

function git(args, capture = false) {
  return execFileSync('git', ['-C', source, ...args], {
    encoding: 'utf8', stdio: capture ? ['ignore', 'pipe', 'inherit'] : 'inherit',
  })?.trim();
}

function buildRuntime() {
  mkdirSync(source, { recursive: true });
  if (!existsSync(join(source, '.git'))) git(['init']);
  if (git(['status', '--porcelain'], true)) throw new Error(`Modified GigaAM runtime source at ${source}`);
  const head = spawnSync('git', ['-C', source, 'rev-parse', '--verify', '--quiet', 'HEAD'], { encoding: 'utf8' });
  if (head.error || ![0, 1].includes(head.status)) throw head.error ?? new Error(head.stderr);
  if (head.stdout.trim() !== revision) {
    git(['fetch', '--depth=1', url, revision]);
    git(['checkout', '--detach', revision]);
  }

  const env = { ...process.env };
  // Cargo's toolchain file selects the Whisper CPU baseline only.
  delete env.CMAKE_TOOLCHAIN_FILE;
  // The fork selects its Windows ONNX Runtime using the Visual Studio platform.
  // Let CMake pick the installed Visual Studio version.
  if (windows) delete env.CMAKE_GENERATOR;
  const cmake = (args) => execFileSync('cmake', args, { stdio: 'inherit', env });
  cmake([
    '-S', source, '-B', build,
    ...(windows ? ['-A', 'x64'] : ['-DCMAKE_POSITION_INDEPENDENT_CODE=ON']),
    // Match the app minimum. The fork defaults to 10.14, before std::filesystem.
    ...(process.platform === 'darwin' ? [
      '-DCMAKE_OSX_ARCHITECTURES=arm64',
      '-DCMAKE_OSX_DEPLOYMENT_TARGET=11.0',
    ] : []),
    `-DCMAKE_PROJECT_INCLUDE=${join(crate, 'native/gigaam/target.cmake')}`,
    '-DCMAKE_BUILD_TYPE=Release',
    `-DBUILD_SHARED_LIBS=${windows ? 'ON' : 'OFF'}`,
    '-DSHERPA_ONNX_USE_PRE_INSTALLED_ONNXRUNTIME_IF_AVAILABLE=OFF',
    '-DSHERPA_ONNX_ENABLE_TTS=OFF',
    '-DSHERPA_ONNX_ENABLE_SPEAKER_DIARIZATION=OFF',
    '-DSHERPA_ONNX_ENABLE_BINARY=OFF',
    '-DSHERPA_ONNX_ENABLE_PORTAUDIO=OFF',
    '-DSHERPA_ONNX_ENABLE_WEBSOCKET=OFF',
    '-DSHERPA_ONNX_ENABLE_C_API=OFF',
    '-DSHERPA_ONNX_BUILD_C_API_EXAMPLES=OFF',
  ]);
  cmake(['--build', build, '--config', 'Release', '--target', 'sotto-gigaam-runtime', '--parallel', linux ? '3' : '8']);
  return { library: readFileSync(join(build, 'sotto', filename)), notices: collectNotices() };
}

function stageFile(bytes, filename, directories) {
  for (const dir of directories) {
    mkdirSync(dir, { recursive: true });
    const dest = join(dir, filename);
    if (!existsSync(dest) || !bytes.equals(readFileSync(dest))) {
      // A test or dev process can still have the previous ELF file mapped.
      if (linux) {
        const temporary = `${dest}.${process.pid}.tmp`;
        writeFileSync(temporary, bytes, { flag: 'wx' });
        renameSync(temporary, dest);
      } else {
        writeFileSync(dest, bytes);
      }
    }
    console.log(`cargo:rerun-if-changed=${dest}`);
  }
}

function onnxNotice(filename, sha256) {
  if (windows) return readFileSync(join(build, '_deps/onnxruntime-src', filename), 'utf8');

  // The static archives omit notices. Use the source revision of ONNX Runtime 1.28.2.
  const revision = '33ca9628233dc8f002435e868d4c2e9f82766ca1';
  const path = join(cache, `onnxruntime-${revision}-${filename}`);
  const url = `https://raw.githubusercontent.com/csukuangfj/onnxruntime/${revision}/${filename}`;
  const cached = existsSync(path);
  const bytes = cached ? readFileSync(path) : execFileSync('curl', ['-fsSL', '--retry', '3', url]);
  if (createHash('sha256').update(bytes).digest('hex') !== sha256) {
    throw new Error(`Invalid ONNX Runtime notice checksum for ${filename}`);
  }
  if (!cached) writeFileSync(path, bytes);
  return bytes.toString('utf8');
}

function collectNotices() {
  const notices = [
    readFileSync(join(source, 'LICENSE'), 'utf8'),
    ...[
      'eigen-src/COPYING.README',
      'eigen-src/COPYING.MPL2',
      'eigen-src/COPYING.APACHE',
      'eigen-src/COPYING.BSD',
      'eigen-src/COPYING.MINPACK',
      'json-src/LICENSE.MIT',
      'kaldi_decoder-src/LICENSE',
      'kaldi_hmm_gmm-src/LICENSE',
      'kaldi_native_fbank-src/LICENSE',
      'kaldi_native_io-src/LICENSE',
      'kaldifst-src/LICENSE',
      'kissfft-src/COPYING',
      'kissfft-src/LICENSES/BSD-3-Clause',
      'openfst-src/COPYING',
      'simple-sentencepiece-src/LICENSE',
      'utf8proc-src/LICENSE.md',
    ].map((file) => `${file}\n\n${readFileSync(join(build, '_deps', file), 'utf8')}`),
    'ONNX Runtime',
    onnxNotice('LICENSE', '2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c'),
    onnxNotice('ThirdPartyNotices.txt', '0e07b95f3a8d6230037707c5c4a2b554d12c4cb67369669ac255635528ffcee2'),
  ].join('\n\n');
  return Buffer.from(notices);
}

if (linux) {
  const libraries = process.env.SHERPA_ONNX_LIB_DIR;
  const staging = join(crate, '.tauri-native/linux/x64');
  const hashes = readFileSync(join(root, 'scripts/linux-runtime.sha256'), 'utf8').trim().split(/\r?\n/);
  for (const name of ['libsherpa-onnx-c-api.so', 'libonnxruntime.so']) {
    const bytes = readFileSync(join(libraries, name));
    if (!hashes.includes(`${createHash('sha256').update(bytes).digest('hex')}  ${name}`)) {
      throw new Error(`Invalid Linux runtime checksum for ${name}`);
    }
    stageFile(bytes, name, [staging, join(profile, 'sotto-runtime')]);
  }
}

const staging = join(crate, '.tauri-native/gigaam');
const license = 'GIGAAM-RUNTIME-LICENSE.txt';
const stamp = join(staging, 'runtime.sha256');
// Only rust-ci opts in. Local builds and release packaging always use CMake.
const ciKey = process.env.GITHUB_ACTIONS === 'true' && process.env.PROFILE === 'debug'
  && process.env.SOTTO_CI_GIGAAM_KEY;

function fingerprint({ library, notices }) {
  return createHash('sha256').update(`${ciKey}:${target}:${library.length}:`)
    .update(library).update(notices).digest('hex');
}

function restoredRuntime() {
  if (!ciKey || !existsSync(stamp)) return;
  const binary = join(staging, filename);
  const notice = join(staging, license);
  if (!existsSync(binary) || !existsSync(notice)) return;
  const cached = { library: readFileSync(binary), notices: readFileSync(notice) };
  if (readFileSync(stamp, 'utf8') === fingerprint(cached)) return cached;
}

const restored = restoredRuntime();
const runtime = restored ?? buildRuntime();
stageFile(runtime.library, filename, [staging, profile, join(profile, 'deps'), join(profile, 'examples')]);
stageFile(runtime.notices, license, [staging, profile]);
if (ciKey && !restored) writeFileSync(stamp, fingerprint(runtime));
