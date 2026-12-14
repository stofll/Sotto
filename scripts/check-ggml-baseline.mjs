// Inspect generated CMake caches, not just the requested toolchain settings.
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, win32 } from 'node:path';

const root = process.argv[2];
if (!root) throw new Error('Usage: node scripts/check-ggml-baseline.mjs <cargo-target-dir>');

const expected = {
  GGML_NATIVE: 'OFF',
  GGML_AVX: 'ON',
  GGML_AVX2: 'ON',
  GGML_FMA: 'ON',
  GGML_F16C: 'ON',
  GGML_AVX_VNNI: 'OFF',
  GGML_AVX512: 'OFF',
  GGML_AVX512_VBMI: 'OFF',
  GGML_AVX512_VNNI: 'OFF',
  GGML_AVX512_BF16: 'OFF',
  GGML_AMX_TILE: 'OFF',
  GGML_AMX_INT8: 'OFF',
  GGML_AMX_BF16: 'OFF',
  GGML_CPU_ARM_ARCH: '',
};

let checked = 0;
function inspect(directory, depth = 0) {
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const path = join(directory, entry.name);
    if (entry.name === 'build') {
      for (const build of readdirSync(path, { withFileTypes: true })) {
        if (!build.isDirectory() || !build.name.startsWith('whisper-rs-sys-')) continue;
        const buildDir = join(path, build.name, 'out', 'build');
        const cache = join(buildDir, 'CMakeCache.txt');
        let text;
        try {
          text = readFileSync(cache, 'utf8');
        } catch (error) {
          if (error.code === 'ENOENT') continue; // Cargo's build-script executable directory.
          throw error;
        }
        const values = new Map([...text.matchAll(/^([^#/:=\r\n]+):[^=\r\n]+=(.*)\r?$/gm)]
          .map(([, key, value]) => [key, value.trim()]));
        for (const [key, value] of Object.entries(expected)) {
          if (values.get(key) !== value) {
            throw new Error(`${cache}: expected ${key}=${value}, got ${values.get(key) ?? '<missing>'}`);
          }
        }
        // cmake-rs strips /O flags for the Visual Studio generator; see ggml-baseline.cmake.
        if (values.get('CMAKE_GENERATOR')?.startsWith('Visual Studio')) {
          const config = (values.get('CMAKE_BUILD_TYPE') || 'Release').toUpperCase();
          for (const lang of ['C', 'CXX']) {
            const key = `CMAKE_${lang}_FLAGS_${config}`;
            if (!/(^|\s)[-/]O2(\s|$)/.test(values.get(key) ?? '')) {
              throw new Error(`${cache}: expected /O2 in ${key}, got ${values.get(key) ?? '<missing>'}`);
            }
          }
        }
        // Absolute includes can leak through __FILE__ even with Rust path remapping.
        const generated = join(buildDir, 'sotto-whisper.cpp');
        if (existsSync(generated)) {
          const source = readFileSync(generated, 'utf8');
          for (const [, header] of source.matchAll(/^\s*#\s*include\s*"([^"]+)"/gm)) {
            if (win32.isAbsolute(header)) throw new Error(`${generated}: absolute include in Whisper source`);
          }
        }
        console.log(`Verified Whisper CPU baseline: ${cache}`);
        checked++;
      }
    } else if (depth < 2 && !['deps', 'incremental', '.fingerprint'].includes(entry.name)) {
      inspect(path, depth + 1);
    }
  }
}
inspect(root);
if (!checked) throw new Error(`No compiled Whisper CMake cache found under ${root}`);
