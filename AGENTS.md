# Working in Sotto

Sotto is a local-first desktop speech-to-text app for Windows x64, macOS arm64, and Linux x86_64 (X11 and Wayland). A Tauri/Rust backend (`desktop/src-tauri/`) owns audio capture, local Whisper, Sherpa-ONNX and TinyASR engines, optional cloud STT/LLM adapters, clipboard/paste integration, settings, history, telemetry, and the `sottoctl` CLI; a React/TypeScript frontend (`desktop/src/`) renders the Settings and Overlay windows over a thin IPC bridge (`desktop/src/bridge/`).

Keep this file focused on durable product principles, traps, and workflow defaults; detailed guides live in `docs/`.

## Product priorities

1. **Responsive dictation path.** Hotkey → audio capture → local STT → optional formatting → predictable paste/copy. Never block the UI, inflate startup/overlay bundles, or add idle polling/redraws to lightweight windows.
2. **Local and private by default.** Local transcription is the core product; cloud STT and LLM formatting are strictly opt-in. Telemetry must stay within its typed allow-listed contract ([docs/telemetry.md](docs/telemetry.md)) and never include audio, transcripts, prompts, clipboard data, paths, hostnames, credentials, or raw errors.
3. **Simple systems over machinery.** Reuse existing code before adding parallel implementations. Solve the real constraint with the smallest obvious design, fight scope creep, and remove complexity when it obstructs the task.
4. **Honest verification.** Compiled builds, unit tests, and browser previews never prove native audio, hotkeys, focus, clipboard/paste, Accessibility, Wayland portals, or installers.

## Repository map

- `desktop/src/` — Settings (`index.html`, lazy onboarding) and Recording Overlay (`overlay.html`), with IPC in `bridge/`, shared UI primitives in `components/`, and design tokens in `styles.css`.
- `desktop/src-tauri/` — Rust workspace (app core, native OS integrations, `sottoctl` CLI).
- `xtask/` — Parallel check and dev runner (`cargo xtask check`, `cargo xtask dev`).
- `docs/` — Durable guides; open only the one relevant to your task ([platforms.md](docs/platforms.md), [architecture.md](docs/architecture.md), [privacy.md](docs/privacy.md), [telemetry.md](docs/telemetry.md), [models.md](docs/models.md), [RELEASE.md](docs/RELEASE.md)).

## Ways to hurt yourself

1. **Touching live user data.** Dev builds and git worktrees do not isolate app data. Never reset, overwrite, or migrate a live profile; set `SOTTO_DATA_DIR`, `SOTTO_MODELS_DIR`, and `SOTTO_LOG_DIR` before any manual run that writes state.
2. **Killing processes by pattern.** Never kill by matching a name or path. Stop only dev processes you started, by their tracked PID.
3. **Cargo footguns.** Reuse the default Cargo target dir (never create a per-task `CARGO_TARGET_DIR` inside the repo). Never run `cargo --all-features` (`gpu-vulkan` and `gpu-metal` are OS-specific; use CPU defaults unless testing that platform). On a clean checkout, run `bun run build` in `desktop/` before direct Cargo checks (and prep the Sherpa runtime on Windows).
4. **Bypassing guards or leaking state.** Never raise bundle (`desktop/check-bundle-size.mjs`) or doc (`scripts/check-docs.mjs`) budgets to silence a failure. Never commit credentials, recordings, local DBs, diagnostic dumps, or temporary reports. Preserve existing git changes.

## Hit every surface

The most common defect is a fix that works on the single path tested and breaks elsewhere. Check every affected surface:

- **Windows & flows:** Settings, Recording Overlay, native system tray, and File Transcription (must stay independent of focused-window paste and dictation history).
- **Platforms:** Windows x64, macOS arm64, and Linux x86_64 (X11 and Wayland portals/layer-shell); verify claims against [docs/platforms.md](docs/platforms.md).
- **Engines & states:** Local Whisper, Sherpa (offline and streaming), TinyASR (language packs and preview), and optional cloud providers; cover `start`, `stop`, `cancel`, `loading`, `empty`, `error`, and `retry` states.
- **UI consistency:** Reuse `desktop/src/styles.css` tokens and `desktop/src/components/` primitives (`Card`, `Modal`, etc.) instead of ad-hoc CSS. Verify dark/light themes, keyboard focus, and localization.

## Engineering, testing, and verification

- **Tests:** Add or update regression tests for behavior changes. Test observable behavior, invariants, and failure paths against real code with minimal mocks — avoid tests that only assert mock wiring or mirror implementation details.
- **Code & IPC:** Keep comments concise and focused on *why* (constraints, contracts), not *what*. When changing an IPC contract, update Rust, `desktop/src/bridge/`, and bridge tests together.
- **Language & i18n:** Write code, comments, commits, and PRs in English. UI localization is gettext-style (`desktop/src/i18n/`): `t("...")` calls use the Russian string as the lookup key, with translations in `desktop/src/i18n/en.ts` and `desktop/src/i18n/locales/*.json` (18 locales, verified by `i18n:check`).
- **Checks:** Run `cargo xtask check` from the repo root (`--all` adds Windows setup, `site/`, `scripts/` tests, and `docs gate`), which enforces typecheck, lint, unit + architectural tests (`desktop/src/architecture.test.ts`), i18n parity, bundle budgets, and doc/repo hygiene. For Rust edits, also run `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` in `desktop/src-tauri/`.
- **Reporting & docs:** Update public guides only when user-facing behavior, config, commands, platform support, or privacy changes. Site claims follow the latest stable release. Mark unreleased behavior in main-branch guides. Never open a PR unless asked. Report the exact checks run, their outcomes, and any unverified native behavior.
