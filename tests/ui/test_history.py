import re
from pathlib import Path

import pytest
from playwright.sync_api import expect
from variants import variants

ENTRIES = [
    {
        "id": 1,
        "timestamp": 1789200000,
        "text": "Synthetic first transcript",
        "raw_text": "raw first speech",
        "length": 26,
    },
    {
        "id": 2,
        "timestamp": 1789200060,
        "text": "Синтетическая вторая запись",
        "raw_text": "исходный текст",
        "length": 27,
    },
]


@pytest.mark.parametrize(
    "locale,theme,action,details",
    [
        ("ru", "dark", "Открыть в истории", "Скрыть детали"),
        ("en", "light", "Open in history", "Hide details"),
    ],
)
def test_paste_failure_opens_only_the_saved_entry(
    app, page, locale, theme, action, details
):
    ui = app(history=ENTRIES, config={"ui_language": locale, "theme": theme})
    message = "Synthetic clipboard warning"
    notice = page.locator(".window-banner").filter(has_text=message)
    button = notice.get_by_role("button", name=action, exact=True)
    ui.emit("paste-failed", {"session_id": 8, "message": message, "history_id": None})
    expect(notice).to_be_visible()
    expect(notice).to_have_class(re.compile(r"\bwindow-banner--error\b"))
    expect(notice).not_to_have_class(re.compile(r"\bwindow-banner--stacked\b"))
    expect(button).to_have_count(0)
    ui.emit("paste-failed", {"session_id": 9, "message": message, "history_id": 1})
    expect(notice).to_have_class(re.compile(r"\bwindow-banner--stacked\b"))
    button.focus()
    expect(button).to_be_focused()
    button.press("Enter")
    expect(notice).to_be_hidden()
    for entry_id, count in [(1, 1), (2, 0)]:
        entry = page.get_by_test_id(f"history-entry-{entry_id}")
        expect(entry).to_be_visible()
        expect(entry.get_by_role("button", name=details)).to_have_count(count)


def test_empty_history(app, page):
    ui = app()
    ui.nav("history")
    expect(page.get_by_text("История пуста", exact=True)).to_be_visible()
    expect(page.get_by_role("button", name="Очистить всё", exact=True)).to_be_disabled()


def test_history_refreshes_when_shown_instead_of_polling(app, page):
    page.clock.install()
    ui = app()
    ui.nav("history")
    expect(page.get_by_text("История пуста", exact=True)).to_be_visible()
    loaded = len(ui.calls("list_history"))
    page.clock.run_for(120_000)
    assert len(ui.calls("list_history")) == loaded
    page.evaluate("""() => {
        Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'visible' });
        document.dispatchEvent(new Event('visibilitychange'));
    }""")
    page.wait_for_function(
        "n => window.__sottoTest.calls.filter(x => x.command === 'list_history').length > n",
        arg=loaded,
    )


def test_history_waits_for_a_hidden_window_and_reloads_once_shown(app, page):
    ui = app()
    ui.nav("history")
    expect(page.get_by_text("История пуста", exact=True)).to_be_visible()
    loaded = len(ui.calls("list_history"))
    checks = len(ui.calls("plugin:window|is_minimized"))
    # Hidden in the tray when the dictation lands.
    ui.queue("plugin:window|is_visible", {"result": False})
    ui.emit("history-updated")
    page.wait_for_function(
        "n => window.__sottoTest.calls.filter(x => x.command === 'plugin:window|is_minimized').length > n",
        arg=checks,
    )
    page.evaluate("() => new Promise(resolve => setTimeout(resolve, 50))")
    assert len(ui.calls("list_history")) == loaded
    ui.emit("tauri://focus")
    page.wait_for_function(
        "n => window.__sottoTest.calls.filter(x => x.command === 'list_history').length === n + 1",
        arg=loaded,
    )
    # Shown again with nothing new: no second reload.
    ui.emit("tauri://focus")
    page.evaluate("() => new Promise(resolve => setTimeout(resolve, 50))")
    assert len(ui.calls("list_history")) == loaded + 1


@pytest.mark.parametrize("query,visible", [("first", 1), ("исходный", 2)])
def test_history_search_including_raw(app, page, query, visible):
    ui = app(history=ENTRIES)
    ui.nav("history")
    page.get_by_role("searchbox", name="Поиск по истории").fill(query)
    expect(page.get_by_test_id(f"history-entry-{visible}")).to_be_visible()
    expect(page.get_by_test_id(f"history-entry-{3 - visible}")).not_to_be_visible()
    page.get_by_role("button", name="Очистить поиск", exact=True).click()
    expect(page.get_by_test_id(f"history-entry-{3 - visible}")).to_be_visible()


def test_history_no_results_and_recovery(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    page.get_by_role("searchbox", name="Поиск по истории").fill("absent text")
    expect(page.get_by_text("Ничего не найдено", exact=True)).to_be_visible()
    page.get_by_role("button", name="Очистить поиск", exact=True).click()
    expect(page.get_by_test_id("history-entry-1")).to_be_visible()


def test_history_delete_single(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    page.get_by_test_id("history-entry-1").get_by_role(
        "button", name="Действия", exact=True
    ).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(page.get_by_test_id("history-entry-1")).not_to_be_visible()
    expect(page.get_by_test_id("history-entry-2")).to_be_visible()
    page.reload()
    ui.nav("history")
    expect(page.get_by_test_id("history-entry-1")).not_to_be_visible()


def test_history_delete_error_preserves_entry(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    ui.queue("delete_history_entry", {"error": "Cannot delete entry"})
    page.get_by_test_id("history-entry-1").get_by_role(
        "button", name="Действия", exact=True
    ).click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(page.get_by_role("alert")).to_contain_text("Cannot delete entry")
    expect(page.get_by_test_id("history-entry-1")).to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_history_view_mode_and_selection(app, page, locale, theme, output_path):
    page.set_viewport_size({"width": 1000, "height": 710})
    ui = app(history=ENTRIES, config={"ui_language": locale, "theme": theme})
    ui.nav("history")
    entry = page.get_by_test_id("history-entry-1")
    count = "· 26 симв." if locale == "ru" else "· 26 chars"
    expect(entry.get_by_text(count, exact=True)).to_be_visible()
    header = entry.get_by_text(count, exact=True).locator("..")
    assert header.inner_text().index(count) < header.inner_text().index("STT:")
    entry.get_by_text(ENTRIES[0]["text"], exact=True).hover()
    expect(page.locator(".hint-bubble")).not_to_be_visible()
    Path(output_path).mkdir(parents=True, exist_ok=True)
    entry.screenshot(path=str(Path(output_path) / "history-metadata.png"))
    page.get_by_role(
        "button", name="Список" if locale == "ru" else "List", exact=True
    ).click()
    expect(entry.get_by_text(count, exact=True)).to_be_visible()
    page.get_by_test_id("history-entry-1").get_by_role("checkbox").check()
    expect(
        page.get_by_role(
            "region",
            name="Действия с выбранными записями"
            if locale == "ru"
            else "Actions on the selected entries",
        )
    ).to_be_visible()
    page.get_by_test_id("history-entry-1").get_by_role("checkbox").uncheck()
    expect(
        page.get_by_role(
            "region",
            name="Действия с выбранными записями"
            if locale == "ru"
            else "Actions on the selected entries",
        )
    ).not_to_be_visible()


def test_history_load_error(app, page):
    ui = app()
    ui.queue(
        "list_history",
        {"error": "History unavailable"},
        {"error": "History unavailable"},
    )
    ui.nav("history")
    expect(page.get_by_role("alert")).to_contain_text("History unavailable")


def test_clear_history_cancel_then_confirm(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    page.get_by_role("button", name="Очистить всё", exact=True).click()
    dialog = page.get_by_role("alertdialog")
    expect(dialog.get_by_role("button", name="Отмена", exact=True)).to_be_focused()
    page.keyboard.press("Escape")
    expect(page.get_by_test_id("history-entry-1")).to_be_visible()
    assert not ui.calls("clear_history")
    page.get_by_role("button", name="Очистить всё", exact=True).click()
    dialog.get_by_role("button", name="Очистить", exact=True).click()
    expect(page.get_by_text("История пуста", exact=True)).to_be_visible()


def test_history_details_display_raw_text(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    card = page.get_by_test_id("history-entry-1")
    card.get_by_role("button", name="Подробнее", exact=True).click()
    card.get_by_role("button", name="Распознавание", exact=True).click()
    expect(card).to_contain_text("raw first speech")


def test_history_reprocess_preview_before_apply(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    card = page.get_by_test_id("history-entry-1")
    card.get_by_role("button", name="Обработать через LLM", exact=True).click()
    ui.queue(
        "preview_history_ai_processing",
        {
            "result": {
                "ok": True,
                "text": "Synthetic revised transcript",
                "provider": "openai",
                "model": "test-model",
                "profile_name": "Test",
                "elapsed_seconds": 0.1,
                "ai_json": '{"provider":"openai"}',
                "stats_json": '{"elapsed_seconds":0.1}',
            }
        },
    )
    card.get_by_role("button", name="Запустить", exact=True).click()
    expect(
        card.get_by_role("button", name="Заменить текст", exact=True)
    ).to_be_visible()
    [preview] = ui.calls("preview_history_ai_processing")
    assert preview["args"]["id"] == ENTRIES[0]["id"]
    assert not ui.calls("apply_history_ai_processing")
    updated = {**ENTRIES[0], "text": "Synthetic revised transcript"}
    ui.queue(
        "apply_history_ai_processing", {"result": {"updated": True, "entry": updated}}
    )
    card.get_by_role("button", name="Заменить текст", exact=True).click()
    expect(card).to_contain_text("Synthetic revised transcript")
    [call] = ui.calls("apply_history_ai_processing")
    assert call["args"] == {
        "id": ENTRIES[0]["id"],
        "text": updated["text"],
        "aiJson": '{"provider":"openai"}',
        "statsJson": '{"elapsed_seconds":0.1}',
    }
    expect(
        card.get_by_role("button", name="Заменить текст", exact=True)
    ).not_to_be_visible()


def test_bulk_delete_partial_failure_keeps_only_failed_rows(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    page.get_by_test_id("history-entry-1").get_by_role("checkbox").check()
    page.get_by_test_id("history-entry-2").get_by_role("checkbox").check()
    ui.queue("delete_history_entry", {"error": "Synthetic partial failure"})
    page.get_by_role("region", name="Действия с выбранными записями").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    page.get_by_role("alertdialog").get_by_role(
        "button", name="Удалить", exact=True
    ).click()
    expect(page.get_by_role("alert")).to_contain_text("Synthetic partial failure")
    expect(page.get_by_test_id("history-entry-1")).to_be_visible()
    expect(page.get_by_test_id("history-entry-2")).not_to_be_visible()
    assert [entry["id"] for entry in ui.state()["history"]] == [1]


def test_history_reprocess_failure_can_retry(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    card = page.get_by_test_id("history-entry-1")
    card.get_by_role("button", name="Обработать через LLM", exact=True).click()
    ui.queue("preview_history_ai_processing", {"error": "Synthetic preview timeout"})
    card.get_by_role("button", name="Запустить", exact=True).click()
    expect(card.get_by_role("alert")).to_contain_text("Synthetic preview timeout")
    expect(card.get_by_role("button", name="Запустить", exact=True)).to_be_enabled()
    expect(card).to_contain_text(ENTRIES[0]["text"])
    assert not ui.calls("apply_history_ai_processing")


# Playwright WebKit rejects WAV playback. The failed-load path runs on both engines.
@pytest.mark.ui_target(exclude_browser="webkit")
def test_history_plays_a_saved_recording(app, page):
    recorded = {**ENTRIES[0], "has_recording": True}
    ui = app(history=[recorded, ENTRIES[1]])
    ui.nav("history")
    expect(page.get_by_test_id("history-play-2")).to_have_count(0)
    play = page.get_by_test_id("history-play-1")
    play.click()
    slider = page.get_by_test_id("history-entry-1").get_by_role(
        "slider", name="Позиция воспроизведения"
    )
    expect(slider).to_be_visible()
    expect(page.get_by_test_id("history-entry-1")).to_contain_text("/ 0:02")
    assert ui.calls("history_recording") == [
        {"command": "history_recording", "args": {"id": 1}}
    ]
    expect(play).to_have_attribute("aria-pressed", "true")
    play.click()
    expect(play).to_have_attribute("aria-pressed", "false")


def test_history_reports_a_recording_that_cannot_be_read(app, page):
    ui = app(history=[{**ENTRIES[0], "has_recording": True}])
    ui.nav("history")
    ui.queue("history_recording", {"error": "read recording: not found"})
    page.get_by_test_id("history-play-1").click()
    expect(page.get_by_role("alert")).to_contain_text("read recording: not found")
    expect(page.get_by_role("slider", name="Позиция воспроизведения")).to_have_count(0)


def test_history_pages_by_fifty_and_search_returns_to_first_page(app, page):
    entries = [
        {
            "id": index,
            "timestamp": 1789200000 + index * 60,
            "text": f"Synthetic entry {index}",
            "length": 18,
        }
        for index in range(120, 0, -1)
    ]
    ui = app(history=entries)
    ui.nav("history")
    pager = page.get_by_role("navigation", name="Страницы истории")
    expect(page.get_by_test_id("history-entry-120")).to_be_visible()
    expect(page.get_by_test_id("history-entry-71")).to_be_visible()
    expect(page.get_by_test_id("history-entry-70")).to_have_count(0)
    expect(pager.get_by_role("button", name="Предыдущая страница")).to_be_disabled()

    pager.get_by_role("button", name="Страница 3", exact=True).click()
    expect(
        pager.get_by_role("button", name="Страница 3", exact=True)
    ).to_have_attribute("aria-current", "page")
    expect(page.get_by_test_id("history-entry-20")).to_be_visible()
    expect(page.get_by_test_id("history-entry-21")).to_have_count(0)
    expect(pager.get_by_role("button", name="Следующая страница")).to_be_disabled()

    page.get_by_role("searchbox", name="Поиск по истории").fill("entry 1")
    expect(page.get_by_test_id("history-entry-119")).to_be_visible()
    expect(page.get_by_test_id("history-entry-1")).to_be_visible()
    expect(pager).to_have_count(0)


def test_long_reprocess_diff_marks_only_edits_and_apply_keeps_entry_in_view(app, page):
    words = [f"слово{i}" for i in range(400)]
    long_text = " ".join(words)
    for index in (17, 233, 391):
        words[index] += ","
    revised = " ".join(words)
    entries = [
        {"id": 3, "timestamp": 1789200120, "text": long_text, "length": len(long_text)},
        # Enough entries below that the page stays long once the panel closes.
        *[
            {
                "id": 100 + index,
                "timestamp": 1789200000 - index * 60,
                "text": f"Synthetic older entry {index}",
                "length": 24,
            }
            for index in range(30)
        ],
    ]
    ui = app(history=entries)
    page.set_viewport_size({"width": 1100, "height": 700})
    ui.nav("history")
    card = page.get_by_test_id("history-entry-3")
    card.get_by_role("button", name="Обработать через LLM", exact=True).click()
    ui.queue(
        "preview_history_ai_processing",
        {
            "result": {
                "ok": True,
                "text": revised,
                "provider": "openai",
                "model": "test-model",
                "profile_name": "Test",
                "elapsed_seconds": 0.1,
                "ai_json": "{}",
                "stats_json": "{}",
            }
        },
    )
    card.get_by_role("button", name="Запустить", exact=True).click()
    apply = card.get_by_role("button", name="Заменить текст", exact=True)
    expect(apply).to_be_visible()
    marked = card.locator("span[style*='line-through'], span[style*='--ok']")
    assert marked.all_inner_texts() == [",", ",", ","]

    ui.queue(
        "apply_history_ai_processing",
        {"result": {"updated": True, "entry": {**entries[0], "text": revised}}},
    )
    apply.scroll_into_view_if_needed()
    apply.click()
    expect(apply).not_to_be_visible()
    expect(card).to_be_in_viewport()


def test_open_history_entry_shows_what_a_late_answer_changed(app, page):
    late_entry = {
        "id": 5,
        "timestamp": 1789200120,
        "text": "Привет, как дела?",
        "formatted_text": "привет как дела",
        "raw_text": "привет как дела",
        "length": 17,
        "ai_processing": {
            "attempted": True,
            "used": True,
            "late": True,
            "enabled": True,
            "provider": "openai",
            "model": "synthetic-model",
        },
    }
    ui = app(history=[*ENTRIES, late_entry])
    ui.nav("settings")
    ui.emit("open-history-entry", 5)
    card = page.get_by_test_id("history-entry-5")
    llm_stage = card.get_by_role("button", name="LLM", exact=True)
    expect(llm_stage).to_have_attribute("aria-pressed", "true")
    expect(card).to_contain_text("Привет, как дела?")
    expect(
        card.get_by_label("LLM: обработано позже · openai / synthetic-model")
    ).to_be_attached()
    # The request is spent: coming back to the page does not reopen the details.
    card.get_by_role("button", name="Скрыть детали", exact=True).click()
    ui.nav("settings")
    ui.nav("history")
    expect(llm_stage).to_have_count(0)


def test_history_names_a_meaning_change_fallback(app, page):
    entry = {
        "id": 6,
        "timestamp": 1789200180,
        "text": "I'd prefer to never merge this",
        "formatted_text": "I'd prefer to never merge this",
        "raw_text": "I'd prefer to never merge this",
        "length": 30,
        "ai_processing": {
            "attempted": True,
            "used": False,
            "fallback": True,
            "enabled": True,
            "provider": "openai",
            "model": "synthetic-model",
            "error_type": "altered_response",
            "skipped_reason": "model_dropped_negation",
        },
    }
    app(history=[entry]).nav("history")
    card = page.get_by_test_id("history-entry-6")
    expect(
        card.get_by_label("LLM: модель убрала отрицание · openai / synthetic-model")
    ).to_be_attached()


def test_history_names_a_partly_tidied_long_text(app, page):
    entry = {
        "id": 7,
        "timestamp": 1789200240,
        "text": "Длинный текст.",
        "formatted_text": "длинный текст",
        "raw_text": "длинный текст",
        "length": 14,
        "ai_processing": {
            "attempted": True,
            "used": True,
            "enabled": True,
            "provider": "openai",
            "model": "synthetic-model",
            "parts": {"total": 6, "used": 5},
        },
    }
    app(history=[entry]).nav("history")
    card = page.get_by_test_id("history-entry-7")
    expect(
        card.get_by_label("LLM: частично · 5 из 6 частей · openai / synthetic-model")
    ).to_be_attached()


TURNED_DOWN = {
    "id": 8,
    "timestamp": 1789200300,
    "text": "посмотри pdf файлы а не сами PD файлы",
    "formatted_text": "посмотри pdf файлы а не сами PD файлы",
    "raw_text": "посмотри pdf файлы а не сами PD файлы",
    "length": 37,
    "ai_processing": {
        "attempted": True,
        "used": False,
        "fallback": True,
        "enabled": True,
        "provider": "openai",
        "model": "synthetic-model",
        "error_type": "altered_response",
        "skipped_reason": "model_changed_terms",
        "rejected_text": "Посмотри PDF-файлы, а не сами PDF-файлы.",
        "rejected_reason": "model_changed_terms",
    },
}


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_history_llm_stage_shows_and_copies_rejected_answer(
    app, page, locale, theme, output_path
):
    entries = {}
    for entry_id, result in enumerate(["rejected", "partial", "legacy"], start=8):
        ai = {**TURNED_DOWN["ai_processing"]}
        # Distinct text catches a copy from another row or a stale clipboard.
        ai["rejected_text"] += f" ({result})"
        entry = {**TURNED_DOWN, "id": entry_id, "ai_processing": ai}
        if result == "partial":
            ai.update(
                used=True,
                fallback=False,
                skipped_reason="",
                parts={"total": 2, "used": 1},
            )
        elif result == "legacy":
            entry.pop("raw_text")
            entry.pop("formatted_text")
        entries[result] = entry

    ui = app(
        history=list(entries.values()), config={"ui_language": locale, "theme": theme}
    )
    ui.nav("history")
    page.evaluate("""() => {
      window.copiedStages = [];
      Object.defineProperty(navigator, 'clipboard', { configurable: true, value: {
        writeText: async text => { window.copiedStages.push(text); },
      }});
    }""")
    with variants(output_path) as check:
        for result, entry in entries.items():
            with check(result):
                page.evaluate("window.copiedStages = []")
                card = page.get_by_test_id(f"history-entry-{entry['id']}")
                copy_llm_stage(
                    page, card, locale, Path(output_path) / f"{result}-llm-stage.png"
                )
                page.wait_for_function("window.copiedStages.length > 0")
                assert page.evaluate("window.copiedStages") == [
                    entry["ai_processing"]["rejected_text"]
                ]
                assert not ui.calls("apply_history_ai_processing")
        assert {row["id"]: row["text"] for row in ui.state()["history"]} == {
            entry["id"]: entry["text"] for entry in entries.values()
        }


def copy_llm_stage(page, card, locale, screenshot):
    card.get_by_role(
        "button", name="Подробнее" if locale == "ru" else "Details", exact=True
    ).click()
    llm = card.get_by_role("button", name="LLM", exact=True)
    llm.focus()
    page.keyboard.press("Enter")
    expect(llm).to_have_attribute("aria-pressed", "true")
    expect(card.get_by_role("note")).to_have_text(
        "Вариант LLM не применён: модель изменила названия."
        if locale == "ru"
        else "The LLM variant was not applied: model changed names."
    )
    expect(
        card.get_by_role("note").locator("..").get_by_text("Посмотри", exact=False)
    ).to_be_visible()
    copy = card.get_by_role(
        "button",
        name="Копировать текст этапа" if locale == "ru" else "Copy stage text",
        exact=True,
    )
    copy.focus()
    expect(copy).to_be_focused()
    card.screenshot(path=str(screenshot))
    page.keyboard.press("Enter")


def test_history_offers_an_answer_a_check_turned_down(app, page):
    ui = app(history=[TURNED_DOWN])
    ui.nav("history")
    card = page.get_by_test_id("history-entry-8")
    toggle = card.get_by_role("button", name="Вариант LLM", exact=True)
    expect(toggle).to_have_attribute("aria-expanded", "false")
    expect(
        card.get_by_role("button", name="Заменить текст", exact=True)
    ).not_to_be_visible()
    toggle.click()
    expect(card).to_contain_text("Проверка отклонила ответ: модель изменила названия.")
    expect(card).to_contain_text("Diff: сейчас → вариант LLM")
    variant = TURNED_DOWN["ai_processing"]["rejected_text"]
    accepted = {
        **TURNED_DOWN,
        "text": variant,
        "ai_processing": {
            **TURNED_DOWN["ai_processing"],
            "used": True,
            "fallback": False,
            "skipped_reason": "",
            "accepted_reason": "model_changed_terms",
            "rejected_text": None,
        },
    }
    ui.queue(
        "apply_history_ai_processing", {"result": {"updated": True, "entry": accepted}}
    )
    card.get_by_role("button", name="Заменить текст", exact=True).click()
    expect(card).to_contain_text(variant)
    expect(
        card.get_by_label("LLM: вариант принят вручную · openai / synthetic-model")
    ).to_be_attached()
    expect(
        card.get_by_role("button", name="Вариант LLM", exact=True)
    ).not_to_be_visible()
    [call] = ui.calls("apply_history_ai_processing")
    assert call["args"]["id"] == TURNED_DOWN["id"]
    assert call["args"]["text"] == variant
    # The row's own status goes back, so Rust can recognise the answer.
    assert '"rejected_text"' in call["args"]["aiJson"]


def test_history_reprocess_offers_a_turned_down_answer(app, page):
    ui = app(history=ENTRIES)
    ui.nav("history")
    card = page.get_by_test_id("history-entry-1")
    card.get_by_role("button", name="Обработать через LLM", exact=True).click()
    ui.queue(
        "preview_history_ai_processing",
        {
            "result": {
                "ok": False,
                "text": ENTRIES[0]["text"],
                "reason": "model_dropped_negation",
                "rejected_text": "Synthetic turned-down answer",
                "provider": "openai",
                "model": "test-model",
                "profile_name": "Test",
                "elapsed_seconds": 0.1,
                "ai_json": '{"rejected_text":"Synthetic turned-down answer"}',
                "stats_json": "{}",
            }
        },
    )
    card.get_by_role("button", name="Запустить", exact=True).click()
    expect(card).to_contain_text("Проверка отклонила ответ: модель убрала отрицание.")
    updated = {**ENTRIES[0], "text": "Synthetic turned-down answer"}
    ui.queue(
        "apply_history_ai_processing", {"result": {"updated": True, "entry": updated}}
    )
    card.get_by_role("button", name="Заменить текст", exact=True).click()
    expect(card).to_contain_text("Synthetic turned-down answer")
    [call] = ui.calls("apply_history_ai_processing")
    assert call["args"]["id"] == ENTRIES[0]["id"]
    assert call["args"]["text"] == "Synthetic turned-down answer"


def test_history_names_the_part_a_check_turned_down(app, page):
    entry = {
        "id": 9,
        "timestamp": 1789200360,
        "text": "Первая часть. Вторая часть.",
        "formatted_text": "первая часть вторая часть",
        "raw_text": "первая часть вторая часть",
        "length": 27,
        "ai_processing": {
            "attempted": True,
            "used": True,
            "enabled": True,
            "provider": "openai",
            "model": "synthetic-model",
            "skipped_reason": "",
            "parts": {"total": 2, "used": 1},
            "rejected_text": "Первая часть. Первая часть. Вторая часть.",
            "rejected_reason": "model_repeated_context",
        },
    }
    app(history=[entry]).nav("history")
    card = page.get_by_test_id("history-entry-9")
    card.get_by_role("button", name="Вариант LLM", exact=True).click()
    expect(card).to_contain_text(
        "Проверка отклонила часть ответа: модель повторила контекст."
    )
