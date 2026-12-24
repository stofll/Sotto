# Product telemetry

> **Maintainer contract.** For the user-facing privacy notice, see [Privacy](privacy.md). The typed Rust event definitions in `desktop/src-tauri/src/telemetry.rs` (and `telemetry/decisions.rs`) are authoritative for exact field lists.

Sotto sends privacy-minimized usage events directly from Rust to PostHog Cloud EU (`https://eu.i.posthog.com/capture/`). There is no browser analytics SDK, autocapture, session replay, exception capture, or click tracking.

## Policy and lifecycle

- **Opt-out default.** Missing `telemetry_enabled` in `config.json` means enabled. Explicit `false` stops ordinary capture and new delivery attempts. In-flight requests can finish and queued events can resume on re-enable. If the config exists but cannot be parsed, telemetry stays disabled for that run.
- **One-time notice:** an installation without a stored `telemetry_enabled` boolean shows a one-time notice after the first successful dictation. Choosing to disable stops ordinary events immediately and sends at most one direct, non-queued, non-retried `telemetry.disabled` request (5 s timeout).
- **Config & storage:** `telemetry_enabled` and `telemetry_session_timeout_minutes` (clamped to `5..=120`, default `30`) are saved through `save_config` without restarting. Installation identity is a random UUIDv4 stored in SQLite `telemetry_meta` (`distinct_id`). Pending events sit in `telemetry_outbox` (max 1,000 rows / 7 days TTL, 15 s HTTP timeout, bounded exponential retry on network/429/5xx, drop 4xx).
- **Non-blocking:** telemetry errors never block recording, transcription, paste, or startup.

## Build and PostHog configuration

- **Release builds:** embed the public PostHog project ingest token via `SOTTO_POSTHOG_API_KEY` (or fallback `POSTHOG_API_KEY`). See [Release process](RELEASE.md#telemetry-ingest-token) for CI vs local script behavior.
- **Debug builds:** read only `SOTTO_POSTHOG_DEV_API_KEY` (pointing to a separate dev project) and must use an isolated `SOTTO_DATA_DIR` so they never share a live installation ID or outbox.
- **No token:** no events are queued and neither the delivery worker nor session watcher starts.
- **PostHog project settings:** every event sets `$process_person_profile: false` and `$geoip_disable: true`. Also disable IP capture, autocapture, session replay, exception capture, and person profiles in the PostHog project, enforce MFA, and set a billing guard.

## Event contract (schema version 3)

Every event carries `schema_version` (`3`), `app_version`, `release_channel` (`dev` / `beta` / `stable`), `os`, `os_major`, and `arch`.

| Event family | Purpose |
| --- | --- |
| `app.started` | Launch mode, resolved/system language, and low-cardinality feature/setting snapshot (never starts a usage session). |
| `telemetry.*` | Notice shown/details/dismissed and opt-in/opt-out decisions with coarse usage buckets (`transcription_count_bucket`, `days_since_first_use_bucket`). |
| `transcription.completed` / `.failed` / `.cancelled` | Source (`microphone`/`file`), pipeline mode, engine, allow-listed provider/service, catalog model ID/name (or `custom_local`/`custom_cloud`), compute backend, durations, output/correction buckets, paste dispatch result, and allow-listed failure stage/reason. |
| `onboarding.*`, `model.*`, `history.*`, `mic_test.started` | Typed UI events via `track_ui_event` (never start a usage session). |
| `usage_session.finished` | Active session duration and counts, closed after inactivity timeout or orderly exit (in-flight transcriptions extend the session). |

`stt_service` and `llm_service` classify known preset endpoints locally by exact host match (Azure Speech maps via adapter label; localhost servers stay `custom`). Adding a provider preset without updating the allowlist silently merges its traffic into `custom`.

## Data that must never be sent

Never add a generic event name or arbitrary JSON payload helper. Telemetry must never contain:

- transcripts, formatted output, prompts, or clipboard contents;
- audio samples or recordings;
- filenames, filesystem paths, usernames, or hostnames;
- API keys, custom endpoints, provider responses, or raw error messages;
- microphone names, focused-window details, or application titles.

Local models outside the catalog become `custom_local` with no display name. Cloud STT and LLM model strings are captured only after a completed/responded call and normalized to bounded safe labels (or `custom_cloud` / `custom_llm`).

## Analytics interpretation notes

- All Sotto dimensions are **event properties** (person profiles are disabled). Optional properties are omitted rather than sent as `"None"`; do not backfill missing `llm_provider` from settings, and keep unfiltered `transcription.completed` as the denominator for LLM adoption.
- Compute DAU/WAU/MAU from unique `distinct_id` on `transcription.completed` over the whole window (never sum daily uniques). Failure rate = `failed / (completed + failed)`; cancellation rate = `cancelled / (completed + failed + cancelled)`. Group models by `stt_model` (not display name) for stability across renames, and treat reported opt-outs as a lower bound.
