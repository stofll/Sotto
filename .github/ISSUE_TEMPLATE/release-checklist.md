---
name: Release Checklist
about: Verify, publish, and follow up on a Sotto release.
title: 'Release vX.Y.Z checklist'
labels: release
assignees: ''
---

<!-- Record actual results and blockers. Follow the release runbook; do not treat successful compilation as proof of native behavior. -->

## Prepare

- [ ] Prepare Release ran on `main` (scheduled beta or manual run) with the intended channel, bump or exact base version.
- [ ] Dependency review and required checks completed: [release preparation](https://github.com/stofll/Sotto/blob/main/docs/RELEASE.md#pre-release) and [testing](https://github.com/stofll/Sotto/blob/main/docs/testing.md).
- [ ] Source tree passed Rust CI and UI tests; the bot committed only version changes and pushed the intended tag.

## Build and verify

- [ ] Windows, macOS and Linux draft release jobs and the artifact path checks pass.
- [ ] Draft contains all [required assets](https://github.com/stofll/Sotto/blob/main/docs/RELEASE.md#draft-contents), including update signatures, checksums, the portable ZIP, and dependency/license reports.
- [ ] Windows and macOS installers tested with isolated data; model loading, recording, stop/cancel, and paste/copy checked. Record OS versions, models, and results below.
- [ ] Linux x86_64 Debian package and AppImage checked in an isolated profile: use a separate test user (required for cloud-provider Secret Service checks and Wayland AppImage portal launchers; temporary `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `SOTTO_DATA_DIR`, `SOTTO_MODELS_DIR`, and `SOTTO_LOG_DIR` overrides do not isolate the keyring or desktop portal session). Record X11 and Wayland results for shortcuts, portal permissions, audio, overlay, copy/paste and manual upgrades.
- [ ] Windows portable ZIP tested, including manual update while preserving its data folder.

## Publish

- [ ] Release description follows the [release notes template](https://github.com/stofll/Sotto/blob/main/docs/RELEASE.md#whats-new-template); placeholders and empty sections removed, changelog link checked.
- [ ] Required user actions and known limitations documented; release blockers resolved.
- [ ] Draft published after verification. Betas retain the GitHub prerelease flag. Check the update channel on installed Windows and macOS builds.

## Follow up

- [ ] Signed updates tested on installed Windows and macOS builds.
- [ ] EN/RU site, platform links, model filters, FAQ and summaries agree with the latest stable release. Review GitHub About and topics when platform support changes.
- [ ] Release health and new issues reviewed during the first 24 hours; use the [rollback procedure](https://github.com/stofll/Sotto/blob/main/docs/RELEASE.md#rollback-procedure) if needed.

## Results and blockers

<!-- Add verification results, CI links, and any remaining limitations. Keep signing keys, credentials, recordings, and personal data out of this issue. -->
