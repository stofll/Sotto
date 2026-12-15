import { readFileSync } from 'node:fs';
import { join } from 'node:path';

export function nativeCacheKey(root) {
  // rust-cache still hashes the entire Cargo config for an exact match.
  // Its restore prefix only needs inputs that can affect the native build.
  const config = Bun.TOML.parse(readFileSync(join(root, '.cargo/config.toml'), 'utf8'));
  delete config.alias;
  const files = [
    'scripts/ggml-baseline.cmake',
    ...new Bun.Glob('scripts/whisper-*.cmake').scanSync(root),
    ...new Bun.Glob('desktop/src-tauri/native/whisper/*').scanSync(root),
  ].map(path => path.replaceAll('\\', '/')).sort();
  const inputs = files.map(path => [path, Bun.SHA256.hash(readFileSync(join(root, path)), 'hex')]);
  return Bun.SHA256.hash(JSON.stringify([config, inputs]), 'hex');
}

if (import.meta.main) console.log(`key=ggml-baseline-${nativeCacheKey(process.cwd())}`);
