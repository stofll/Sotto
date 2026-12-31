# Documentation

These guides follow `main`. See [stable release notes](https://github.com/stofll/Sotto/releases/latest) for the published build. Every file in `docs/` is listed here; where a guide disagrees with executable code or CI configuration, the code/CI is authoritative.

## Using Sotto

- [First launch](onboarding.md) — introduction, model download, interface languages, skip and resume.
- [Platform support](platforms.md) — supported targets, shortcuts, and Linux X11/Wayland integration.
- [Models](models.md) — choose Whisper, Sherpa or TinyASR by language, download size, RAM and live preview.
- [Portable version](portable.md) — Windows ZIP keeping its data beside the executable.
- [Overlay appearance](overlay.md) — templates, constructor, positioning, and window size invariants.
- [Dictionaries](dictionaries.md) — built-in/personal term sets, replacement rules, templates, spelling, and verbal tics.
- [Numbers and punctuation](dictation-formatting.md) — Russian numbers, dimensions, formulas, and punctuation removal.
- [Command line](cli.md) — search retained dictations, preview corrections, and draft JSON imports with `sotto`.
- [Privacy](privacy.md) — local, hybrid and cloud modes, telemetry opt-out, network calls, clipboard preservation, and data paths.
- [Verifying a download](verifying-downloads.md) — checksums, minisign verification, and opening unsigned builds.
- [Troubleshooting](troubleshooting.md) — common installation, permission, paste, and cloud issues.

## Contributing and maintenance

- [Architecture](architecture.md) — application boundaries, window entry points, and overlay event lifetime.
- [Development](development.md) — prerequisites, local loop, Sherpa native setup, CSP, capabilities, and i18n.
- [Installers](installers.md) — Windows custom setup, NSIS template edits, and macOS DMG packaging.
- [Testing](testing.md) — pre-PR checks, docs gate, opt-in model suites, and native verification.
- [Browser UI testing](ui-testing.md) — Playwright harness, isolation rules, and README screenshot/GIF capture.
- [Release process](RELEASE.md) — Prepare Release automation, signing, updater keys, draft assets, and rollback.
- [Telemetry](telemetry.md) — maintainer event contract, forbidden data, and PostHog setup.
- [Benchmarks](benchmarks.md) — Criterion microbenchmarks, catalog speed references, and timing logs.
- [Local speech evaluation](speech-evaluation.md) — isolated audio/text evaluation, scoring, and local audio review UI.
