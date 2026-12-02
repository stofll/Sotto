# Platform support

Sotto is a desktop dictation application for Windows and macOS. The table below describes the support policy for the current tree; a CI build is not by itself a promise of a published installer.

| Platform | Status | Local speech models | Published installer |
| --- | --- | --- | --- |
| Windows x64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS arm64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS x64 | Not currently promised | A local native build requires a separately pinned Sherpa x64 runtime; none is currently in `scripts/sherpa-runtime.lock` | Confirm per release |
| Linux x86_64 | Experimental | Whisper on CPU in CI packages | Test `.deb` and AppImage from GitHub Actions |

The bundle catalogue is gated on `#[cfg(any(windows, target_os = "macos"))]`, so Windows and macOS carry the same set; there are no Windows-only entries in it. See [Models](models.md) for the families and their languages.

The macOS deployment minimum is configured in the Tauri bundle metadata. Check the current release notes before relying on a particular architecture or installer format.

Platform-specific prerequisites, permissions, and the commands contributors should use are all in [Development](development.md).

## Platform caveats

- The Windows x64 and experimental Linux x86_64 packages require AVX2, FMA and F16C for Whisper. The [CPU baseline](RELEASE.md#cpu-instruction-baseline) also applies to GPU-enabled Windows builds.
- Sherpa-ONNX bundles run on CPU on Windows and macOS. On macOS, ONNX Runtime is statically linked into Sotto and the bundled GigaAM Multilingual v2 adapter. Linux currently exposes only Whisper models.
- Whisper is the portable local engine; GPU acceleration depends on the build target and available native toolchain.
- Sound cues play only on Windows. On macOS the settings are saved, but no cue is heard yet.
- Microphone capture, global shortcuts, clipboard access, and accessibility behavior are platform-specific. Report a problem with OS version, hardware, app version, and exact reproduction steps.

## Trying the Linux packages

Open [manual Linux package builds from main](https://github.com/stofll/Sotto/actions/workflows/linux-packages.yml?query=branch%3Amain+event%3Aworkflow_dispatch), select a successful run and download the `sotto-linux-x86_64` artifact while signed in. Maintainers can start a fresh run on `main` when the seven-day artifact expires.

Extract the archive. On Ubuntu, install the Debian package with `sudo apt install ./deb/*.deb`. To try the AppImage, run `chmod +x appimage/*.AppImage` and then `./appimage/*.AppImage`. If FUSE is unavailable, run `APPIMAGE_EXTRACT_AND_RUN=1 ./appimage/*.AppImage`. Download a newer artifact to update.

The AppImage uses the host's graphics, audio and font libraries. On a minimal Ubuntu 24.04 X11 installation, install the tested runtime dependencies with `sudo apt install libegl1 libegl-mesa0 libgl1-mesa-dri libglx-mesa0 libasound2t64 libfontconfig1 fonts-dejavu-core libfribidi0 libharfbuzz0b`.

CI builds on Ubuntu 22.04 and checks that both packages open a window under Xvfb on Ubuntu 24.04. It also checks Debian package removal. The AppImage smoke test uses extraction mode. Microphone capture, global hotkeys and paste still need verification on a real desktop. To report results, include the workflow run, package format, distribution and X11 or Wayland session. Try recording and stopping with the hotkey, pasting into a focused editor, and cancelling a second recording.
