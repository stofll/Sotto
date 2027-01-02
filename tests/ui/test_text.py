import json
import re
from pathlib import Path

import pytest
from playwright.sync_api import expect
from variants import variants

CLEANUP_SWITCHES = json.loads(
    (Path(__file__).parent / "harness/cleanup-switches.json").read_text(
        encoding="utf-8"
    )
)


def test_cleanup_groups_and_sentence_style_reach_config(app, page, output_path):
    """Keep the real page-to-IPC path for the combinations exercised in TextPage.test.tsx."""
    ui = app(
        config={"text_formatting": {"remove_fillers": True, "remove_duplicates": False}}
    )
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    with variants(output_path) as check:
        with check("pause cleanup default"):
            expect(
                page.get_by_role("button", name="Убирать многоточия пауз", exact=True)
            ).to_have_attribute("aria-pressed", "false")
        with check("grouped switches"):
            switch = page.get_by_role(
                "button", name="Убирать запинки и повторы", exact=True
            )
            expect(switch).to_have_attribute("aria-pressed", "true")
            for enabled in (False, True):
                switch.click()
                expect(switch).to_have_attribute("aria-pressed", str(enabled).lower())
                saved = ui.state()["config"]["text_formatting"]
                assert saved["remove_fillers"] is enabled
                assert saved["remove_duplicates"] is enabled

        with check("sentence style default"):
            expect(
                page.get_by_role("button", name="Заглавные и точка", exact=True)
            ).to_have_attribute("aria-pressed", "true")
        for choice, capitalize in [
            ("Без точки в конце", True),
            ("Как в чате: строчные, без точки", False),
        ]:
            with check(choice):
                segment = page.get_by_role("button", name=choice, exact=True)
                segment.click()
                expect(segment).to_have_attribute("aria-pressed", "true")
                saved = ui.state()["config"]["text_formatting"]
                assert saved["capitalize_sentences"] is capitalize
                assert saved["final_punctuation"] is False


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_cleanup_switches_recover_and_persist(app, page, locale, theme, output_path):
    page.set_viewport_size({"width": 1000, "height": 710})
    expected = {entry["key"]: True for entry in CLEANUP_SWITCHES}
    ui = app(
        config={"ui_language": locale, "theme": theme, "text_formatting": expected}
    )
    ui.nav("text")
    title = "Очистка" if locale == "ru" else "Cleanup"
    heading = page.get_by_role("button", name=re.compile("^" + title))
    heading.click()

    # Each control still exercises a rejected write, real keyboard input and
    # focus. One reload also detects a later write clobbering an earlier one.
    with variants(output_path) as check:
        for entry in CLEANUP_SWITCHES:
            with check(f"retry {entry['key']}"):
                key = entry["key"]
                before = {
                    k: ui.state()["config"]["text_formatting"][k] for k in expected
                }
                switch = page.get_by_role("button", name=entry[locale], exact=True)
                expect(switch).to_have_attribute("aria-pressed", "true")
                reason = f"Synthetic save failure for {key}"
                ui.queue("save_config", {"error": reason})
                try:
                    switch.click()
                    alert = page.get_by_role("alert")
                    expect(alert).to_contain_text(reason)
                    expect(switch).to_have_attribute("aria-pressed", "true")
                    switch.focus()
                    expect(switch).to_be_focused()
                    page.keyboard.press("Space")
                    expect(switch).to_have_attribute("aria-pressed", "false")
                    expect(alert).not_to_be_visible()
                    saved = ui.state()["config"]["text_formatting"]
                    assert {k: saved[k] for k in expected} == {**before, key: False}
                finally:
                    ui.clear_queue("save_config")

        page.reload()
        ui.nav("text")
        if heading.get_attribute("aria-expanded") != "true":
            heading.click()
        shots = Path(output_path)
        shots.mkdir(parents=True, exist_ok=True)
        for entry in CLEANUP_SWITCHES:
            with check(f"reload {entry['key']}"):
                switch = page.get_by_role("button", name=entry[locale], exact=True)
                expect(switch).to_have_attribute("aria-pressed", "false")
                switch.focus()
                expect(switch).to_be_focused()
                overflow = page.get_by_test_id("main-content").evaluate(
                    "e => e.scrollWidth - e.clientWidth"
                )
                assert overflow <= 1
                page.screenshot(
                    path=str(shots / f"{entry['key']}.png"), animations="disabled"
                )


def test_preview_preserves_draft_across_navigation(app, page):
    ui = app()
    ui.nav("text")
    field = page.get_by_placeholder("Введите текст для проверки обработки")
    field.fill("Synthetic preview draft")
    ui.nav("settings")
    ui.nav("text")
    expect(field).to_have_value("Synthetic preview draft")


def test_preview_backend_error(app, page):
    ui = app()
    ui.nav("text")
    ui.queue("preview_format", {"error": "Synthetic formatting failure"})
    page.get_by_placeholder("Введите текст для проверки обработки").fill(
        "Synthetic input"
    )
    expect(page.get_by_test_id("page-text")).to_contain_text(
        "Synthetic formatting failure"
    )


def test_replacement_example_persists(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    page.get_by_role("button", name=re.compile(r"щас.*сейчас")).click()
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.some(r=>r.find==='щас' && r.replace==='сейчас')"
    )
    ui.nav("settings")
    ui.nav("text")
    # The block was opened to reach the examples, and stays open.
    expect(page.get_by_placeholder("что искать", exact=True)).to_have_value("щас")


def test_dictionary_create_read_search_delete(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Словари")).click()
    page.get_by_role("button", name="Создать", exact=True).click()
    dialog = page.get_by_role("dialog", name="Редактор набора")
    dialog.get_by_label("Название набора", exact=True).fill("Synthetic vocabulary")
    dialog.get_by_label("Термины", exact=True).fill("Playwright\nSotto")
    dialog.get_by_role("button", name="Сохранить", exact=True).click()
    expect(dialog).not_to_be_visible()
    assert (
        ui.state()["config"]["text_formatting"]["dictionary_sets"][0]["enabled"]
        is False
    )
    page.get_by_role(
        "button", name=re.compile(r"^Synthetic vocabulary Пользовательский")
    ).click()
    dialog = page.get_by_role("dialog", name="Synthetic vocabulary")
    expect(dialog.get_by_text("Playwright", exact=True)).to_be_visible()
    dialog.get_by_label("Проверить слово", exact=True).fill("absent")
    expect(dialog.get_by_text("Не меняется", exact=True)).to_be_visible()
    dialog.get_by_role("button", name="Удалить", exact=True).click()
    dialog.get_by_role("alert").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(dialog).not_to_be_visible()
    assert ui.state()["config"]["text_formatting"]["dictionary_sets"] == []


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_thematic_dictionary_catalog_toggle_search_and_copy(
    app, page, locale, theme, output_path
):
    # Use the shipped word lists; the browser harness supplies the IPC boundary.
    source = (
        Path(__file__).resolve().parents[2] / "desktop/src-tauri/src/formatter.rs"
    ).read_text(encoding="utf-8")
    presets = []
    for name, key in [
        ("PRESET_DEVELOPMENT", "development"),
        ("PRESET_AI_VOICE", "ai_voice"),
        ("PRESET_WORK_APPS", "work_apps"),
    ]:
        body = re.search(rf"const {name}:.*?= &\[(.*?)\];", source, re.DOTALL)
        assert body is not None
        words = re.findall(r'"([^"\n]+)"', body.group(1))
        assert len(words) >= 20
        presets.append([key, words])
    ru = locale == "ru"
    names = (
        ["Разработка", "ИИ и голос", "Приложения и работа"]
        if ru
        else ["Development", "AI and voice", "Apps and work"]
    )
    page.set_viewport_size({"width": 1000, "height": 710})
    ui = app(
        config={
            "ui_language": locale,
            "theme": theme,
            "text_formatting": {"enabled_presets": ["development"]},
        },
        responses={"dictionary_presets": [{"result": presets}] * 12},
    )
    ui.nav("text")
    page.get_by_role(
        "button", name=re.compile(r"^Словари" if ru else r"^Dictionaries")
    ).click()
    expect(page.locator(".dictionary-open")).to_have_count(3)
    for name in names:
        expect(
            page.get_by_role("button", name=re.compile("^" + re.escape(name) + " "))
        ).to_be_visible()
    ai = page.get_by_role(
        "button", name=f"{names[1]}: {'Выключен' if ru else 'Disabled'}", exact=True
    )
    expect(ai).to_have_attribute("aria-pressed", "false")
    ai.focus()
    expect(ai).to_be_focused()
    page.keyboard.press("Space")
    page.wait_for_function(
        "window.__sottoTest.state.config.text_formatting.enabled_presets.includes('ai_voice')"
    )
    assert "work_apps" not in ui.state()["config"]["text_formatting"]["enabled_presets"]
    page.get_by_role("button", name=re.compile("^" + re.escape(names[1]) + " ")).click()
    dialog = page.get_by_role("dialog", name=names[1], exact=True)
    expect(dialog.get_by_text("Meta", exact=True)).to_be_visible()
    expect(dialog.get_by_text("Meta AI", exact=True)).to_be_visible()
    check = dialog.get_by_label("Проверить слово" if ru else "Check a word", exact=True)
    check.fill("absent")
    expect(
        dialog.get_by_text("Не меняется" if ru else "Unchanged", exact=True)
    ).to_be_visible()
    check.fill("")
    check.focus()
    expect(check).to_be_focused()
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "ai-voice.png"), animations="disabled")
    dialog.get_by_role(
        "button", name="Создать копию" if ru else "Create copy", exact=True
    ).click()
    dialog = page.get_by_role("dialog")
    dialog.get_by_role("button", name="Сохранить" if ru else "Save", exact=True).click()
    expect(dialog).not_to_be_visible()
    copy = ui.state()["config"]["text_formatting"]["dictionary_sets"][0]
    assert copy["enabled"] is False
    assert "Meta" in copy["words"]
    page.reload()
    ui.nav("text")
    heading = page.get_by_role(
        "button", name=re.compile(r"^Словари" if ru else r"^Dictionaries")
    )
    if heading.get_attribute("aria-expanded") != "true":
        heading.click()
    expect(
        page.get_by_role(
            "button", name=f"{names[1]}: {'Включён' if ru else 'Enabled'}", exact=True
        )
    ).to_have_attribute("aria-pressed", "true")
    expect(
        page.get_by_role(
            "button", name=f"{names[2]}: {'Выключен' if ru else 'Disabled'}", exact=True
        )
    ).to_have_attribute("aria-pressed", "false")
    assert (
        page.get_by_test_id("main-content").evaluate(
            "e => e.scrollWidth - e.clientWidth"
        )
        <= 1
    )
    page.screenshot(
        path=str(Path(output_path) / "dictionary-library.png"), animations="disabled"
    )


def test_dictionary_unsaved_changes_and_focus_restore(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Словари")).click()
    create = page.get_by_role("button", name="Создать", exact=True)
    create.click()
    dialog = page.get_by_role("dialog")
    dialog.get_by_label("Название набора", exact=True).fill("Unsaved vocabulary")
    page.keyboard.press("Escape")
    expect(dialog).to_contain_text("Закрыть без сохранения изменений?")
    dialog.get_by_role("button", name="Не сохранять", exact=True).click()
    expect(dialog).not_to_be_visible()
    expect(create).to_be_focused()
    assert ui.state()["config"]["text_formatting"]["dictionary_sets"] == []


def test_dictionary_rejected_save_shows_reason_in_editor(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Словари")).click()
    page.get_by_role("button", name="Создать", exact=True).click()
    dialog = page.get_by_role("dialog", name="Редактор набора")
    dialog.get_by_label("Название набора", exact=True).fill("Synthetic limits")
    dialog.get_by_label("Термины", exact=True).fill("Playwright")
    reason = "Синтетический отказ: слишком много терминов."
    ui.queue("save_config", {"error": reason})
    dialog.get_by_role("button", name="Сохранить", exact=True).click()
    # The modal covers the window banner, so the reason belongs in the editor.
    expect(dialog.get_by_role("alert")).to_contain_text(reason)
    expect(page.get_by_role("alert").filter(has_text=reason)).to_have_count(1)
    expect(dialog.get_by_label("Термины", exact=True)).to_have_value("Playwright")
    dialog.get_by_role("button", name="Сохранить", exact=True).click()
    expect(dialog).not_to_be_visible()
    assert ui.state()["config"]["text_formatting"]["dictionary_sets"][0]["words"] == [
        "Playwright"
    ]


def test_replacement_save_failure_keeps_retry_available(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    page.get_by_role("button", name=re.compile(r"щас.*сейчас")).click()
    ui.queue("save_config", {"error": "Synthetic replacement save failure"})
    page.get_by_role("button", name="Сохранить", exact=True).click()
    expect(page.get_by_role("alert")).to_contain_text(
        "Synthetic replacement save failure"
    )
    expect(page.get_by_role("button", name="Сохранить", exact=True)).to_be_enabled()
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.length === 1"
    )


def test_replacement_import_export_roundtrip(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    rule = {
        "id": "synthetic-rule",
        "find": "sotto",
        "replace": "Sotto",
        "enabled": True,
        "match": "word",
        "case_sensitive": False,
        "preserve_case": True,
        "usage_count": 0,
    }
    with page.expect_file_chooser() as chooser:
        page.locator(".fold__body").get_by_role(
            "button", name="Импорт", exact=True
        ).click()
    chooser.value.set_files(
        {
            "name": "rules.json",
            "mimeType": "application/json",
            "buffer": json.dumps({"replacement_rules": [rule]}).encode(),
        }
    )
    dialog = page.get_by_role("dialog", name="Импорт правил замен")
    expect(dialog.get_by_role("button", name="Добавить в список")).to_be_enabled()
    assert ui.state()["config"]["replacement_rules"] == []
    dialog.get_by_role("button", name="Добавить в список").click()
    expect(page.get_by_placeholder("что искать", exact=True)).to_have_value("sotto")
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.length === 1"
    )
    ui.queue("export_replacement_rules", {"result": None})
    page.get_by_role("button", name="Экспорт и импорт правил", exact=True).click()
    page.get_by_role("menuitem", name="Экспорт", exact=True).click()
    calls = ui.calls("export_replacement_rules")
    assert len(calls) == 1, "Export must invoke the native save command"
    exported = json.loads(calls[0]["args"]["content"])["replacement_rules"]
    assert len(exported) == 1
    assert exported[0]["id"] != rule["id"]
    assert exported[0] == {**rule, "id": exported[0]["id"]}


def test_replacement_export_cancel_and_retry(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    page.get_by_role("button", name="Добавить правило", exact=True).click()
    menu = page.get_by_role("button", name="Экспорт и импорт правил", exact=True)
    export = page.get_by_role("menuitem", name="Экспорт", exact=True)
    error = page.get_by_role("alert").filter(
        has_text="Не удалось экспортировать правила замен."
    )
    ui.queue(
        "export_replacement_rules",
        {"hold": True},
        {"error": "synthetic write failure"},
        {"result": None},
    )

    menu.click()
    export.click()
    menu.click()
    expect(export).to_be_disabled()
    ui.settle("export_replacement_rules", result=None)
    expect(export).to_be_enabled()
    expect(error).to_have_count(0)

    export.click()
    expect(error).to_be_visible()
    menu.click()
    export.click()
    expect(error).to_have_count(0)


def test_replacement_options_live_behind_the_row_menu(app, page):
    """A rule is one line; its matching options open from «⋯», and a mode
    other than the default stays visible on the row."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    expect(page.get_by_role("button", name="Сохранить", exact=True)).to_have_count(0)
    page.get_by_role("button", name=re.compile(r"щас.*сейчас")).click()
    expect(page.get_by_role("button", name="Сохранить", exact=True)).to_be_visible()
    page.get_by_role("button", name="Действия с правилом", exact=True).click()
    page.get_by_role("menuitem", name="Параметры", exact=True).click()
    page.get_by_role("button", name="Слово", exact=True).click()
    page.get_by_role("option", name="Фраза", exact=True).click()
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.some(r => r.match === 'phrase')"
    )
    expect(page.get_by_role("button", name="Сохранить", exact=True)).to_have_count(0)
    expect(
        page.get_by_test_id("page-text").locator(".pill", has_text="Фраза")
    ).to_have_count(1)


def test_invalid_replacement_import_preserves_rules(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    with page.expect_file_chooser() as chooser:
        page.locator(".fold__body").get_by_role(
            "button", name="Импорт", exact=True
        ).click()
    chooser.value.set_files(
        {"name": "invalid.json", "mimeType": "application/json", "buffer": b"not json"}
    )
    dialog = page.get_by_role("dialog", name="Импорт правил замен")
    expect(dialog.get_by_role("alert")).to_contain_text("JSON")
    expect(dialog.get_by_role("button", name="Добавить в список")).to_be_disabled()
    dialog.get_by_role("button", name="Отмена").click()
    expect(page.get_by_text("Нет правил замены", exact=True)).to_be_visible()
    assert ui.state()["config"]["replacement_rules"] == []


def test_builtin_parasite_words_are_shown_and_can_be_switched_off(app, page):
    """The built-in list used to live only in the Rust source: a word vanished
    from the dictation and there was no way to see which one, or to stop it."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name="Список: 3 слова", exact=True).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")
    # How a chip works is said once, under the title — not per set.
    expect(dialog.get_by_text("Нажмите на слово")).to_have_count(1)
    korotche = dialog.get_by_role("button", name="короче", exact=True)
    expect(korotche).to_be_visible()
    expect(korotche).to_have_attribute("aria-pressed", "true")

    korotche.click()
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        ".disabled_parasite_words) === '[\"короче\"]'"
    )
    expect(korotche).to_have_attribute("aria-pressed", "false")
    # The rest of the list keeps working — switching one word off is not a
    # master switch.
    expect(dialog.get_by_role("button", name="типа", exact=True)).to_have_attribute(
        "aria-pressed", "true"
    )

    # The summary on the row is the only trace of the list once the dialog is
    # closed, so it has to report the change. Nothing is pending — the dialog
    # saves as it goes — so Escape is a complete way to leave it.
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    expect(
        page.get_by_role("button", name="Список: 3 слова · 1 выключено", exact=True)
    ).to_be_visible()


def test_english_set_is_off_until_switched_on(app, page):
    """The English set ships switched off because «like» and «well» are ordinary
    vocabulary. Off, it shows its switch and nothing else — a list of words that
    cannot be removed from anything is the clutter this replaced."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name="Список: 3 слова", exact=True).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")
    expect(
        dialog.get_by_role("button", name="basically", exact=True)
    ).not_to_be_visible()

    dialog.get_by_label("Английские", exact=True).click()
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        '.parasite_sets) === \'["ru","en"]\''
    )
    expect(dialog.get_by_role("button", name="basically", exact=True)).to_be_visible()

    # Both sets now count towards the summary on the row.
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    expect(
        page.get_by_role("button", name="Список: 5 слов", exact=True)
    ).to_be_visible()


def test_set_for_the_dictation_language_comes_first(app, page):
    """Dictating in English, the English set is the one worth reading, so it is
    the one at the top."""
    ui = app(config={"language": "en"})
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name=re.compile(r"^Список: 3")).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")
    # Level 3 only: the dialog's own title is an h2 and would always be first.
    expect(dialog.get_by_role("heading", level=3).first).to_have_text("Английские")


def test_switching_the_last_set_off_stays_off(app, page):
    """An empty selection is a choice, not «never configured» — it must not
    resolve back to the defaults on the next render."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name="Список: 3 слова", exact=True).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")
    dialog.get_by_label("Русские", exact=True).click()
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        ".parasite_sets) === '[]'"
    )
    expect(dialog.get_by_role("button", name="короче", exact=True)).not_to_be_visible()
    expect(
        page.get_by_role("button", name="Список: 0 слов", exact=True)
    ).to_be_visible()


def test_own_parasite_word_is_added_as_a_chip_and_can_be_removed(app, page):
    """Typing a word used to leave it inside a textarea that was parsed on save:
    nothing appeared, and there was nothing to take back out."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name="Список: 3 слова", exact=True).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")

    field = dialog.get_by_label("Своё слово-паразит", exact=True)
    field.fill("скажем так")
    field.press("Enter")
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        ".custom_parasite_words) === '[\"скажем так\"]'"
    )
    expect(dialog.get_by_text("скажем так", exact=True)).to_be_visible()
    expect(field).to_have_value("")

    # Several at once, and a repeat that must not become a second chip.
    field.fill("вроде, скажем так, как-то")
    field.press("Enter")
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        '.custom_parasite_words) === \'["скажем так","вроде","как-то"]\''
    )

    dialog.get_by_role("button", name="Удалить: вроде", exact=True).click()
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        '.custom_parasite_words) === \'["скажем так","как-то"]\''
    )
    expect(dialog.get_by_text("вроде", exact=True)).not_to_be_visible()


def test_two_quick_switches_do_not_overwrite_each_other(app, page):
    """`config` only moves when a write comes back, so two clicks in a row used
    to read the same stale list and the second dropped the first."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name="Список: 3 слова", exact=True).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")

    # The first write hangs, so the second one is composed while it is in flight.
    before = len(ui.calls("save_config"))
    ui.queue("save_config", {"hold": True})
    korotche = dialog.get_by_role("button", name="короче", exact=True)
    korotche.click()
    # Shown as off before the backend confirms it, or the second click would
    # have nothing to build on.
    expect(korotche).to_have_attribute("aria-pressed", "false")

    dialog.get_by_role("button", name="типа", exact=True).click()
    # Writes are serialized, while both requested changes are visible in the
    # draft. The second patch starts only after the first answer arrives.
    assert len(ui.calls("save_config")) == before + 1
    first_result = ui.state()["config"]
    first_result["text_formatting"]["disabled_parasite_words"] = ["короче"]
    ui.settle("save_config", result=first_result)
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        '.disabled_parasite_words) === \'["короче","типа"]\''
    )
    # Both words remain off after the draft has been cleared.
    expect(korotche).to_have_attribute("aria-pressed", "false")
    expect(dialog.get_by_role("button", name="типа", exact=True)).to_have_attribute(
        "aria-pressed", "false"
    )


def test_a_failed_save_keeps_the_typed_word(app, page):
    """The field used to be cleared before the write was confirmed: a failed
    save took the phrase with it, leaving nothing to retry from."""
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    page.get_by_role("button", name="Список: 3 слова", exact=True).click()
    dialog = page.get_by_role("dialog", name="Слова-паразиты")

    ui.queue("save_config", {"error": "Synthetic save failure"})
    field = dialog.get_by_label("Своё слово-паразит", exact=True)
    field.fill("скажем так")
    field.press("Enter")
    expect(field).to_have_value("скажем так")
    expect(dialog.get_by_text("скажем так", exact=True)).not_to_be_visible()

    # The retry needs nothing retyped.
    field.press("Enter")
    page.wait_for_function(
        "JSON.stringify(window.__sottoTest.state.config.text_formatting"
        ".custom_parasite_words) === '[\"скажем так\"]'"
    )
    expect(field).to_have_value("")


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_dictionary_copy_layout_and_discard(app, page, locale, theme):
    ru = locale == "ru"
    preset = {"result": [["Test terms", [f"Synthetic term {i}" for i in range(60)]]]}
    ui = app(
        config={"ui_language": locale, "theme": theme},
        responses={"dictionary_presets": [preset, preset]},
    )
    ui.nav("text")
    page.get_by_role(
        "button", name=re.compile(r"^Словари" if ru else r"^Dictionaries")
    ).click()
    page.locator(".dictionary-open").last.click()
    dialog = page.get_by_role("dialog")
    close = dialog.get_by_role("button", name="Закрыть" if ru else "Close", exact=True)
    expect(close).to_have_count(1)
    term_list = dialog.locator(".dictionary-term-list")
    expect(term_list).to_have_css("scrollbar-width", "thin")
    heading = dialog.get_by_text(
        "Термины" if ru else "Terms", exact=True
    ).bounding_box()
    count = (
        dialog.locator(".dictionary-term-heading")
        .get_by_text("60", exact=True)
        .bounding_box()
    )
    assert abs(heading["y"] - count["y"]) < 2
    assert 0 < count["x"] - heading["x"] - heading["width"] <= 12
    body = dialog.locator(".modal__body")
    assert term_list.evaluate("e => e.scrollHeight > e.clientHeight")
    expect(body).to_have_css("overflow-y", "hidden")
    expect(dialog.locator(".card")).to_have_count(0)
    search = dialog.get_by_label(
        "Проверить слово" if ru else "Check a word", exact=True
    )
    search_top = search.bounding_box()["y"]
    term_list.evaluate("e => e.scrollTop = e.scrollHeight")
    assert search.bounding_box()["y"] == search_top
    expect(search).to_be_in_viewport()
    expect(dialog.get_by_text("Synthetic term 59", exact=True)).to_be_in_viewport()
    dialog.get_by_role(
        "button", name="Создать копию" if ru else "Create copy", exact=True
    ).click()
    expect(
        dialog.get_by_role("button", name="Отмена" if ru else "Cancel", exact=True)
    ).to_have_count(0)
    expect(dialog.get_by_role("checkbox")).to_have_count(0)
    terms = dialog.get_by_label("Термины" if ru else "Terms", exact=True)
    terms.fill("\n".join(f"Synthetic term {i}" for i in range(60)))
    expect(dialog.locator(".dictionary-label .dictionary-note")).to_have_text("60")
    expect(terms).to_have_css("scrollbar-width", "thin")
    terms.focus()
    expect(terms).to_be_focused()
    close.click()
    expect(close).to_have_count(0)
    expect(dialog.get_by_role("heading")).to_have_count(0)
    expect(dialog).to_have_accessible_name(
        "Закрыть без сохранения изменений?" if ru else "Close without saving changes?"
    )
    assert dialog.bounding_box()["width"] <= 342
    resume = dialog.get_by_role(
        "button",
        name="Вернуться" if ru else "Go back",
        exact=True,
    )
    discard = dialog.get_by_role(
        "button", name="Не сохранять" if ru else "Discard changes", exact=True
    )
    for prop in ["font-family", "font-size", "font-weight", "height"]:
        assert resume.evaluate(
            "(e, p) => getComputedStyle(e).getPropertyValue(p)", prop
        ) == discard.evaluate("(e, p) => getComputedStyle(e).getPropertyValue(p)", prop)
    expect(discard).not_to_have_class(re.compile(r"btn--primary"))
    expect(resume).to_have_css("white-space", "nowrap")
    expect(discard).to_have_css("white-space", "nowrap")
    expect(resume).to_be_focused()
    page.keyboard.press("Shift+Tab")
    expect(discard).to_be_focused()
    page.keyboard.press("Tab")
    expect(resume).to_be_focused()
    page.keyboard.press("Escape")
    expect(close).to_be_focused()
    expect(terms).to_have_value("\n".join(f"Synthetic term {i}" for i in range(60)))
    close.click()
    discard.click()
    expect(dialog).not_to_be_visible()
    assert ui.state()["config"]["text_formatting"]["dictionary_sets"] == []


@pytest.mark.parametrize("enabled", [False, True])
def test_dictionary_edit_preserves_activation_and_copy_starts_disabled(
    app, page, enabled
):
    original = {
        "id": "synthetic",
        "name": "Synthetic set",
        "description": "",
        "words": ["Sotto"],
        "enabled": enabled,
    }
    ui = app(config={"text_formatting": {"dictionary_sets": [original]}})
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Словари")).click()
    page.get_by_role(
        "button", name=re.compile(r"^Synthetic set Пользовательский")
    ).click()
    dialog = page.get_by_role("dialog")
    dialog.get_by_role("button", name="Редактировать", exact=True).click()
    expect(dialog.get_by_role("checkbox")).to_have_count(0)
    dialog.get_by_label("Термины", exact=True).fill("Sotto\nPlaywright")
    dialog.get_by_role("button", name="Сохранить", exact=True).click()
    expect(dialog).not_to_be_visible()
    assert (
        ui.state()["config"]["text_formatting"]["dictionary_sets"][0]["enabled"]
        is enabled
    )
    page.get_by_role(
        "button", name=re.compile(r"^Synthetic set Пользовательский")
    ).click()
    dialog.get_by_role("button", name="Создать копию", exact=True).click()
    dialog.get_by_role("button", name="Сохранить", exact=True).click()
    expect(dialog).not_to_be_visible()
    sets = ui.state()["config"]["text_formatting"]["dictionary_sets"]
    copy = next(item for item in sets if item["id"] != "synthetic")
    assert copy["enabled"] is False
    page.get_by_role("button", name=copy["name"] + ": Выключен", exact=True).click()
    page.wait_for_function(
        "id => window.__sottoTest.state.config.text_formatting.dictionary_sets.find(s => s.id === id).enabled",
        arg=copy["id"],
    )


def test_dictionary_header_create_while_collapsed(app, page):
    ui = app()
    ui.nav("text")
    heading = page.get_by_role("button", name=re.compile(r"^Словари"))
    expect(heading).to_contain_text("Нет активных")
    if heading.get_attribute("aria-expanded") == "true":
        heading.click()
    section = heading.locator("../..")
    create = section.get_by_role("button", name="Создать", exact=True)
    create.click()
    expect(heading).to_have_attribute("aria-expanded", "false")
    dialog = page.get_by_role("dialog")
    dialog.get_by_label("Название набора", exact=True).fill("Header terms")
    dialog.get_by_label("Термины", exact=True).fill("Sotto")
    dialog.get_by_role("button", name="Сохранить", exact=True).click()
    expect(dialog).not_to_be_visible()
    heading.click()
    ui.queue(
        "analyze_dictionary",
        {"result": {"effective_count": 1, "conflicts": [], "unsupported_words": []}},
    )
    page.get_by_role("button", name="Header terms: Выключен", exact=True).click()
    expect(
        page.get_by_role("button", name="Header terms: Включён", exact=True)
    ).to_have_attribute("aria-pressed", "true")


@pytest.mark.parametrize("locale", ["ru", "en"])
def test_text_section_hints(app, page, locale):
    ui = app(config={"ui_language": locale})
    ui.nav("text")
    for title in (
        ["Очистка", "Замены и шаблоны", "Словари"]
        if locale == "ru"
        else ["Cleanup", "Replacements and templates", "Dictionaries"]
    ):
        toggle = page.get_by_role("button", name=re.compile("^" + title))
        hint = toggle.locator("..").locator(".hint")
        expanded = toggle.get_attribute("aria-expanded")
        hint.hover()
        expect(page.get_by_role("tooltip")).to_be_visible()
        hint.focus()
        expect(page.get_by_role("tooltip")).to_be_visible()
        page.keyboard.press("Escape")
        expect(page.get_by_role("tooltip")).not_to_be_visible()
        expect(toggle).to_have_attribute("aria-expanded", expanded)


def test_preview_names_dictionary_corrections_apart_from_rules(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_placeholder("Введите текст для проверки обработки").fill(
        "залил на гидхап"
    )
    row = page.locator(".preview-matches", has_text="Словари")
    expect(row).to_contain_text("гидхап → GitHub")
    expect(page.locator(".preview-matches", has_text="Замены")).to_have_count(0)


@pytest.mark.parametrize("theme", ["light", "dark"])
@pytest.mark.parametrize("locale", ["ru", "en"])
def test_set_view_shows_what_each_term_reacts_to(app, page, theme, locale):
    ui = app(config={"theme": theme, "ui_language": locale})
    ru = locale == "ru"
    ui.nav("text")
    page.get_by_role(
        "button", name=re.compile(r"^Словари" if ru else r"^Dictionaries")
    ).click()
    page.get_by_role("button", name=re.compile(r"^Test terms ")).click()
    dialog = page.get_by_role("dialog", name="Test terms")
    exact = dialog.locator(
        ".dictionary-group", has_text="Точные написания" if ru else "Exact spellings"
    )
    expect(exact).to_contain_text("Sotto")
    expect(exact).to_contain_text("сотто")
    hint = dialog.locator(
        ".dictionary-group",
        has_text="Только подсказка модели" if ru else "Model hint only",
    )
    expect(hint).to_contain_text("Playwright")
    # The check runs the set itself and names the route it took.
    probe = dialog.get_by_label("Проверить слово" if ru else "Check a word", exact=True)
    probe.focus()
    expect(probe).to_be_focused()
    ui.queue(
        "check_dictionary_text",
        {"result": [{"from": "ишью", "to": "issue", "count": 1, "exact": True}]},
    )
    probe.fill("создадим ишью")
    result = dialog.locator(".dictionary-check__result")
    expect(result).to_contain_text("ишью → issue")
    expect(result).to_contain_text("точное написание" if ru else "exact spelling")


def test_voice_punctuation_switch_is_opt_in_and_persists(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Очистка")).click()
    switch = page.get_by_role("button", name="Голосовая пунктуация", exact=True)
    expect(switch).to_have_attribute("aria-pressed", "false")
    field = page.get_by_placeholder("Введите текст для проверки обработки")
    field.fill("точка")
    preview = page.locator(".preview-result")
    expect(preview).to_have_text("точка")
    ui.queue("preview_format", {"result": {"original": "точка", "formatted": "."}})
    switch.click()
    page.wait_for_function(
        "window.__sottoTest.state.config.text_formatting.voice_punctuation === true"
    )
    expect(switch).to_have_attribute("aria-pressed", "true")
    expect(preview.get_by_text(".", exact=True)).to_be_visible()
    expect(field).to_have_value("точка")


def test_replacements_tabs_templates_bulk_delete_and_top_save(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()

    # Add two plain rules, one using '|' variants, and verify top Save saves them.
    page.get_by_role("button", name="Добавить правило", exact=True).click()
    page.get_by_label("что искать", exact=True).first.fill("кубер | кубернетес")
    page.get_by_label("на что заменить", exact=True).first.fill("Kubernetes")
    page.get_by_role("button", name="Добавить правило", exact=True).click()
    page.get_by_label("что искать", exact=True).first.fill("докер")
    page.get_by_label("на что заменить", exact=True).first.fill("Docker")

    save_btn = page.get_by_role("button", name="Сохранить", exact=True)
    expect(save_btn).to_be_visible()
    expect(save_btn).to_be_in_viewport()
    save_btn.click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.length === 2 && "
        "window.__sottoTest.state.config.replacement_rules[1].split_variants"
    )
    expect(save_btn).to_have_count(0)

    # Switch to the Templates tab and create a multiline template preserving newlines/indentation.
    page.get_by_role("button", name=re.compile(r"^Шаблоны \(0\)")).click()
    page.get_by_role("button", name="Добавить шаблон", exact=True).click()
    page.get_by_label("что искать", exact=True).fill("норма мрт | стандарт мрт")
    multiline = "Область осмотра:\n  - без очаговых изменений\n  - контуры ровные"
    page.get_by_label("текст шаблона", exact=True).fill(multiline)
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.some("
        "r => r.kind === 'template' && r.replace.includes('\\n  - контуры ровные'))"
    )
    expect(
        page.get_by_role("button", name=re.compile(r"^Шаблоны \(1\)"))
    ).to_be_visible()

    # Switch back to Rules, select all on page via checkbox, and bulk-delete selected rules.
    page.get_by_role("button", name=re.compile(r"^Правила \(2\)")).click()
    page.get_by_label("Выбрать на странице", exact=True).check()
    page.get_by_role("button", name="Удалить выбранные (2)", exact=True).click()
    dialog = page.get_by_role("alertdialog")
    dialog.get_by_role("button", name="Удалить", exact=True).click()
    expect(
        page.get_by_role("button", name=re.compile(r"^Правила \(0\)"))
    ).to_be_visible()
    expect(
        page.get_by_role("button", name=re.compile(r"^Шаблоны \(1\)"))
    ).to_be_visible()
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.length === 1"
    )

    # Delete all remaining entries via the section menu.
    page.get_by_role("button", name="Экспорт и импорт правил", exact=True).click()
    page.get_by_role("menuitem", name="Удалить все правила", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules.length === 0"
    )


@pytest.mark.parametrize("theme,locale", [("light", "ru"), ("dark", "en")])
def test_shared_order_and_template_options(app, page, theme, locale):
    ru = locale == "ru"
    ui = app(
        config={
            "theme": theme,
            "ui_language": locale,
            "replacement_rules": [
                {
                    "id": "tpl",
                    "find": "beta|gamma",
                    "replace": "Head\n  Body",
                    "preserve_case": True,
                },
                {"id": "rule", "find": "alpha", "replace": "beta"},
            ],
        }
    )
    ui.nav("text")
    page.get_by_role(
        "button", name=re.compile("^Замены" if ru else "^Replacements")
    ).click()
    page.get_by_role(
        "button", name=re.compile("^Шаблоны" if ru else "^Templates")
    ).click()
    page.get_by_role(
        "button", name="Действия с правилом" if ru else "Rule actions"
    ).click()
    page.get_by_role("menuitem", name="Параметры" if ru else "Options").click()
    preserve = page.get_by_role(
        "checkbox", name="Регистр" if ru else "Case", exact=True
    )
    expect(preserve).to_be_checked()
    preserve.uncheck()
    variants = page.get_by_role(
        "checkbox", name="Варианты через |" if ru else "Split on |"
    )
    expect(variants).not_to_be_checked()
    variants.check()
    page.get_by_role("button", name="Порядок" if ru else "Order", exact=True).click()
    up = page.get_by_role("button", name="Поднять «alpha»" if ru else "Move “alpha” up")
    up.focus()
    page.keyboard.press("Enter")
    expect(up).to_be_disabled()
    page.get_by_role("button", name="Сохранить" if ru else "Save", exact=True).click()
    page.wait_for_function(
        """() => {
            const [rule, template] = window.__sottoTest.state.config.replacement_rules;
            return rule.id === "rule" && template.id === "tpl"
                && template.split_variants && !template.preserve_case;
        }"""
    )


def test_reordering_rules_skips_templates_from_other_tab(app, page):
    ui = app(
        config={
            "replacement_rules": [
                {
                    "id": "tpl0",
                    "kind": "template",
                    "find": "шаблон",
                    "replace": "Строка 1\nСтрока 2",
                    "match": "phrase",
                    "enabled": True,
                },
                {
                    "id": "r1",
                    "find": "первое",
                    "replace": "One",
                    "match": "word",
                    "enabled": True,
                },
                {
                    "id": "tpl1",
                    "kind": "template",
                    "find": "шаблон два",
                    "replace": "Строка А\nСтрока Б",
                    "match": "phrase",
                    "enabled": True,
                },
                {
                    "id": "r2",
                    "find": "второе",
                    "replace": "Two",
                    "match": "word",
                    "enabled": True,
                },
            ]
        }
    )
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    inputs = page.get_by_label("что искать", exact=True)
    expect(inputs.nth(0)).to_have_value("первое")
    expect(inputs.nth(1)).to_have_value("второе")

    # Even though tpl0 sits at index 0 in the combined array, "Поднять" on the
    # first visible rule must be disabled, and "Опустить" must swap directly
    # with "второе" in one click (skipping tpl1).
    menus = page.get_by_role("button", name="Действия с правилом", exact=True)
    menus.nth(0).click()
    expect(page.get_by_role("menuitem", name="Поднять", exact=True)).to_be_disabled()
    page.get_by_role("menuitem", name="Опустить", exact=True).click()
    expect(inputs.nth(0)).to_have_value("второе")
    expect(inputs.nth(1)).to_have_value("первое")


def test_selection_does_not_follow_filter_or_tab(app, page):
    ui = app(
        config={
            "replacement_rules": [
                {
                    "id": key,
                    "find": key,
                    "replace": "value",
                    "match": "word",
                    "enabled": True,
                }
                for key in ["foo", "bar", "one", "two", "three", "four", "five"]
            ]
        }
    )
    ui.nav("text")
    page.get_by_role("button", name=re.compile(r"^Замены")).click()
    search = page.get_by_placeholder("Найти правило")
    search.fill("foo")
    page.get_by_label("Выбрать на странице", exact=True).check()
    search.fill("bar")
    page.get_by_label("Выбрать на странице", exact=True).check()
    expect(page.get_by_role("button", name="Удалить выбранные (1)")).to_be_visible()
    page.get_by_role("button", name=re.compile(r"^Шаблоны")).click()
    page.get_by_role("button", name=re.compile(r"^Правила")).click()
    expect(page.get_by_role("button", name="Снять выбор")).to_have_count(0)


@pytest.mark.parametrize("theme", ["light", "dark"])
@pytest.mark.parametrize("locale", ["ru", "en"])
def test_bulk_delete_preserves_template_with_duplicate_id(app, page, theme, locale):
    ru = locale == "ru"
    ui = app(
        config={
            "theme": theme,
            "ui_language": locale,
            "replacement_rules": [
                {
                    "id": "same",
                    "find": "foo",
                    "replace": "bar",
                    "match": "word",
                    "enabled": True,
                },
                {
                    "id": "same",
                    "find": "tpl",
                    "replace": "one\ntwo",
                    "kind": "template",
                    "match": "word",
                    "enabled": True,
                },
            ],
        }
    )
    ui.nav("text")
    page.get_by_role(
        "button", name=re.compile("^Замены" if ru else "^Replacements")
    ).click()
    page.get_by_label(re.compile("^Выбрать правило" if ru else "^Select rule")).check()
    page.get_by_role(
        "button", name=re.compile("^Удалить выбранные" if ru else "^Delete selected")
    ).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить" if ru else "Delete", exact=True
    ).click()
    page.get_by_role(
        "button", name=re.compile("^Шаблоны" if ru else "^Templates")
    ).click()
    count = page.get_by_role("button", name="2 строки" if ru else "2 lines")
    expect(count).to_be_visible()
    count.focus()
    page.keyboard.press("Enter")
    expect(count).to_have_attribute("aria-expanded", "false")
    page.keyboard.press("Enter")
    field = page.get_by_label("текст шаблона" if ru else "template text", exact=True)
    field.fill("one")
    expect(
        page.get_by_role("button", name="1 строка" if ru else "1 line")
    ).to_be_visible()


def test_pending_template_save_locks_editor_until_response(app, page):
    ui = app()
    ui.nav("text")
    page.get_by_role("button", name=re.compile("^Замены")).click()
    page.get_by_role("button", name=re.compile("^Шаблоны")).click()
    page.get_by_role("button", name="Добавить шаблон", exact=True).click()
    page.get_by_label("что искать", exact=True).fill("trigger")
    field = page.get_by_label("текст шаблона", exact=True)
    field.fill("first\nline")
    ui.queue("save_config", {"hold": True})
    page.get_by_role("button", name="Сохранить", exact=True).click()
    expect(page.get_by_role("button", name="Сохраняю", exact=True)).to_be_visible()
    field.focus()
    expect(field).not_to_be_focused()
    ui.settle("save_config", error="Temporary failure")
    field.fill("second\nline")
    page.get_by_role("button", name="Сохранить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.config.replacement_rules[0]?.replace === 'second\\nline'"
    )
