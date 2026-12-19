# First launch

On Wayland, approve the dictation shortcut in the system dialog. The introduction and Help show the shortcut assigned by the desktop. If the desktop declines it, use the retry button or [bind a desktop command](platforms.md#wayland).

On Wayland, turn on **Auto-paste** in Settings to request keyboard access. If it is already on, select **Allow** below it. Until you grant access, paste the result manually from the clipboard or copy it from History if **Keep clipboard unchanged** is enabled.

A new installation opens a four-step introduction in the main window: how dictation works, a local speech model, the shortcut and microphone, then optional preferences. The model shortlist uses the current catalogue and speech language, or the interface language before a speech language is set. On Linux x86_64, the same language filters apply to Whisper turbo, GigaAM v4 and Nemotron 3.5. When you repeat the introduction, a downloaded model you already use stays on the list, and continuing with it does not reload it.

When you finish or skip the introduction, Sotto uses the base language of the interface for speech if none was set. Both Portuguese variants use `pt` and both Chinese scripts use `zh`. If the active local model does not support that language, Sotto uses the first language the model supports. A pending download does not change this choice, and cloud recognition ignores local model restrictions.

**Download and continue** starts the existing verified model download in the background. You can configure the shortcut and microphone while it runs. After the introduction, a dismissible card shows download progress or explains how to dictate into another application's text field. Once it is dismissed, the usual download notification and the missing-model warning take over.

The first step continues with **Next**. On the model step, **Skip step** advances without starting a model download. **Skip introduction** finishes the whole flow; if no model is available and no download is running, it opens Models. Closing the window hides it in the tray and preserves the current step. A download already started continues when the window is hidden or the introduction is skipped.

Existing installations with saved settings or a downloaded model go straight to the regular interface after an update. An unfinished introduction resumes at its saved step. Use **Help → Repeat introduction** to open it again. Automatic release notes wait until the next launch when the introduction is shown.

Local recognition remains the default. Cloud recognition and LLM processing require separate configuration.

With a cloud route, the model step's button reads **Switch to local model** or **Download and switch to local**; only that choice, once the model is active, switches recognition back to local while keeping provider settings. Skipping preserves the cloud route. A pending or failed download leaves the previous route available.

The last step lets you enable built-in term dictionaries and configure startup and recording sound cues. Autostart is omitted in portable mode; macOS shows the existing Accessibility check alongside microphone setup.

Telemetry is not configured during the introduction and stays enabled by default until you turn it off. After the first successful dictation, the main window shows a notice offering the event details, a choice to keep telemetry on, and a choice to turn it off after a confirmation. Keeping or disabling stores the decision; closing the notice hides it until the next launch. See [Privacy](privacy.md) for storage and network details.

## Interface language

Choose a language in the introduction toolbar or under **Settings → Interface language**. The language changes immediately, including the overlay and native tray menu. Without a saved preference Sotto uses a supported system language and falls back to English. Selecting another interface language preserves an explicit speech language.

The interface supports Russian, English, German, French, Spanish, Italian, Brazilian Portuguese, European Portuguese, Ukrainian, Polish, Dutch, Turkish, Czech, Romanian, Simplified Chinese, Traditional Chinese, Japanese and Korean. The additional translations are machine-assisted drafts. Report unclear wording with the language and screen name, omitting private dictations.

Both Portuguese variants and both Chinese scripts are available separately. Generic Portuguese defaults to Brazilian Portuguese and generic Chinese to Simplified Chinese. The dictionaries ship with Sotto and switching languages requires no network connection.
