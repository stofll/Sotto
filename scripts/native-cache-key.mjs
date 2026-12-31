import { readFileSync } from 'node:fs';
import { join } from 'node:path';

function hashInputs(root, config, files) {
  const paths = files.map(path => path.replaceAll('\\', '/')).sort();
  const inputs = paths.map(path => [path, Bun.SHA256.hash(readFileSync(join(root, path)), 'hex')]);
  return Bun.SHA256.hash(JSON.stringify([config, inputs]), 'hex');
}

export function nativeCacheKey(root) {
  // rust-cache still hashes the entire Cargo config for an exact match.
  // Its restore prefix only needs inputs that can affect the native build.
  const config = Bun.TOML.parse(readFileSync(join(root, '.cargo/config.toml'), 'utf8'));
  delete config.alias;
  return hashInputs(root, config, [
    'scripts/ggml-baseline.cmake',
    ...new Bun.Glob('scripts/whisper-*.cmake').scanSync(root),
    ...new Bun.Glob('desktop/src-tauri/native/whisper/*').scanSync(root),
  ]);
}

// The C++ adapter has no Cargo lockfile. Include the hosted toolchain image
// and every local input to the pinned fork, independently of the Rust cache.
export function gigaamCacheKey(root, env) {
  const image = [env.RUNNER_OS, env.RUNNER_ARCH, env.ImageOS, env.ImageVersion];
  return hashInputs(root, image, [
    '.cargo/config.toml',
    'desktop/src-tauri/build.rs',
    'scripts/build-gigaam-runtime.mjs',
    'scripts/native-components.json',
    'scripts/sherpa-runtime.lock',
    'scripts/linux-runtime.sha256',
    ...new Bun.Glob('desktop/src-tauri/native/gigaam/**/*').scanSync(root),
  ]);
}

if (import.meta.main) {
  console.log(`key=ggml-baseline-${nativeCacheKey(process.cwd())}`);
  if (process.argv.includes('--gigaam')) {
    console.log(`gigaam=gigaam-${gigaamCacheKey(process.cwd(), process.env)}`);
  }
}
