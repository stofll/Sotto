# Platform support

Sotto is a desktop dictation application for Windows and macOS. The table below describes the support policy for the current tree; a CI build is not by itself a promise of a published installer.

| Platform | Status | Local speech models | Published installer |
| --- | --- | --- | --- |
| Windows x64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS arm64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS x64 | Not currently promised | A local native build requires a separately pinned Sherpa x64 runtime; none is currently in `scripts/sherpa-runtime.lock` | Confirm per release |
| Linux x86_64 | Experimental | Whisper on CPU | Debian package and AppImage in release assets |

The bundle catalogue is gated on `#[cfg(any(windows, target_os = "macos"))]`, so Windows and macOS carry the same set; there are no Windows-only entries in it. See [Models](models.md) for the families and their languages.

The macOS deployment minimum is configured in the Tauri bundle metadata. Check the current release notes before relying on a particular architecture or installer format.

Platform-specific prerequisites, permissions, and the commands contributors should use are all in [Development](development.md).

## Platform caveats

- The Windows x64 and experimental Linux x86_64 packages require AVX2, FMA and F16C for Whisper. The [CPU baseline](RELEASE.md#cpu-instruction-baseline) also applies to GPU-enabled Windows builds.
- Sherpa-ONNX bundles run on CPU on Windows and macOS. On macOS, ONNX Runtime is statically linked into Sotto and the bundled GigaAM Multilingual v2 adapter. Linux currently exposes only Whisper models.
- Whisper is the portable local engine; GPU acceleration depends on the build target and available native toolchain.
- Sound cues play only on Windows. On macOS the settings are saved, but no cue is heard yet.
- Microphone capture, global shortcuts, clipboard access, and accessibility behavior are platform-specific. Report a problem with OS version, hardware, app version, and exact reproduction steps.
- Standalone right-side modifiers (`Right Ctrl`, `Right Alt`/`Right Option`, and `Right Cmd` on macOS) and extra mouse buttons (`Middle`, `Mouse 4`, `Mouse 5`) are supported on Windows and macOS, and are not supported on Linux. Windows uses Raw Input for right-side modifiers and a low-level mouse hook when an extra mouse button is bound; macOS uses `CGEventTap` and requires Accessibility permission.

## Dictation shortcuts

Choose **Shortcut** in Settings or during first launch. Type a shortcut or record it. While recording a shortcut, Sotto passes the bound mouse button or right modifier through to the editor. Press Escape or switch away from the window to cancel.

If Sotto rejects a shortcut, the previous binding stays active. If an older or manually edited configuration contains a blocked shortcut, Sotto leaves it unregistered and shows the reason in Settings. Choose another shortcut to resume hotkey recording.

Sotto protects common editing and application commands. On Windows and Linux this includes Ctrl with C, V, X, Z, Y, A, S, O, N, P, F, T, W or R, plus Alt+Tab and Alt+F4. Windows also protects Ctrl+Shift+Esc and Win+L. On macOS the protected combinations are Cmd with C, V, X, Z, A, S, O, N, P, F, T, W, R, Tab, Q, H, M or Space, plus Cmd+Shift+Z, Cmd+Option+Esc and Cmd+Ctrl+Q.

On macOS, if Accessibility was off at launch or revoked while Sotto was running, grant access and return to Sotto. The app retries the saved binding when it detects the permission. If the shortcut still cannot be restored, select **Retry** in the shortcut notice.

In toggle mode, a right modifier must be tapped on its own. Holding another modifier first, scrolling or pressing another key during the tap cancels it.

You can still assign F1–F24, including F5 and F11, and supported numpad keys. Other applications may lose their usual action while Sotto owns a global shortcut.

Sotto asks for confirmation before taking over a middle or side mouse button. The button then controls dictation instead of opening links, closing tabs or navigating back and forward. On Windows, Right Alt can conflict with AltGr because Windows can report both AltGr and Left Ctrl + Right Alt as the same combination.

In push-to-talk mode a standalone right modifier starts recording immediately, even when pressed as part of another shortcut. If you change the mode while holding a shortcut, releasing it still ends that recording. Replacing the shortcut while holding it also ends that recording.

## Trying the Linux packages

Open [Sotto releases](https://github.com/stofll/Sotto/releases) and download the Debian package or AppImage labeled **Experimental Linux x86_64**. Pre-release testing on `main` also uses the seven-day `sotto-linux-x86_64` artifact from the manual Linux package workflow.

From the download directory, install the Debian package with `sudo apt install ./<filename>.deb`. To try the AppImage, run `chmod +x ./<filename>.AppImage` and then `./<filename>.AppImage`, replacing the placeholder with the downloaded name. If FUSE is unavailable, run `APPIMAGE_EXTRACT_AND_RUN=1 ./<filename>.AppImage`. Download a newer package to update.

The AppImage uses the host's graphics, audio and font libraries. On a minimal Ubuntu 24.04 X11 installation, install the tested runtime dependencies with `sudo apt install libegl1 libgles2 libegl-mesa0 libgl1-mesa-dri libglx-mesa0 libasound2t64 libfontconfig1 fonts-dejavu-core libfribidi0 libharfbuzz0b`.

CI builds on Ubuntu 22.04 and checks that both packages open a window under Xvfb on Ubuntu 24.04. It also checks Debian package removal. The AppImage smoke test uses extraction mode. Microphone capture, global hotkeys and paste still need verification on a real desktop. To report results, include the workflow run, package format, distribution and X11 or Wayland session. Try recording and stopping with the hotkey, pasting into a focused editor, and cancelling a second recording.
