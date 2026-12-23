# Testing

Run `bun install --frozen-lockfile` in `desktop/`, then `cargo xtask check` from the repository root to run the frontend checks in parallel. Run `cargo test --locked --manifest-path xtask/Cargo.toml` to test the runner itself.

To include the Windows setup frontend, the site and tests under `scripts/`, also run `bun install --frozen-lockfile` in `site/` and make sure `sh` is on `PATH`. Then run `cargo xtask check --all` from the repository root.

To run the individual checks, start at the repository root and use the following commands.

```bash
cd desktop
bun install --frozen-lockfile
bun x --bun tsgo --noEmit
bun x --bun tsgo --noEmit -p ../tests/ui/tsconfig.json
bun run lint
bun run test
bun run i18n:check
bun run build
bun run bundle:check
```

`bun run bundle:check` reads the built `dist/` and compares each window's startup JavaScript against a budget declared in `desktop/check-bundle-size.mjs`. Vite's own 500 kB notice only warns; this step fails.

Raising a budget is a deliberate decision, not a way to make the check quiet.

Run the Rust checks from the repository root:

```bash
cd desktop/src-tauri
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Build the frontend before Cargo checks: Tauri reads `desktop/dist`. On Windows x64, macOS arm64 and Linux x86_64, prepare the verified Sherpa runtime before direct Cargo commands using the steps in [Development](development.md) and [Rust CI](../.github/workflows/rust-ci.yml); plain Cargo does not run the bundling hook. Use CPU defaults unless testing the appropriate platform's GPU feature.

The [`sotto` CLI](cli.md) uses the internal Cargo target `sottoctl` to avoid overwriting the desktop executable on case-insensitive filesystems. Run `cargo test --locked -p sottoctl` for its integration tests with synthetic profiles and temporary databases. From `desktop/`, `bun run build:cli` stages the public executable in a separate `bin` folder. PR CI runs that executable with `--version` on all three platforms.

CI runs formatting once on Linux and Clippy on Linux, Windows, and macOS so platform-specific code is also linted. The CI workflow is authoritative for the operating-system matrix. Run relevant checks locally before a pull request; CI repeats them on clean runners. Local success does not replace CI, and CI does not replace native verification.

All changes to `main` go through pull requests. Rust CI runs its full checks on PRs and manual dispatches; after a merge, it only prepares native dependencies, builds the frontend, Rust application and test targets, and runs Clippy to warm the shared Cargo cache on all three operating systems. Clippy runs there because its dependency artifacts differ from a build's, and without them every PR re-checks all dependencies. Apart from the Windows setup check, push runs do not execute tests, download speech models, or repeat format and audit checks.

PRs read the Cargo cache and only runs on `main` save it. Pushes and PRs confined to `site/` skip the application checks.

[The native cache key](../scripts/native-cache-key.mjs) lets CI restore dependencies across Cargo alias edits. Changes to other Cargo settings, the Whisper toolchain, CMake patches or native Whisper inputs invalidate that restore prefix. The cache action still includes the full Cargo configuration in its exact key. Run `bun test ./scripts/native-cache-key.test.mjs` after changing those rules.

A verified version-only push from Prepare Release skips the cache builds because its source checks already populated the cache. Push builds are named `Build shared cache`; PR and preparation checks retain `Build + test`. Release also reuses the successful preparation's UI tests after verifying the version-only diff; missing proof falls back to the ordinary checks.

## Browser UI tests

Run the Python/Playwright suite for UI changes. [Browser UI testing](ui-testing.md) documents setup, focused commands, test boundaries and failure artifacts; `.github/workflows/ui-tests.yml` runs Chromium and WebKit on pull requests. Keep the existing frontend checks above: browser tests complement their logic, IPC-contract, i18n and bundle checks.

## Release automation

Run `bun test --parallel=4 --timeout 30000 ./scripts/release-version.test.mjs ./scripts/check-release-changes.test.mjs ./scripts/check-prepared-release.test.mjs ./scripts/check-merged-pull-request.test.mjs` from the repository root when changing version preparation, scheduled release eligibility or reuse of source checks. These tests use temporary Git repositories, metadata copies and simulated GitHub API responses; they do not bump the working copy, push tags, or launch the application. PR CI also runs them and checks version consistency with `sh scripts/check-version.sh`.

On Windows, run these release tests from Git Bash or put Git for Windows' `bin` directory on `PATH`: the tests invoke `sh` to check version consistency.

Validate workflow edits with `actionlint`. A local pass cannot verify GitHub repository permissions, the release App’s bypass permission, or signed artifact publication; those require a real Prepare Release run after the workflow is merged.

For Windows packaging changes, run `bun test --timeout 30000 ./scripts/build-portable.test.mjs ./scripts/build-windows-installer.test.mjs ./scripts/build-setup.test.mjs ./scripts/finalize-windows-updater.test.mjs` on Windows. Temporary fixtures verify the portable ZIP, native preparation order, cache recovery and failure handling.

Also run `bun scripts/test-nsis-bundle.mjs` on Windows. It compiles the production NSIS template with and without an explicit target and checks CLI registration retries, relocation, ownership conflicts and removal. A temporary INI file and a stand-in executable let it exercise these cases, shortcut options and silent update arguments without registering Sotto or changing the user's `PATH`.

On macOS, PR CI builds a debug app, checks its nested signature and runs the bundled CLI. Unix tests exercise link creation in temporary directories. See [release checks](RELEASE.md#bundled-command-line) for manual verification on test accounts.

Run `bun test --timeout 30000 ./scripts/generate-native-inventory.test.mjs` when changing native dependency inventory or its locks. On macOS this also checks preparation of both Apple Silicon runtimes, corruption handling and switching back to the standard library using local test archives.

## Prepared speech and real models

Every PR runs deterministic tests without speech downloads, plus an explicitly selected real Whisper CPU smoke test on Windows, macOS and Linux. All three also run the Sherpa smoke test. Linux additionally runs the catalog test with `SOTTO_TEST_CATALOG_MODEL=gigaam-multilingual-v2` to exercise the adapter on public speech. The ignored marker keeps network/model downloads out of an ordinary local `cargo test`; the CI commands explicitly include those tests.

Whisper uses the repository's portable [CPU instruction baseline](RELEASE.md#cpu-instruction-baseline), including in GPU builds. CI cache keys include its configuration. When adopting or changing that baseline in an existing local build directory, run `cargo clean -p whisper-rs-sys` before rebuilding (also `cargo clean --release -p whisper-rs-sys` for release builds): Cargo does not track edits inside the CMake toolchain file. From the repository root, run `bun scripts/check-ggml-baseline.mjs desktop/src-tauri/target/debug` to check the compiled debug baseline, or pass the full target directory to check all compiled profiles. Test the benchmark's argument validation with `cargo test --locked --example model_benchmark` from `desktop/src-tauri`.

Reproduce the model tests locally from `desktop/src-tauri` when changing capture, resampling, model loading or inference:

```bash
cargo test --locked --test test_whisper_engine -- --ignored --nocapture
cargo test --locked --test test_sherpa_runtime -- --ignored --nocapture
```

Linux Rust CI runs `scripts/check-linux-input.sh` with a compiled library test binary as a non-root user in an environment without /dev/snd. It starts an isolated PulseAudio null sink, runs ten one-second capture sessions, and verifies automatic paste with and without Enter in the US layout. A Russian-only layout must receive neither paste nor Enter. The test also checks the physical right modifiers on a German keymap and bounds a read from a suspended clipboard owner. It also replaces the clipboard while Ctrl is held and checks that neither paste nor Enter reaches the editor. Reproduce it from `desktop/src-tauri` after native preparation with the command in the Linux input step of [Rust CI](../.github/workflows/rust-ci.yml).

For Wayland, confirm the portal's assigned shortcut, release during hold mode, refusal and retry, and cancellation before decoding. Check paste into a native Wayland editor with and without keyboard permission and after revocation. Verify that the recording overlay never takes focus.

Run GNOME Shell with Mutter and KDE with KWin in separate Wayland sessions with their own D-Bus buses and matching portal backends. Test a fresh profile and a returning one. Launch the installed package directly outside a desktop launcher. Test AppImage separately with the Debian package absent. Confirm the permission dialog appears above Settings and identifies Sotto.

Use a native Wayland editor. Hold the shortcut past the keyboard repeat delay for at least ten seconds. Expect one capture and one delivery. Release Ctrl before the main key as well as after it. Repeat in toggle mode, change the shortcut, and check that only the new combination works, including after a restart. Confirm denial and retry in the real permission dialogs. On GNOME check clipboard transfer through XWayland as well.

On a desktop without Global Shortcuts, bind the [running-instance commands](platforms.md#wayland) and repeat the toggle and cancel checks.

For Linux package checks, run `bash scripts/check-linux-native-libs.sh /usr` after installing the Debian package in an isolated environment. For AppImage, run the file with `--appimage-extract` in a fresh directory, then run the same check with the absolute path to `squashfs-root/usr`. It loads the packaged adapter and checks its API, notices and native dependencies. Verify both packages on a real desktop with a streaming model and GigaAM Multilingual v2, including cancel and retry.

After changing the Parakeet unified export, run `cargo test --locked --test test_parakeet_streaming -- --ignored --nocapture`. This separate test downloads approximately 632 MB into a temporary directory, or copies weights from `SOTTO_TEST_PARAKEET_DIR` when supplied; both paths verify the catalog hashes. It checks repeated full-file recognition, chunked input, final words and reset on public English speech.

These tests download verified weights into isolated temporary directories. Their public speech fixtures are pinned by source revision and SHA-256 in the test sources. Whisper tiny checks two recognizable English phrases from the upstream JFK sample and repeated inference with the same state. Sherpa checks loading, silence, reset/reload and the final word of a Russian streaming sample. These are inference regressions, not a broad accuracy benchmark or the full hotkey-to-paste flow.

For GigaAM segmentation, set `SOTTO_TEST_GIGAAM_DIR` to an installed GigaAM bundle and run `cargo test --locked --test test_gigaam_longform -- --ignored --nocapture`. The test copies and verifies the model in a temporary directory, downloads a checksum-pinned public Russian sample, and checks short-input parity, twelve repeated phrases across fragment boundaries, cancellation and reuse. It does not read or save user recordings. Continuous speech without clear pauses still needs separate accuracy evaluation on representative audio.

For Parakeet Ultra, GigaAM v4, GigaAM Multilingual, Multilingual Large, Multilingual v2 and Qwen3, run `cargo test --locked --test test_catalog_expansion -- --ignored --nocapture`. It downloads the bundles into an isolated temporary directory, or copies them from `SOTTO_TEST_CATALOG_DIR`, and verifies all hashes. Set `SOTTO_TEST_CATALOG_MODEL` to one catalog ID to test just that model.

The test covers prepared Russian and English speech, long-input boundaries, cancellation and reload. Multilingual v2 and Qwen3 check distinct phrases before and after a long pause. The other models check repeated phrases. Qwen3 also checks tokenizer integrity, large dictionaries and silence.

For the other Sherpa models — Parakeet TDT, Ultra again with its two-minute fragments, Zipformer, Nemotron, Parakeet unified, Canary, Moonshine, SenseVoice and Omnilingual — set `SOTTO_TEST_MODELS_DIR` to a directory holding all eleven verified bundles (about 5 GB; the model benchmark cache in `target/model-benchmark/models` works) and run `cargo test --release --locked --test test_sherpa_longform -- --ignored --nocapture`. The directory is read in place; set `SOTTO_TEST_SHERPA_MODEL` to one catalog ID to test just that model. The test checks twelve repetitions of a public Russian or English sample through the fragmented offline path or a single streaming pass, cancellation, and short-input parity afterwards. It is not an accuracy benchmark.

## Formatter corpus tests

`cargo test --locked --test formatter_corpus` runs the reviewed synthetic examples in [the formatter fixture](../desktop/src-tauri/tests/fixtures/formatter/cases.json). Each case declares its input, settings, expected output and category. The test checks the full formatter, preview, dictation/file delivery and repeated processing. A separate delivery expectation covers intentional differences such as restoring raw text after incidental empty cleanup; a case may explicitly opt out of repeated-processing checks when its configured replacement produces a result that later cleanup can change. This corpus also runs in the ordinary Cargo test suite.

For a correction change, add both an example that should be corrected and a similar valid or ambiguous example that must be preserved. Include interaction cases for replacement modes, technical text and language settings rather than testing only one step. Review expected outputs as product behavior; do not regenerate them from the implementation. Ordinary vocabulary, term dictionaries, replacement rules and deletion rules have different purposes and need separate categories, even though they share the same pipeline.

Two ignored tests run the formatter over a dump of real transcriptions instead of hand-written cases: `collapse_over_corpus` reports how often the filler cleanup rewrites a line, and `dictionary_over_corpus` reports what a term list does to the same text. Both need a corpus file with one transcription per line, supplied through `SOTTO_CORPUS`, and the dictionary test also needs a term list through `SOTTO_DICT`, one term per line. They print the changed lines and a summary, and assert nothing: the result is a stability rate to read, not a pass/fail threshold, which is why they stay out of ordinary runs.

```bash
cd desktop/src-tauri
SOTTO_CORPUS=corpus.txt cargo test --locked --lib formatter::tests::collapse_over_corpus -- --ignored --nocapture
SOTTO_CORPUS=corpus.txt SOTTO_DICT=dict.txt cargo test --locked --lib formatter::custom_words_tests::dictionary_over_corpus -- --ignored --nocapture
```

Keep a user's transcription dump out of the repository: place the corpus outside the working tree, and if a case has to be committed, reduce it to a synthetic fixture.

To compare the complete local pipeline, run `cargo test --locked --lib formatter::tests::format_over_corpus -- --ignored --nocapture` with `SOTTO_CORPUS`, `SOTTO_FORMAT_CONFIG` (a JSON file containing only language and formatting settings), and `SOTTO_FORMATTED` (a new output path). The test writes one JSON string per input line, reports first-pass, median and maximum elapsed times, and refuses to overwrite an existing output file. Keep all three files outside the repository and review the changes against the input; timings and changed-line counts alone do not establish correction accuracy.

When expanding accuracy coverage, use a reviewed corpus with expected transcripts and explicit word-error tolerances per model/language. Include silence, short speech, noise and trailing speech. Keep this separate from deterministic timeout, cancellation and lifecycle tests so a recognition-quality change cannot hide a broken session transition.

## Native verification before release

On a macOS desktop, run `cargo run --locked --example macos_window_layout` after native dependency preparation to verify the three system buttons against the settings title bar before and after resizing. The check opens an isolated blank Tauri window without application setup, plugins or user data. Check sidebar collapse, dragging, minimizing and full screen separately in the packaged app.

Run `uv run --locked --project scripts/macos-dmg python scripts/macos-dmg/test_dmg.py` on macOS for disk image changes. It builds and mounts a temporary DMG containing a signed synthetic app, checks Finder layout metadata and artwork visibility, and verifies that packaging preserves the app signature. It does not install or launch the application; visual Finder checks remain required.

On a Windows desktop session, run `cargo test --locked --lib language_changes_preserve_one_native_tray -- --ignored --nocapture` from `desktop/src-tauri` after native runtime preparation. It creates a tray in a minimal Tauri application, checks that its menu has only **Quit**, switches through every supported interface language, and checks that the original native tray resource survives without duplicates. It creates no application windows, loads no application plugins, and never opens configuration, history, recordings or models. This opt-in test requires a native desktop; browser mocks cannot verify icon ownership. In a packaged Windows application, check that left-click opens Settings on the tab left open, right-click shows only **Quit** in the native menu, and **Quit** closes the app. On macOS, check the translated native menu labels and left-click opening Settings without switching tabs.

Run `cargo test --locked --lib native_hotkey_rebinding_preserves_ownership -- --ignored --nocapture` separately to check Windows shortcut ownership. This isolated app loads only the shortcut plugin, temporarily registers Ctrl+Alt+Shift+F23/F24, checks aliases, replacement, invalid settings and reacquisition, and releases its own shortcuts on exit. It sends no key presses and opens no microphone or application data. A conflicting external shortcut fails the test instead of unregistering another application's binding. Use separate Cargo invocations for these native tests because Tauri permits only one event loop per process; neither test verifies real hotkey-to-paste delivery.

Changes to microphone capture, global shortcuts, clipboard behavior, installers, or model loading require checks on each affected OS with a packaged application. Establish where configuration, history, recordings and models will be stored before launching it, and isolate test data from the developer's live data. Never reset live data to prepare a test.

For capture or audio-dependency changes, also run the native recorder regression on each affected OS with an available microphone and microphone permission:

```bash
cd desktop/src-tauri
cargo test --locked --lib native_microphone_repeated_sessions_preserve_duration -- --ignored --nocapture
```

This records five short sessions with the system default microphone, then five with the same device explicitly selected through enumeration. It checks PCM duration against elapsed time and verifies that callbacks release their buffers after stop. Audio stays in memory; the test does not load app configuration, save recordings, transcribe, or write history.

It is opt-in because ordinary CI runners do not guarantee a microphone or permission; a skipped hardware test is not evidence of correct capture. Synthetic PCM and prepared-speech inference tests cannot verify native stream teardown.

- Start/stop through the hotkey, in toggle and push-to-talk modes. Repeat immediately after silence, cancellation and a recoverable failure.
- Cancel during capture, inference and optional LLM processing. Verify that cancelled text is neither inserted nor written as a successful history entry.
- Test 44.1 kHz and 48 kHz input where available, microphone disconnect and device-open failure. Verify the next recording still works.
- Verify paste in a native text editor and a browser input, with Latin and Cyrillic layouts. Test held/released hotkey modifiers, focus changes, clipboard-only mode and manual paste after an automatic-paste failure. On macOS this requires Accessibility access for the actual installed build.
- Transcribe a file while an editable field is focused: no automatic paste or dictation history entry. Competing microphone/file jobs must be refused without interrupting the active job.
- Exercise local Whisper and supported Sherpa models, configured cloud STT and optional LLM formatting. Verify timeout/error fallback with a controlled endpoint. Check packaged GPU inference on the applicable release target.

Record the OS, application build, cases actually run and limitations. A compile/test pass on Windows is not evidence that macOS focus, Accessibility or key injection works.

Local logs include capture queue/stream-ready/first-callback durations, stop queue/native-stop/processing-notice/preparation durations, and delivery database/queue/paste durations. These timing records contain no audio or transcript. Compare the same device, model and cold/warm state when investigating latency; the first-callback timer starts around stream construction, while stream-ready is measured from the start request.

The stop worker emits `recording-stopped` after successful nonempty native capture teardown and before recording-save hooks, config loading, VAD and cloud request preparation. `processing_notice_ms` measures stop submission to that backend event, not frontend paint; `prepare_ms` covers the following preparation work. Cancellation is observed between detector frames without changing the input grid, speech threshold, padding or no-detection fallback.

History's `processing_stats.format_seconds` measures dispatch to the blocking formatter executor through its result or fallback, including executor wait. `total_seconds` sums the existing STT measurement, this formatting stage and the LLM's reported elapsed time; the same stages contribute once to daily and lifetime processing counters. This sum is not hotkey-to-paste or stop-to-paste latency: capture, stop-worker preparation, model restoration, config/key lookup, clipboard delivery and database work are outside it. LLM retries replace only the LLM duration and preserve formatting and other original measurements. Older entries and counters are retained without reconstructing missing timing data.

Speech analysis logs `audio_seconds` and `elapsed_ms` at debug level. With silence trimming disabled, dictation measures speech on a separate thread started when recording stops, in parallel with recognition, and the engine only collects the result; with trimming enabled, one pass supplies both the trim bounds and speech timing before recognition. File transcription does not request speech timing. To measure VAD independently of capture and model inference, run `cargo test --locked --release --lib vad::tests::analysis_latency -- --ignored --nocapture`; it reports the median of five passes over one- and ten-minute synthetic tone and silence buffers. These measurements do not establish detection accuracy or native stop-to-processing latency.

When a test needs audio, keep the fixture under the repository's test fixture directory. User recordings and diagnostic output belong in runtime directories and must not be added to the repository.
