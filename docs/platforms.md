# Platform support

Sotto supports Windows, macOS and Linux x86_64. The table below describes the support policy for the current tree; a CI build is not by itself a promise of a published installer.

| Platform | Status | Local speech models | Published installer |
| --- | --- | --- | --- |
| Windows x64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS arm64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS x64 | Not currently promised | A local native build requires a separately pinned Sherpa x64 runtime; none is currently in `scripts/sherpa-runtime.lock` | Confirm per release |
| Linux x86_64 (glibc) | Supported on X11 and Wayland with the desktop requirements below | Whisper and all Sherpa-ONNX bundles on CPU | Debian package and AppImage in release assets |

Windows x64, macOS arm64 and Linux x86_64 (glibc) share the same bundle catalogue. See [Models](models.md) for the families and their languages.

The macOS deployment minimum is configured in the Tauri bundle metadata. Check the current release notes before relying on a particular architecture or installer format.

Platform-specific prerequisites, permissions, and the commands contributors should use are all in [Development](development.md).

## Platform caveats

- The Windows x64 and Linux x86_64 packages require AVX2, FMA and F16C for Whisper. The [CPU baseline](RELEASE.md#cpu-instruction-baseline) also applies to GPU-enabled Windows builds.
- Sherpa-ONNX bundles run on the CPU. On macOS, Sotto and the bundled GigaAM Multilingual v2 adapter each link ONNX Runtime statically. Linux packages include a shared ONNX Runtime. Linux arm64 and musl builds have no pinned Sherpa runtime.
- Whisper is the portable local engine; GPU acceleration depends on the build target and available native toolchain.
- Sound cues play only on Windows. On macOS the settings are saved, but no cue is heard yet.
- Microphone capture, global shortcuts, clipboard access, and accessibility behavior are platform-specific. Report a problem with OS version, hardware, app version, and exact reproduction steps.
- Standalone right-side modifiers (`Right Ctrl`, `Right Alt`/`Right Option`, and `Right Cmd` on macOS) and extra mouse buttons (`Middle`, `Mouse 4`, `Mouse 5`) are supported on Windows, macOS and Linux X11, except that Right Cmd is macOS-only. Wayland applications cannot make these grabs directly. Windows uses Raw Input for right-side modifiers and a low-level mouse hook when an extra mouse button is bound; macOS uses `CGEventTap` and requires Accessibility permission.

## Dictation shortcuts

Choose **Shortcut** in Settings or during first launch. Type a shortcut or record it. While recording a shortcut, Sotto passes the bound mouse button or right modifier through to the editor. Press Escape or switch away from the window to cancel.

If Sotto rejects a shortcut, the previous binding stays active. If an older or manually edited configuration contains a blocked shortcut, Sotto leaves it unregistered and shows the reason in Settings. Choose another shortcut to resume hotkey recording.

Sotto protects common editing and application commands. On Windows and Linux this includes Ctrl with C, V, X, Z, Y, A, S, O, N, P, F, T, W or R, plus Alt+Tab and Alt+F4. Windows also protects Ctrl+Shift+Esc and Win+L. On macOS the protected combinations are Cmd with C, V, X, Z, A, S, O, N, P, F, T, W, R, Tab, Q, H, M or Space, plus Cmd+Shift+Z, Cmd+Option+Esc and Cmd+Ctrl+Q.

On macOS, if Accessibility was off at launch or revoked while Sotto was running, grant access and return to Sotto. The app retries the saved binding when it detects the permission. If the shortcut still cannot be restored, select **Retry** in the shortcut notice.

In toggle mode, a right modifier must be tapped on its own. Holding another modifier first, scrolling or pressing another key during the tap cancels it.

You can still assign F1–F24, including F5 and F11, and supported numpad keys. Other applications may lose their usual action while Sotto owns a global shortcut.

Sotto asks for confirmation before taking over a middle or side mouse button. The button then controls dictation instead of opening links, closing tabs or navigating back and forward. On Windows, Right Alt can conflict with AltGr because Windows can report both AltGr and Left Ctrl + Right Alt as the same combination.

In push-to-talk mode a standalone right modifier starts recording immediately, even when pressed as part of another shortcut. If you change the mode while holding a shortcut, releasing it still ends that recording. Replacing the shortcut while holding it also ends that recording.

## Linux desktop integration

### Microphone

Select **System default microphone** to follow the desktop input route when a recording starts. Sotto uses ALSA through CPAL. For a PipeWire or PulseAudio desktop, install the matching ALSA plugin (`pipewire-alsa` or `libasound2-plugins` on Ubuntu). Check the default source and the microphone level in Settings before dictating.

If ALSA cannot open the default input configuration, Sotto tries the PipeWire and PulseAudio default routes. A microphone explicitly chosen in Settings must be available. Reconnect it or select another input. A physical disconnect during capture may require a new recording.

### Paste options

**Enter after paste** is off by default. When enabled it can send a message or execute a command. Sotto sends Enter only after the paste keystroke succeeds. Wayland cannot confirm which window consumed it. Keep the target focused. Copy-only mode and the paste test never send Enter.

Linux requires a unique device name for an explicit input. If two microphones have the same name or an old preference uses a device number, select the system default and choose the input in the desktop sound settings.

### X11

Use the default Ctrl+Shift+Space or set a different shortcut. Right Ctrl, Right Alt, Middle, Mouse 4 and Mouse 5 are also available. Standalone modifiers and mouse buttons require XInput 2.1. Automatic paste requires XTest and an unshifted Latin V. Without it Sotto skips both paste and Enter because Shift+Insert can paste the primary selection. Terminals and applications with custom paste shortcuts may require manual paste.

### Wayland

Approve the shortcut in the desktop's [Global Shortcuts portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). The desktop can assign a different shortcut. Sotto displays the actual assignment in Settings. Hold mode uses the portal's press and release events. When you change the shortcut, approve the new assignment in the desktop dialog. GNOME and KDE may remember the approved combination across launches.

Release the main key before the modifiers in hold mode. For example, release Space before Ctrl and Shift. Otherwise KDE may pass the remaining repeated characters to your editor. A single function key avoids this issue.

GNOME may omit the release signal when a modifier comes up first. Sotto uses the keyboard repeat timing from GNOME at shortcut registration to stop after repeat ends. With key repeat disabled, Sotto limits holds to 15 seconds. Use toggle mode for longer recordings. If KDE remembers an empty shortcut after a refusal, choose another shortcut or bind the command below in System Settings.

Turn on **Auto-paste** in Settings and grant keyboard control in the [Remote Desktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html). If **Auto-paste** is already on or you dismissed the dialog, select **Allow** under it. On GNOME, turn on **Allow Remote Interaction** before choosing **Share**. On KDE, approve **Control input devices**.

To disconnect without changing your preference, choose **Settings → Advanced → Revoke access**. Turning off **Auto-paste** also disconnects the session.

Sotto checks the native Wayland keymap for an unambiguous Ctrl+V. If configured layouts assign different symbols to that key, such as US and Russian, paste manually. A missing or ambiguous V or an XWayland-only map requires manual paste. The grant lasts until disconnected, revoked or Sotto exits. Sotto requests only keyboard input. Without it, Sotto copies the result for manual paste. With **Keep clipboard unchanged** enabled it saves the result in History instead. Clipboard operations need Wayland data control or a working XWayland clipboard bridge.

On desktops without a shortcut portal, assign `Sotto --toggle-dictation` and optionally `Sotto --cancel-dictation` in the desktop shortcut settings. With AppImage, replace `Sotto` with the full path to the AppImage. Start Sotto first. These commands control the running instance without raising Settings. The toggle command also works with a mouse button mapped by the desktop. The tray offers both actions as well.

The portal needs a desktop entry to identify Sotto. The Debian package installs `Sotto.desktop`. On Wayland the AppImage creates a hidden entry at `$XDG_DATA_HOME/applications/com.sotto.app.AppImage.desktop` (normally under `~/.local/share`). Keep the AppImage at a stable path without quotes, backslashes, dollar signs, backticks, percent or equals signs.

Existing entries are never overwritten. If you move the image and the portal no longer recognizes it, remove the old Sotto AppImage entry and restart the app. You can also remove that entry when uninstalling.

The floating overlay needs the Wayland layer-shell protocol. Where it is unavailable, Sotto requests recording notifications instead of opening a window that could steal keyboard focus. Sotto asks for the recording notice to expire after 30 seconds and replaces it on stop. Expiry does not stop recording. The compositor controls notification visibility.

If saving fails and Sotto copies a history-only result to the clipboard, the main window also shows a warning until dismissed.

## Linux packages

Open [Sotto releases](https://github.com/stofll/Sotto/releases) and download the Debian package or AppImage labeled **Linux x86_64**. Pre-release testing on `main` also uses the seven-day `sotto-linux-x86_64` artifact from the manual Linux package workflow.

From the download directory, install the Debian package with `sudo apt install ./<filename>.deb`. To try the AppImage, run `chmod +x ./<filename>.AppImage` and then `./<filename>.AppImage`, replacing the placeholder with the downloaded name. If FUSE is unavailable, run `APPIMAGE_EXTRACT_AND_RUN=1 ./<filename>.AppImage`. Download a newer package to update.

The AppImage uses the host's graphics, audio and font libraries. On a minimal Ubuntu 24.04 X11 installation, install the tested runtime dependencies with `sudo apt install libegl1 libgles2 libegl-mesa0 libgl1-mesa-dri libglx-mesa0 libasound2t64 libasound2-plugins libfontconfig1 fonts-dejavu-core libfribidi0 libharfbuzz0b`.

CI builds on Ubuntu 22.04 and checks that both packages open a window under Xvfb on Ubuntu 24.04. It also loads the GigaAM adapter from both packages, checks its exports and verifies Debian package removal. The AppImage smoke test uses extraction mode. Rust CI decodes speech with GigaAM Multilingual v2, exercises an isolated PulseAudio input and checks pasting into a GTK editor under Xvfb. Hardware and desktop-specific permission dialogs still need native checks. To report results, include the workflow run, package format, distribution and X11 or Wayland session. Try recording and stopping with the hotkey, pasting into a focused editor, and cancelling a second recording.
