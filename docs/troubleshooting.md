# Troubleshooting

## Windows or macOS refuses to open the download

Expected: the builds carry no publisher certificate, so SmartScreen and Gatekeeper cannot say who made them. [Verifying a download](verifying-downloads.md) has the click-through for both systems, plus the checksum and update-signature checks worth doing first.

## History does not open after a module-loading error

Try the Reload button in the error message. If the error persists, quit Sotto completely and start it again; closing the settings window alone can leave the application running. If restarting does not help, reinstall a verified application package; reloading cannot repair a missing or damaged bundled file.

## Reopen release notes

Open Help → Updates → What's new to read the installed version's release notes again, including after restarting Sotto. Cached notes work offline; if they have not been cached, Sotto retrieves them from that version's GitHub release. If notes are unavailable, check your connection and use Retry.

## The application does not build

Use the Rust and Bun versions pinned in `rust-toolchain.toml` and `.bun-version`. Confirm that CMake, LLVM/libclang, and the platform-specific native toolchain are installed.

Run the frontend and Rust checks separately from their documented working directories in [Development](development.md), which also lists the Windows-specific MSVC, NSIS, WebView2, and `LIBCLANG_PATH` requirements.

## A model is missing or fails to load

Check the model family, platform, cache directory, and available disk space in [Models](models.md). GigaAM v3 is available on Windows x64, macOS arm64 and Linux x86_64.

A custom Whisper file must be a compatible `.bin` model; do not rename an unrelated model to make it appear in the catalog.

## The first dictation after a pause is slower

The model is unloaded from memory after a period without dictation — five minutes by default — and is loaded again at the start of the next recording. The load runs while you speak, so it is usually invisible; a large model on a slow disk can still delay the transcription that follows.

Change the interval, or switch the behaviour off entirely, under Settings → Advanced → "Unload the model".

While the model is out of memory the sidebar says so and states that it comes back on its own; "No model loaded" means something else — nothing is selected or downloaded.

## Estimated savings are negative

Statistics estimate typing time from the final character count and the typing speed in Settings → Advanced. Estimated savings subtract dictation time and processing from that estimate, so a negative value is possible when dictation takes longer than typing at the configured speed.

New microphone dictations use local speech detection to exclude long pauses from the estimate. Gaps of up to one second remain part of the spoken phrase, and a 250 ms margin is kept around phrases. This affects statistics only; internal pauses are not cut from the audio sent for recognition. The Audio and Speed cards continue to use the duration of audio submitted for recognition, including internal pauses.

Older records have no pause measurements and retain the original duration-based calculation. New records also use audio duration if speech detection finds no speech. Existing totals are not retroactively guessed or reset. The calculation remains an estimate rather than a measurement of time saved at the keyboard.

## Recording seems to start late

There is no intentional countdown before capture. The hotkey's 500 ms auto-repeat guard ignores repeated key-down events while the key is held; it does not postpone the first press. Start dictation with the global hotkey while the target editor has focus. Left-click the Windows tray icon to open Settings, or right-click it and choose **Quit** to exit.

Each recording opens the selected microphone again. Configuration and route checks, the audio worker queue, device setup and the first audio callback all precede captured speech; their duration depends on the device and system. The recording overlay is notified after the stream starts and the start hooks run, so its appearance is not an exact timestamp for the first captured sample. Model restoration is queued after the stream starts and does not wait for inference readiness before capturing audio.

For measurements, use the local `capture timing` log entries described in [Testing](testing.md). `queue_ms` includes start checks before the audio worker runs, and `stream_ready_ms` is measured from the same start request. `first_callback_ms` starts later, just before stream construction: it excludes device selection and configuration, and must not be treated as the full hotkey-to-audio delay or added to `stream_ready_ms`. Compare cold and repeated starts with the same microphone, OS and build; file transcription does not exercise microphone startup.

## macOS asks for the microphone again after an update, and the paste stops working

macOS ties both permissions to the application's signature. Builds without a publisher certificate are identified by their code hash instead, so an update is a different application to the system: the microphone is requested again, and Accessibility stops delivering the paste while its switch in **Privacy & Security → Accessibility** stays on.

Grant the microphone when asked. For the paste, remove Sotto from the Accessibility list and add the updated `/Applications/Sotto.app` again — switching it off and on is not enough, because the entry itself is stale.

Releases built with a signing certificate keep both grants; [Releasing](RELEASE.md#5-code-signing-checklist) covers what that needs.

## The hotkey, microphone, or paste action does not work

Check the operating-system permissions and verify that another application has not claimed the shortcut.

To test delivery without recording or transcription, open **Help → Diagnostics → Test paste**. Switch to an editable field in the target application during the three-second countdown. Sotto copies sample text to the clipboard and attempts to paste it through the dictation delivery path. Compare the sample in the result with the text in the field.

On Windows, Sotto skips both the paste shortcut and automatic Enter when keyboard focus is missing, a menu is active or a standard control such as a button or read-only text box has focus. Click inside an editable field and try again. Browsers and custom editors may accept the shortcut even when the selected area cannot receive text.

If macOS dictation reaches the clipboard and manual Cmd+V works, capture and transcription completed; investigate automatic paste separately. Test in a native text editor and a browser field, include the active keyboard layout and the shortcut used to start recording. Sotto sends the physical V key for Cmd+V so Cyrillic layouts do not require switching to English.

Automatic key dispatch cannot confirm that every target application accepted the text. If insertion fails, the clipboard remains available for manual Ctrl+V on Windows or Cmd+V on macOS, unless **Keep clipboard unchanged** is enabled: then Sotto restores your previous clipboard and the text is available from the history, or stays on the clipboard if the history write failed and Sotto had already put the text there for pasting. If preparation fails, Sotto skips the paste. When both delivery and the history write fail, open the Sotto window and expand **Unsaved dictation** to select and copy the text. On Windows, Sotto only dispatches paste after confirming that the captured target window has focus; a denied focus request leaves the text on the clipboard. Report whether the failure affects all applications or only a particular field; repeated permission changes alone do not diagnose a layout or focus problem.

Sotto normalizes any microphone rate to the 16 kHz the speech models expect, so a 44.1 kHz device no longer produces distorted or wrongly timed audio. A device whose sample format the application cannot read is refused with an error at the start of the recording instead of capturing silence.

Include the OS, architecture, app version, selected model, and whether the failure affects microphone or file transcription when opening an issue. Never include API keys, raw transcripts, or recordings.

## Cloud processing behaves unexpectedly

Cloud STT and LLM formatting are opt-in. Verify the selected provider, endpoint, model, and key in the Integrations settings, then retry with local processing to separate provider failures from the local pipeline.

For Gemini transcription, Sotto limits the [inline audio request](https://ai.google.dev/gemini-api/docs/audio) to 20 MB, including the Base64-encoded WAV, model name and language settings. This fits about 7 minutes 49 seconds of 16 kHz mono audio. Sotto rejects larger requests before sending them. Split a longer recording or use local transcription. Sotto does not upload it to the Files API.

If a check rejects an LLM answer, History → Details → LLM shows the saved answer with a warning and a copy button. The main transcript keeps the accepted text; open **LLM variant** and choose **Replace text** to accept the rejected answer manually. File transcription also shows saved rejected answers under Details → LLM.

The LLM timeout in the Integrations settings is the whole budget for one dictation, including retries and the pause between them, not the limit for a single attempt. When it runs out, the transcription is delivered without cloud formatting rather than held back.

The timeout is a minimum: a long text gets as much time as a model needs to rewrite it at a conservative output speed, up to five minutes.

A text whose answer would not fit the profile's answer limit is processed in parts, three at a time, cut at paragraph or sentence boundaries into parts of about equal length. With the automatic limit a single request takes up to about 10,000 characters (roughly ten minutes of speech), and about half that when the profile leaves reasoning to the model. A higher limit means fewer, larger parts, up to about 24,000 characters, which one request can return well within five minutes. Each part after the first is sent with the end of the part before it as read-only context, so the model continues the text rather than starting a new one.

Each part is checked on its own, so a part the model fails or changes keeps its local formatting while the others keep the model's; the history then shows how many parts were processed. A part whose answer repeats the context instead of only its own text also keeps its local formatting. A dictation, text pasted on the LLM page and history reprocessing keep the usual time budget, and a part not finished by then stays local rather than arriving as a late answer. File transcription, which its panel can cancel, may take up to 30 minutes for its parts.

A request that misses the timeout is not cancelled by default. The local text is pasted at once, and if the model answers within the next five minutes, its result replaces the text in that history entry — it is never typed into the window you have moved on to. The overlay then offers to copy the result or open the entry. **LLM processing → Advanced → Late LLM answer** switches the notice off or cancels late requests at the timeout as before.

Reasoning models think before they answer, and that thinking shares the answer's token limit and the timeout. Sotto removes reasoning from the pasted text. Two settings in **LLM processing → Advanced**, stored per profile, control the rest:

- **Reasoning** — **Minimal** (the default) asks the model to think as little as its API allows: the lowest `reasoning_effort` an OpenAI model accepts, a zero or lowest thinking budget on Gemini, disabled thinking on Anthropic and DeepSeek, and disabled or low reasoning on OpenRouter. Other OpenAI-compatible servers, including Ollama and LM Studio, receive no reasoning parameter. **Model default** sends nothing and triples the time budget, up to five minutes.
- **Answer limit** — **Auto** sizes the token limit to the text, **No limit** leaves it out where the API allows (Anthropic requires one, so it receives 32,000), and **Custom value** sets it explicitly.

When a model refuses one of these values with an error that names the parameter, Sotto retries with the next lower option and remembers the accepted one until the app restarts; an automatic answer limit depends on the text and is not remembered. If a reasoning model still returns an empty answer, the history shows the stop reason and token counts; raise the answer limit or choose a non-reasoning model for dictation.

In **Integrations**, edit a profile’s **Base URL**, then press Enter or leave the field. **Saved** beside the address confirms the write. **Test connection** uses that profile even when another one is active. If the request fails, expand **Provider response** below the HTTP status to read the available excerpt.

## Report a problem or suggest an improvement

Open **Help → Report a problem** to preview a public technical summary and optionally prepare sanitized logs. Continue on GitHub opens a bug-report draft in your browser; a GitHub account is required, and you must submit the issue there. You can exclude the summary or copy it manually. Add your OS version, reproduction steps, expected result and actual result on GitHub.

The sanitized export includes event timestamps, levels, known modules and selected numeric latency measurements from at most the last 256 KiB of the active log. Free-form messages, source locations, paths, recordings and rotated archives are excluded. This conservative export can omit details needed to diagnose an error. Review and save the preview, then attach that file manually on GitHub. GitHub uploads an attachment immediately when selected, before issue submission; reports and attachments are public. Never attach the entire diagnostics folder.

**Suggest an improvement** opens the feature template without diagnostics. **View known issues** opens the tracker so you can check for existing reports. Opening GitHub does not confirm issue publication. No feedback server, Telegram integration or GitHub credentials in Sotto are involved. Report security vulnerabilities through the private flow in [SECURITY.md](../SECURITY.md).
