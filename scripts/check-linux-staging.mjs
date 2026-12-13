// Verify the target resolved by Tauri, including local Cargo configuration.
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

if (process.env.TAURI_ENV_TARGET_TRIPLE !== 'x86_64-unknown-linux-gnu') {
  throw new Error('Linux packages require x86_64-unknown-linux-gnu');
}
const hashes = readFileSync(new URL('./linux-runtime.sha256', import.meta.url), 'utf8');
for (const line of hashes.trim().split(/\r?\n/)) {
  const [expected, name] = line.split('  ');
  const path = new URL(`../desktop/src-tauri/.tauri-native/linux/x64/${name}`, import.meta.url);
  if (createHash('sha256').update(readFileSync(path)).digest('hex') !== expected) {
    throw new Error(`Invalid staged library: ${name}`);
  }
}
