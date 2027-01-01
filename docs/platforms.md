# Platform support

| Platform | Status | Local speech models | Published installer |
| --- | --- | --- | --- |
| Windows x64 | Supported | Whisper (CPU/Vulkan), Sherpa-ONNX and TinyASR (CPU) | `.exe` setup + portable `.zip` |
| macOS arm64 | Supported | Whisper (CPU/Metal), Sherpa-ONNX and TinyASR (CPU) | `.dmg` |
| macOS x64 | Not promised | Requires separately pinned Sherpa x64 runtime (not in `sherpa-runtime.lock`) | Confirm per release |
| Linux x86_64 (glibc) | Supported (X11 & Wayland) | Whisper, Sherpa-ONNX and TinyASR (CPU) | `.deb` and `.AppImage` |

Windows x64 and Linux x86_64 require AVX2, FMA, and F16C for Whisper ([CPU baseline](RELEASE.md#cpu-instruction-baseline)). Linux arm64 and musl have no pinned Sherpa runtime. Sound cues and lowering other applications’ volume during dictation are Windows-only. The bundled [command line](cli.md) is available on Windows and macOS. Prerequisites and build commands live in [Development](development.md).

## Updates

Installed Windows and macOS builds support [signed in-app updates](verifying-downloads.md#update-signature-minisign). The current updater manifest has no Linux target. For Linux, quit Sotto and install the newer `.deb` over the existing package or replace the AppImage at its current path. Keep your data directories. For [Windows portable](portable.md), preserve the `data` folder when replacing the program files.

## Dictation shortcuts

Configure shortcuts in **Settings** or first launch (Escape cancels recording; rejected shortcuts keep the previous binding). Common OS/editing shortcuts (e.g., Ctrl/Cmd+C/V/X/Z/A/S/W/Q, Alt+Tab, Alt+F4, Win+L, Cmd+Space) are protected and cannot be bound; F1–F24 and numpad keys remain available.

- **Right modifiers & extra mouse buttons:** `Right Ctrl`, `Right Alt`/`Right Option`, `Right Cmd` (macOS only), and `Middle`/`Mouse 4`/`Mouse 5` work on Windows (Raw Input / mouse hook), macOS (`CGEventTap`, requires Accessibility), and Linux X11 (XInput 2.1). Wayland apps cannot grab these directly. In toggle mode, tap a right modifier alone (pressing another key or scrolling cancels it); on Windows, Right Alt can conflict with AltGr.
- **macOS Accessibility:** if revoked, grant access and return to Sotto (or click **Retry** in the shortcut notice) to rebind automatically.
- **Enter after paste (off by default):** sends Enter only after automatic paste dispatches; never used in copy-only mode or the paste test.

## Linux desktop integration

- **Microphone:** Sotto uses ALSA via CPAL (install `pipewire-alsa` or `libasound2-plugins` on PipeWire/PulseAudio desktops). **System default microphone** falls back to PipeWire/PulseAudio default routes; explicit devices require a unique device name.
- **X11:** supports standard shortcuts, XInput 2.1 right modifiers/mouse buttons, and auto-paste via XTest when an unshifted Latin `V` exists in the keymap (otherwise skips paste/Enter).

### Wayland

- **Shortcuts:** approved via the desktop [Global Shortcuts portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html). In hold mode, release the main key before modifiers (otherwise KDE may repeat characters into your editor, and GNOME may drop release — Sotto falls back to GNOME repeat timing or a 15 s cap when key repeat is off).
- **Auto-paste:** enable **Auto-paste** (or click **Allow**) to grant keyboard-only control via the [Remote Desktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html); revoke via **Settings → Advanced → Revoke access**. Requires an unambiguous native Wayland `Ctrl+V` keymap (mixed US/Cyrillic layouts or XWayland-only maps fall back to manual paste/History). **Unreleased:** Sotto follows a remapped left Ctrl key, including when you swap left Ctrl and left Alt.
- **Desktops without Global Shortcuts:** bind `Sotto --toggle-dictation` (and optionally `Sotto --cancel-dictation`, or the full AppImage path) in desktop shortcut settings while Sotto is running.
- **AppImage desktop entry & overlay:** on Wayland, AppImage creates a hidden `$XDG_DATA_HOME/applications/com.sotto.app.AppImage.desktop` entry so portals recognize it (keep the AppImage at a stable path without quotes/shell metacharacters; delete the entry if you move or remove it). The floating overlay requires `gtk-layer-shell`; without it, Sotto uses non-focus-stealing desktop notifications.

## Linux packages

Download the **Linux x86_64** `.deb` or `.AppImage` from [Releases](https://github.com/stofll/Sotto/releases/latest). [Verify the checksum](verifying-downloads.md#checksums), substitute the downloaded version for `X.Y.Z`, then use the commands for your format.

```bash
sudo apt install ./Sotto_X.Y.Z_amd64.deb
# Or AppImage (add APPIMAGE_EXTRACT_AND_RUN=1 if FUSE is unavailable):
chmod +x ./Sotto_X.Y.Z_amd64.AppImage
./Sotto_X.Y.Z_amd64.AppImage
```

On minimal Ubuntu 24.04 X11 hosts, AppImage needs host graphics/audio/font libraries (`libegl1 libgles2 libegl-mesa0 libgl1-mesa-dri libglx-mesa0 libasound2t64 libasound2-plugins libfontconfig1 fonts-dejavu-core libfribidi0 libharfbuzz0b`). When reporting Linux issues, include distro, package format, and X11 vs. Wayland session.
