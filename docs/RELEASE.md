# Release Process

> **Maintainer runbook.** Where this document and `.github/workflows/release.yml` or `.github/workflows/prepare-release.yml` disagree, the workflows are authoritative. Track each release with [`.github/ISSUE_TEMPLATE/release-checklist.md`](../.github/ISSUE_TEMPLATE/release-checklist.md).

## Pre-release

Run the checks in [Testing](testing.md) and verify affected platforms. Do not commit signing keys, updater private keys, provider keys, or telemetry secrets; keep them in protected CI secrets.

### CPU instruction baseline

Whisper's ggml CPU backend compiles with AVX2, FMA, and F16C on x86-64 (AVX-512, AVX-VNNI, and AMX disabled), including in GPU builds. `.cargo/config.toml` points to `scripts/ggml-baseline.cmake`, which also restores MSVC `/O2` flags that `cmake-rs` drops on Visual Studio generators (without `/O2`, Windows Whisper inference is ~10× slower).

Do not override `CMAKE_TOOLCHAIN_FILE` for distributed binaries unless the replacement preserves this baseline. After editing a CMake toolchain file, run `cargo clean -p whisper-rs-sys` (and `--release` for release builds), because Cargo does not track CMake toolchain edits. Verify compiled caches with `bun scripts/check-ggml-baseline.mjs <cargo-target-dir>`.

### 1. Prepare the version in GitHub Actions

Keep application versions unchanged during normal development. **Prepare Release** (`.github/workflows/prepare-release.yml`) runs from `main` every Monday and Thursday at 18:00 UTC (21:00 MSK) to cut a `-beta.N` when application or build files changed since the latest tag (ignoring `site/`, `docs/`, and root Markdown). For a stable release or manual beta, run **Actions → Prepare Release → Run workflow** on `main` and pick `stable`/`beta`, `patch`/`minor`/`major`, or an exact base version (no `v` prefix).

Prepare Release reuses green Rust CI and UI test results from a merged PR with an identical tree, or runs both workflows against the pinned commit. It updates `desktop/src-tauri/Cargo.toml`, `desktop/src-tauri/Cargo.lock`, `desktop/package.json`, and `desktop/src-tauri/Info.plist` together (`scripts/check-version.sh` enforces parity), commits with a `Release-Preparation` trailer, and pushes the commit and tag atomically via the release GitHub App, which triggers `release.yml`.

**GitHub App permissions (one-time setup):** create a private GitHub App installed only on Sotto with **Contents: Read and write**, store its ID in variable `RELEASE_APP_ID` and PEM key in secret `RELEASE_APP_PRIVATE_KEY`, and add it to the `main` PR/checks ruleset bypass list (**Always allow**). Keep force-push and branch-deletion prohibitions in a separate ruleset with no bypass actors. Never call `release.yml` directly from `prepare-release.yml` — the App's tag push triggers it once.

**Failures and retries:** if source CI fails, fix on `main` and rerun. Never force-push or re-tag a published version. For transient failures after tagging, rerun failed jobs or manually dispatch **Release** against the existing tag. Note that GitHub disables scheduled workflows after 60 days of repository inactivity.

### Code signing checklist

| Signature | Purpose | Secrets / location | Status |
| --- | --- | --- | --- |
| **minisign** (updater) | Verifies update integrity and signed version | `TAURI_SIGNING_PRIVATE_KEY` (`pubkey` in `tauri.conf.json`) | Active |
| **codesign** (macOS) | Preserves TCC microphone & Accessibility grants across updates | `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY` (plus `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` for Developer ID notarization) | Active when secrets set |
| **Authenticode** (Windows) | Establishes publisher identity (silences SmartScreen) | `WINDOWS_CERT_BASE64`, `WINDOWS_CERT_PASSWORD` | Not configured |

Without a consistent macOS certificate, ad-hoc signing changes the code hash every release and resets TCC grants while Accessibility still appears toggled on. Even a backed-up self-signed certificate from `scripts/macos-signing.py` preserves permissions across updates; Developer ID + notarization removes Gatekeeper warnings. On Windows, EV certificates no longer grant instant SmartScreen trust and OV keys require a cloud HSM. Until publisher certs are configured, users verify downloads via [Verifying a download](verifying-downloads.md).

### Bundled command line

`beforeBundleCommand` hooks build `sotto` (`scripts/build-cli.mjs --bundle`): `bin/sotto.exe` on Windows and a signed `Contents/Helpers/sotto` inside `Sotto.app` on macOS. On a clean test account, verify [command discovery](cli.md#use-the-installed-command), Windows `PATH` cleanup on move/uninstall, and `codesign --verify --deep --strict /Applications/Sotto.app` on macOS.

For Windows setup, NSIS template edits, and macOS DMG rules, see [Installers](installers.md).

## Updater keys (one-time setup)

Generated via `bun x --bun tauri signer generate -w ~/.tauri/sotto.key`. Public key lives in `desktop/src-tauri/tauri.conf.json` (`plugins.updater.pubkey`); private key lives in secret `TAURI_SIGNING_PRIVATE_KEY` (and password in `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`). Back up the private key securely — losing it breaks in-app updates for all installed copies.

The updater enforces `requireSignedVersion` (manifest version must match the signature's trusted comment). Manual signing must pass `tauri signer sign --app-version <version> <artifact>`.

## Build details

### Tag format

Automated releases use `vX.Y.Z` (stable) or `vX.Y.Z-beta.N` (beta, marked as GitHub prerelease). The in-app beta channel offers only `-beta.N` tags. Never convert a published beta into stable by unchecking prerelease — cut a separate stable tag.

### Telemetry ingest token

Release builds embed the public PostHog ingest key at compile time (`option_env!`). A binary built without it sends nothing.

- **CI:** `release.yml` passes the `SOTTO_POSTHOG_API_KEY` secret to Windows, macOS and the reusable Linux workflow. Windows and macOS have no build-time guard.
- **Linux:** release and manual package builds require the token and check the compiled binary before uploading the `.deb` and AppImage. PR builds omit the token. Package smoke tests disable telemetry in their temporary profiles.
- **Local (`scripts/build-installer.sh`):** reads `~/.tauri/sotto-posthog.key` (override with `SOTTO_POSTHOG_KEY_PATH` or `SOTTO_POSTHOG_API_KEY`), refuses to build if missing, and checks the built binary for the ingest host. Pass `SOTTO_ALLOW_NO_TELEMETRY=1` to waive both.

Never use a personal or administrative PostHog key. See [Telemetry](telemetry.md).

### Build paths

Release binaries must not leak developer paths (`rustc` `file!()` via `--remap-path-prefix`, MSVC `__FILE__` by building outside the checkout). `scripts/build-installer.sh` builds in `<drive>:/sotto-build` (`SOTTO_BUILD_DIR` override), stages verified Sherpa DLLs, and verifies the binary with `python scripts/check-build-paths.py <path-to-exe>` (also run in `release.yml` before publication).

### Build commands

```bash
# Windows maintainer build (Git Bash; sets signing, telemetry, and clean target dir)
bash scripts/build-installer.sh

# macOS arm64
cd desktop && bun run tauri build --bundles app --target aarch64-apple-darwin && cd ..
sh scripts/build-dmg.sh desktop/src-tauri/target/aarch64-apple-darwin/release/bundle/macos/Sotto.app Sotto_X.Y.Z_aarch64.dmg
```

## Publish

`release.yml` creates a **draft** release, attaches Windows, macOS, Linux packages, `latest.json`, `Sotto-<tag>-metadata.zip`, and `SHA256SUMS.txt`.

1. Verify all [Draft contents](#draft-contents) are present (never hand-upload missing CI jobs; fix and rebuild).
2. Install and smoke-test each target natively (audio, hotkeys, clipboard, model load, update path).
3. Write the user-facing release body using the [What's New template](#whats-new-template). Keep beta releases flagged as prerelease.
4. Publish the draft. For installed Windows and macOS builds, stable updates read `releases/latest/download/latest.json`; beta updates query the GitHub Releases API (falling back to the Atom feed when rate-limited).

5. Check both [site locales](../site/README.md) against the latest stable tag. Verify all platform downloads, live model filters, FAQ and `llms.txt`. A prerelease must leave stable claims unchanged. When a feature ships, retire its development-only note in the README and guides.

### Draft contents

| Asset | Purpose |
| --- | --- |
| `Sotto_X.Y.Z_aarch64.dmg` | macOS arm64 installer |
| `Sotto_X.Y.Z_aarch64.app.tar.gz` + `.sig` | macOS updater artifact |
| `Sotto-vX.Y.Z-windows-x64-setup.exe` | Main Windows installer and updater artifact |
| `Sotto-<tag>-windows-x64-fallback.zip` | Standard NSIS fallback + detached signatures for both Windows installers |
| `Sotto-<tag>-windows-x64-portable.zip` | Windows portable build (manual updates) |
| `latest.json` | Windows and macOS only (Windows entries finalized in `checksums` job) |
| `Sotto-<tag>-metadata.zip` | CycloneDX SBOMs (app, setup, npm), license reports, and `native-components.json` |
| `Sotto_X.Y.Z_amd64.deb` and `Sotto_X.Y.Z_amd64.AppImage` | Linux x86_64 packages, manual updates |
| `SHA256SUMS.txt` | Checksums over the draft's actual uploaded assets |

### What's New template

Write release notes in English. The GitHub release body is rendered directly in Sotto's update and post-update "What's new" dialogs (images and raw HTML are inert). Open each bullet with a bold sentence ending in a period — the update dialog shows only that sentence and links full details to GitHub. Remove empty sections and comments before publishing.

```markdown
<!-- Briefly describe the main benefit of this release. -->

## New and improved

- **[Name the improvement in one sentence.]** [Describe where to use it.]

## Fixed

- **[Name the fix in one sentence.]** [Describe the affected scenario and the corrected behavior.]

## Update notes

<!-- Keep only if there are required actions, compatibility changes, or known limitations. -->

[Full changelog](https://github.com/stofll/Sotto/compare/PREVIOUS_TAG...CURRENT_TAG)
```

## Rollback procedure

1. Mark the bad stable release as a **pre-release** (or delete it; for a bad beta, delete or unpublish it). GitHub immediately moves `releases/latest` back to the previous stable release and its `latest.json`.
2. Users who have not updated yet stop seeing the bad release.
3. Already-updated users are never auto-downgraded: either ship a `vX.Y.Z+1` revert release (preferred) or point affected users to the previous installer.

Never re-tag a published version: installed clients cache release notes by version string.
