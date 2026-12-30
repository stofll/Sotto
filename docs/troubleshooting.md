# Troubleshooting

## Windows or macOS refuses to open the download

Expected: builds do not carry a publisher certificate yet. Follow [Verifying a download](verifying-downloads.md) to verify `SHA256SUMS.txt` / minisign and bypass SmartScreen or Gatekeeper.

## macOS asks for microphone again after update, or paste stops working

Ad-hoc / unsigned builds are identified by code hash, so an update looks like a new app to macOS TCC while the old Accessibility switch still appears enabled. Grant microphone access, then **remove** Sotto from **Privacy & Security → Accessibility** and re-add the updated `/Applications/Sotto.app` (toggling the switch alone does not clear a stale entry). See [code signing](RELEASE.md#code-signing-checklist).

## Linux installation, shortcuts and paste

- **AppImage will not start.** Check the executable bit and the x86_64 glibc requirement. If FUSE is missing, try `APPIMAGE_EXTRACT_AND_RUN=1 ./Sotto_X.Y.Z_amd64.AppImage` with the actual filename. See [host libraries](platforms.md#linux-packages).
- **No microphone.** Try System default microphone. Check the desktop input route and [ALSA integration](platforms.md#linux-desktop-integration).
- **Wayland.** Check Global Shortcuts and Remote Desktop permissions separately. For a missing shortcut portal, bind `Sotto --toggle-dictation` in desktop settings while Sotto is running. Mixed keyboard layouts can prevent automatic paste. Recover text from History. Notifications can replace the overlay when layer-shell is unavailable. See [Wayland](platforms.md#wayland).
- **X11.** Check that the keymap has a Latin V without Shift and that XTest is available. Extra mouse buttons and right modifiers need XInput 2.1.
- **Provider keys will not save.** Check that a Secret Service keyring is running and unlocked.

Include your distribution, package format and X11 or Wayland session when reporting the issue.

## The hotkey, microphone, or paste action does not work

1. Confirm OS permissions and check that no other app owns the hotkey.
2. Run **Help → Diagnostics → Test paste** and focus a text field during the 3-second countdown to isolate paste delivery from recording/STT.
3. On Windows, Sotto skips paste/Enter when no editable control has focus or a menu is active, and requires target window focus before pasting. On macOS, Sotto sends the physical `V` key for `Cmd+V` so Cyrillic layouts work without switching.
4. If paste fails, check the active field before trying again. With **Keep clipboard unchanged** on, select **Open in history** in the Sotto notice to find the saved dictation. If Sotto could not read the clipboard, it skipped the paste and left the clipboard untouched. Use or save the previous clipboard contents before copying the dictation manually. If both delivery and saving failed, open Settings and expand **Unsaved dictation**.
5. Sotto resamples any supported microphone rate (including 44.1/48 kHz) to 16 kHz; unsupported sample formats return a start error instead of recording silence.

## The first dictation after a pause is slower, or recording feels delayed

- **Idle model unload:** Sotto unloads the local model after 5 minutes of inactivity by default and restores it in parallel with your next recording (change or disable via **Settings → Advanced → Unload the model**).
- **Start latency:** there is no countdown before capture (the 500 ms guard only ignores key auto-repeat). Opening the microphone device happens before the first audio sample and before the overlay appears; inspect local `capture timing` logs ([Benchmarks](benchmarks.md)) if diagnosing slow hardware.

## Model missing, module error, or negative time-saved stats

- **Model fails to load:** check platform support, disk space, and models directory in [Models](models.md). Custom Whisper files must be compatible GGML `.bin` models.
- **History fails to load a module:** click **Reload**, or fully quit Sotto from the tray and relaunch; if it persists, reinstall a verified package.
- **Reopen release notes:** **Help → Updates → What's new** (uses cached notes offline, or fetches from GitHub with Retry).
- **Negative estimated savings:** typing time is estimated from final character count and your configured typing speed minus active speech + processing time (pauses > 1 s are excluded for new microphone dictations). When dictation takes longer than typing at your configured speed, savings can be negative.

## Cloud STT or LLM processing behaves unexpectedly

Verify provider, Base URL (press Enter / blur until **Saved** appears), model, and API key in **Integrations**, click **Test connection** (expand **Provider response** on HTTP errors), and test local mode to isolate provider issues.

- **Gemini STT limit:** inline audio requests are capped at 20 MB (~7 min 49 s of 16 kHz mono WAV); split longer recordings or use local models.
- **Timeouts, chunking, and late answers:** the LLM timeout is the total budget for one dictation (scaled up to 5 min for long texts; file transcription allows up to 30 min). Long inputs split into sentence/paragraph chunks (3 in parallel) with read-only context from the previous chunk. By default, a timed-out dictation pastes local text immediately and updates the History entry if the LLM answers within 5 minutes (**LLM processing → Advanced → Late LLM answer**).
- **Reasoning models & answer limits:** Sotto strips reasoning blocks and defaults to **Reasoning: Minimal** and **Answer limit: Auto** per profile (under **LLM processing → Advanced**), falling back automatically if an API rejects a parameter. If a reasoning model returns empty output, check stop reason/tokens in History, raise the answer limit, or pick a non-reasoning model.
- **Rejected LLM output.** Open **History → Details → LLM → LLM variant** to review answers rejected for excessive word loss or changes in meaning. Choose **Replace text** to use that answer. Empty answers and comments about the text have no saved variant.

## The application does not build

Match the Rust and Bun versions in `rust-toolchain.toml` and `.bun-version`, verify native prerequisites (CMake, LLVM/`LIBCLANG_PATH`, MSVC/NSIS/WebView2 on Windows, Xcode CLT on macOS), and prepare `SHERPA_ONNX_LIB_DIR` per [Development](development.md).

## Report a problem or suggest an improvement

Open **Help → Report a problem** to preview a public technical summary and optionally export a sanitized log (timestamps, levels, known modules, and selected numeric timings from at most the last 256 KiB — no free-form messages, paths, transcripts, or recordings). Sotto never uploads files automatically: review the saved file before attaching it on GitHub. Use [SECURITY.md](../SECURITY.md) for vulnerabilities.
