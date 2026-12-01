# Platform support

Sotto is a desktop dictation application for Windows and macOS. The table below describes the support policy for the current tree; a CI build is not by itself a promise of a published installer.

| Platform | Status | Local speech models | Published installer |
| --- | --- | --- | --- |
| Windows x64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS arm64 | Supported | Whisper and the Sherpa-ONNX bundles | Release workflow target |
| macOS x64 | Not currently promised | A local native build requires a separately pinned Sherpa x64 runtime; none is currently in `scripts/sherpa-runtime.lock` | Confirm per release |
| Linux | Experimental CI/build target | Whisper when built locally | No supported artifact currently documented |

Linux builds are experimental; full functionality is not guaranteed.

The bundle catalogue is gated on `#[cfg(any(windows, target_os = "macos"))]`, so Windows and macOS carry the same set; there are no Windows-only entries in it. See [Models](models.md) for the families and their languages.

The macOS deployment minimum is configured in the Tauri bundle metadata. Check the current release notes before relying on a particular architecture or installer format.

Platform-specific prerequisites, permissions, and the commands contributors should use are all in [Development](development.md).

## Platform caveats

- Windows x64 requires AVX2, FMA and F16C CPU instructions, including for GPU-enabled builds. Whisper's CPU backend follows the fixed [release baseline](RELEASE.md#cpu-instruction-baseline) rather than the build machine's instruction set.
- Sherpa-ONNX bundles run on CPU on Windows and macOS. On macOS, ONNX Runtime is statically linked into Sotto and the bundled GigaAM Multilingual v2 adapter. Linux currently exposes only Whisper models.
- Whisper is the portable local engine; GPU acceleration depends on the build target and available native toolchain.
- Sound cues play only on Windows. On macOS the settings are saved, but no cue is heard yet.
- Microphone capture, global shortcuts, clipboard access, and accessibility behavior are platform-specific. Report a problem with OS version, hardware, app version, and exact reproduction steps.
