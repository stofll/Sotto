# Development

## Prerequisites

Develop and verify native behavior on the target OS. Versions are pinned in `rust-toolchain.toml` and `.bun-version`.

- **All platforms:** Rust stable, Bun (no separate Node.js needed; use `bun x --bun` for Node-shebang CLIs), CMake, LLVM/`libclang` (`LIBCLANG_PATH`).
- **Windows:** Visual Studio Build Tools 2022+ (`vcvars64.bat`), NSIS 3.x (`winget install NSIS.NSIS`), WebView2 runtime.
- **macOS:** Xcode Command Line Tools (`xcode-select --install`).
- **Linux x86_64 (glibc):** CMake 3.24+ (Ubuntu 22.04 needs newer CMake; see `.github/workflows/linux-packages.yml` for the exact apt list including WebKitGTK, ALSA, X11, and `libgtk-layer-shell-dev`), `git`, `curl`, `bzip2`, `shasum`.

## Run locally

From the repository root, `cargo xtask dev` and `cargo xtask build` wrap `bun run tauri dev/build` in `desktop/`, verifying the pinned Sherpa runtime before Cargo starts. Or run directly from `desktop/`:

```bash
bun install --frozen-lockfile
bun run tauri dev
```

- `bun run dev` runs the frontend server only (no HTTP backend fallback); use the [browser UI harness](ui-testing.md) for mocked states.
- Cargo automatically builds the GigaAM Multilingual v2 adapter on Windows x64, macOS arm64, and Linux x86_64.
- On macOS, `tauri dev` runs `target/debug/Sotto`, so Accessibility must be granted to your terminal app, not `/Applications/Sotto.app`. Ad-hoc rebuilds invalidate grants; reset with `tccutil reset Accessibility com.sotto.app` or use a stable local certificate below.
- On Windows, debug builds do not overwrite an installed copy's autostart entry.
- When updating Tauri, keep JS core/plugin packages synchronized with their Rust crate versions across `desktop/bun.lock`, `desktop/src-tauri/Cargo.lock`, and `desktop/setup/src-tauri/Cargo.lock`.

### Prepare native dependencies for direct Cargo checks

Plain `cargo test` / `cargo clippy` does not run Tauri's bundling hook. Build the frontend first (`bun run --cwd desktop build`), then set `SHERPA_ONNX_LIB_DIR` in the same shell (`.cargo/config.toml` intentionally fails direct Cargo builds if unset so `sherpa-onnx-sys` never downloads unverified binaries):

```powershell
# Windows PowerShell (from repo root, inside MSVC environment)
$env:SHERPA_ONNX_LIB_DIR = ./scripts/fetch-sherpa-runtime.ps1 -Target win-x64-shared
Set-Location desktop/src-tauri
cargo build --locked -p sherpa-onnx-sys
if (-not (Test-Path target/debug/sherpa-onnx-c-api.dll)) { cargo clean -p sherpa-onnx-sys; cargo build --locked -p sherpa-onnx-sys }
$env:TAURI_ENV_DEBUG = "true"
./prepare-native-libs.ps1
```

```sh
# Linux x86_64 (static archive is incompatible; use shared)
SHERPA_ONNX_LIB_DIR="$(sh scripts/fetch-sherpa-runtime.sh linux-x64-shared)" && export SHERPA_ONNX_LIB_DIR

# macOS arm64 (prefix with SOTTO_MAC_CPUINFO=1 to match release ONNX Runtime with UDOT)
SHERPA_ONNX_LIB_DIR="$(sh scripts/fetch-sherpa-runtime.sh osx-arm64-static)" && export SHERPA_ONNX_LIB_DIR
```

See [`.github/workflows/rust-ci.yml`](../.github/workflows/rust-ci.yml) for the authoritative preparation steps.

## Build the desktop app

- **Standard local bundle:** `cd desktop && bun run tauri build` (Linux: `bun run tauri build --ci --bundles deb,appimage -- --locked`).
- **Windows maintainer installer:** `bash scripts/build-installer.sh` (see [Release process](RELEASE.md#build-commands) and [Installers](installers.md)).
- **macOS DMG:** `sh scripts/build-dmg.sh desktop/src-tauri/target/release/bundle/macos/Sotto.app Sotto.dmg` (needs `uv`).

### Keep the macOS permissions across builds

Ad-hoc signatures identify an app by its code hash, resetting microphone and Accessibility grants on every rebuild. Create a local self-signed identity once (and back up its directory), then sign each built app:

```bash
python3 scripts/macos-signing.py init
bun run --cwd desktop tauri build --bundles app
python3 scripts/macos-signing.py sign desktop/src-tauri/target/release/bundle/macos/Sotto.app
```

Remove the stale Accessibility entry once and re-add the signed app; later builds signed with the same certificate retain permissions.

## Security boundaries

### Content Security Policy

`app.security.csp` in `desktop/src-tauri/tauri.conf.json` applies to both settings and overlay windows:

- `script-src 'self'` stays closed (no `'unsafe-inline'`, `'unsafe-eval'`, or external hosts). Treat any relaxation as a security change.
- `style-src 'self' 'unsafe-inline'` works in dev; packaged builds add Tauri nonces (which disable `'unsafe-inline'`), so dynamic stylesheets must copy `.nonce` (the property, not `getAttribute("nonce")`) from an existing style element.
- `connect-src 'self' ipc: http://ipc.localhost` confines windows to Tauri IPC; network access lives in Rust ([Privacy](privacy.md)).
- `img-src` allows `asset:`, `http://asset.localhost`, and `data:`; `media-src 'self' blob:` lets History play saved WAV bytes via blob URLs.

### Window capabilities

Every command must be registered in `generate_handler!`, listed in `APP_COMMANDS` (`desktop/src-tauri/build.rs`), and granted in the calling window's capability file under `desktop/src-tauri/capabilities/`. `desktop/src/bridge/window-capabilities.test.ts` fails on missing or unused grants. External links leave the app only via `open_url` (validated in Rust).

## Pinned GitHub Actions and dependency audits

- Every `uses:` in `.github/workflows/` and `.github/actions/` must be pinned to a full 40-char commit SHA with a trailing version comment (`static-gate` in `rust-ci.yml` enforces this). Resolve tags with `gh api repos/<owner>/<repo>/commits/<tag> --jq .sha`.
- Dependabot (`.github/dependabot.yml`) opens monthly minor/major PRs (excluding `sherpa-onnx` which moves with `scripts/sherpa-runtime.lock`, and holding React 19.3 while it adds ~30 kB to startup chunks).
- `.github/actions/dependency-audit` builds the pinned auditor in [scripts/dependency-audit](../scripts/dependency-audit/README.md) and runs on PRs and weekly (`security-audit.yml`). Justified ignores live in `desktop/src-tauri/.cargo/audit.toml`.
- `.github/workflows/sbom.yml` generates CycloneDX SBOMs (`--target all --all-features` for app Rust, `--target all` for setup Rust, plus npm) and attaches `Sotto-<tag>-metadata.zip` to release drafts.

## Interface translations

Russian source strings are the keys; English lives in `desktop/src/i18n/en.ts`, lazy locales in `desktop/src/i18n/locales/`, and native tray/backend messages in `desktop/src-tauri/src/ui_text/`. When changing keys, keep placeholders, API names, shortcuts, and replacement preview examples aligned across all catalogs, then run `bun run i18n:keys` and `bun run i18n:check` from `desktop/`.
