# Browser UI testing

The UI suite uses Python, pytest and Playwright against Sotto's production frontend by default. It complements Vitest logic/bridge tests and native Rust tests. These are browser UI integration tests with a controlled backend, not end-to-end verification of a packaged Tauri application.

## Run

Use the repository's Bun version. Install frontend dependencies with `bun install --frozen-lockfile` in `desktop/`, then run from the repository root:

```bash
uv sync --locked --project tests/ui
uv run --locked --project tests/ui playwright install chromium webkit
uv run --locked --project tests/ui pytest tests/ui --browser chromium --browser webkit
```

Python 3.12 or newer is required. `tests/ui/uv.lock` pins Python dependencies; CI installs uv 0.13.5 and uses Python 3.12 on Ubuntu 24.04. On a fresh Linux machine, use `playwright install --with-deps chromium webkit` to install browser system dependencies too.

The session fixture creates a fresh minified build and a separate test harness in a temporary directory, then serves the build through `vite preview` on an available loopback port. It clears `TAURI_ENV_DEBUG` for the build and uses the Windows frontend target by default; select `--ui-build-platform macos` for the macOS target. The development server receives the same target platform, as it does under `tauri dev`. It neither reuses nor overwrites `desktop/dist`, and stops its own server at teardown.

CI runs production Chromium in one job and splits each of the other three browser and mode combinations into two jobs. The halves take alternating cases from the same pytest collection so expensive parameterized tests are distributed across runners. Run `uv run --locked --project tests/ui python tests/ui/check_shards.py` to verify that both halves together cover every collected case exactly once.

Each job uses two pytest-xdist workers with `-n 2 --dist loadfile`. Each worker gets its own temporary harness directory, server port, Vite dependency cache, browser process and `test-results/gwN/` artifact directory. In production mode the first worker builds the frontend and the others serve that same build. Dev servers keep their per-worker dependency caches in `desktop/node_modules/.vite-tests-*`, apart from `bun run dev`, and load each entry once before the first test so Vite's cold transforms do not count against a test's navigation timeout. Local commands remain serial unless you pass the same flags; `--headed` runs are easiest to inspect without them.

Use `--ui-mode dev` to exercise Vite's development server and React StrictMode's extra effect setup/cleanup cycle. Production tests catch failures caused by minification, chunk loading and the absence of development-only behavior. Both modes are required in CI. Do not launch `bun run tauri dev` for this suite; no Rust build, microphone, model download, credentials or existing Sotto installation is needed.

To reproduce one CI job, use the same test selection and specify `--ui-shard 1` or `--ui-shard 2`. Omitting the option runs the entire selection. For local iteration, `--tracing=off` skips trace recording but keeps failure screenshots. Reproduce failures with the default tracing before diagnosing them.

```bash
uv run --locked --project tests/ui pytest tests/ui --strict-ui -rs -n 2 --dist loadfile --browser webkit --ui-build-platform macos --ui-mode dev --ui-shard 1 --output test-results/first
uv run --locked --project tests/ui pytest tests/ui --strict-ui -rs -n 2 --dist loadfile --browser webkit --ui-build-platform macos --ui-mode dev --ui-shard 2 --output test-results/second
```

The desktop suite excludes the [site browser tests](../site/README.md) and both README capture modules from directory discovery. Invoke those files explicitly. The Site workflow runs the site suite against its own production build.

Both workflows pass `--strict-ui`. A skipped module, fixture or test fails CI unless the test declares an incompatible target with `@pytest.mark.ui_target`. Use `mode="production"` for release assets, `platform="windows"` or `platform="macos"` for platform-specific renderers, and `exclude_browser="webkit"` for unsupported audio playback. A missing element on a supported target must fail its assertion.

Run `uv run --locked --project tests/ui pytest -p pytester tests/ui/check_reporting.py --strict-ui` to check the reporting rules against synthetic failures.

## Faster local checks

For local development, add `--ui-bundled` to `--ui-mode dev`. This experimental Vite mode combines application modules before serving them. It disables hot module replacement for this test server because React Refresh can execute before its preamble is installed. It keeps development StrictMode and the existing diagnostics. The normal dev server and production preview remain the CI defaults.

```bash
uv run --locked --project tests/ui pytest tests/ui --ui-mode dev --ui-bundled --browser chromium
```

Each test still starts with a fresh browser context, IPC state and React root. Tests that intercept or count individual source requests must use `@pytest.mark.source_modules`. They run on a separate ordinary Vite server on demand, since bundled dev may inline a lazy module on subsequent visits. Windows setup keeps its own server. Use ordinary dev for diagnosing module loading or hot reload.

## Component tests

Run `bun run test --maxWorkers=1 .test.tsx` from `desktop/` for the component tests, or `bun run test --maxWorkers=1 src/pages/TextPage.test.tsx` for text cleanup alone. The regular Vitest suite also collects these files.

Use static rendering for output such as platform-specific shortcut notices. Use the per-file Happy DOM environment and React Testing Library for interactions that depend on state, effects or a rejected save. Mount a fresh component for each case and clear mocks, storage and locale changes after it. Use only synthetic inputs.

The [text cleanup tests](../desktop/src/pages/TextPage.test.tsx) start each switch with its own configuration and verify the exact update, retry and remount. They share the [switch cases](../tests/ui/harness/cleanup-switches.json) and [config fixture](../tests/ui/harness/config.ts) with Playwright. [Browser tests](../tests/ui/test_text.py) exercise the switches together in each theme and locale, including error banners, keyboard focus, layout, screenshots and one reload that verifies all saved values. Keep browser coverage for these behaviors when moving more logic to component tests.

## Focused runs

Run these commands from the repository root.

```bash
uv run --locked --project tests/ui pytest tests/ui/test_settings.py --headed
uv run --locked --project tests/ui pytest tests/ui/test_windows.py --browser webkit
uv run --locked --project tests/ui pytest tests/ui --browser webkit --ui-build-platform macos
uv run --locked --project tests/ui pytest tests/ui --ui-mode dev
uv run --locked --project tests/ui pytest tests/ui -k cancellation
uv run --locked --project tests/ui ruff check tests/ui
uv run --locked --project tests/ui ruff format --check tests/ui
cd desktop
bun x --bun tsgo -p ../tests/ui/tsconfig.json
```

## Refresh README screenshots

`test_readme_screenshots.py` renders Settings, Models and History in both locales and themes. `readme_models.py` reads the Windows/macOS catalog metadata from the Rust manifests in `model.rs` and matches speed references from `model_reference.json`; unsupported manifest syntax fails the capture instead of silently retaining a partial catalog. Installation, selection, configuration and localized example transcripts are synthetic. Three history entries have saved-recording metadata so the playback controls appear; a fourth illustrates an entry without audio.

The capture runs only when explicitly selected and never starts the native application or reads user data. On Windows, generate candidates from the repository root:

```powershell
$env:SOTTO_README_SHOTS_DIR = Join-Path $env:TEMP "sotto-readme-shots"
uv run --locked --project tests/ui pytest tests/ui/test_readme_screenshots.py --browser chromium
Remove-Item Env:SOTTO_README_SHOTS_DIR
```

Review all twelve generated PNGs before copying them to `docs/images/` with the same filenames. Settings uses a 1200×680 viewport, Models uses 1280×930, and History uses 1200×780, all at device scale 2. The test checks the complete catalog before collapsing Whisper for the Models capture; models below the viewport remain available by scrolling. History uses a fixed clock to keep relative dates consistent. The screenshots illustrate current UI; they do not establish native performance or audio playback.

## Refresh the README overlay demos

`test_readme_overlay_demo.py` records the actual constructor in Russian and English using the same isolated harness and the constructor's built-in simulated voice. It creates a graphite matrix bead and a light overlay with a streaming draft, previews processing and insertion, saves both templates, and switches between them. The application stays in its dark theme throughout. No native application, microphone, transcription or user configuration is involved. Select the module explicitly and supply an output directory.

With the browser dependencies above and FFmpeg on `PATH`, run from the repository root:

```powershell
$env:SOTTO_OVERLAY_DEMO_DIR = Join-Path $env:TEMP "sotto-overlay-readme"
uv run --locked --project tests/ui pytest tests/ui/test_readme_overlay_demo.py --browser chromium
if ($LASTEXITCODE -ne 0) { throw "Overlay capture failed" }
foreach ($locale in @("ru", "en")) {
    $video = Get-Content (Join-Path $env:SOTTO_OVERLAY_DEMO_DIR "overlay-$locale-video.txt")
    $gif = Join-Path $env:SOTTO_OVERLAY_DEMO_DIR "overlay-constructor-$locale.gif"
    ffmpeg -y -ss 1 -i $video -vf "fps=8,scale=1000:-1:flags=lanczos,hqdn3d=3:3:4:4,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" -loop 0 $gif
    if ($LASTEXITCODE -ne 0) { throw "GIF conversion failed" }
}
Remove-Item Env:SOTTO_OVERLAY_DEMO_DIR
```

Review both GIFs and the captured PNG checkpoints for readable text, the expected templates and colors, and clean transitions before copying only `overlay-constructor-ru.gif` and `overlay-constructor-en.gif` into `docs/images/`. Keep the raw videos and checkpoints outside the repository. These are recordings of browser-rendered product UI with synthetic state, not evidence of native dictation or window behavior.

## Test boundary and isolation

Playwright injects the separately bundled `tests/ui/harness/runtime.ts` before application JavaScript. It uses the installed Tauri package's `mockIPC` and `mockWindows`, including event mocking. Production entry points do not import this harness, and no production test mode or IPC bypass is added.

Each test receives a fresh browser context. Synthetic configuration, model metadata, history and key availability live in memory; session storage preserves them only across that test's page reloads. No application config directory, history database, recording directory or operating-system credential store is accessed. Test keys and paths must always be synthetic.

Unknown IPC commands, uncaught page errors, failed script/style/font/image requests and external HTTP requests fail the test. Failure-path tests must explicitly allow the exact asset pattern they interrupt with `ui.allow_asset_failure(...)`; the remaining assets stay checked. Lazy-module tests cover both source URLs and hashed production chunks, including recovery from a missing history chunk and preservation of recording cancellation when the optional glow chunk is unavailable.

Lazy entries are fetched by `import()` rather than also being module-preloaded: WebKit can retain a failed modulepreload across document reloads and prevent recovery. Their dependencies and the HTML entry points retain preloading. Keep the failed-history-load/reload test in both browsers when changing Vite's preload configuration.

Production pages receive the Content Security Policy from `tauri.conf.json` as an HTTP response header, and policy violations fail the test. The harness also adds fresh nonces to bundled `<style>` blocks and `style-src`, reproducing Tauri's style authorization during packaging; this catches dynamic stylesheets that work under `'unsafe-inline'` in development but are blocked in the release. It does not reproduce Tauri's script authorization, custom protocol or native IPC enforcement. Predicate waits use the automation evaluation API because Playwright's animation-frame polling invokes `eval`, which WebKit rejects under this policy. Development pages omit this header because Vite's development runtime has different requirements.

Style violation reports include their source sample. The harness ignores only WebKit's blocked `body {}` rule, which Playwright inserts while preparing screenshots to synchronize animations; application style violations still fail the test.

An expected backend failure must be explicitly queued in the test and handled by the actual UI. Processing outputs are supplied fixtures: the harness does not reproduce Rust transcription, formatting or provider algorithms. A UI assertion about a mocked result proves how the frontend presents that result, not whether Rust can produce it.

`app()` opens settings by default; `app("overlay")` opens the other entry point. Open one window per test — the fixture refuses a second call, because Playwright accumulates init scripts and the second harness would lose its seed to the first. Initial state can be supplied through `config`, `models`, `history`, `keys`, `runtime` and `stats`. `queue` supplies one-shot command results, errors or held promises; `settle` completes a held command. `emit` waits for a live subscription before delivering an event, avoiding arbitrary UI sleeps.

When several variants exercise the same loaded page, one browser test per theme and locale can avoid repeated startup. Verify each variant before advancing, give screenshots distinct names and restore any state the next interaction depends on. Keep separate cases when the initial render, reload, error recovery or a fresh browser context is part of the behavior being tested.

## Coverage map

The executable test modules are the detailed scenario inventory. Extend the relevant module when adding a feature or fixing a regression; do not infer complete code or branch coverage from a passing suite.

| Area | Test module | Covered behavior |
| --- | --- | --- |
| Shell | `test_navigation.py` | All eight pages, RU/EN and themes, theme persistence/rollback, startup failure, permission banners |
| First launch | `test_onboarding.py` | Step persistence, skip, background download and recovery, optional settings, telemetry opt-in and the one-time question, replay and themes/locales |
| Settings | `test_settings.py` | Preferences and reload, paste dependencies, recording mode, locale, microphone selection/test/meter, hotkey validation/cancel, portable autostart |
| Models | `test_models.py` | Search, selection/rollback, confirmations, download progress/cancellation/failure/success, cache preparation/removal without changing the selected model, deletion, missing-model guidance |
| Text | `test_text.py` | Preview draft and error, replacement persistence, import/export and failed-save retry, dictionary creation/search/deletion, unsaved changes and a rejected save's reason in the set editor |
| LLM and files | `test_ai.py` | Keyboard route selection, missing-key gate, manual result/fallback/error, file selection/loading/result/error/retry, cancellation during decoding and on leaving the page |
| Providers and keys | `test_profiles.py` | Wizard search, URL validation, unsaved guard, local profile creation including a fresh config, rename/delete, key masking/replacement/deletion, credential-store and config-write failures with retry, queued deletions, connection retry |
| Delayed replies | `test_async_state.py` | Ordered settings writes and notifications, complete LLM route on a fresh config, theme toggle during a queued write, stale provider/history/overlay replies |
| History | `test_history.py` | Empty/loading failure, refresh on show without polling, search including raw text, no results, single deletion/error, clear confirmation, selection/view mode, partial bulk-delete failure, raw details, copying rejected LLM output, reprocess preview/apply/retry |
| Help and statistics | `test_info_stats.py` | Update checks/retry/install failure, log cleanup confirmation, statistics periods and refreshed totals, heatmap contrast across themes and accent colors |
| Lightweight windows | `test_windows.py` | Overlay lifecycle, stale events, cancellation/silence/error recovery, streaming, initial-state handshake, glow style authorization and full-width processing travel across sizes and reduced motion |
| Layout | `test_layout.py` | Minimum settings-window size, themes/locales, horizontal overflow, reviewable page and overlay screenshots |

The layout overflow check depends on font metrics, which differ between a developer machine and the CI image. A failure names the page, locale, theme and overflow in pixels: treat it as a layout to widen on the reported page, and reproduce it against the CI browsers rather than only locally.

## Results and visual review

For related checks sharing a page, [variants](../tests/ui/variants.py) records the name, outcome and elapsed seconds of each attempted check in `variants.json` beside its test artifacts. Assertion and Playwright failures are reported together after the remaining checks run. A broken shared setup or an unexpected exception can still stop the group. JUnit counts the parent test once.

The suite saves failure traces and screenshots under `test-results/`. The layout suite also saves screenshots on success for visual review; these are not approved pixel-diff baselines. Open an individual trace with `uv run --locked --project tests/ui playwright show-trace <path-to-trace.zip>`. Keep generated reports and screenshots out of commits.

`.github/workflows/ui-tests.yml` runs Chromium and WebKit against both production and development servers on pull requests and supports manual dispatch. Production Chromium uses the Windows build target; production WebKit uses the macOS target. Browser installation and the test run have separate 15- and 22-minute limits within a 45-minute job, so a slow package mirror cannot consume the test budget. Each job logs the 15 slowest test phases and uploads its JUnit report and screenshots/traces in `ui-test-results-<browser>-<mode>-<shard>` for seven days. The unsplit job uses `all` as its shard. The aggregate `browser-ui` check requires all seven jobs to succeed.

Prepare Release reuses this suite's result from the pull request that merged the identical tree; see [Release](RELEASE.md#1-prepare-the-version-in-github-actions). Release reuses successful Prepare Release UI checks only after verifying that the tagged commit changes solely the version relative to the checked source. Otherwise it calls this suite on the resolved release-tag commit before packaging. A successful compilation alone cannot pass this gate, and a manual release retry cannot substitute tests of a different branch.

For layout assertions, wait for the relevant computed style or geometry rather than collecting every descendant animation's `finished` promise. Overlay regressions exercise delayed animation frames as well as regular refresh rates; their settling deadline must use the same elapsed time as easing.

Use a different `--output` directory for concurrent local runs because pytest-playwright cleans its output directory at session start.

## Native verification remains required

Browser Chromium and WebKit approximate rendering engines, not Windows WebView2 or macOS WKWebView integration. These tests do not validate actual window focus/positioning, global shortcuts, audio capture, clipboard delivery, model inference, system dialogs, credential storage, updater verification or installation. The windows are exercised as separate browser pages with controlled events, not as a running multi-window Tauri process.

Follow [Testing](testing.md#native-verification-before-release) for native checks on each affected OS with isolated application data. Add native automation separately when testing these boundaries; do not replace it with extra mocked UI assertions or describe this suite as 100% application coverage.
