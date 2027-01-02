# Privacy and network behavior

Sotto transcribes locally by default. Cloud speech-to-text and LLM formatting are optional and require configuring a provider profile.

## Which provider sees what?

| Recognition mode | Audio | Text |
| --- | --- | --- |
| Local (default) | Decoded on this computer | Local cleanup only |
| Local recognition + LLM (hybrid) | Decoded on this computer | Sent to the selected LLM, which can run locally or remotely |
| Cloud recognition | Entire recording sent to the speech provider | Optional further processing uses the selected LLM |

These choices also apply to file transcription. Its result stays in the file panel, outside dictation history and automatic paste. Reprocessing an existing history entry with a cloud LLM sends its text.

**Unreleased.** Dictation and file transcription use the recognition and formatting settings selected at the start. If the mode or destination differs when Sotto checks it before dispatch, Sotto stops the cloud upload with a notice (keeping any opted-in WAV recording) or keeps the local text without starting LLM formatting. Changing profiles cannot recall requests already sent.

OpenAI-compatible transcription endpoints (including OpenAI and Groq), Gemini Transcribe, ElevenLabs Scribe and Azure Speech MAI-Transcribe accept audio. ElevenLabs and Azure Speech are speech-only. For formatting, use OpenAI, Anthropic, Gemini, OpenCode Go or an OpenAI-compatible endpoint such as a local Ollama or LM Studio server.

## Product telemetry

Telemetry is **enabled by default (opt-out)**. After the first successful dictation, the main window shows a notice if you have not made a choice. You can turn telemetry off at any time in **Settings → Advanced → Telemetry**.

Turning it off stops collection of ordinary events and new delivery attempts. An in-flight request may finish. Pending events remain in the local queue and can be sent if you turn telemetry back on.

Sotto makes at most one final attempt to report the opt-out to PostHog Cloud EU using the same installation ID. It never queues or retries that report. Disabling telemetry does not retract delivered events.

Events are sent directly from Rust using a random UUIDv4 installation ID (not derived from any account, hostname, path, or hardware ID). They include app version, release channel, OS/arch, language resolution, and low-cardinality feature/usage buckets — never transcripts, prompts, clipboard contents, audio, filenames, paths, usernames, hostnames, API keys, provider responses, microphone names, focused-window details, or raw errors.

For the versioned event contract and build/PostHog controls, see [Telemetry](telemetry.md).

## Network requests

Sotto contacts only:

- your configured cloud STT or LLM provider, when enabled (Gemini STT requests opt out of Google interaction storage; OpenCode Go sends a fresh random session ID per operation);
- the model hosting endpoint when you download a model (all catalog files are SHA-256 verified);
- GitHub Releases for update checks (every 6 hours while Settings is active; stable by default, or opt-in betas via **Help → Updates → Receive beta builds**), release notes, and user-approved update downloads (signed in-app updates for installed Windows and macOS builds, manual installation on Linux, checks disabled in debug and portable builds);
- PostHog Cloud EU for telemetry while enabled and the final opt-out report (if the build includes an ingest token).

The UI uses system fonts and loads no third-party CDN assets.

## LLM prompts and safety checks

The **System prompt** on the AI page is the exact prompt sent to your LLM profile (saved custom prompts survive updates; **Restore the built-in** resets to the preset; supports `{{language}}`, `{{app}}`, `{{datetime}}`). Dictated text is sent in a separate `<dictation>` message (chunked with `<preceding_text>` read-only context for long texts).

Sotto strips reasoning blocks and falls back to the local transcript for empty answers or comments about the text. Neither becomes an LLM variant.

When an answer drops too many words or changes meaning (for example, by losing a negation, changing a number, or altering a Latin term in mostly Russian text), Sotto keeps the local transcript. For saved dictations, you can inspect the rejected answer under **History → LLM variant** and choose whether to use it.

## Local data, clipboard, and permissions

- **Recordings** are off by default. Enable **Settings → Advanced → Save audio recordings** to keep WAV files in `recordings`, separate from `logs`. Sotto keeps the newest 50 by default. You can change the limit or choose unlimited storage.
- **Deleting recordings.** Cancelling a dictation or deleting its History entry removes its recording. If recognition fails or returns no text, the WAV can remain without a History entry. Clearing History leaves those files in place until the recording limit removes them or you delete them from the folder.
- **Custom sound cues** are copied into `sounds` without storing their original path.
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

**Linux** uses the XDG directories below. Each variable defaults to the path in parentheses when unset.

| Data | Linux path |
| --- | --- |
| Settings | `$XDG_CONFIG_HOME/com.sotto.app` (`~/.config/com.sotto.app`) |
| History, statistics, logs, recordings, custom cues | `$XDG_DATA_HOME/com.sotto.app` (`~/.local/share/com.sotto.app`) |
| Downloaded models | `$XDG_CACHE_HOME/sotto/models` (`~/.cache/sotto/models`) |
| API keys | Desktop Secret Service, service `sotto` |

On Windows, audio ducking temporarily stores active session volumes in `output-duck.json` inside the history folder until restored (cleaned up within 7 days after a crash). Portable Windows copies store everything except API keys in `data` beside `Sotto.exe` ([Portable version](portable.md)).

Automatic migration from builds `≤ 0.1.3` (`~/.speech_to_text`, Python `history.json`, `speech-to-text` keychain service) has been retired; upgrade through [v0.3.1](https://github.com/stofll/Sotto/releases/tag/v0.3.1) or copy files manually.

### Removing all data

- **Windows:** run the uninstaller and check **Delete application data** (removes all paths above, API keys, and pre-0.1.3 folders; normal updates keep all data).
- **macOS:** move Sotto to Trash, delete the folders in the table above (and `~/.speech_to_text` if present), and remove `sotto` / `speech-to-text` entries in Keychain Access.
- **Linux:** remove saved keys in Sotto or your desktop keyring and revoke any Wayland permissions. Quit Sotto, uninstall the Debian package or remove the AppImage, then remove only the Sotto directories listed above. For AppImage, also remove the [portal desktop entry](platforms.md#wayland). Check any custom data, model or log directory overrides separately.

## User-initiated GitHub reports

**Help → Report a problem** opens a browser draft on GitHub with an optional, previewed technical summary (which appears in the URL/browser history) and lets you save a local sanitized log file (never uploaded by Sotto; see [Troubleshooting](troubleshooting.md#report-a-problem-or-suggest-an-improvement)). Report security vulnerabilities privately per [SECURITY.md](../SECURITY.md).
