# Architecture overview

Sotto is a Tauri desktop application with a React/TypeScript frontend and a Rust backend. The frontend invokes a deliberately small command/event bridge (`desktop/src/bridge/`); the Rust side owns audio capture, local model execution, cloud adapters, clipboard/paste integration, settings, history, statistics, and telemetry.

The default dictation path is:

```text
global hotkey → audio capture → local STT → optional text formatting → paste/copy
```

File transcription uses the same speech pipeline without touching the focused window or adding the result to history. Cancellation is available from file decoding through optional LLM processing, and leaving the file panel cancels its active session.

Decoding checks cancellation between packets; an in-progress blocking file read or codec call must finish before the engine claim is released. Speech recognition checks cancellation between Whisper encoder windows/decoder steps, streaming decode steps, offline Sherpa fragments, and TinyASR segments. Once recognition finishes, other dictations can use the engine independently.

Local recognition uses Whisper, Sherpa-ONNX or TinyASR. The model manifest defines live preview support. On `main`, TinyASR only starts a preview when the overlay needs live output. The full recording is decoded on stop. File transcription skips preview. See [Models](models.md) for release differences and [Privacy](privacy.md#which-provider-sees-what) for hybrid and cloud routing.

The frontend has two entry points, one per window:

- `index.html` — settings (with first-launch onboarding loaded lazily; a pending model choice is persisted separately so an interrupted download never breaks the active route).
- `overlay.html` — the recording overlay.

Rust opens each window at its own URL so the overlay never downloads the settings UI. The system tray uses a native menu. Shared bridge, i18n, and React code is extracted into common chunks.

Rust classifies a new installation before startup settings writes, preserving existing installations and unfinished introductions; see [First launch](onboarding.md).

## Overlay presentation and event lifetime

Keep overlay session transitions and cancellation in `useOverlaySession`, and visual layout in the overlay components and stylesheet. Appearance preferences come from configuration; native geometry changes run through the same worker queue as show/hide.

A hide does not conceal the window at once: the worker emits `overlay-leaving`, the WebView plays its exit, and the window is concealed after `LEAVE_DURATION` in `overlay.rs`. A show arriving during the exit cancels concealment so a new dictation never waits.

Audio levels belong to the level/waveform component so frequent samples do not rerender the whole window; time updates run only while recording or waiting for post-processing. New visual variants must preserve the session contract, cancel path, and named native window sizes documented in [Overlay appearance](overlay.md#sizes-and-invariants).

Architectural boundaries (bridge-only Tauri calls, overlay entry isolation, `Card`/notice reuse, `bridge/events.subscribe` default, one name per CSS token, and exit duration parity with `LEAVE_DURATION`) are enforced mechanically in `desktop/src/architecture.test.ts`.
