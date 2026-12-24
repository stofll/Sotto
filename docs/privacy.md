# Privacy and network behavior

Sotto transcribes locally by default. Cloud speech-to-text and LLM formatting are optional and require configuring a provider profile.

## Product telemetry

Telemetry is **enabled by default (opt-out)** and can be turned off at any time in **Settings → Advanced → Telemetry** (a one-time notice also appears after the first successful dictation). Turning it off stops new ordinary events immediately and makes at most one non-retried final opt-out report to PostHog Cloud EU.

Events are sent directly from Rust using a random UUIDv4 installation ID (not derived from any account, hostname, path, or hardware ID). They include app version, release channel, OS/arch, language resolution, and low-cardinality feature/usage buckets — never transcripts, prompts, clipboard contents, audio, filenames, paths, usernames, hostnames, API keys, provider responses, microphone names, focused-window details, or raw errors.

For the versioned event contract and build/PostHog controls, see [Telemetry](telemetry.md).

## Network requests

Sotto contacts only:

- your configured cloud STT or LLM provider, when enabled (Gemini STT requests opt out of Google interaction storage; OpenCode Go sends a fresh random session ID per operation);
- the model hosting endpoint when you download a model (all catalog files are SHA-256 verified);
- GitHub Releases for update checks (every 6 hours while Settings is active; stable by default, or opt-in betas via **Help → Updates → Receive beta builds**), release notes, and user-approved update downloads (signature and signed version verified before install; disabled in debug and portable builds);
- PostHog Cloud EU for telemetry while enabled (if the build includes an ingest token).

The UI uses system fonts and loads no third-party CDN assets.

## LLM prompts and safety checks

The **System prompt** on the AI page is the exact prompt sent to your LLM profile (saved custom prompts survive updates; **Restore the built-in** resets to the preset; supports `{{language}}`, `{{app}}`, `{{datetime}}`). Dictated text is sent in a separate `<dictation>` message (chunked with `<preceding_text>` read-only context for long texts).

Built-in safety checks strip reasoning blocks and fall back to the local transcript on empty responses, meta-commentary, excessive word loss, dropped negations/numbers, or altered Latin terms in mostly Russian text. Rejected responses stay local under **History → LLM variant** for manual inspection or replacement.

## Local data, clipboard, and permissions

- **Recordings & sounds:** saving audio recordings (**Settings → Advanced → Save audio recordings**) is off by default (keeps the newest 50 WAVs in a `recordings` folder separate from `logs`, deleted together with History entries or cancelled sessions). Custom sound cues are copied into `sounds` without storing their original path.
- **CLI & focused window:** [`sotto`](cli.md) reads local config/history on demand with no network or telemetry. The overlay `target` element holds the focused app name in memory during the recording only — never written to disk, logs, or telemetry.
- **Linux input permissions:** on X11, standalone right-modifier/mouse shortcuts grab only their bound key/button via XInput2 (never typed text). On Wayland, global shortcuts and **Auto-paste** use the desktop portals (keyboard-only, no screen capture or persistent token; revoke anytime via **Settings → Advanced → Revoke access**).
- **Clipboard preservation:** pasting uses the system clipboard. With **Keep clipboard unchanged** (`preserve_clipboard`), Sotto snapshots supported formats before auto-paste, marks dictated text as transient (excluded from Win+V / cloud clipboard / `org.nspasteboard.TransientType`), and restores the previous clipboard ~0.5 s later unless a new copy arrived (Windows: memory formats except GDI/OLE internals, guarded via `Sotto.ClipboardOwner`; macOS: all pasteboard items via change count; Linux: plain text or one PNG up to 64 MiB / 16 MP, skipping Wayland KDE password hints). If a supported format cannot be read, Sotto skips pasting and keeps the text in History; if both history and delivery fail, Settings shows an in-memory **Unsaved dictation** recovery box.

### Where data is stored

| Data | Windows | macOS |
| --- | --- | --- |
| Settings (`config.json`) | `%APPDATA%\com.sotto.app` | `~/Library/Application Support/com.sotto.app` |
| History/stats DB, logs, recordings, custom cues | `%LOCALAPPDATA%\com.sotto.app` | `~/Library/Application Support/com.sotto.app` |
| Downloaded models | `%LOCALAPPDATA%\sotto\models` | `~/Library/Caches/sotto/models` |
| API keys | Credential Manager (`*.sotto`) | Keychain (service `sotto`) |

On Windows, audio ducking temporarily stores active session volumes in `output-duck.json` inside the history folder until restored (cleaned up within 7 days after a crash). Portable Windows copies store everything except API keys in `data` beside `Sotto.exe` ([Portable version](portable.md)).

Automatic migration from builds `≤ 0.1.3` (`~/.speech_to_text`, Python `history.json`, `speech-to-text` keychain service) has been retired; upgrade through [v0.3.1](https://github.com/stofll/Sotto/releases/tag/v0.3.1) or copy files manually.

### Removing all data

- **Windows:** run the uninstaller and check **Delete application data** (removes all paths above, API keys, and pre-0.1.3 folders; normal updates keep all data).
- **macOS:** move Sotto to Trash, delete the folders in the table above (and `~/.speech_to_text` if present), and remove `sotto` / `speech-to-text` entries in Keychain Access.

## User-initiated GitHub reports

**Help → Report a problem** opens a browser draft on GitHub with an optional, previewed technical summary (which appears in the URL/browser history) and lets you save a local sanitized log file (never uploaded by Sotto; see [Troubleshooting](troubleshooting.md#report-a-problem-or-suggest-an-improvement)). Report security vulnerabilities privately per [SECURITY.md](../SECURITY.md).
