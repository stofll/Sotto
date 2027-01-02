from pathlib import Path

import pytest
from playwright.sync_api import expect


def open_overlay_settings(page):
    disclosure = page.get_by_test_id("overlay-disclosure")
    if disclosure.get_attribute("open") is None:
        disclosure.locator("summary").click()
    settings = disclosure.get_by_test_id("overlay-settings")
    expect(settings).to_be_visible()
    return settings


@pytest.mark.parametrize(
    "label,field,initial",
    [
        ("Авто-вставка текста", "auto_paste", True),
        ("Приглушать звук", "duck_output_while_recording", False),
        # Absent from the mock config, as in a config from an older release.
        ("Не изменять буфер обмена", "preserve_clipboard", False),
    ],
)
def test_preferences_persist(app, page, label, field, initial):
    ui = app()
    control = page.get_by_role("checkbox", name=label, exact=True)
    expect(control).to_be_checked(checked=initial)
    control.click()
    ui.saved(field, not initial)
    ui.nav("models")
    ui.nav("settings")
    expect(page.get_by_role("checkbox", name=label, exact=True)).to_be_checked(
        checked=not initial
    )


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["light", "dark"])
def test_wayland_keyboard_permission_is_explicit_and_retryable(
    app, page, locale, theme
):
    ui = app(
        config={"ui_language": locale, "theme": theme},
        runtime={
            "os": "linux",
            "linux_input": {
                "wayland": True,
                "shortcut": "Portal F9",
                "shortcut_failed": False,
                "paste_granted": False,
            },
        },
        responses={"set_wayland_paste": [{"error": "Dialog cancelled"}]},
    )
    expect(page.get_by_text("Portal F9", exact=True)).to_be_visible()
    allow = "Разрешить" if locale == "ru" else "Allow"
    revoke = "Отозвать доступ" if locale == "ru" else "Revoke access"
    button = page.get_by_role("button", name=allow, exact=True)
    expect(button).to_be_visible()
    assert not ui.calls("set_wayland_paste")
    button.focus()
    page.keyboard.press("Enter")
    expect(page.get_by_text("Dialog cancelled")).to_be_visible()
    button.click()
    expect(page.get_by_text("Dialog cancelled")).to_have_count(0)
    expect(button).not_to_be_visible()
    advanced = page.get_by_test_id("advanced-settings")
    advanced.locator("summary").click()
    disconnect = advanced.get_by_role("button", name=revoke)
    ui.queue("set_wayland_paste", {"error": "Retry disconnect"})
    disconnect.click()
    expect(advanced.get_by_role("alert")).to_have_text("Retry disconnect")
    expect(button).not_to_be_visible()
    disconnect.click()
    expect(button).to_be_visible()
    assert [call["args"]["enabled"] for call in ui.calls("set_wayland_paste")] == [
        True,
        True,
        False,
        False,
    ]


def test_wayland_paste_prompts_only_after_enabling_is_saved(app, page):
    ui = app(
        config={"auto_paste": False},
        runtime={
            "os": "linux",
            "linux_input": {
                "wayland": True,
                "shortcut": "F9",
                "shortcut_failed": False,
                "paste_granted": False,
            },
        },
        responses={"set_wayland_paste": [{"hold": True}]},
    )
    toggle = page.get_by_role("checkbox", name="Авто-вставка текста", exact=True)
    allow = page.get_by_role("button", name="Разрешить", exact=True)
    expect(allow).not_to_be_visible()
    ui.queue("save_config", {"error": "Save failed"})
    toggle.click()
    expect(page.get_by_role("alert")).to_contain_text("Save failed")
    expect(toggle).not_to_be_checked()
    assert not ui.calls("set_wayland_paste")
    toggle.click()
    ui.saved("auto_paste", True)
    expect(page.get_by_text("Ожидаем разрешения…")).to_be_visible()
    expect(allow).not_to_be_visible()
    ui.settle("set_wayland_paste", error="Dialog cancelled")
    expect(allow).to_be_visible()
    expect(toggle).to_be_checked()
    toggle.click()
    ui.saved("auto_paste", False)
    expect(allow).not_to_be_visible()
    assert len(ui.calls("set_wayland_paste")) == 1


def test_wayland_reenable_requests_access_before_runtime_refresh_finishes(app, page):
    ui = app(
        runtime={
            "os": "linux",
            "linux_input": {
                "wayland": True,
                "shortcut": "F9",
                "shortcut_failed": False,
                "paste_granted": True,
            },
        },
        responses={"set_wayland_paste": [{"hold": True}]},
    )
    toggle = page.get_by_role("checkbox", name="Авто-вставка текста", exact=True)
    toggle.click()
    expect(toggle).not_to_be_checked()
    # Rust revokes the grant on save, but the event's snapshot can arrive later.
    page.evaluate("window.__sottoTest.state.runtime.linux_input.paste_granted = false")
    revoked = ui.state()["runtime"]
    ui.queue("get_runtime_status", {"hold": True})
    ui.emit("linux-input-changed")
    page.wait_for_function("window.__sottoTest.pending('get_runtime_status')")
    toggle.click()
    expect(page.get_by_text("Ожидаем разрешения…")).to_be_visible()
    ui.settle("get_runtime_status", result=revoked)
    ui.settle("set_wayland_paste", error="Dialog cancelled")
    page.get_by_role("button", name="Разрешить", exact=True).click()
    advanced = page.get_by_test_id("advanced-settings")
    advanced.locator("summary").click()
    expect(advanced.get_by_role("button", name="Отозвать доступ")).to_be_visible()


def test_wayland_late_denial_does_not_replace_a_new_request(app, page):
    ui = app(
        runtime={
            "os": "linux",
            "linux_input": {
                "wayland": True,
                "shortcut": "F9",
                "shortcut_failed": False,
                "paste_granted": False,
            },
        },
        responses={"set_wayland_paste": [{"hold": True}, {"error": "New denial"}]},
    )
    page.get_by_role("button", name="Разрешить", exact=True).click()
    expect(page.get_by_text("Ожидаем разрешения…")).to_be_visible()
    toggle = page.get_by_role("checkbox", name="Авто-вставка текста", exact=True)
    toggle.click()
    expect(toggle).not_to_be_checked()
    toggle.click()
    expect(page.get_by_role("alert")).to_contain_text("New denial")
    ui.settle("set_wayland_paste", error="Old denial")
    expect(page.get_by_role("alert")).to_contain_text("New denial")


def test_wayland_shortcut_fallback_does_not_replace_the_saved_preference(app, page):
    ui = app(
        runtime={
            "os": "linux",
            "linux_input": {
                "wayland": True,
                "shortcut": None,
                "shortcut_failed": True,
                "paste_granted": False,
            },
        },
    )
    expect(page.locator(".hotkey-display__keys .kbd")).to_have_count(0)
    expect(page.get_by_text("Sotto --toggle-dictation", exact=False)).to_be_visible()
    page.get_by_role("button", name="Повторить", exact=True).click()
    ui.saved("hotkey", ui.state()["config"]["hotkey"])


def test_submit_warning_does_not_claim_that_paste_failed(app, page):
    ui = app()
    ui.emit("submit-warning", "Synthetic Enter skipped")
    banner = page.locator(".window-banner--error")
    expect(banner).to_be_visible()
    expect(page.get_by_role("alert")).to_have_text("Synthetic Enter skipped")
    card = banner.bounding_box()
    close = banner.locator(".window-banner__close").bounding_box()
    assert (
        abs((close["y"] + close["height"] / 2) - (card["y"] + card["height"] / 2)) <= 1
    )
    ui.emit("recording-started", 22)
    expect(page.get_by_text("Synthetic Enter skipped")).to_have_count(0)


def test_pending_portal_hides_preference(app, page):
    app(
        runtime={
            "os": "linux",
            "linux_input": {
                "wayland": True,
                "shortcut": None,
                "shortcut_failed": False,
                "paste_granted": False,
            },
        }
    )
    expect(page.locator(".hotkey-display__keys")).to_contain_text(
        "Подтвердите сочетание"
    )
    expect(page.locator(".hotkey-display__keys .kbd")).to_have_count(0)


def test_emergency_copy_stays_visible_until_dismissed(app, page):
    ui = app()
    message = "Synthetic clipboard warning"
    ui.emit(
        "paste-failed", {"session_id": 1, "message": message, "emergency_copy": True}
    )
    expect(page.locator(".sidebar-footer")).to_contain_text("Ошибка")
    ui.emit("recording-started", 2)
    notice = page.locator(".window-banner").filter(has_text=message)
    expect(notice).to_be_visible()
    ui.emit(
        "whisper-failed",
        {
            "session_id": 3,
            "start_failed": True,
            "message": "Synthetic microphone error",
        },
    )
    expect(page.get_by_text("Synthetic microphone error")).to_be_visible()
    expect(notice).to_be_visible()
    notice.get_by_role("button").click()
    expect(notice).to_have_count(0)


def test_paste_options_depend_on_auto_paste(app, page):
    ui = app()
    page.get_by_text("Дополнительно", exact=True).click()
    trailing = page.get_by_role("checkbox", name="Пробел в конце", exact=True)
    trailing.check()
    ui.saved("paste_trailing_space", True)
    page.get_by_role("checkbox", name="Авто-вставка текста", exact=True).uncheck()
    expect(trailing).to_be_disabled()
    expect(trailing).to_be_checked()
    page.get_by_role("checkbox", name="Авто-вставка текста", exact=True).check()
    expect(trailing).to_be_enabled()


def test_preserve_clipboard_is_independent_of_auto_paste(app, page):
    ui = app()
    preserve = page.get_by_role("checkbox", name="Не изменять буфер обмена", exact=True)
    page.get_by_role("checkbox", name="Авто-вставка текста", exact=True).uncheck()
    ui.saved("auto_paste", False)
    expect(preserve).to_be_enabled()
    preserve.check()
    ui.saved("preserve_clipboard", True)
    expect(
        page.get_by_role("checkbox", name="Авто-вставка текста", exact=True)
    ).not_to_be_checked()


@pytest.mark.parametrize(
    "locale,theme,title,dismiss",
    [
        ("ru", "dark", "Несохранённая диктовка", "Закрыть уведомление"),
        ("en", "light", "Unsaved dictation", "Dismiss notification"),
    ],
)
def test_unsaved_dictation_can_be_recovered(app, page, locale, theme, title, dismiss):
    first = {"session_id": 5, "text": "Синтетическая диктовка.\nИ ещё одна строка."}
    second = {"session_id": 6, "text": "A second unsaved dictation."}
    ui = app(config={"ui_language": locale, "theme": theme}, unsavedDictations=[first])
    main = page.get_by_role("main")
    disclosures = main.get_by_text(title, exact=True)
    expect(disclosures).to_have_count(1)
    recovered = main.get_by_role("textbox", name=title)
    expect(recovered).to_be_hidden()
    disclosures.first.focus()
    expect(disclosures.first).to_be_focused()
    disclosures.first.press("Enter")
    expect(recovered).to_have_value(first["text"])
    expect(recovered).not_to_be_editable()

    page.evaluate(
        "entry => window.__sottoTest.state.unsavedDictations.push(entry)", second
    )
    ui.emit("dictation-recovery")
    expect(disclosures).to_have_count(2)
    expect(recovered).to_have_value(first["text"])
    main.get_by_role("button", name=dismiss).first.click()
    expect(disclosures).to_have_count(1)

    page.reload()
    expect(disclosures).to_have_count(1)
    disclosures.first.press("Enter")
    expect(recovered).to_have_value(second["text"])


def test_setting_failure_and_retry(app, page):
    ui = app()
    ui.queue("save_config", {"error": "Synthetic disk full"})
    control = page.get_by_role("checkbox", name="Авто-вставка текста", exact=True)
    control.click()
    expect(page.get_by_role("alert")).to_contain_text("Synthetic disk full")
    expect(control).to_be_checked()
    control.click()
    expect(control).not_to_be_checked()
    ui.saved("auto_paste", False)


def test_recording_mode(app, page):
    ui = app()
    page.get_by_role("button", name="Удерживать", exact=True).click()
    ui.saved("recording_mode", "push_to_talk")
    page.reload()
    expect(page.get_by_role("button", name="Удерживать", exact=True)).to_have_attribute(
        "aria-pressed", "true"
    )


@pytest.mark.parametrize("theme", ["light", "dark"])
def test_all_interface_languages_preserve_speech(app, page, theme, output_path):
    ui = app(config={"language": "auto", "theme": theme})
    picker = page.locator(".lang-row__ui-language button")
    expect(picker).to_have_accessible_name("Язык интерфейса Русский")
    for locale, name in [
        ("de", "Deutsch"),
        ("fr", "Français"),
        ("es", "Español"),
        ("it", "Italiano"),
        ("pt-BR", "Português (Brasil)"),
        ("pt-PT", "Português (Portugal)"),
        ("uk", "Українська"),
        ("pl", "Polski"),
        ("nl", "Nederlands"),
        ("tr", "Türkçe"),
        ("cs", "Čeština"),
        ("ro", "Română"),
        ("zh-Hans", "简体中文"),
        ("zh-Hant", "繁體中文"),
        ("ja", "日本語"),
        ("ko", "한국어"),
    ]:
        picker.click()
        page.get_by_role("option", name=name, exact=True).click()
        expect(page.locator("html")).to_have_attribute("lang", locale)
        expect(picker).to_contain_text(name)
        assert ui.state()["config"]["language"] == "auto"
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
        if locale in {"de", "pt-BR", "zh-Hant", "ko"}:
            page.screenshot(
                path=str(Path(output_path) / f"settings-{locale}.png"),
                animations="disabled",
            )


def test_locale_changes_live_and_persists(app, page):
    ui = app()
    page.locator(".lang-row__ui-language button").click()
    page.get_by_role("option", name="English", exact=True).click()
    ui.saved("ui_language", "en")
    expect(page.get_by_role("heading", name="Settings", exact=True)).to_be_visible()
    page.reload()
    expect(page.get_by_role("heading", name="Settings", exact=True)).to_be_visible()


def test_speech_language_labels_follow_the_interface_locale(app, page):
    app(config={"ui_language": "en", "language": "auto"})
    picker = page.locator(".custom-select--language")
    # English strings load after the first render; the label must not stay Russian.
    expect(picker).to_contain_text("Auto")
    page.locator(".lang-row__ui-language button").click()
    page.get_by_role("option", name="Русский", exact=True).click()
    expect(picker).to_contain_text("Авто")
    page.locator(".lang-row__ui-language button").click()
    page.get_by_role("option", name="English", exact=True).click()
    expect(picker).to_contain_text("Auto")


@pytest.mark.parametrize("mode,code", [("cloud", "AR"), ("local", "AR-EG")])
def test_tinyasr_dialect_is_preserved_when_using_cloud(app, page, mode, code):
    ui = app(
        config={
            "model": "tinyasr-ar",
            "language": "ar-EG",
            "ai_processing": {"pipeline_mode": mode},
        },
        models=[
            {
                "id": "tinyasr-ar",
                "label": "TinyASR AR",
                "engine": "tinyasr",
                "languages": ["ar", "ar-EG", "apc", "afb"],
                "downloaded": True,
                "selected": True,
            }
        ],
    )
    picker = page.locator(".custom-select--language")
    expect(picker.get_by_text(code, exact=True)).to_be_visible()
    picker.get_by_role("button").click()
    expect(page.get_by_role("option")).to_have_count(2 if mode == "cloud" else 5)
    assert ui.state()["config"]["language"] == "ar-EG"


@pytest.mark.parametrize("pipeline_mode", ["cloud", "local", "hybrid"])
def test_cloud_language_is_not_corrected_to_the_dormant_local_model(
    app, page, pipeline_mode
):
    ui = app(
        config={
            "model": "small.en",
            "language": "ru",
            "ai_processing": {"pipeline_mode": pipeline_mode},
        },
        models=[
            {
                "id": "small.en",
                "label": "English-only model",
                "size": "1 MB",
                "downloaded": True,
                "selected": True,
                "languages": ["en"],
            },
            {
                "id": "tiny",
                "label": "Multilingual model",
                "size": "1 MB",
                "downloaded": False,
                "selected": False,
                "languages": ["ru", "en"],
            },
        ],
    )
    picker = page.locator(".custom-select--language")
    picker.get_by_role("button").click()
    if pipeline_mode == "cloud":
        expect(page.get_by_role("option", name="Русский", exact=False)).to_be_visible()
        assert ui.state()["config"]["language"] == "ru"
        assert not any(
            "language" in call["args"]["patch"] for call in ui.calls("save_config")
        )
        page.get_by_role("option", name="Английский", exact=False).click()
        ui.saved("language", "en")
        picker.get_by_role("button").click()
        page.get_by_role("option", name="Русский", exact=False).click()
        ui.saved("language", "ru")
    else:
        ui.saved("language", "en")
        expect(page.get_by_role("option", name="Русский", exact=False)).to_have_count(0)


@pytest.mark.parametrize(
    "locale,next_locale,label", [("ru", "en", "English"), ("en", "ru", "Русский")]
)
@pytest.mark.parametrize("theme", ["light", "dark"])
def test_locale_save_failure_keeps_language_and_selection(
    app, page, locale, next_locale, label, theme, output_path
):
    ui = app(config={"ui_language": locale, "theme": theme})
    ui.queue("save_config", {"hold": True})
    button = page.locator(".lang-row__ui-language button")
    button.focus()
    expect(button).to_be_focused()
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(
        path=str(Path(output_path) / "locale-focused.png"), animations="disabled"
    )
    button.press("Enter")
    page.get_by_role("option", name=label, exact=True).press("Enter")
    expect(button).to_be_disabled()
    page.screenshot(
        path=str(Path(output_path) / "locale-pending.png"), animations="disabled"
    )
    expect(page.locator("html")).to_have_attribute("lang", locale)
    expect(button).not_to_contain_text(label)
    ui.settle("save_config", error="Synthetic language save failure")
    expect(page.get_by_role("alert")).to_contain_text("Synthetic language save failure")
    expect(button).to_be_enabled()
    expect(page.locator("html")).to_have_attribute("lang", locale)
    expect(button).not_to_contain_text(label)
    assert ui.state()["config"]["ui_language"] == locale
    button.click()
    page.get_by_role("option", name=label, exact=True).click()
    ui.saved("ui_language", next_locale)
    expect(page.locator("html")).to_have_attribute("lang", next_locale)
    expect(button).to_contain_text(label)


def test_microphone_selection(app, page):
    ui = app()
    page.get_by_role(
        "button", name="Системный микрофон по умолчанию", exact=True
    ).click()
    page.get_by_role("option", name="Synthetic microphone").click()
    ui.saved("microphone", "test-mic")
    expect(
        page.get_by_role("button", name="Synthetic microphone", exact=True)
    ).to_be_visible()


@pytest.mark.parametrize("failure", [False, True])
def test_hotkey_validation(app, page, failure):
    ui = app(config={"ui_accent": "#e68a3d"})
    ui.queue(
        "validate_hotkey",
        {"error": "Invalid shortcut"} if failure else {"result": None},
    )
    page.get_by_role("button", name="Изменить", exact=True).click()
    field = page.get_by_test_id("hotkey-input")
    field.fill("ctrl+alt+k")
    field.press("Enter")
    if failure:
        expect(page.get_by_text("Invalid shortcut", exact=False)).to_be_visible()
        assert ui.state()["config"]["hotkey"] == "Ctrl+Shift+Space"
    else:
        ui.saved("hotkey", "ctrl+alt+k")
        expect(field).not_to_be_visible()
        assert len(ui.calls("save_config")) == 1


@pytest.mark.parametrize("capture", [False, True])
def test_hotkey_failed_save_keeps_draft_and_retries_one_transaction(app, page, capture):
    ui = app(config={"ui_accent": "#e68a3d"})
    page.get_by_role("button", name="Изменить", exact=True).click()
    field = page.get_by_test_id("hotkey-input")
    ui.queue("validate_hotkey", {"result": None}, {"result": None})
    ui.queue("save_config", {"hold": True})
    if capture:
        page.get_by_role("button", name="Записать", exact=True).click()
        page.keyboard.press("Control+Alt+k")
    else:
        field.fill("ctrl+alt+k")
        field.press("Enter")
    apply = page.get_by_role("button", name="Применить", exact=True)
    expect(field).to_be_disabled()
    expect(apply).to_be_disabled()
    expect(field).to_have_value("ctrl+alt+k")
    # Even a synthetic second key event cannot enqueue another transaction.
    field.dispatch_event("keydown", {"key": "Enter"})
    ui.settle("save_config", error="Synthetic hotkey persistence failure")
    expect(page.get_by_role("alert")).to_contain_text(
        "Synthetic hotkey persistence failure"
    )
    expect(field).to_be_enabled()
    expect(field).to_have_value("ctrl+alt+k")
    assert len(ui.calls("save_config")) == 1
    assert ui.state()["config"]["hotkey"] == "Ctrl+Shift+Space"
    apply.click()
    ui.saved("hotkey", "ctrl+alt+k")
    expect(field).not_to_be_visible()
    assert len(ui.calls("save_config")) == 2


@pytest.mark.parametrize(
    "keys,hotkey",
    [
        ("Numpad0", "numpad0"),
        ("NumpadAdd", "numpadadd"),
        ("F9", "f9"),
        ("Alt+Numpad7", "alt+numpad7"),
        # Capture preserves the user's modifier press order, so press the
        # modifiers in the order the asserted chord spells them.
        ("Control+Shift+F5", "ctrl+shift+f5"),
        ("Control+Alt+Shift+Meta+KeyK", "ctrl+alt+shift+cmd+k"),
    ],
)
def test_hotkey_capture_records_physical_chord(app, page, keys, hotkey):
    ui = app(config={"ui_accent": "#e68a3d"})
    ui.queue("validate_hotkey", {"result": None})
    page.get_by_role("button", name="Изменить", exact=True).click()
    page.get_by_role("button", name="Записать", exact=True).click()
    page.keyboard.press(keys)
    ui.saved("hotkey", hotkey)
    assert [call["args"] for call in ui.calls("validate_hotkey")] == [
        {"hotkey": hotkey}
    ]


@pytest.mark.parametrize(
    "hotkey,depends",
    [
        ("numpad0", True),
        ("alt+numpaddecimal", True),
        ("numpadadd", False),
        ("ctrl+shift+f5", False),
    ],
)
def test_numpad_digit_hotkey_mentions_num_lock(
    app, page, pytestconfig, hotkey, depends
):
    app(config={"hotkey": hotkey})
    expect(page.get_by_role("button", name="Изменить", exact=True)).to_be_visible()
    windows = pytestconfig.getoption("--ui-build-platform") == "windows"
    expect(page.get_by_text("Срабатывает при включённом NumLock")).to_have_count(
        1 if depends and windows else 0
    )


def test_hotkey_escape_leaves_config_unchanged(app, page):
    ui = app(config={"ui_accent": "#e68a3d"})
    page.get_by_role("button", name="Изменить", exact=True).click()
    field = page.get_by_test_id("hotkey-input")
    expect(field).to_be_focused()
    field.fill("ctrl+alt+k")
    field.press("Escape")
    expect(field).not_to_be_visible()
    assert not ui.calls("save_config")


def test_sound_theme_and_disable(app, page):
    ui = app()
    page.get_by_role("button", name="Дерево", exact=True).click()
    page.get_by_role("option", name="Выключено", exact=True).click()
    ui.saved("sound_feedback", False)
    expect(page.get_by_role("slider", name="Громкость сигналов")).to_be_disabled()
    page.get_by_role("button", name="Выключено", exact=True).click()
    page.get_by_role("option", name="Сонар", exact=True).click()
    ui.saved("sound_feedback", True)
    ui.saved("sound_theme", "sonar")
    # Switching off and back keeps the volume the user had.
    assert ui.state()["config"]["sound_volume"] == 0.35
    previewed = [call["args"] for call in ui.calls("preview_sound_cue")]
    # Only the start cue: the others are heard in the per-cue panel.
    assert len(previewed) == 1
    assert previewed[0] == {
        "cue": "start",
        "theme": "sonar",
        "source": "theme",
        "volume": 0.35,
    }


def test_sound_volume_saves_on_release(app, page):
    ui = app()
    slider = page.get_by_role("slider", name="Громкость сигналов")
    slider.focus()
    slider.press("ArrowLeft")
    # One step down from the default on the 40 dB scale.
    expected = 10 ** ((76 / 100 - 1) * 40 / 20)
    page.wait_for_function(
        "v => Math.abs(window.__sottoTest.state.config.sound_volume - v) < 1e-6",
        arg=expected,
    )
    # Saved once, on release, not on every step of the thumb.
    saves = [c for c in ui.calls("save_config") if "sound_volume" in c["args"]["patch"]]
    assert len(saves) == 1


def sound_cue_row(page, label):
    return page.locator(".sound-cues__row").filter(has_text=label)


def test_sound_cue_custom_file_and_mute(app, page):
    ui = app(responses={"import_sound_cue": [{"result": "chime.mp3"}]})
    page.get_by_role("button", name="Настроить каждый сигнал").click()
    row = sound_cue_row(page, "Вставка текста")
    row.get_by_role("button", name="Из общего набора", exact=True).click()
    page.get_by_role("option", name="Выбрать файл…", exact=True).click()
    ui.saved("sound_cues", {"done": {"source": "custom", "file_name": "chime.mp3"}})
    assert ui.calls("import_sound_cue")[0]["args"] == {"cue": "done"}
    assert ui.calls("preview_sound_cue")[-1]["args"]["source"] == "custom"

    row.get_by_role("button", name="chime.mp3", exact=True).click()
    page.get_by_role("option", name="Без звука", exact=True).click()
    ui.saved("sound_cues", {"done": {"source": "mute", "file_name": "chime.mp3"}})
    expect(row.get_by_role("slider")).to_be_disabled()
    # The imported file stays on offer after switching away from it.
    row.get_by_role("button", name="Без звука", exact=True).click()
    expect(page.get_by_role("option", name="chime.mp3", exact=True)).to_be_visible()


def test_sound_cue_from_another_theme(app, page):
    ui = app()
    page.get_by_role("button", name="Настроить каждый сигнал").click()
    row = sound_cue_row(page, "Ошибка")
    row.get_by_role("button", name="Из общего набора", exact=True).click()
    page.get_by_role("option", name="Сонар", exact=True).click()
    ui.saved("sound_cues", {"error": {"source": "theme", "theme": "sonar"}})
    assert ui.calls("preview_sound_cue")[-1]["args"]["theme"] == "sonar"
    # The overall theme is untouched; going back follows it again.
    assert ui.state()["config"].get("sound_theme") is None
    row.get_by_role("button", name="Сонар", exact=True).click()
    page.get_by_role("option", name="Из общего набора", exact=True).click()
    ui.saved("sound_cues", {"error": {"source": "theme", "theme": None}})


def test_sound_cue_import_failure_is_shown(app, page):
    ui = app(responses={"import_sound_cue": [{"error": "В файле нет звука."}]})
    page.get_by_role("button", name="Настроить каждый сигнал").click()
    row = sound_cue_row(page, "Начало записи")
    row.get_by_role("button", name="Из общего набора", exact=True).click()
    page.get_by_role("option", name="Выбрать файл…", exact=True).click()
    expect(row.get_by_role("alert")).to_have_text("В файле нет звука.")
    saves = [c["args"]["patch"] for c in ui.calls("save_config")]
    assert not [patch for patch in saves if "sound_cues" in patch]


@pytest.mark.parametrize(
    "label,field",
    [
        ("Запускать вместе с системой", "auto_start"),
        ("Enter после вставки", "paste_auto_submit"),
    ],
)
def test_advanced_preferences(app, page, label, field):
    ui = app()
    page.get_by_text("Дополнительно", exact=True).click()
    page.get_by_role("checkbox", name=label, exact=True).check()
    ui.saved(field, True)
    page.reload()
    page.get_by_text("Дополнительно", exact=True).click()
    expect(page.get_by_role("checkbox", name=label, exact=True)).to_be_checked()


def test_portable_mode_disables_autostart(app, page):
    app(runtime={"portable": True})
    page.get_by_text("Дополнительно", exact=True).click()
    expect(
        page.get_by_role("checkbox", name="Запускать вместе с системой", exact=True)
    ).to_be_disabled()


def test_microphone_test_shows_only_its_own_errors(app, page):
    ui = app()
    microphone = page.locator(".mic-control").locator("..")
    ui.emit("app-error", {"kind": "paste", "message": "Synthetic paste failure"})
    expect(microphone.get_by_role("alert")).to_have_count(0)
    ui.emit("microphone-test-silence", {"message": "Synthetic silence"})
    expect(microphone.get_by_role("alert")).to_have_text("Synthetic silence")
    ui.emit("app-error", {"kind": "paste", "message": "Another paste failure"})
    expect(microphone.get_by_role("alert")).to_have_text("Synthetic silence")
    ui.emit("microphone-test-started")
    expect(microphone.get_by_role("alert")).to_have_count(0)


def test_microphone_test_error_retry_and_stop(app, page):
    ui = app()
    ui.queue("start_microphone_test", {"error": "Synthetic device unavailable"})
    button = page.get_by_role("button", name="Проверка микрофона", exact=True)
    button.click()
    expect(page.get_by_role("alert")).to_contain_text("Synthetic device unavailable")
    button.click()
    expect(button).to_have_attribute("aria-pressed", "true")
    expect(page.locator(".mic-control [role=status]")).to_have_count(0)
    button.click()
    expect(button).to_have_attribute("aria-pressed", "false")
    expect(page.locator(".mic-control [role=status]")).to_have_count(0)
    button.click()
    ui.emit("microphone-test-stopped", None)
    expect(button).to_have_attribute("aria-pressed", "false")
    expect(page.locator(".mic-control [role=status]")).to_have_count(0)


def test_microphone_stream_failure_can_be_retried(app, page):
    ui = app()
    button = page.get_by_role("button", name="Проверка микрофона", exact=True)
    button.click()
    expect(button).to_have_attribute("aria-pressed", "true")
    ui.emit("microphone-test-stopped", None)
    ui.emit("microphone-test-failed", {"message": "Synthetic stream failure"})
    expect(button).to_have_attribute("aria-pressed", "false")
    expect(page.get_by_role("alert")).to_contain_text("Synthetic stream failure")
    button.click()
    expect(button).to_have_attribute("aria-pressed", "true")
    assert len(ui.calls("start_microphone_test")) == 2


@pytest.mark.parametrize("stream", ["live", "replaced", "stopped"])
def test_meter_preserves_echo_only_on_live_stream(app, page, stream):
    ui = app()
    # Some headless WebKit builds have no audio output API.
    page.evaluate(
        "() => { window.AudioContext ??= class { async resume() {} async close() {} }; }"
    )
    echo = page.get_by_role("button", name="Эхо", exact=True)
    meter = page.get_by_role("button", name="Проверка микрофона", exact=True)
    echo.click()
    expect(echo).to_have_attribute("aria-pressed", "true")
    status = page.get_by_text("Эхо включено", exact=True)
    expect(status).to_be_visible()
    if stream != "live":
        ui.queue("start_microphone_test", {"hold": True})
    meter.click()
    if stream != "live":
        page.wait_for_function("window.__sottoTest.pending('start_microphone_test')")
        if stream == "stopped":
            ui.emit("microphone-test-stopped", None)
        ui.settle("start_microphone_test", result={"active": True, "monitor": False})
    expect(meter).to_have_attribute("aria-pressed", "true")
    assert ui.calls("start_microphone_test")[-1]["args"]["monitor"] is None
    if stream == "live":
        expect(echo).to_have_attribute("aria-pressed", "true")
        expect(status).to_be_visible()
    else:
        expect(echo).to_have_attribute("aria-pressed", "false")
        expect(status).not_to_be_visible()


def test_microphone_meter_responds_to_events(app, page):
    ui = app()
    page.get_by_role("button", name="Проверка микрофона", exact=True).click()
    ui.emit("microphone-test-level", {"level": 1})
    expect(page.get_by_role("meter")).not_to_have_attribute("aria-valuenow", "0")
    page.get_by_role("button", name="Проверка микрофона", exact=True).click()
    expect(page.get_by_role("meter")).to_have_attribute("aria-valuenow", "0")


def test_overlay_preferences_persist_and_center_keeps_offset(app, page):
    ui = app(config={"ui_accent": "#e68a3d"})
    settings = open_overlay_settings(page)
    settings.get_by_role("button", name="Бусина", exact=True).click()
    expect(settings.get_by_role("button", name="Бусина", exact=True)).to_have_attribute(
        "aria-pressed", "true"
    )
    settings.get_by_role("button", name="L", exact=True).click()
    offset = settings.get_by_label("Отступ от края", exact=True)
    offset.fill("128")
    offset.press("Tab")
    settings.get_by_role("button", name="По центру", exact=True).click()
    expect(offset).to_be_disabled()
    steppers = settings.locator(".number-field__steppers button")
    for button in steppers.all():
        expect(button).to_be_disabled()
        button.evaluate("e => e.click()")
    saved_overlay = ui.state()["config"]["overlay"]
    assert saved_overlay["recipe"]["shell"] == "bead"
    assert {
        key: saved_overlay[key] for key in ["form", "size", "edge_offset", "anchor"]
    } == {
        "form": "bead",
        "size": "l",
        "edge_offset": 128,
        "anchor": "center",
    }
    page.reload()
    open_overlay_settings(page)
    settings.get_by_role("button", name="Сверху слева", exact=True).click()
    expect(offset).to_be_enabled()
    expect(offset).to_have_value("128")
    steppers.first.click()
    expect(offset).to_have_value("129")
    page.wait_for_function(
        "window.__sottoTest.state.config.overlay.edge_offset === 129"
    )
    expect(settings.get_by_role("button", name="Бусина", exact=True)).to_have_attribute(
        "aria-pressed", "true"
    )


def test_overlay_save_failure_rolls_back_and_retries(app, page):
    ui = app(config={"ui_accent": "#e68a3d"})
    settings = open_overlay_settings(page)
    ui.queue("save_config", {"hold": True})
    bead = settings.get_by_role("button", name="Бусина", exact=True)
    bead.click()
    for button in settings.locator(".number-field__steppers button").all():
        expect(button).to_be_disabled()
        button.evaluate("e => e.click()")
    assert len(ui.calls("save_config")) == 1
    ui.settle("save_config", error="Synthetic disk full")
    expect(settings.get_by_role("alert")).to_contain_text("Не удалось сохранить")
    expect(settings.get_by_role("button", name="Пилюля", exact=True)).to_have_attribute(
        "aria-pressed", "true"
    )
    bead.click()
    expect(bead).to_have_attribute("aria-pressed", "true")
    expect(settings.get_by_role("alert")).to_have_count(0)


@pytest.mark.parametrize("configured", [None, "#5b8def"])
def test_accent_migration_respects_existing_config(app, page, configured):
    page.add_init_script("localStorage.setItem('sotto.ui.accent', '#9b75ef')")
    ui = app(config={"ui_accent": configured} if configured else {})
    ui.saved("ui_accent", configured or "#9b75ef")
    expect(page.locator("html")).to_have_css("--accent", configured or "#9b75ef")


def test_overlay_palette_swatches_save_and_name_on_hover(app, page):
    ui = app()
    settings = open_overlay_settings(page)
    palette = settings.get_by_role("group", name="Цвет оверлея", exact=True)
    expect(palette.get_by_role("button", name="Графит", exact=True)).to_have_attribute(
        "aria-pressed", "true"
    )
    lagoon = palette.get_by_role("button", name="Лагуна", exact=True)
    lagoon.click()
    ui.saved("overlay", {"palette": "lagoon"})
    expect(lagoon).to_have_attribute("aria-pressed", "true")
    expect(lagoon).to_have_css("border-radius", "4px")
    label = palette.locator(".set-label")
    label_box, swatch_box = label.bounding_box(), lagoon.bounding_box()
    assert label_box["y"] + label_box["height"] <= swatch_box["y"] + 1
    # The name is no longer printed under the row; hovering says it instead.
    lagoon.hover()
    expect(page.get_by_role("tooltip", name="Лагуна", exact=True)).to_be_visible()
    # The interface colour is not an overlay setting any more.
    expect(settings.get_by_text("Акцент приложения")).to_have_count(0)


@pytest.mark.parametrize(
    "locale,group_label,graphite_label",
    [
        ("ru", "Цвет оверлея", "Графит"),
        ("en", "Overlay colour", "Graphite"),
    ],
)
@pytest.mark.parametrize("theme", ["light", "dark"])
def test_overlay_defaults_to_graphite_in_both_themes(
    app, page, locale, group_label, graphite_label, theme, output_path
):
    app(config={"ui_language": locale, "theme": theme})
    settings = open_overlay_settings(page)
    palette = settings.get_by_role("group", name=group_label, exact=True)
    graphite = palette.get_by_role("button", name=graphite_label, exact=True)
    expect(palette.get_by_role("button").first).to_have_attribute(
        "aria-label", graphite_label
    )
    expect(graphite).to_have_attribute("aria-pressed", "true")
    graphite.focus()
    expect(graphite).to_be_focused()
    assert " 0 0 " in settings.get_by_test_id("overlay-preview").get_attribute("style")
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(
        path=str(Path(output_path) / "overlay-default.png"), animations="disabled"
    )


def test_overlay_timer_toggle_saves(app, page):
    ui = app()
    settings = open_overlay_settings(page)
    control = settings.get_by_role("checkbox", name="Секундомер", exact=True)
    expect(control).to_be_checked()
    control.click()
    ui.saved("overlay", {"show_timer": False})
    expect(control).not_to_be_checked()


def test_interface_color_presets_and_custom_value(app, page):
    ui = app(config={"ui_accent": "#e68a3d"})
    page.get_by_text("Дополнительно", exact=True).click()
    cell = page.locator(".advanced__appearance-cell")
    picker = page.get_by_role("group", name="Цвет интерфейса", exact=True)
    label = cell.locator(".set-label")
    assert label.bounding_box()["x"] < picker.bounding_box()["x"]
    picker.get_by_role("button", name="Зелёный", exact=True).click()
    ui.saved("ui_accent", "#3dc97c")
    assert (
        page.evaluate(
            "getComputedStyle(document.documentElement).getPropertyValue('--accent').trim()"
        )
        == "#3dc97c"
    )
    # Any colour goes, not only the four presets.
    picker.get_by_label("Свой цвет", exact=True).fill("#123456")
    ui.saved("ui_accent", "#123456")


@pytest.mark.parametrize("custom", [False, True])
def test_interface_color_save_failure_rolls_back_and_retries(app, page, custom):
    ui = app(config={"ui_accent": "#e68a3d"})
    page.get_by_text("Дополнительно", exact=True).click()
    picker = page.get_by_role("group", name="Цвет интерфейса", exact=True)
    ui.queue("save_config", {"error": "Synthetic accent save failure"})

    def pick():
        if custom:
            picker.get_by_label("Свой цвет", exact=True).fill("#123456")
        else:
            picker.get_by_role("button", name="Зелёный", exact=True).click()

    pick()
    expect(page.get_by_role("alert")).to_contain_text("Synthetic accent save failure")
    expect(
        picker.get_by_role("button", name="Оранжевый", exact=True)
    ).to_have_attribute("aria-pressed", "true")
    assert ui.state()["config"]["ui_accent"] == "#e68a3d"
    expect(page.locator("html")).to_have_css("--accent", "#e68a3d")
    pick()
    ui.saved("ui_accent", "#123456" if custom else "#3dc97c")
    page.reload()
    expect(page.locator("html")).to_have_css(
        "--accent", "#123456" if custom else "#3dc97c"
    )


def test_leaving_settings_cancels_unsaved_color_preview(app, page):
    page.clock.install(time="2026-01-01T00:00:00Z")
    ui = app(config={"ui_accent": "#e68a3d"})
    page.get_by_text("Дополнительно", exact=True).click()
    # Installing the clock still lets time pass during browser actions.
    # Pause before picking so navigation cannot race the 250 ms save timer.
    page.clock.pause_at("2026-01-01T00:01:00Z")
    page.get_by_role("group", name="Цвет интерфейса", exact=True).get_by_label(
        "Свой цвет", exact=True
    ).fill("#123456")
    expect(page.locator("html")).to_have_css("--accent", "#123456")
    ui.nav("models")
    page.clock.run_for(300)
    assert not ui.calls("save_config")
    assert ui.state()["config"]["ui_accent"] == "#e68a3d"
    expect(page.locator("html")).to_have_css("--accent", "#e68a3d")


@pytest.mark.parametrize("saved_offset", [20, 200])
def test_offset_reset_returns_to_default(app, page, saved_offset):
    ui = app(config={"overlay": {"edge_offset": saved_offset}})
    settings = open_overlay_settings(page)
    reset = settings.get_by_role("button", name="Сбросить отступ", exact=True)
    reset.click()
    ui.saved("overlay", {"edge_offset": 25})
    expect(settings.get_by_label("Отступ от края", exact=True)).to_have_value("25")
    expect(reset).to_be_disabled()


@pytest.mark.parametrize(
    "form,size,shell",
    [
        ("pill", "s", ("280px", "52px")),
        ("pill", "m", ("308px", "56px")),
        ("pill", "l", ("360px", "64px")),
        ("bead", "s", ("56px", "56px")),
        ("bead", "m", ("64px", "64px")),
        ("bead", "l", ("72px", "72px")),
        ("glow", "s", ("360px", "92px")),
        ("glow", "m", ("400px", "104px")),
        ("glow", "l", ("440px", "116px")),
    ],
)
def test_overlay_preview_matches_real_geometry(app, page, form, size, shell):
    app(config={"overlay": {"form": form, "size": size}})
    open_overlay_settings(page)
    screen = page.get_by_test_id("overlay-preview")
    # The layout size is the real logical size; only a transform shrinks it to
    # fit the screen rectangle, so CSS is asked rather than the bounding box.
    mini = screen.locator(".overlay-mini__shell")
    expect(mini).to_have_css("width", shell[0])
    expect(mini).to_have_css("height", shell[1])


def test_overlay_position_zones_are_marked_before_hovering(app, page):
    app()
    open_overlay_settings(page)
    page.mouse.move(0, 0)
    screen = page.get_by_test_id("overlay-preview")
    # Every place the overlay can take is visible on its own; only the chosen
    # one drops its mark, because the preview of the overlay stands there.
    marks = screen.evaluate(
        "el => [...el.querySelectorAll('.overlay-screen__zone')]"
        ".map(zone => Number(getComputedStyle(zone, '::after').opacity))"
    )
    assert len(marks) == 9
    assert sum(1 for value in marks if value > 0) == 8
    chosen = screen.get_by_role("button", name="Снизу по центру", exact=True)
    assert chosen.evaluate("el => getComputedStyle(el, '::after').opacity") == "0"


def test_overlay_position_is_chosen_on_the_screen_preview(app, page):
    ui = app()
    open_overlay_settings(page)
    screen = page.get_by_test_id("overlay-preview")
    zone = screen.get_by_role("button", name="Сверху справа", exact=True)
    mini = screen.locator(".overlay-mini")
    zone.click()
    ui.saved("overlay", {"anchor": "top-right"})
    expect(zone).to_have_attribute("aria-pressed", "true")
    expect(mini).to_have_attribute("data-anchor", "top-right")
    # The offset moves the overlay away from the edges it is pinned to.
    near = mini.bounding_box()
    settings = open_overlay_settings(page)
    offset = settings.get_by_label("Отступ от края", exact=True)
    offset.fill("400")
    offset.press("Tab")
    far = mini.bounding_box()
    assert far["y"] > near["y"] and far["x"] + far["width"] < near["x"] + near["width"]


@pytest.mark.parametrize("form", ["pill", "bead"])
@pytest.mark.parametrize(
    "anchor",
    [
        "top-left",
        "top-center",
        "top-right",
        "center-left",
        "center",
        "center-right",
        "bottom-left",
        "bottom-center",
        "bottom-right",
    ],
)
def test_preview_offset_uses_window_scale_throughout_range(app, page, form, anchor):
    app(config={"overlay": {"form": form, "anchor": anchor, "edge_offset": 0}})
    open_overlay_settings(page)
    screen = page.get_by_test_id("overlay-preview")
    mini = screen.locator(".overlay-mini")
    field = page.get_by_label("Отступ от края", exact=True)
    window_width, window_height = (72, 72) if form == "bead" else (308, 64)
    # Resizing must preserve the logical distances, including values above the
    # old 250px saturation point, for every anchored edge.
    for viewport in [1280, 1000]:
        page.set_viewport_size({"width": viewport, "height": 1000})
        # The responsive sidebar animates the available panel width.
        page.locator(".win__layout").evaluate(
            "e => Promise.all(e.getAnimations().map(animation => animation.finished))"
        )
        for offset in [0] if anchor == "center" else [0, 20, 250, 400, 512]:
            if anchor != "center":
                field.fill(str(offset))
                field.press("Tab")
                expect(field).to_be_enabled()
            # Scroll once after a resize. Subsequent offsets are relative to the
            # same preview, so take all three measurements in one browser frame.
            if offset == 0:
                screen.scroll_into_view_if_needed()
                expect(mini).to_have_js_property("clientWidth", window_width)
            bounds, box, client_width = screen.evaluate("""screen => {
                const mini = screen.querySelector('.overlay-mini');
                return [screen.getBoundingClientRect().toJSON(),
                        mini.getBoundingClientRect().toJSON(), mini.clientWidth];
            }""")
            assert client_width == window_width
            scale = bounds["width"] / 1920
            assert box["width"] == pytest.approx(window_width * scale, abs=0.1)
            assert box["height"] == pytest.approx(window_height * scale, abs=0.1)
            x = (box["x"] - bounds["x"]) / scale
            y = (box["y"] - bounds["y"]) / scale
            expected_x = (1920 - window_width) / 2
            expected_y = (1080 - window_height) / 2
            if anchor.endswith("left"):
                expected_x = offset
            elif anchor.endswith("right"):
                expected_x = 1920 - window_width - offset
            if anchor.startswith("top"):
                expected_y = offset
            elif anchor.startswith("bottom"):
                expected_y = 1080 - window_height - offset
            assert x == pytest.approx(expected_x, abs=1)
            assert y == pytest.approx(expected_y, abs=1)
            assert 0 <= x + 1 and x + window_width <= 1921
            assert 0 <= y + 1 and y + window_height <= 1081


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
@pytest.mark.parametrize("form", ["pill", "bead"])
def test_position_preview_visuals(app, page, locale, theme, form, output_path):
    app(
        config={
            "ui_language": locale,
            "theme": theme,
            "overlay": {
                "form": form,
                "size": "s",
                "anchor": "center-right",
                "edge_offset": 25,
            },
        }
    )
    expect(page.get_by_test_id("overlay-settings")).not_to_be_visible()
    summary = page.get_by_test_id("overlay-disclosure").locator("summary")
    summary.focus()
    summary.press("Enter")
    settings = open_overlay_settings(page)
    screen = page.get_by_test_id("overlay-preview")
    selected = screen.locator('[aria-pressed="true"]')
    selected.focus()
    selected.press("Space")
    expect(selected).to_be_focused()
    expect(selected).to_have_css("outline-style", "solid")
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    settings.screenshot(path=str(shots / "offset-25.png"), animations="disabled")
    field = settings.locator("#overlay-offset")
    field.fill("400")
    field.press("Tab")
    settings.locator(".set-label").first.click()
    page.mouse.move(0, 0)
    settings.screenshot(path=str(shots / "offset-400.png"), animations="disabled")


def test_custom_palette_saves_on_release_and_retains_other_fields(app, page):
    ui = app(
        config={
            "ui_accent": "#e68a3d",
            "overlay": {"palette": "custom", "form": "bead", "size": "l"},
        }
    )
    settings = open_overlay_settings(page)
    settings.get_by_role("button", name="Открыть конструктор", exact=True).click()
    editor = page.get_by_test_id("overlay-editor")
    editor.get_by_role("button", name="Стиль", exact=True).click()
    hue = editor.locator(".ove-tone__range--hue")
    hue.focus()
    hue.press("ArrowRight")
    page.wait_for_function(
        "window.__sottoTest.state.config.overlay.palette_hue === 269"
    )
    assert ui.state()["config"]["overlay"]["form"] == "bead"
    assert ui.state()["config"]["overlay"]["size"] == "l"
    page.reload()
    open_overlay_settings(page).get_by_role(
        "button", name="Открыть конструктор", exact=True
    ).click()
    editor.get_by_role("button", name="Стиль", exact=True).click()
    expect(hue).to_have_value("269")


def test_failed_accent_migration_retains_legacy_value_for_restart(app, page):
    page.add_init_script("localStorage.setItem('sotto.ui.accent', '#9b75ef')")
    ui = app(responses={"save_config": [{"error": "Synthetic migration failure"}]})
    expect(page.get_by_role("alert")).to_contain_text("Synthetic migration failure")
    assert page.evaluate("localStorage.getItem('sotto.ui.accent')") == "#9b75ef"
    assert "ui_accent" not in ui.state()["config"]


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_overlay_and_advanced_are_independent_collapsed_sections(
    app, page, locale, theme, output_path
):
    app(config={"ui_language": locale, "theme": theme})
    overlay = page.get_by_test_id("overlay-disclosure")
    advanced = page.get_by_test_id("advanced-settings")
    expect(overlay).not_to_have_attribute("open", "")
    expect(advanced).not_to_have_attribute("open", "")
    assert overlay.evaluate(
        "e => e.parentElement === document.querySelector('[data-testid=advanced-settings]').parentElement"
    )
    summary = overlay.locator("summary")
    summary.focus()
    summary.press("Enter")
    expect(page.get_by_test_id("overlay-settings")).to_be_visible()
    expect(advanced).not_to_have_attribute("open", "")
    timer = overlay.get_by_role(
        "checkbox", name="Секундомер" if locale == "ru" else "Timer", exact=True
    )
    label = timer.locator("..")
    swatches = overlay.locator(".overlay-swatches").bounding_box()
    timer_box = label.bounding_box()
    assert timer_box["x"] + timer_box["width"] <= swatches["x"]
    assert (
        abs(
            timer_box["y"]
            + timer_box["height"] / 2
            - swatches["y"]
            - swatches["height"] / 2
        )
        < 1
    )
    caption = overlay.locator(".set-label").first
    for prop in ["font-size", "font-weight", "font-family", "color"]:
        expect(label).to_have_css(
            prop,
            caption.evaluate("(e, p) => getComputedStyle(e).getPropertyValue(p)", prop),
        )
    advanced.locator("summary").click()
    expect(overlay).to_have_attribute("open", "")
    expect(advanced).to_have_attribute("open", "")
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    overlay.screenshot(path=str(shots / "overlay-section.png"), animations="disabled")
    summary.click()
    expect(page.get_by_test_id("overlay-settings")).not_to_be_visible()
    expect(advanced).to_have_attribute("open", "")


def test_audio_recordings_are_opt_in_with_a_keep_limit(app, page):
    ui = app()
    page.get_by_text("Дополнительно", exact=True).click()
    row = page.get_by_test_id("recordings-settings")
    switch = row.get_by_role("checkbox", name="Сохранять аудиозаписи", exact=True)
    keep = row.locator(".custom-select__button")
    expect(switch).not_to_be_checked()
    expect(keep).to_be_disabled()
    expect(keep).to_have_text("Последние 50")
    expect(row.get_by_role("button", name="Открыть папку")).to_contain_text("3,0 МБ")

    switch.check()
    ui.saved("debug_save_recordings", True)
    keep.click()
    page.get_by_role("option", name="Без ограничения", exact=True).click()
    ui.saved("debug_max_recordings", 0)
    row.get_by_role("button", name="Открыть папку").click()
    page.wait_for_function(
        "() => window.__sottoTest.calls.some(x => x.command === 'open_recordings_folder')"
    )


@pytest.mark.ui_target(platform="windows")
def test_capture_accepts_current_shortcut_consumed_by_the_os(app, page):
    ui = app(config={"hotkey": "f8"})
    page.locator(".hotkey-display__edit").click()
    page.get_by_role("button", name="Записать", exact=True).click()
    expect(page.locator(".hotkey-record-chip")).to_be_visible()
    ui.emit("captured-current-shortcut")
    expect(page.locator(".hotkey-record-chip")).not_to_be_visible()
    assert ui.calls("set_hotkey_capture")[-1]["args"] == {"active": False}
    ui.saved("hotkey", "f8")


def test_hotkey_capture_releases_binding_on_cancel_blur_and_save(app, page):
    ui = app(config={"hotkey": "mouse4"})
    page.locator(".hotkey-display__edit").click()
    record = page.get_by_role("button", name="Записать", exact=True)
    for action in ["cancel", "blur", "save"]:
        record.click()
        expect(page.locator(".hotkey-record-chip")).to_be_visible()
        assert ui.calls("set_hotkey_capture")[-1]["args"] == {"active": True}
        if action == "cancel":
            page.keyboard.press("Escape")
        elif action == "blur":
            page.evaluate("window.dispatchEvent(new Event('blur'))")
        else:
            page.keyboard.press("F8")
            ui.saved("hotkey", "f8")
        expect(page.locator(".hotkey-record-chip")).not_to_be_visible()
        assert ui.calls("set_hotkey_capture")[-1]["args"] == {"active": False}


def test_hotkey_capture_records_right_modifier_and_mouse_triggers(
    app, page, pytestconfig
):
    windows = pytestconfig.getoption("--ui-build-platform") == "windows"
    ui = app(config={"ui_accent": "#e68a3d"})
    ui.queue(
        "validate_hotkey",
        {"result": None},
        {"result": None},
        {"result": None},
        {"result": None},
    )

    # Standalone Right Ctrl commits on clean key-up.
    page.get_by_role("button", name="Изменить", exact=True).click()
    page.get_by_role("button", name="Записать", exact=True).click()
    page.keyboard.down("ControlLeft")
    page.keyboard.up("ControlLeft")
    # Left Ctrl alone must not commit a shortcut; capture stays active.
    assert ui.state()["config"]["hotkey"] == "Ctrl+Shift+Space"
    page.keyboard.down("ControlRight")
    expect(page.locator(".hotkey-record-chip__key")).to_have_text("Right Ctrl")
    page.keyboard.up("ControlRight")
    ui.saved("hotkey", "rctrl")

    # Right Alt commits on clean key-up.
    page.get_by_role("button", name="Изменить", exact=True).click()
    page.get_by_role("button", name="Записать", exact=True).click()
    page.keyboard.down("AltRight")
    page.keyboard.up("AltRight")
    if windows:
        dialog = page.get_by_role("alertdialog")
        expect(dialog).to_contain_text("AltGr")
        dialog.get_by_role("button", name="Назначить").click()
    ui.saved("hotkey", "ralt")

    # Right Ctrl held with a regular key still records a normal chord.
    page.get_by_role("button", name="Изменить", exact=True).click()
    page.get_by_role("button", name="Записать", exact=True).click()
    page.keyboard.down("ControlRight")
    page.keyboard.press("KeyK")
    page.keyboard.up("ControlRight")
    ui.saved("hotkey", "ctrl+k")

    # Extra mouse button (Mouse 4, DOM button 3) requires confirmation before saving.
    page.get_by_role("button", name="Изменить", exact=True).click()
    page.get_by_role("button", name="Записать", exact=True).click()
    page.evaluate(
        "window.dispatchEvent(new MouseEvent('mousedown', { button: 3, bubbles: true, cancelable: true }))"
    )
    dialog = page.get_by_role("alertdialog")
    expect(dialog).to_contain_text("назад")
    for event in ["mouseup", "auxclick"]:
        assert not page.evaluate(
            "type => window.dispatchEvent(new MouseEvent(type, { button: 3, cancelable: true }))",
            event,
        )
    dialog.get_by_role("button", name="Назначить").click()
    ui.saved("hotkey", "mouse4")

    # Windows AltGr layout emits ControlLeft + AltRight (key='AltGraph');
    # capture must treat it as standalone ralt instead of ctrl+alt.
    ui.queue("validate_hotkey", {"result": None})
    page.get_by_role("button", name="Изменить", exact=True).click()
    page.get_by_role("button", name="Записать", exact=True).click()
    page.evaluate(
        """() => {
            window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Control', code: 'ControlLeft', ctrlKey: true, bubbles: true, cancelable: true }));
            window.dispatchEvent(new KeyboardEvent('keydown', { key: 'AltGraph', code: 'AltRight', ctrlKey: true, altKey: true, bubbles: true, cancelable: true }));
            window.dispatchEvent(new KeyboardEvent('keyup', { key: 'Control', code: 'ControlLeft', altKey: true, bubbles: true, cancelable: true }));
            window.dispatchEvent(new KeyboardEvent('keyup', { key: 'AltGraph', code: 'AltRight', bubbles: true, cancelable: true }));
        }"""
    )
    if windows:
        dialog = page.get_by_role("alertdialog")
        expect(dialog).to_contain_text("AltGr")
        dialog.get_by_role("button", name="Назначить").click()
    ui.saved("hotkey", "ralt")


def test_single_language_model_fallback_matches_backend_when_language_unset(app, page):
    app(
        config={"ui_language": "en", "model": "gigaam", "language": None},
        models=[
            {
                "id": "gigaam",
                "label": "GigaAM RU",
                "size": "240 MB",
                "downloaded": True,
                "selected": True,
                "languages": ["ru"],
            }
        ],
    )
    picker = page.locator(".custom-select--language")
    expect(picker).to_contain_text("Russian")


@pytest.mark.parametrize(
    ("locale", "theme", "expected"), [("ru", "light", "ZH"), ("en", "dark", "EN")]
)
def test_multilingual_model_without_saved_language(app, page, locale, theme, expected):
    app(
        config={
            "ui_language": locale,
            "theme": theme,
            "model": "sense-voice",
            "language": None,
        },
        models=[
            {
                "id": "sense-voice",
                "label": "SenseVoice",
                "size": "229 MB",
                "downloaded": True,
                "selected": True,
                "languages": ["zh", "en", "ja", "ko", "yue"],
            }
        ],
    )
    expect(page.locator(".custom-select--language")).to_contain_text(expected)


@pytest.mark.parametrize("locale,theme", [("ru", "light"), ("en", "dark")])
def test_mouse_hotkey_requires_confirmation(app, page, locale, theme):
    ui = app(config={"ui_language": locale, "theme": theme})
    ui.queue("validate_hotkey", {"result": None}, {"result": None})
    page.locator(".hotkey-display__edit").click()
    field = page.get_by_test_id("hotkey-input")
    field.fill("XButton2")
    field.press("Enter")
    dialog = page.get_by_role("alertdialog")
    expect(dialog).to_contain_text("вперёд" if locale == "ru" else "forward")
    expect(dialog.get_by_role("button").last).to_be_focused()
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert not any(
        "hotkey" in call["args"]["patch"] for call in ui.calls("save_config")
    )
    expect(field).to_be_focused()
    field.press("Enter")
    dialog.get_by_role("button").first.click()
    ui.saved("hotkey", "XButton2")


def test_modifier_hotkey_warns_when_switching_to_hold(app, page):
    ui = app(config={"hotkey": "rctrl", "recording_mode": "toggle"})
    hold = page.get_by_text("Удерживать", exact=True)
    hold.click()
    dialog = page.get_by_role("alertdialog")
    expect(dialog).to_contain_text("Right Ctrl")
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert ui.state()["config"]["recording_mode"] == "toggle"
    hold.click()
    dialog.get_by_role("button").first.click()
    ui.saved("recording_mode", "push_to_talk")


@pytest.mark.parametrize("single", [False, True])
def test_hotkey_refused_at_startup_can_be_replaced(app, page, pytestconfig, single):
    key = (
        "cmd+c"
        if pytestconfig.getoption("--ui-build-platform") == "macos"
        else "ctrl+c"
    )
    if single:
        key = "lctrl"
    count = 2 if pytestconfig.getoption("--ui-mode") == "dev" else 1
    ui = app(
        config={"hotkey": key},
        responses={"validate_hotkey": [{"error": "Invalid shortcut"}] * count},
    )
    expect(page.get_by_role("alert")).to_contain_text("Invalid shortcut")
    assert not any(
        "hotkey" in call["args"]["patch"] for call in ui.calls("save_config")
    )
    page.locator(".hotkey-display__edit").click()
    field = page.get_by_test_id("hotkey-input")
    field.fill("f11")
    field.press("Enter")
    ui.saved("hotkey", "f11")
    expect(page.get_by_role("alert")).not_to_be_visible()
