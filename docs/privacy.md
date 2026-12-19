# Privacy and network behavior

Sotto performs local transcription by default. Cloud speech-to-text and LLM formatting are optional and require the user to configure a provider.

## Product telemetry

Telemetry is enabled by default and can be turned off at any time in **Settings → Advanced → Telemetry**. Turning it off takes effect at once; re-enabling it shows an explanation of the collected events first.

After the first successful dictation on an installation without a stored telemetry choice, the main window shows a one-time notice explaining what is sent, with buttons to keep it on or disable it. Choosing either option stores the decision; closing the notice hides it until the next launch.

The Rust process sends a small allow-listed set of de-identified usage events directly to PostHog Cloud EU. Events use a random installation ID; they are not derived from an account, username, hostname, MAC address, path, or hardware fingerprint.

Events include the application version and release channel. Known cloud service names are classified locally from the request endpoint; unknown services are reported as `custom`, without transmitting the endpoint.

Telemetry does not send transcript text, formatted output, prompts, clipboard contents, audio, filenames, filesystem paths, usernames, hostnames, API keys, provider responses, microphone names, focused-window details, or raw errors.

At startup Sotto reports the system language from a fixed list, whether a translation is available, the resolved interface language and whether it was chosen automatically. It does not send the full system locale. Brazilian and European Portuguese and the two Chinese writing systems have separate labels.

While telemetry is on, Sotto records when the notice appears, when you open the explanation or dismiss the notice, and when you choose to keep telemetry on. Re-enabling telemetry also records a decision. Decisions include where you made the choice, the interface language and ranges for lifetime dictations and days since the first dictation, based on local statistics.

Turning telemetry off in the app stops new ordinary events and delivery attempts immediately. A request already in progress may still complete. Separately, Sotto makes one final attempt to report the change to PostHog, as described in **What telemetry sends**.

The final report includes the decision details, time, app version and release channel, OS, architecture and the same random installation ID. This links the decision to earlier events. Sotto never queues or retries this request. Turning telemetry off does not retract events already sent. Pending ordinary events can resume delivery if you turn telemetry back on.

See [telemetry.md](telemetry.md) for the versioned event contract. That file also contains maintainer-only deployment details and is not a substitute for a privacy notice.

## Network requests

The application may contact:

- the configured cloud STT or LLM provider, sending the audio/text required by that provider (Gemini cloud STT requests ask Google not to store the interaction);
- the model hosting endpoint used by the model downloader;
- GitHub Releases for automatic and manual update checks in installed release builds, for an update download after the user requests installation, and for release notes before installation or after an upgrade when they are not cached;
- PostHog Cloud EU for telemetry while enabled and one final opt-out report when disabled in the app, if the build includes an ingest token.

For OpenCode Go, each connection check or text formatting operation sends a fresh random session ID. Retries and chunks of the same operation share that ID so the provider can route related requests together.

The application UI uses system fonts and does not load font assets from a third-party CDN.

Update checks use stable releases by default. Enabling **Help → Updates → Receive beta builds** also queries the public GitHub Releases list to find newer published betas; the choice is saved locally. Update checks send no audio, transcripts, provider credentials, or application history, and installation still requires an explicit click.

While the settings window is visible and active, Sotto checks for updates on opening and every six hours; a check that fails is retried after 30 minutes. A quiet notice at the top of the window appears at most once every 24 hours, waits until dictation and open dialogs finish, and disappears after 12 seconds; hovering or focusing its controls pauses dismissal. **Update now** starts the installation in Help, which shows the download progress and any error; nothing is downloaded until it is clicked.

The reminder timestamp is saved locally in settings so restarting the app does not repeat it immediately. Debug and portable builds do not check for installable updates.

Before installing an update, Sotto verifies its signature and requires the release version to match the version authenticated by that signature. Missing or mismatched signed versions are rejected.

Review provider settings before enabling a cloud workflow. Do not put secrets, transcripts, recordings, or provider responses into public bug reports.

## LLM prompts

The System prompt field on the AI page contains all instructions Sotto sends to the selected LLM profile. You can edit every rule; Sotto does not append mandatory instructions. The source text is sent separately inside a `<dictation>` block; when a long text is processed in parts, each part after the first is preceded by the end of the previous part in a `<preceding_text>` block marked as context only. The built-in presets use English instructions and preserve the language of each source passage, including mixed-language text.

Save your prompt before testing it. Saved custom prompts survive updates unchanged; **Restore the built-in** replaces a custom prompt with the current preset and resumes receiving preset updates. The paragraph and list presets are starting points, and all their rules remain editable.

Versions up to 0.3.2-beta.1 appended fixed response and data-boundary rules to every prompt. A custom prompt saved in those versions no longer receives them, so copy the relevant rules from a preset if you need them.

Custom templates can still use `{{language}}`, `{{app}}` and `{{datetime}}`. Legacy `{{text}}` and `{{transcript}}` markers are removed from the system prompt; the source text is always sent in the separate message. An empty prompt skips LLM processing and inserts the local transcript. Response handling still removes reasoning blocks and falls back to the source text for empty responses, comments about the text or excessive word loss; changing the prompt does not disable these checks.

The response is also rejected when it changes the meaning: it has fewer negations than the source, drops a number from it (amounts and list numbers included, while thousands separators and decimal commas may change), or alters a Latin-script name inside mostly Russian text. History names the reason. These checks compare words, not meaning, so they cannot catch every distortion. Number formatting, ranges and repeated stutters pass, and so does a Latin term written like another term of the same dictation with one letter more or fewer, as a misheard «PD» beside «PDF». An abandoned false start or a spoken self-correction that drops a negation or a number, and other legitimate corrections of a recognised English term in Russian text, also fall back to the local transcript.

A response rejected by these checks or by excessive word loss is not discarded. The history entry keeps it under **LLM variant**, with a diff against the inserted text and the reason; **Replace the text** stores it in the entry. A comment about the text is not kept, since it cannot replace the dictation. Like the rest of the history, it stays on this computer.

## Local data

History, settings, telemetry outbox data, and optional audio recordings are stored locally by the application. To request help, share only the minimum redacted logs needed to reproduce a problem.

The optional [`sotto` command line](cli.md) reads saved dictations on request within your history limits. It uses no telemetry or network service. Its output, search arguments and dictionary drafts may contain private text. Check how your terminal and any agent you use handle this data.

Audio recordings are off by default. When **Settings → Advanced → Save audio recordings** is on, every dictation is kept as a WAV file in the `recordings` folder and can be played from History. The newest 50 are kept unless you choose another limit.

A recording is deleted with its History entry: when you delete the entry, clear History, or the History retention limits remove it. A cancelled dictation's recording is deleted as well. A dictation that produced no text or failed to transcribe has no History entry, so its recording stays in the folder until the recordings limit removes it or you delete it there.

The folder is separate from the logs, so sharing the logs folder does not share your voice. Builds before this change kept recordings inside `logs`, and the first launch of a newer build moves them out.

An audio file chosen as a sound cue is copied into the `sounds` folder as a short WAV, one per cue, and replaced when you choose another file for that cue. The settings keep only the original file's name to label it, not its location.

When an overlay recipe shows the **target** element, the overlay asks the application for the name of the focused program as it was when the recording started, so it can say where the text will go. The name stays in memory for that recording: it is not saved, written to the logs or sent anywhere, and telemetry never includes focused-window details.

On Linux X11, an optional standalone right-modifier shortcut uses XInput2 while that binding is active. The listener distinguishes the selected key from other presses so a chord does not count as a tap. It does not record typed text. An extra mouse binding grabs only its assigned button. Normal shortcuts do not start either listener.

On Wayland, Sotto requests global shortcuts through the desktop portal. Turning on **Auto-paste** or selecting **Allow** under it requests keyboard control for Ctrl+V without requesting screen capture, pointer access or a persistent token. Opening Settings alone never requests keyboard control.

Choose **Settings → Advanced → Revoke access** or turn off **Auto-paste** to end the session. Without a grant the same copy or history policy as disabling auto-paste applies. Desktop recording notifications contain only recording status.

Pasting goes through the system clipboard, so by default the last dictated text stays there until something else is copied, and a clipboard history such as Windows' Win+V may keep it longer.

With **Keep clipboard unchanged** (`preserve_clipboard`) enabled, Sotto saves the clipboard before an automatic paste and puts it back about half a second later; with auto-paste off it saves the text in the history and uses the clipboard only as a fallback if saving fails. The dictated text is marked so that Win+V history, the cloud clipboard and clipboard managers that honour the Windows exclusion formats or the macOS `org.nspasteboard.TransientType` convention do not record it. If Sotto detects a new copy during that half second, it leaves the new contents in place. Detection depends on the platform limits below.

If a format that the platform keeps (listed below) cannot be read in full, Sotto does not paste rather than lose part of the clipboard; a successful history write keeps the text available there. Formats a platform does not keep are not covered by this check: they are lost after the paste, as are copied files and anything other than plain text or a single image on Linux. With auto-paste off, a dictation counts as delivered only once it is saved in the history: if saving fails, Sotto copies the text to the clipboard after all and says so.

With auto-paste and clipboard preservation on, Sotto attempts to save the dictation in history before pasting. If that write fails and the text has already reached the clipboard, a failed paste skips automatic restoration so the text remains available there until something else is copied.

If both the history write and delivery fail, the Sotto window offers each unsaved dictation for manual copying. The recovery copies stay in the app's memory until you dismiss them or quit Sotto.

The restore is best effort. Sotto cannot tell when the target application has read the pasted text, only that the keystroke was sent; an application that reads the clipboard more than half a second later pastes your previous contents instead. The dictation is still in the history, and turning the option off returns to the default behavior.

What is restored depends on the platform:

- Windows: every format stored as a memory block — text, HTML, RTF, images, copied files and application formats. GDI-handle formats, application-private formats and OLE's internal formats are not saved: a bitmap is rebuilt from its DIB copy, but metafile-only content is lost.
- macOS: every type of every pasteboard item, including several copied files.
- Linux preserves plain text or a single image. On native Wayland, a clipboard with the KDE password manager hint stops a preserving paste. Wayland reads are limited to 64 MiB per transfer and PNG images to 16 megapixels. It compares the contents again before writing and abandons a paste if a read stalls. Other formats such as HTML or copied files are lost.

The restore needs the clipboard to be free. If another application holds it, or a format cannot be written back, Sotto tries again a few times and then on the next dictation; if Sotto quits first, the dictated text remains on the clipboard. On Windows, Sotto marks what it writes with a private `Sotto.ClipboardOwner` format, which stays on your restored contents, and checks for that mark while holding the clipboard open, so a copy made in the meantime is never overwritten. macOS has no such lock: Sotto checks the pasteboard's change count as the last step before clearing it, which narrows the window for a copy made at that moment but does not close it. On Linux, Sotto recognizes its own write only by the text, so a copy of exactly the dictated text made before the restore is overwritten. Unless this option is enabled, the clipboard behaves as described above.

Model cards take their speed from measurements bundled with the application and record nothing about your own dictations or model loads. Builds up to 0.1.3 kept such timings in the local database; a newer build deletes them on its first launch.

### Where data is stored

| Data | Windows | macOS |
| --- | --- | --- |
| Settings (`config.json`) | `%APPDATA%\com.sotto.app` | `~/Library/Application Support/com.sotto.app` |
| History and statistics database, logs, audio recordings, custom sound cues | `%LOCALAPPDATA%\com.sotto.app` | `~/Library/Application Support/com.sotto.app` |
| Downloaded models | `%LOCALAPPDATA%\sotto\models` | `~/Library/Caches/sotto/models` |
| API keys | Credential Manager, entries ending in `.sotto` | Keychain, service `sotto` |

On Windows, while other apps are ducked during a recording, `output-duck.json` in the history folder lists their audio-session identifiers, which include the executable path, and their volumes. It is removed when the volume comes back. After a crash, an entry whose app is not playing stays until a later start or recording finds that app, for at most seven days.

A portable copy keeps everything except API keys in the `data` folder next to `Sotto.exe`; see [Portable version](portable.md).

Automatic migration from builds up to 0.1.3 has been retired. The app no longer discovers or moves `~/.speech_to_text` automatically, imports Python-era `stats.json` / `history.json`, or retrieves keys from the `speech-to-text` service. Those sources remain untouched during normal startup; existing data in the current locations continues to work.

If you still use one of those old builds, first launch [v0.3.1](https://github.com/stofll/Sotto/releases/tag/v0.3.1), which includes the migration. Check that your history and downloaded models are available, and open provider settings to verify each stored key: keys migrate when read. Then upgrade to this build. Otherwise, transfer data manually and enter your API keys again; see [Models](models.md#models-directory) for reusing old downloads.

### Removing all data

On Windows, uninstall Sotto and select the option to delete application data. The uninstaller then removes everything in the table above, including API keys and the folders left by builds up to 0.1.3. Without that option, and during updates, all data is kept.

On macOS, move Sotto to the Trash, then delete the folders in the table above, `~/.speech_to_text` if it still exists, and the `sotto` and `speech-to-text` items in Keychain Access.

For a security vulnerability, use the repository's private vulnerability reporting flow described in [SECURITY.md](../SECURITY.md), not a public issue.

## User-initiated GitHub reports

The Help page can open GitHub issue templates in your browser. A reviewed, optional technical summary is passed in the bug-report URL and can therefore appear in browser history. GitHub receives it when that page opens; publication requires a separate action on GitHub. Suggestions open without diagnostics. This flow works independently of the telemetry switch.

Sanitized logs are prepared locally and saved only to a location you choose. Sotto does not upload them: you attach the reviewed file on GitHub yourself. GitHub uploads selected attachments before issue submission. Public reports must not contain secrets or personal data; see [Troubleshooting](troubleshooting.md#report-a-problem-or-suggest-an-improvement) for the export's contents and limitations.
