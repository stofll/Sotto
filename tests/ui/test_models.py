from pathlib import Path

import pytest
from playwright.sync_api import expect
from readme_models import assessments, catalog
from variants import variants


def dismiss_open_overlay(page):
    for role in ("dialog", "menu"):
        locator = page.get_by_role(role)
        if locator.count() and locator.first.is_visible():
            page.keyboard.press("Escape")


@pytest.mark.parametrize("theme", ["light", "dark"])
def test_tinyasr_pack_picker(app, page, theme, output_path):
    page.set_viewport_size({"width": 1000, "height": 710})
    models, revisions = catalog(("tinyasr-fr-de",))
    ui = app(
        config={"ui_language": "ru", "language": "ru", "theme": theme},
        models=models,
        assessments=assessments(models, revisions),
    )
    ui.nav("models")
    search = page.get_by_role("searchbox", name="Поиск по названию")
    search.fill("tinyasr")
    card = page.get_by_test_id("tinyasr-packs")
    expect(page.locator(".model-card2")).to_have_count(1)
    picker = card.get_by_role("button", name="Языковой пакет")
    expect(picker).to_contain_text("Русский")
    expect(card.get_by_role("button", name="Скачать")).to_be_visible()
    path = Path(output_path)
    path.mkdir(parents=True, exist_ok=True)
    page.screenshot(path=path / "closed.png", animations="disabled")
    picker.click()
    menu = page.get_by_role("listbox")
    expect(menu.get_by_role("option")).to_have_count(38)
    field = menu.get_by_role("searchbox")
    expect(field).to_be_focused()
    page.screenshot(path=path / "open.png", animations="disabled")
    field.fill("немец")
    expect(menu.get_by_role("option")).to_have_count(1)
    field.press("Enter")
    expect(picker).to_contain_text("Немецкий")
    expect(picker).to_be_focused()
    assert not ui.calls("set_model") and not ui.calls("download_model")
    card.get_by_role("button", name="Выбрать").click()
    page.get_by_role("dialog").get_by_role("button", name="Выбрать").click()
    ui.saved("model", "tinyasr-fr-de")
    assert ui.state()["config"]["language"] == "auto"
    search.fill("tinyasr-en-ru-uk")
    expect(picker).to_contain_text("Русский")
    search.fill("tinyasr")
    page.get_by_role("checkbox", name="Только скачанные").check()
    expect(picker).to_contain_text("Немецкий")
    card.get_by_role("button", name="Действия с моделью").click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("dialog").get_by_role("button", name="Удалить", exact=True).click()
    expect(card).not_to_be_visible()
    assert ui.calls("delete_model")[-1]["args"]["model"] == "tinyasr-fr-de"


@pytest.mark.parametrize("theme", ["light", "dark"])
def test_tinyasr_loaded_pack_layout(app, page, theme, output_path):
    page.set_viewport_size({"width": 1000, "height": 710})
    active = "tinyasr-en-ru-uk"
    models, revisions = catalog((active,))
    for model in models:
        model["loaded"] = model["selected"] = model["id"] == active
    ui = app(
        config={
            "ui_language": "ru",
            "model": active,
            "language": "auto",
            "theme": theme,
        },
        models=models,
        assessments=assessments(models, revisions),
    )
    ui.nav("models")
    page.get_by_role("searchbox", name="Поиск по названию").fill("tinyasr")
    card = page.get_by_test_id("tinyasr-packs")
    picker = card.get_by_role("button", name="Языковой пакет")
    status = card.get_by_text("В памяти", exact=True)
    expect(status).to_be_visible()
    expect(card.get_by_text("Потоковая", exact=True)).to_be_visible()
    card_width = card.bounding_box()["width"]
    assert card_width <= 700
    picker.click()
    menu = page.get_by_role("listbox")
    expect(menu.get_by_role("searchbox")).to_be_focused()
    assert picker.bounding_box()["width"] == pytest.approx(
        menu.bounding_box()["width"], abs=1
    )
    assert status.evaluate(
        "el => el.offsetHeight <= Math.ceil(parseFloat(getComputedStyle(el).lineHeight))"
    )
    page.screenshot(path=Path(output_path) / "loaded.png", animations="disabled")
    menu.get_by_role("option", name="Болгарский").click()
    expect(picker).to_contain_text("Македонский")
    assert card.bounding_box()["width"] == card_width
    label = picker.locator(".custom-select__label")
    assert label.evaluate(
        "el => el.scrollHeight <= el.clientHeight && el.scrollWidth <= el.clientWidth"
    )


def test_tinyasr_search_prioritizes_codes_and_ignores_download_metadata(app, page):
    models, _ = catalog(("tinyasr-en-ru-uk", "tinyasr-be"))
    ui = app(config={"ui_language": "en"}, models=models)
    ui.nav("models")
    card = page.get_by_test_id("tinyasr-packs")
    picker = card.get_by_role("button", name="Language pack")
    picker.click()
    menu = page.get_by_role("listbox")
    field = menu.get_by_role("searchbox")
    for query in ("Downloaded", "MB"):
        field.fill(query)
        expect(menu.get_by_role("option")).to_have_count(0)
    field.fill("el")
    expect(menu.get_by_role("option").first).to_contain_text("Greek")
    field.fill("DE")
    expect(menu.get_by_role("option").first).to_contain_text("German")
    field.press("Enter")
    expect(picker).to_contain_text("German")
    picker.click()
    field.fill("Levantine")
    expect(menu.get_by_role("option")).to_contain_text("Arabic")


def test_tinyasr_disk_warning_waits_for_download_and_supports_keyboard(app, page):
    models, revisions = catalog()
    ui = app(config={"language": "ru", "ui_language": "ru"}, models=models)
    ui.nav("models")
    card = page.get_by_test_id("tinyasr-packs")
    download = card.get_by_role("button", name="Скачать")
    ui.queue("download_model", {"hold": True})
    download.click()
    rows = assessments(models, revisions)
    for row in rows:
        row["download"] = {
            "required_bytes": 1024**3,
            "available_bytes": 0,
            "insufficient": True,
        }
    ui.queue("model_assessments", {"result": rows})
    page.evaluate("() => window.dispatchEvent(new Event('focus'))")
    expect(
        page.get_by_test_id("model-base").get_by_text("Не хватает места")
    ).to_be_visible()
    expect(download).to_be_disabled()
    ui.settle("download_model", result=None)
    warning = card.get_by_role("button", name="Не хватает места")
    expect(warning).to_be_visible()
    card.get_by_role("button", name="Языковой пакет").press("Tab")
    expect(warning).to_be_focused()
    expect(page.get_by_role("tooltip")).to_contain_text("свободно 0 ГБ")


def test_tinyasr_download_activates_only_the_chosen_pack(app, page):
    models, _ = catalog()
    ui = app(config={"language": "ru", "ui_language": "ru"}, models=models)
    ui.nav("models")
    card = page.get_by_test_id("tinyasr-packs")
    card.get_by_role("button", name="Языковой пакет").click()
    field = page.get_by_role("listbox").get_by_role("searchbox")
    field.fill("испанский")
    field.press("Enter")
    expect(card).to_contain_text("Испанский")
    ui.queue("download_model", {"hold": True})
    card.get_by_role("button", name="Скачать").click()
    expect(page.get_by_role("button", name="Отменить скачивание")).to_be_visible()
    pack_id = "tinyasr-en-es-it-pt"
    assert [call["args"]["model"] for call in ui.calls("download_model")] == [pack_id]
    installed, _ = catalog((pack_id,))
    ui.queue("list_models", {"result": installed}, {"result": installed})
    ui.settle("download_model", result={"downloaded": True})
    ui.saved("model", pack_id)
    expect(card).to_contain_text("Выбран")
    assert ui.state()["config"]["language"] == "auto"


@pytest.mark.parametrize("locale", ["ru", "en"])
def test_expanded_catalog_selection_preserves_russian_and_keyboard_access(
    app, page, locale, output_path
):
    models, _ = catalog()
    for model in models:
        model["downloaded"] = True
        model["selected"] = model["id"] == "gigaam-v3"
    ui = app(
        config={"ui_language": locale, "model": "gigaam-v3", "language": "ru"},
        models=models,
    )
    ui.nav("models")

    def select(model_id):
        before = len(ui.calls("set_model"))
        card = page.get_by_test_id(f"model-{model_id}")
        card.focus()
        expect(card).to_be_focused()
        card.press("Enter")
        page.get_by_role("dialog").get_by_role(
            "button", name="Выбрать" if locale == "ru" else "Use", exact=True
        ).click()
        ui.saved("model", model_id)
        assert [call["args"]["model"] for call in ui.calls("set_model")[before:]] == [
            model_id
        ]
        expect(card).to_have_attribute("aria-pressed", "true")
        assert ui.state()["config"]["language"] == "ru"

    with variants(output_path) as check:
        for model_id in [
            "parakeet-ultra",
            "gigaam-multilingual",
            "gigaam-multilingual-large",
            "gigaam-multilingual-v2",
            "qwen3-asr-0.6b",
        ]:
            with check(model_id):
                try:
                    select(model_id)
                    # Restore the original selection through the same keyboard flow.
                    select("gigaam-v3")
                finally:
                    dismiss_open_overlay(page)


def test_unknown_speed_uses_hatching(app, page):
    ui = app()
    ui.nav("models")
    card = page.get_by_test_id("model-tiny")
    expect(card.get_by_role("img", name="Скорость: Нет замера")).to_be_visible()
    expect(card.locator(".model-meter__unknown")).to_have_count(1)


def test_search_and_reset(app, page):
    ui = app()
    ui.nav("models")
    search = page.get_by_role("searchbox", name="Поиск по названию")
    search.fill("GigaAM")
    expect(page.get_by_test_id("model-gigaam")).to_be_visible()
    expect(page.get_by_test_id("model-tiny")).not_to_be_visible()
    search.fill("missing synthetic model")
    expect(page.get_by_test_id("model-gigaam")).not_to_be_visible()
    search.fill("")
    expect(page.get_by_test_id("model-tiny")).to_be_visible()


def test_select_installed_model_with_keyboard(app, page):
    ui = app()
    ui.nav("models")
    model = page.get_by_test_id("model-gigaam")
    model.focus()
    model.press("Enter")
    page.get_by_role("dialog").get_by_role("button", name="Выбрать", exact=True).click()
    ui.saved("model", "gigaam")
    [selection] = ui.calls("set_model")
    assert selection["args"] == {"model": "gigaam"}
    expect(model).to_have_attribute("aria-pressed", "true")
    page.reload()
    ui.nav("models")
    expect(page.get_by_test_id("model-gigaam")).to_have_attribute(
        "aria-pressed", "true"
    )


def test_download_confirmation_can_cancel(app, page):
    ui = app()
    ui.nav("models")
    page.get_by_test_id("model-base").click()
    dialog = page.get_by_role("dialog", name="Скачать модель?")
    expect(dialog).to_contain_text("Whisper Base")
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert not ui.calls("download_model")


def test_delete_model_updates_catalog(app, page):
    ui = app()
    ui.nav("models")
    card = page.get_by_test_id("model-gigaam")
    card.get_by_role("button", name="Действия с моделью").click()
    page.get_by_role("menuitem", name="Удалить", exact=True).click()
    page.get_by_role("dialog").get_by_role("button", name="Удалить", exact=True).click()
    page.wait_for_function(
        "window.__sottoTest.state.models.find(m=>m.id==='gigaam').downloaded === false"
    )
    card.click()
    expect(page.get_by_role("dialog", name="Скачать модель?")).to_be_visible()


CACHE_BYTES = {
    "gigaam-multilingual-v2": 787823851,
    "nemotron-streaming": 657601403,
    "zipformer-ru": 70876638,
    "zipformer-ru-streaming": 26214060,
    "parakeet-ultra": 612266760,
    "parakeet-streaming-en": 654046391,
    "qwen3-asr-0.6b": 755914231,
}


@pytest.mark.parametrize("theme", ["light", "dark"])
@pytest.mark.parametrize("locale", ["ru", "en"])
def test_load_cache_is_opt_in_and_independent_of_model_selection(
    app, page, theme, locale, output_path
):
    models, _ = catalog()
    by_id = {model["id"]: model for model in models}
    for model_id, size in CACHE_BYTES.items():
        by_id[model_id].update(
            downloaded=True,
            load_cache={"state": "absent", "bytes": size, "insufficient": False},
        )
    ui = app(config={"theme": theme, "ui_language": locale}, models=models)
    ui.nav("models")
    selected = ui.state()["config"]["model"]
    assert not cache_actions(ui)
    with variants(output_path) as check:
        for model_id, cache_bytes in CACHE_BYTES.items():
            with check(model_id):
                try:
                    before = cache_actions(ui)
                    check_cache_cycle(ui, page, locale, model_id, cache_bytes, before)
                    assert cache_actions(ui) == before + [
                        (model_id, "prepare"),
                        (model_id, "remove"),
                    ]
                    assert ui.state()["config"]["model"] == selected
                finally:
                    dismiss_open_overlay(page)
        assert not ui.calls("delete_model")
        assert not ui.calls("set_model")


def cache_actions(ui):
    return [
        (call["args"]["model"], call["args"]["action"])
        for call in ui.calls("model_cache_action")
    ]


def check_cache_cycle(ui, page, locale, model_id, cache_bytes, expected):
    card = page.get_by_test_id(f"model-{model_id}")
    menu = card.locator(".model-card2__more")
    create = "Подготовить кэш" if locale == "ru" else "Prepare cache"
    remove = "Удалить кэш" if locale == "ru" else "Remove cache"
    menu.press("Enter")
    item = page.get_by_role("menuitem", name=create)
    expect(item).to_be_visible(timeout=2500)
    item.press("Enter")
    dialog = page.get_by_role("dialog")
    size = f"{cache_bytes / 2**20:.1f}"
    expect(dialog).to_contain_text(size.replace(".", ",") if locale == "ru" else size)
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert cache_actions(ui) == expected
    menu.click()
    item.click()
    dialog.get_by_role("button", name=create).click()
    expect(card).to_contain_text("Кэш" if locale == "ru" else "Cached")
    menu.click()
    page.get_by_role("menuitem", name=remove).click()
    dialog.get_by_role("button", name=remove).click()
    expect(card).not_to_contain_text("Кэш" if locale == "ru" else "Cached")
    menu.click()
    expect(item).to_be_visible()
    page.keyboard.press("Escape")
    expect(item).not_to_be_visible()


def test_cache_insufficient_space_and_unsupported_model(app, page):
    models, _ = catalog()
    for model in models:
        model["downloaded"] = True
        if model["id"] == "parakeet-ultra":
            model["load_cache"] = {
                "state": "absent",
                "bytes": 612266760,
                "insufficient": True,
            }
    ui = app(models=models)
    ui.nav("models")
    page.get_by_test_id("model-tiny").locator(".model-card2__more").click()
    expect(page.get_by_role("menuitem", name="Подготовить кэш")).to_have_count(0)
    page.keyboard.press("Escape")
    page.get_by_test_id("model-parakeet-ultra").locator(".model-card2__more").click()
    page.get_by_role("menuitem", name="Подготовить кэш").click()
    dialog = page.get_by_role("dialog")
    expect(dialog.get_by_role("alert")).to_have_text("Не хватает места")
    expect(dialog.get_by_role("button", name="Подготовить кэш")).to_be_disabled()
    assert not ui.calls("model_cache_action")


def cache_preparation_page(app, page):
    models, _ = catalog()
    model = next(m for m in models if m["id"] == "parakeet-ultra")
    model.update(
        downloaded=True,
        load_cache={"state": "absent", "bytes": 612266760, "insufficient": False},
    )
    ui = app(models=models)
    ui.nav("models")
    card = page.get_by_test_id("model-parakeet-ultra")
    menu = card.locator(".model-card2__more")

    def open_confirmation():
        menu.click()
        page.get_by_role("menuitem", name="Подготовить кэш").click()
        return page.get_by_role("dialog").get_by_role("button", name="Подготовить кэш")

    return ui, card, open_confirmation


def test_automatic_cache_refreshes_without_changing_selection(app, page):
    ui, card, _ = cache_preparation_page(app, page)
    models = ui.state()["models"]
    model = next(m for m in models if m["id"] == "parakeet-ultra")
    ui.emit("model-cache-preparing", {"model": model["id"], "preparation_id": 41})
    expect(card).to_contain_text("Подготовка…")
    model["load_cache"].update(state="ready", bytes=903428)
    ui.queue("list_models", {"result": models})
    ui.emit("model-cache-finished", model["id"])
    expect(card).to_contain_text("Кэш")
    assert not cache_actions(ui)
    assert not ui.calls("set_model")


def test_busy_cache_request_preserves_the_active_export_if_refresh_fails(app, page):
    ui, card, open_confirmation = cache_preparation_page(app, page)
    ui.queue("model_cache_action", {"hold": True}, {"error": "CACHE_BUSY"})
    open_confirmation().click()
    page.wait_for_function("window.__sottoTest.pending('model_cache_action')")
    stale = open_confirmation()
    ui.emit("model-cache-preparing", {"model": "parakeet-ultra", "preparation_id": 41})
    expect(card).to_contain_text("Подготовка…")
    ui.queue("list_models", {"error": "Synthetic refresh failure"})
    stale.click()
    expect(page.get_by_text("Synthetic refresh failure", exact=False)).to_be_visible()
    card.locator(".model-card2__more").click()
    page.get_by_role("menuitem", name="Отменить подготовку").click()
    assert ui.calls("model_cache_action")[-1]["args"]["preparationId"] == 41
    ui.settle("model_cache_action", error="CACHE_CANCELLED")
    expect(card).not_to_contain_text("Подготовка…")


def test_cache_error_cancel_and_retry(app, page):
    ui, card, open_confirmation = cache_preparation_page(app, page)
    models = ui.state()["models"]
    model = next(m for m in models if m["id"] == "parakeet-ultra")
    ui.queue("model_cache_action", {"error": "CACHE_EXPORT"}, {"hold": True})
    open_confirmation().click()
    expect(page.get_by_role("alert")).to_contain_text("Не удалось подготовить кэш")
    ui.queue("list_models", {"hold": True})
    ui.emit("model-ready")
    page.wait_for_function("window.__sottoTest.pending('list_models')")
    open_confirmation().click()
    # The IPC request is still queued. Cancellation becomes available only
    # after the native side reserves this model.
    assert len(ui.calls("model_cache_action")) == 2
    expect(card).not_to_contain_text("Подготовка…")
    ui.emit("model-cache-preparing", {"model": model["id"], "preparation_id": 41})
    expect(card).to_contain_text("Подготовка…")
    ui.settle("list_models", result=models)
    card.locator(".model-card2__more").click()
    expect(page.get_by_role("menuitem", name="Удалить", exact=True)).to_be_disabled()
    page.get_by_role("menuitem", name="Отменить подготовку").click()
    assert ui.calls("model_cache_action")[-1]["args"]["preparationId"] == 41
    ui.queue("list_models", {"hold": True})
    ui.emit("model-ready")
    page.wait_for_function("window.__sottoTest.pending('list_models')")
    ui.settle("model_cache_action", error="CACHE_CANCELLED")
    expect(card).not_to_contain_text("Подготовка…")
    # A reply taken during export must not revive the finished operation.
    model["load_cache"].update(state="preparing", preparation_id=41)
    ui.settle("list_models", result=models)
    open_confirmation().click()
    expect(card).to_contain_text("Кэш")
    assert [call["args"]["action"] for call in ui.calls("model_cache_action")] == [
        "prepare",
        "prepare",
        "cancel",
        "prepare",
    ]


def test_no_model_banner_navigates_to_catalog(app, page):
    app(
        models=[
            {
                "id": "tiny",
                "label": "Whisper Tiny",
                "size": "75 MB",
                "ram": "400 MB",
                "downloaded": False,
                "selected": True,
            }
        ],
        runtime={"model_loaded": False, "loaded_model": None},
    )
    expect(
        page.get_by_text("Модель распознавания не скачана.", exact=True)
    ).to_be_visible()
    page.get_by_role("button", name="Скачать модель", exact=True).click()
    expect(page.get_by_test_id("page-models")).to_be_visible()


def test_model_selection_failure_preserves_previous(app, page):
    ui = app()
    ui.nav("models")
    ui.queue("set_model", {"error": "Synthetic model load failure"})
    page.get_by_test_id("model-gigaam").click()
    page.get_by_role("dialog").get_by_role("button", name="Выбрать", exact=True).click()
    expect(page.get_by_role("alert")).to_contain_text("Synthetic model load failure")
    [selection] = ui.calls("set_model")
    assert selection["args"]["model"] == "gigaam"
    expect(page.get_by_test_id("model-tiny")).to_have_attribute("aria-pressed", "true")
    assert ui.state()["config"]["model"] == "tiny"


def test_download_progress_cancel_and_retry(app, page):
    ui = app()
    ui.nav("models")
    ui.queue("download_model", {"hold": True})
    ui.queue("cancel_model_download", {"result": None})
    page.get_by_test_id("model-base").click()
    page.get_by_role("dialog").get_by_role(
        "button", name="Скачать", exact=False
    ).click()
    expect(
        page.get_by_role("button", name="Отменить скачивание", exact=True)
    ).to_be_visible()
    ui.emit(
        "model-download-progress",
        {"model": "base", "percent": 50, "downloaded": 50, "total": 100},
    )
    expect(page.get_by_role("progressbar")).to_have_attribute("aria-valuenow", "50")
    page.get_by_role("button", name="Отменить скачивание", exact=True).click()
    ui.settle("download_model", result=None)
    expect(page.get_by_text("Загрузка отменена", exact=True)).to_be_visible()
    ui.queue("download_model", {"error": "Synthetic network failure"})
    page.get_by_test_id("model-base").click()
    page.get_by_role("dialog").get_by_role(
        "button", name="Скачать", exact=False
    ).click()
    expect(page.get_by_role("alert")).to_contain_text("Synthetic network failure")


def test_download_success_selects_model(app, page):
    ui = app()
    ui.nav("models")
    ui.queue("download_model", {"hold": True})
    page.get_by_test_id("model-base").click()
    page.get_by_role("dialog").get_by_role(
        "button", name="Скачать", exact=False
    ).click()
    # Model availability is a backend output; the test supplies the completed catalog.
    next_models = ui.state()["models"]
    next_models[1]["downloaded"] = True
    ui.queue("list_models", {"result": next_models}, {"result": next_models})
    ui.settle("download_model", result={"downloaded": True})
    expect(page.get_by_role("status")).to_contain_text("Модель скачана и активна")
    ui.saved("model", "base")


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_compact_speed_reads_without_a_detail_panel(
    app, page, locale, theme, output_path
):
    ui = app(
        config={"ui_language": locale, "theme": theme},
        assessments=[
            {
                "id": "tiny",
                "compute": "cpu",
                "speed": {"score": 0.9, "source": "reference"},
                "memory": {
                    "score": 0.7,
                    "status": "enough",
                    "required_bytes": 2 * 1024**3,
                    "available_bytes": 8 * 1024**3,
                },
            }
        ],
    )
    ui.nav("models")
    card = page.get_by_test_id("model-tiny")
    speed_name = "Скорость" if locale == "ru" else "Speed"
    speed = card.get_by_role("img", name=speed_name + ":")
    expect(speed.locator("svg")).to_have_count(0)
    expect(speed.locator(".model-meter__fill")).to_have_css("width", "48px")
    speed.hover()
    tooltip = page.get_by_role("tooltip")
    expect(tooltip).to_contain_text(
        "Высокая относительная" if locale == "ru" else "High relative"
    )
    # The number is a comparative benchmark, and the card says so rather than
    # naming the machine it came from.
    expect(tooltip).to_contain_text(
        "может отличаться" if locale == "ru" else "may differ"
    )
    speed.focus()
    expect(tooltip).to_be_visible()
    speed.press("Escape")
    expect(tooltip).not_to_be_visible()
    speed.click()
    speed.press("Enter")
    expect(page.get_by_role("region", name=speed_name, exact=True)).to_have_count(0)
    expect(page.get_by_role("dialog")).to_have_count(0)
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "models.png"), animations="disabled")


@pytest.mark.parametrize("available", [None, 0, 2 * 1024**3])
def test_disk_capacity_controls_download_without_blocking_unknown(app, page, available):
    ui = app(
        assessments=[
            {
                "id": "base",
                "compute": "cpu",
                "speed": {"score": None, "source": "unknown"},
                "memory": {
                    "status": "unknown",
                    "required_bytes": None,
                    "available_bytes": None,
                },
                "download": {
                    "required_bytes": 1024**3,
                    "available_bytes": available,
                    "insufficient": available == 0,
                },
            }
        ]
    )
    ui.nav("models")
    card = page.get_by_test_id("model-base")
    if available == 0:
        warning = card.get_by_role("button", name="Не хватает места")
        expect(warning).to_be_visible()
        expect(card.get_by_role("button", name="Скачать модель")).to_have_count(0)
        warning.focus()
        expect(page.get_by_role("tooltip")).to_contain_text("свободно 0 ГБ")
        card.click()
        expect(page.get_by_role("dialog")).to_have_count(0)
        assert not ui.calls("download_model")
    else:
        expect(card.get_by_role("button", name="Скачать модель")).to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_disk_warning_recovers_on_focus_and_spares_installed_models(
    app, page, locale, theme, output_path
):
    rows = [
        {
            "id": model,
            "compute": "cpu",
            "speed": {"score": None, "source": "unknown"},
            "memory": {
                "status": "unknown",
                "required_bytes": None,
                "available_bytes": None,
            },
            "download": {
                "required_bytes": 1024**3,
                "available_bytes": 0,
                "insufficient": True,
            },
        }
        for model in ["tiny", "base"]
    ]
    ui = app(config={"ui_language": locale, "theme": theme}, assessments=rows)
    ui.nav("models")
    card = page.get_by_test_id("model-base")
    warning_name = "Не хватает места" if locale == "ru" else "Not enough space"
    download_name = "Скачать модель" if locale == "ru" else "Download model"
    expect(
        page.get_by_test_id("model-tiny").get_by_role("button", name=warning_name)
    ).to_have_count(0)
    warning = card.get_by_role("button", name=warning_name)
    expect(warning).to_be_visible()
    warning.focus()
    expect(page.get_by_role("tooltip")).to_be_visible()
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "disk.png"), animations="disabled")
    for row in rows:
        row["download"]["available_bytes"] = 2 * 1024**3
        row["download"]["insufficient"] = False
    ui.queue("model_assessments", {"result": rows})
    page.evaluate("() => window.dispatchEvent(new Event('focus'))")
    expect(card.get_by_role("button", name=download_name)).to_be_visible()
    expect(card.get_by_role("button", name=warning_name)).to_have_count(0)
