#!/usr/bin/env node
// Prepare the pinned native runtime before Tauri can start Cargo build scripts.
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const repoFile = (path) => fileURLToPath(new URL(path, import.meta.url));
const args = process.argv.slice(2);
const env = { ...process.env };

// beforeBundleCommand also builds the CLI. TAURI_ENV_TARGET_TRIPLE includes
// the implicit host, which must keep Cargo's flat target/<profile> layout.
if (args[0] === 'build' || args[0] === 'bundle') {
  const { values } = parseArgs({
    args: args.slice(1), strict: false,
    options: { target: { type: 'string', short: 't' } },
  });
  const target = values.target ?? env.CARGO_BUILD_TARGET;
  if ((process.platform === 'linux' || target?.includes('-linux-')) &&
      (process.platform !== 'linux' || process.arch !== 'x64' ||
       !process.report.getReport().header.glibcVersionRuntime ||
       (target && target !== 'x86_64-unknown-linux-gnu'))) {
    console.error('Linux packaging requires an x86_64 glibc host and target.');
    process.exit(1);
  }
  if (typeof values.target === 'string' && values.target !== 'universal-apple-darwin') {
    env.CARGO_BUILD_TARGET = values.target;
  }
}

if (args[0] === 'dev' || args[0] === 'build') {
  let command;
  let fetchArgs;
  if (process.platform === 'win32' && process.arch === 'x64') {
    command = 'powershell.exe';
    // PowerShell 7's module search path can hide Windows PowerShell cmdlets.
    delete env.PSModulePath;
    env.SOTTO_SHERPA_FETCH_SCRIPT = repoFile('./fetch-sherpa-runtime.ps1');
    env.SOTTO_SHERPA_STAGE_SCRIPT = repoFile('../desktop/src-tauri/prepare-native-libs.ps1');
    fetchArgs = [
      '-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command',
      '$ErrorActionPreference = "Stop"; $OutputEncoding = [Console]::OutputEncoding = [Text.UTF8Encoding]::new(); '
      + '$libDir = & $env:SOTTO_SHERPA_FETCH_SCRIPT -Target win-x64-shared; '
      + '& $env:SOTTO_SHERPA_STAGE_SCRIPT -LibraryDirectory $libDir; $libDir',
    ];
  } else if (process.platform === 'darwin' && process.arch === 'arm64') {
    command = 'sh';
    fetchArgs = [repoFile('./fetch-sherpa-runtime.sh'), 'osx-arm64-static'];
  } else if (process.platform === 'linux' && process.arch === 'x64') {
    command = 'sh';
    fetchArgs = [repoFile('./fetch-sherpa-runtime.sh'), 'linux-x64-shared'];
  } else if (process.platform !== 'linux') {
    console.error(`No verified Sherpa runtime is pinned for ${process.platform}/${process.arch}`);
    process.exit(1);
  }

  if (command) {
    const fetched = spawnSync(command, fetchArgs, { env, encoding: 'utf8' });
    if (fetched.stderr) process.stderr.write(fetched.stderr);
    if (fetched.error || fetched.status !== 0) {
      console.error(fetched.error ?? `Sherpa runtime preparation failed (${fetched.status})`);
      process.exit(1);
    }
    const lines = fetched.stdout.trim().split(/\r?\n/);
    const libDir = lines.at(-1);
    if (!libDir) {
      console.error('Sherpa runtime preparation returned no library directory');
      process.exit(1);
    }
    for (const message of lines.slice(0, -1)) process.stdout.write(`${message}\n`);
    env.SHERPA_ONNX_LIB_DIR = libDir;
  }
}

const tauri = repoFile('../desktop/node_modules/@tauri-apps/cli/tauri.js');
const result = spawnSync(process.execPath, [tauri, ...args], { env, stdio: 'inherit' });
if (result.error) {
  console.error(result.error);
  process.exit(1);
}
process.exit(result.status ?? 1);
