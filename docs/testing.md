# Testing

Run `bun install --frozen-lockfile` in `desktop/`. For `--all`, install the dependencies in `site/` the same way and make sure `sh` and `bash` are on `PATH`. On Windows put Git Bash ahead of the WSL launcher for this shell (`$env:PATH = "C:\Program Files\Git\bin;$env:PATH"`).

## Frontend and documentation checks

From the repository root, choose the checks you need.

```bash
cargo xtask check       # Desktop typecheck, lint, Vitest, i18n, build and bundle budgets
cargo xtask docs        # Documentation and repository hygiene only
cargo xtask check --all # Desktop checks plus setup, site, scripts and docs
```

Command definitions live in `xtask/src/main.rs`; bundle size budgets live in `desktop/check-bundle-size.mjs`; documentation and repo-hygiene checks live in `scripts/check-docs.mjs`. Never raise budgets merely to silence a failure.

## Rust checks

Build the frontend first (`desktop/dist` is read by Tauri) and prepare the verified Sherpa runtime per [Development](development.md#prepare-native-dependencies-for-direct-cargo-checks). Use CPU defaults unless testing a platform GPU feature:

```bash
cd desktop/src-tauri
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

The [`sotto` CLI](cli.md) builds under Cargo package `sottoctl` (`cargo test --locked -p sottoctl`). Run `bun run build:cli` from `desktop/` to stage `bin/sotto`.

[Rust CI](../.github/workflows/rust-ci.yml) and [UI tests](../.github/workflows/ui-tests.yml) run both matrices for app changes. [PR path checks](../scripts/check-pr-paths.mjs) skip unrelated builds for documentation, site and isolated test edits. Incomplete diffs trigger both matrices. Pushes to `main` warm the shared Cargo and GigaAM caches for native builds.

## Browser UI and script tests

- **Browser UI:** run the Python/Playwright suite in [Browser UI testing](ui-testing.md) for UI changes (`.github/workflows/ui-tests.yml` runs Chromium and WebKit in both dev and production modes).
- **Release & cache scripts (repo root):** `bun test --parallel=4 --timeout 30000 ./scripts/release-version.test.mjs ./scripts/check-release-changes.test.mjs ./scripts/check-prepared-release.test.mjs ./scripts/check-merged-pull-request.test.mjs ./scripts/native-cache-key.test.mjs ./scripts/check-ggml-baseline.test.mjs ./scripts/generate-native-inventory.test.mjs ./scripts/check-docs.test.mjs ./scripts/check-pr-paths.test.mjs` plus `sh scripts/check-version.sh` (use Git Bash on Windows) and `actionlint` for workflow edits.
- **Windows packaging:** `bun test --timeout 30000 ./scripts/build-portable.test.mjs ./scripts/build-windows-installer.test.mjs ./scripts/build-setup.test.mjs ./scripts/finalize-windows-updater.test.mjs` and `bun scripts/test-nsis-bundle.mjs`.
- **macOS DMG:** `uv run --locked --project scripts/macos-dmg python scripts/macos-dmg/test_dmg.py`.

## Prepared speech and real model tests

Ignored tests download checksum-verified weights and public speech fixtures into temporary directories. Run from `desktop/src-tauri` after native preparation:

```bash
cargo test --locked --test test_whisper_engine -- --ignored --nocapture      # Whisper tiny smoke
cargo test --locked --test test_sherpa_runtime -- --ignored --nocapture      # Sherpa offline + streaming smoke
cargo test --locked --test test_parakeet_streaming -- --ignored --nocapture  # Parakeet unified (~632 MB or SOTTO_TEST_PARAKEET_DIR)
cargo test --locked --test test_catalog_expansion -- --ignored --nocapture   # Set SOTTO_TEST_CATALOG_MODEL=<id> for one model
```

Additional opt-in suites: `test_gigaam_longform` (`SOTTO_TEST_GIGAAM_DIR`), `test_sherpa_longform` (`--release`, `SOTTO_TEST_MODELS_DIR`, optional `SOTTO_TEST_SHERPA_MODEL`), and `bun scripts/check-ggml-baseline.mjs desktop/src-tauri/target` after CMake toolchain edits.

For Linux packages and X11 input, CI runs `scripts/check-linux-input.sh` (isolated PulseAudio + Xvfb paste checks) and `scripts/check-linux-native-libs.sh` against the installed `.deb` or extracted `.AppImage` (`--appimage-extract`).

## Formatter corpus tests

`cargo test --locked --test formatter_corpus` runs [the formatter fixture](../desktop/src-tauri/tests/fixtures/formatter/cases.json) across the formatter, preview, delivery, and idempotency paths (also part of `cargo test --workspace`). For any correction change, add both a positive example and a similar valid/ambiguous example that must stay unchanged; never auto-regenerate expectations from implementation output.

Ignored corpus diagnostic runners (keep private transcription dumps outside the repo):

```bash
cd desktop/src-tauri
SOTTO_CORPUS=corpus.txt cargo test --locked --lib formatter::tests::collapse_over_corpus -- --ignored --nocapture
SOTTO_CORPUS=corpus.txt SOTTO_DICT=dict.txt cargo test --locked --lib formatter::custom_words_tests::dictionary_over_corpus -- --ignored --nocapture
SOTTO_CORPUS=corpus.txt SOTTO_FORMAT_CONFIG=cfg.json SOTTO_FORMATTED=out.jsonl cargo test --locked --lib formatter::tests::format_over_corpus -- --ignored --nocapture
```

## Native verification before release

Compiled builds and browser mocks never prove native audio, hotkeys, focus, clipboard, Accessibility, or installer behavior. Always test on each affected OS with isolated data (`SOTTO_DATA_DIR`, `SOTTO_MODELS_DIR`, `SOTTO_LOG_DIR`, or a disposable portable folder; on Linux use a separate test user — temporary `XDG_CONFIG_HOME` and `XDG_DATA_HOME` overrides still share Secret Service credentials and Wayland AppImage portal sessions) — never reset live user data.

Opt-in native hardware/window tests from `desktop/src-tauri` (run each in a separate invocation because Tauri allows one event loop per process):

- **Microphone capture (all OSes with mic):** `cargo test --locked --lib native_microphone_repeated_sessions_preserve_duration -- --ignored --nocapture`
- **Windows tray & hotkeys:** `language_changes_preserve_one_native_tray` and `native_hotkey_rebinding_preserves_ownership` (`cargo test --locked --lib <name> -- --ignored --nocapture`)
- **macOS title bar layout:** `cargo run --locked --example macos_window_layout`
- **VAD latency:** `cargo test --locked --release --lib vad::tests::analysis_latency -- --ignored --nocapture`

Manual pre-release checklist on packaged builds:

- Start/stop via global hotkey in toggle and push-to-talk modes; repeat after silence, cancellation, and recoverable failure.
- Cancel during capture, inference, and LLM processing; confirm nothing is pasted or saved as a completed entry.
- Test 44.1/48 kHz mics, disconnect recovery, and paste in native editors + browsers under Latin and Cyrillic layouts (on macOS verify Accessibility on the installed bundle; on Wayland verify Global Shortcuts and Remote Desktop portals on GNOME and KDE, plus overlay non-focus).
- Verify file transcription while an editor has focus: no auto-paste, no dictation history entry, and mutual exclusion with active dictation.
- Exercise Whisper, offline and streaming Sherpa, TinyASR, cloud STT/LLM fallbacks and supported GPU paths. For TinyASR, check a language pack switch and file transcription. On builds with live preview, compare an overlay with draft text against one without any live metrics and verify the full final pass. Report the exact OS, build, checks run, and any unverified areas.
