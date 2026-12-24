# Installers

Windows uses a separate Tauri setup application (`desktop/setup/`) that embeds the NSIS package so installer UI and animation never enter the dictation, overlay, or tray startup paths. macOS uses a drag-to-Applications `.dmg` built with `dmgbuild`.

## Windows setup

The setup executable (`Sotto-v<version>-windows-x64-setup.exe`) embeds the NSIS package and delegates file replacement, native libraries, shortcuts, previous-name migration, and uninstall registration to it. The fallback ZIP ships the standard NSIS package and detached signatures for both installers.

The UI shows the Sotto wordmark, subtitle «Мысли становятся текстом.», one primary Install button, quiet animated waves, top-right theme/language controls (same [18 languages](onboarding.md#interface-language)), and a dismissible details popover. Installation options (full Windows-resolved path and independent Desktop / Start menu shortcuts) open in a separate view in the same window without resizing or scrolling. Decorative animation respects reduced motion and pauses while hidden.

Fresh installs default to `%LOCALAPPDATA%\Sotto`; custom destinations must be empty local folders. Existing registrations show the directory read-only, refuse downgrades, and keep shortcut choices across updates. Updates pass through the existing NSIS updater arguments, run silently, and preserve restart arguments.

### Runtime constraints

- **Serialization:** installation work is serialized across processes via an OS file lock in the user's temp directory; competing setups show Retry. Preview windows do not take the lock.
- **No WebView2:** if WebView2 is absent, a native dialog falls back to the embedded NSIS interface directly.
- **Closing & retry:** closing is blocked once file replacement begins; failed attempts offer Retry without promising transactional rollback.
- **Separate identity:** setup uses `com.sotto.setup`, keeping its WebView cache and data isolated from `com.sotto.app`.

### NSIS template and artwork

Files in `desktop/src-tauri/installer/` extend Tauri's bundler configuration: `header.bmp` (150×57) and `sidebar.bmp` (164×314) must stay 24-bit BMP (32-bit renders corrupted in MUI2; regenerate with `powershell -ExecutionPolicy Bypass -File scripts/make-installer-art.ps1`). `installer.nsi` forks Tauri's template with `Sotto:`-tagged edits (`LangString` branding, `NOSTRETCH`, and moving the hooks `!include` below `!define` so `${PRODUCTNAME}` resolves). `hooks.nsh` cleans up legacy `Шёпот` (`com.shepot.app`) installations via `LEGACYPUBLISHER` during installs and `/UPDATE` without deleting user data; `cli.nsh` manages `bin\sotto.exe` and user `PATH` ownership.

### Development, packaging, and verification

From `desktop/`:

```powershell
bun run setup:dev     # Vite browser preview (?demo=error tests error screen)
bun run setup:native  # Native preview (stop setup:dev first; or pass --preview to a packaged EXE)
```

To wrap a freshly built NSIS package from [Release process](RELEASE.md#build-commands):

```powershell
$version = (Get-Content -Raw -LiteralPath ./package.json | ConvertFrom-Json).version
$payload = (Resolve-Path -LiteralPath "D:/sotto-build/release/bundle/nsis/Sotto_${version}_x64-setup.exe" -ErrorAction Stop).Path
$digest = (Get-FileHash -LiteralPath $payload -Algorithm SHA256).Hash
bun run setup:package --payload $payload --sha256 $digest --output "D:/sotto-build/Sotto_${version}_x64-setup-ui.exe"
```

The packager verifies filename, SHA-256, executable header, and the `SottoSetupOptionsV1` capability marker; setup version comes from `desktop/package.json`.

Verification commands:

```powershell
# From desktop/
bun run setup:build && bun run setup:check && bun run i18n:check && bun run test
# From desktop/setup/src-tauri/
cargo fmt --all -- --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked
# From repo root
bun test --timeout 30000 ./scripts/build-setup.test.mjs ./scripts/finalize-windows-updater.test.mjs
bun scripts/test-nsis-bundle.mjs
uv run --locked --project tests/ui pytest tests/ui/test_installer.py --browser chromium
```

Before releasing, test fresh install, reinstall, upgrade, previous-name migration, missing-WebView2 fallback, running-app handling, and uninstall on an isolated Windows 10/11 machine.

## macOS DMG

The disk image is built with `scripts/build-dmg.sh` and `dmgbuild` (pinned in `scripts/macos-dmg/uv.lock`) instead of Tauri's AppleScript Finder automation, which fails on headless CI and drops layout settings on macOS 26. The script combines `background.png` and `background@2x.png` into a multi-resolution TIFF, attaches the license, and signs the DMG when `APPLE_SIGNING_IDENTITY` is set.

Editable artwork lives at `desktop/src-tauri/installer/macos/background.svg`. Regenerate PNGs from the repo root with `uv run --locked --project tests/ui python scripts/render-dmg-background.py` and keep icon positions in `scripts/macos-dmg/dmg_settings.py` aligned with the chevrons' center line.

Key invariants:

- Keep the background light with no text: Finder always draws icon labels in black regardless of system appearance.
- Keep window and artwork at 660 × 400 points and icon-view grid spacing below 100 (Finder rejects `dmgbuild`'s default of 100).
- Mark the background and volume icon invisible, and never hide the `.app` extension via `dmgbuild` (modifying Finder info breaks `codesign --verify --strict`).
- Test locally with `uv run --locked --project scripts/macos-dmg python scripts/macos-dmg/test_dmg.py`, and visually verify the release DMG in a fresh Finder window in both appearances with hidden files off (`⌘⇧.`).
