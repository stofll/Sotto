# Browser UI testing

The Python/Playwright suite in `tests/ui/` exercises Sotto's settings, overlay, and Windows setup frontends against mocked Tauri IPC. It complements Vitest unit/component tests and Rust tests; it does not verify packaged Tauri windows, native audio, hotkeys, clipboard, or model inference.

## Run

Install desktop dependencies first (`bun install --frozen-lockfile` in `desktop/`), then from the repository root (Python 3.12+ and `uv`):

```bash
uv sync --locked --project tests/ui
uv run --locked --project tests/ui playwright install chromium webkit   # add --with-deps on fresh Linux
uv run --locked --project tests/ui pytest tests/ui --browser chromium --browser webkit
```

Common flags and focused commands:

```bash
uv run --locked --project tests/ui pytest tests/ui/test_settings.py --headed
uv run --locked --project tests/ui pytest tests/ui --browser webkit --ui-build-platform macos
uv run --locked --project tests/ui pytest tests/ui --ui-mode dev --ui-bundled --browser chromium  # fast local dev mode
uv run --locked --project tests/ui pytest tests/ui --strict-ui -n 4 --dist worksteal --ui-shard 1 --output test-results/s1
uv run --locked --project tests/ui ruff check tests/ui && uv run --locked --project tests/ui ruff format --check tests/ui
uv run --locked --project tests/ui python tests/ui/check_shards.py
uv run --locked --project tests/ui pytest -p pytester tests/ui/check_reporting.py --strict-ui
uv run --locked --project tests/ui pytest -p pytester tests/ui/check_artifacts.py --strict-ui --browser chromium --browser webkit
```

- By default, the fixture builds a fresh temporary minified bundle (`TAURI_ENV_DEBUG` unset) without touching `desktop/dist`. `--ui-mode dev` runs Vite dev server with React StrictMode (`--ui-bundled` skips HMR for faster local runs; tests needing unbundled module requests use `@pytest.mark.source_modules`).
- CI (`.github/workflows/ui-tests.yml`) runs Chromium (Windows target) and WebKit (macOS target) in both production and dev modes with `--strict-ui`, sharding heavier combinations across two jobs (`--ui-shard 1|2`). Skipped tests fail `--strict-ui` unless annotated with `@pytest.mark.ui_target(...)`.
- Vitest component tests (`desktop/src/**/*.test.tsx`) run via `bun run test --maxWorkers=1 .test.tsx` in `desktop/` and share fixtures (`tests/ui/harness/cleanup-switches.json`, `config.ts`) with Playwright.
- Site browser tests (`tests/ui/test_site_browser.py`) and README capture scripts are excluded from default discovery and invoked explicitly.

## Isolation and harness rules

Playwright injects `tests/ui/harness/runtime.ts` using Tauri's `mockIPC` and `mockWindows` without adding test hooks to production code. Each worker reuses one browser context to keep HTTP and bytecode caches warm, while each test gets a fresh `Page`, isolated `sessionStorage`, cleared `localStorage`, and independent in-memory state. No real config, DB, recordings, or keychain are touched.

- Unknown IPC commands, uncaught page errors, failed asset loads, external HTTP requests, and CSP violations fail the test automatically (failure-path tests opt in via `ui.allow_asset_failure(...)`).
- Production mode serves the CSP from `desktop/src-tauri/tauri.conf.json` with fresh `<style>` nonces, matching Tauri's packaged style policy. Lazy chunks intentionally omit `modulepreload` so WebKit can recover on reload after a chunk failure.
- Call `app()` (settings) or `app("overlay")` at most once per test (`conftest.py` rejects a second call because Playwright accumulates init scripts). Seed state with `config`, `models`, `history`, `keys`, `runtime`, and `stats`. Use `responses` for initial IPC answers. Call `queue()`, `settle()`, and `emit()` on the returned `App` to control replies and events during the test.
- Failure traces and layout review screenshots are saved under `test-results/` (never commit them). Open traces with `uv run --locked --project tests/ui playwright show-trace <trace.zip>`. Use distinct `--output` dirs for concurrent local runs.
- With the default failure-only options, the harness records lightweight trace chunks per test (`start_chunk`/`stop_chunk`) and saves both `trace.zip` and a full PNG screenshot only on failure. Use `--tracing=on --screenshot=on` to retain full DOM snapshots and screenshots for successful tests too. Run `check_artifacts.py` after updating pytest-playwright to verify the recorder integration.

## Refresh README screenshots and overlay demos

Both capture modules run only when explicitly invoked and use synthetic data:

```powershell
# 12 Settings / Models / History PNGs (reads native catalog metadata via readme_models.py)
$env:SOTTO_README_SHOTS_DIR = Join-Path $env:TEMP "sotto-readme-shots"
uv run --locked --project tests/ui pytest tests/ui/test_readme_screenshots.py --browser chromium
if ($LASTEXITCODE -ne 0) { throw "Screenshot capture failed" }
Remove-Item Env:SOTTO_README_SHOTS_DIR

# Capture the real constructor at 1280×820, one PNG per 50 ms of simulated time.
# Use a fresh directory so a shorter recording cannot pick up stale frames.
$env:SOTTO_OVERLAY_DEMO_DIR = Join-Path $env:TEMP ("sotto-overlay-" + [guid]::NewGuid())
uv run --locked --project tests/ui pytest tests/ui/test_readme_overlay_demo.py --browser chromium -n 2 --strict-ui
if ($LASTEXITCODE -ne 0) { throw "Overlay capture failed" }
foreach ($locale in @("ru", "en")) {
    $frames = Join-Path $env:SOTTO_OVERLAY_DEMO_DIR "$locale/%04d.png"
    $palette = Join-Path $env:SOTTO_OVERLAY_DEMO_DIR "$locale-palette.png"
    $gif = Join-Path $env:SOTTO_OVERLAY_DEMO_DIR "overlay-constructor-$locale.gif"
    # A single palette keeps static text stable. Two passes bound memory use.
    ffmpeg -y -framerate 20 -i $frames -vf "palettegen=stats_mode=full" -frames:v 1 -update 1 $palette
    if ($LASTEXITCODE -ne 0) { throw "Palette generation failed for $locale" }
    ffmpeg -y -framerate 20 -i $frames -i $palette -lavfi "paletteuse=dither=none:diff_mode=rectangle" -loop 0 $gif
    if ($LASTEXITCODE -ne 0) { throw "GIF conversion failed for $locale" }
}
Write-Output $env:SOTTO_OVERLAY_DEMO_DIR
Remove-Item Env:SOTTO_OVERLAY_DEMO_DIR
```

Use FFmpeg for the GIFs. Check both locales for readable labels, click highlights, draft text, both saved templates and a clean loop. Copy only the final assets into `docs/images/`. For native checks that Playwright cannot cover, follow [Testing](testing.md#native-verification-before-release).
