import re
import time
from pathlib import Path

import pytest
from playwright.sync_api import expect

RECIPE = {"shell": "pill", "slots": {"center": "level"}, "draw": {"level": "wave"}}


def wait_until_still(locator, quiet_ms=200, timeout_ms=7000):
    """Wait until a box stops moving, covering size transitions and entrance motion."""
    deadline = time.monotonic() + timeout_ms / 1000
    box, since = locator.bounding_box(), time.monotonic()
    while time.monotonic() - since < quiet_ms / 1000:
        assert time.monotonic() < deadline, f"{locator} kept moving: {box}"
        locator.page.wait_for_timeout(20)
        current = locator.bounding_box()
        if current != box:
            box, since = current, time.monotonic()
    return box


def open_editor(page):
    page.get_by_test_id("overlay-disclosure").locator("summary").click()
    page.get_by_role("button", name="Открыть конструктор", exact=True).click()
    return page.get_by_test_id("overlay-editor")


def test_recipe_save_failure_rolls_back_and_same_choice_retries(app, page):
    ui = app(config={"overlay": {"recipe": RECIPE}})
    editor = open_editor(page)
    mini = editor.locator(".ove-shell").filter(has_text="Мини")
    ui.queue("save_config", {"error": "Synthetic save failure"})
    mini.click()
    expect(editor.get_by_role("alert")).to_be_visible()
    expect(editor.locator(".ove-stage .ovs")).to_have_attribute("data-shell", "pill")
    assert ui.state()["config"]["overlay"]["recipe"]["shell"] == "pill"
    mini.click()
    expect(editor.get_by_role("alert")).to_have_count(0)
    expect(editor.locator(".ove-stage .ovs")).to_have_attribute("data-shell", "mini")
    page.reload()
    editor = open_editor(page)
    expect(editor.locator(".ove-stage .ovs")).to_have_attribute("data-shell", "mini")


def test_tall_popover_scrolls_inside_the_window(app, page):
    page.set_viewport_size({"width": 1000, "height": 560})
    app(config={"overlay": {"recipe": RECIPE}})
    editor = open_editor(page)
    editor.locator('.ove-stage [data-filled="level"]').click()
    pop = editor.get_by_role("dialog", name="Уровень: варианты")
    expect(pop).to_be_visible()
    box = wait_until_still(pop)
    assert box["y"] >= 0 and box["y"] + box["height"] <= 560, box
    assert pop.evaluate("el => el.scrollHeight > el.clientHeight")
    # The nearest scrolling ancestor of the editor is the page the wheel used to move.
    page_scroll = """el => {
      for (let node = el.parentElement; node; node = node.parentElement) {
        if (/auto|scroll/.test(getComputedStyle(node).overflowY)) return node.scrollTop;
      }
      return document.scrollingElement.scrollTop;
    }"""
    before = editor.evaluate(page_scroll)
    page.mouse.move(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
    page.mouse.wheel(0, 2000)
    page.wait_for_function(
        "el => el.scrollTop + el.clientHeight >= el.scrollHeight - 1",
        arg=pop.element_handle(),
    )
    assert editor.evaluate(page_scroll) == before


@pytest.mark.parametrize(
    "name,shell,width,height",
    [
        ("Двойка", "split", 254, 36),
        ("Кольцо", "ring", 80, 80),
        ("Чёлка", "notch", 356, 32),
    ],
)
def test_new_shells_can_be_picked_and_keep_their_window(
    app, page, name, shell, width, height
):
    app(config={"overlay": {"recipe": RECIPE}})
    editor = open_editor(page)
    editor.locator(".ove-shell").filter(has_text=name).click()
    stage = editor.locator(".ove-stage .ovs")
    expect(stage).to_have_attribute("data-shell", shell)
    shell_box = stage.locator(".ovs-shell")
    expect(shell_box).to_have_css("width", f"{width}px")
    expect(shell_box).to_have_css("height", f"{height}px")


def test_later_recipe_edit_survives_an_earlier_save_failure(app, page):
    ui = app(config={"overlay": {"recipe": RECIPE}})
    editor = open_editor(page)
    ui.queue("save_config", {"hold": True})
    editor.locator(".ove-shell").filter(has_text="Мини").click()
    editor.locator(".ove-shell").filter(has_text="Карточка").click()
    ui.settle("save_config", error="Synthetic save failure")
    page.wait_for_function(
        "window.__sottoTest.state.config.overlay.recipe.shell === 'card'"
    )
    expect(editor.locator(".ove-stage .ovs")).to_have_attribute("data-shell", "card")
    expect(editor.get_by_role("alert")).to_have_count(0)


def test_failed_edit_restores_last_successful_recipe(app, page):
    ui = app(config={"overlay": {"recipe": RECIPE}})
    editor = open_editor(page)
    editor.locator(".ove-shell").filter(has_text="Мини").click()
    page.wait_for_function(
        "window.__sottoTest.state.config.overlay.recipe.shell === 'mini'"
    )
    ui.queue("save_config", {"error": "Synthetic save failure"})
    editor.locator(".ove-shell").filter(has_text="Карточка").click()
    expect(editor.get_by_role("alert")).to_be_visible()
    expect(editor.locator(".ove-stage .ovs")).to_have_attribute("data-shell", "mini")


@pytest.mark.parametrize("slider", [False, True])
def test_editor_colour_failure_rolls_back_and_retries(app, page, slider):
    ui = app(
        config={"overlay": {"recipe": RECIPE, "palette": "custom", "palette_hue": 120}}
    )
    editor = open_editor(page)
    editor.get_by_role("button", name="Стиль", exact=True).click()
    hue = editor.locator(".ove-tone__range--hue")
    violet = editor.get_by_role("button", name="Фиолетовый", exact=True)
    ui.queue("save_config", {"error": "Synthetic save failure"})

    def change():
        if slider:
            hue.focus()
            hue.press("ArrowRight")
        else:
            violet.click()

    change()
    expect(editor.get_by_role("alert")).to_be_visible()
    expect(hue).to_have_value("120")
    expect(violet).to_have_attribute("aria-pressed", "false")
    change()
    expect(editor.get_by_role("alert")).to_have_count(0)
    if slider:
        expect(hue).to_have_value("121")
        assert ui.state()["config"]["overlay"]["palette_hue"] == 121
    else:
        expect(violet).to_have_attribute("aria-pressed", "true")
        assert ui.state()["config"]["overlay"]["palette"] == "violet"


def test_native_pointer_tests_the_caption_chip_not_the_transparent_window(app, page):
    page.set_viewport_size({"width": 520, "height": 138})
    page.mouse.move(0, 0)
    ui = app(
        "overlay",
        config={
            "overlay": {
                "size": "s",
                "recipe": {"shell": "caps", "slots": {"c1": "timer"}},
            }
        },
    )
    ui.emit("recording-started", 42)
    chip = page.locator(".ovs-chip")
    expect(chip).to_be_visible()
    expect(page.locator(".ovs")).to_have_attribute("data-shown", "1")
    # Read pointer coordinates only after the entrance and resizing have settled.
    expect(page.locator(".ovs")).to_have_css("transform", "none")
    bounds = wait_until_still(chip)
    ui.emit(
        "overlay-pointer",
        {
            "x": bounds["x"] + bounds["width"] / 2,
            "y": bounds["y"] + bounds["height"] / 2,
        },
    )
    close = page.get_by_role("button", name="Отменить запись", exact=True)
    expect(close).to_have_css("opacity", "1")
    ui.emit("overlay-pointer", {"x": 1, "y": 1})
    expect(close).to_have_css("opacity", "0")
    close.focus()
    expect(close).to_have_css("opacity", "1")
    page.keyboard.press("Enter")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["light", "dark"])
def test_captions_long_error_keeps_close_inside_window(
    app, page, locale, theme, output_path
):
    page.set_viewport_size({"width": 520, "height": 138})
    ui = app(
        "overlay",
        config={
            "ui_language": locale,
            "theme": theme,
            "overlay": {"size": "s", "recipe": {"shell": "caps"}},
        },
    )
    ui.emit("recording-started", 42)
    message = (
        "Не удалось распознать речь. Откройте раздел «Модели» и убедитесь, что модель скачана."
        if locale == "ru"
        else "Speech recognition failed. Open Models and make sure the selected model has been downloaded."
    )
    ui.emit("whisper-failed", {"session_id": 42, "message": message})
    expect(page.locator(".ovs")).to_have_attribute("data-phase", "error")
    expect(page.locator(".ovs")).to_have_attribute("data-shown", "1")
    # Assert the visible end state without enumerating unrelated animations;
    # awaiting their finished promises has crashed WebKit in this scenario.
    expect(page.locator(".ovs")).to_have_css("transform", "none")
    # WebKit can retain 0.999999 at the end of the opacity animation.
    page.wait_for_function(
        "Math.abs(Number(getComputedStyle(document.querySelector('.ovs-stl')).opacity) - 1) < 1e-5"
    )
    expect(page.locator(".ovs-stl")).to_have_css(
        "transform", re.compile(r"^(none|matrix\(1, 0, 0, 1, 0, 0\))$")
    )
    close = page.get_by_role(
        "button", name="Закрыть" if locale == "ru" else "Close", exact=True
    )
    close.focus()
    expect(close).to_have_css("opacity", "1")
    # The shell resize for the error outlasts the text fade-in.
    bounds = wait_until_still(close)
    assert bounds and bounds["x"] >= 0 and bounds["x"] + bounds["width"] <= 520
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(
        path=str(Path(output_path) / "captions-error.png"), animations="disabled"
    )
    hides = len(ui.calls("hide"))
    close.click()
    page.wait_for_function(
        "count => window.__sottoTest.calls.filter(call => call.command === 'hide').length > count",
        arg=hides,
    )
    ui.emit("overlay-reset")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()


@pytest.mark.parametrize(
    "module,recipe",
    [
        ("OverlayScene", {"shell": "mini"}),
        (
            "OverlayGlow",
            {"shell": "card", "slots": {"edge": "level"}, "draw": {"level": "beam"}},
        ),
        (
            "OverlayMatrix",
            {"shell": "bead", "slots": {"core": "level"}, "draw": {"level": "matrix"}},
        ),
        ("OverlayRing", {"shell": "ring", "slots": {"hole": "timer"}}),
    ],
)
@pytest.mark.source_modules
def test_recipe_module_failure_keeps_cancel_available(
    app, page, pytestconfig, module, recipe
):
    production = pytestconfig.getoption("--ui-mode") == "production"
    pattern = (
        f"**/assets/{module}-*.js" if production else f"**/src/overlay/{module}.tsx*"
    )
    page.set_viewport_size({"width": 148, "height": 44})
    ui = app("overlay", config={"overlay": {"recipe": recipe}})
    ui.allow_asset_failure(pattern)
    page.route(pattern, lambda route: route.abort())
    with page.expect_event(
        "requestfailed", predicate=lambda request: f"/{module}" in request.url
    ):
        ui.emit("recording-started", 42)
    # Wait for the failed request to be handled, rather than clicking before loading starts.
    page.wait_for_function(
        "document.querySelector('.overlay-scene-fallback[aria-busy=false]') !== null"
        if module == "OverlayScene"
        else "document.querySelector('.ovs') !== null"
    )
    close = page.get_by_role("button", name="Отменить запись", exact=True)
    close.focus()
    page.keyboard.press("Enter")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 42
    ui.emit("recording-started", 43)
    expect(close).to_be_attached()


def test_template_save_failure_can_be_retried(app, page):
    ui = app(config={"overlay": {"recipe": RECIPE}})
    editor = open_editor(page)
    save = editor.get_by_role("button", name="Сохранить как шаблон", exact=True)
    ui.queue("save_config", {"error": "Synthetic save failure"})
    save.click()
    page.get_by_role("dialog").get_by_role(
        "button", name="Сохранить", exact=True
    ).click()
    expect(editor.get_by_role("alert")).to_be_visible()
    expect(save).to_be_enabled()
    expect(editor).not_to_contain_text("Шаблон «Мой оверлей 1» сохранён")
    save.click()
    page.get_by_role("dialog").get_by_role(
        "button", name="Сохранить", exact=True
    ).click()
    expect(editor).to_contain_text("Шаблон «Мой оверлей 1» сохранён")
    expect(save).to_be_disabled()
    assert len(ui.state()["config"]["overlay"]["templates"]) == 1


def test_header_save_respects_template_limit(app, page):
    templates = [
        {"id": str(i), "name": f"Template {i}", "recipe": {"shell": "bead"}}
        for i in range(8)
    ]
    app(config={"overlay": {"recipe": RECIPE, "templates": templates}})
    editor = open_editor(page)
    expect(
        editor.get_by_role("button", name="Сохранить как шаблон", exact=True)
    ).to_be_disabled()


def test_existing_template_update_failure_can_be_retried(app, page):
    template = {"id": "saved", "name": "Saved", "recipe": RECIPE}
    ui = app(config={"overlay": {"recipe": RECIPE, "templates": [template]}})
    page.get_by_test_id("overlay-disclosure").locator("summary").click()
    page.get_by_role("button", name="Действия с шаблоном «Saved»").click()
    page.get_by_role("menuitem", name="Изменить в конструкторе").click()
    editor = page.get_by_test_id("overlay-editor")
    editor.get_by_role("button", name="Сбросить", exact=True).click()
    save = editor.get_by_role("button", name="Сохранить в «Saved»", exact=True)
    expect(save).to_be_enabled()
    ui.queue("save_config", {"error": "Synthetic update failure"})
    save.click()
    expect(editor.get_by_role("alert")).to_be_visible()
    expect(save).to_be_enabled()
    save.click()
    expect(
        editor.get_by_role("button", name="Шаблон сохранён", exact=True)
    ).to_be_disabled()
    assert (
        ui.state()["config"]["overlay"]["templates"][0]["recipe"]["draw"]["level"]
        == "bars"
    )


@pytest.mark.parametrize("locale,theme", [("ru", "dark"), ("en", "light")])
@pytest.mark.parametrize(
    "shell,width,height",
    [
        ("pill", 280, 60),
        ("bead", 64, 64),
        ("stack", 72, 112),
        ("card", 360, 100),
        ("caps", 520, 138),
        ("split", 240, 40),
        ("ring", 80, 80),
        ("notch", 340, 30),
    ],
)
def test_timerless_limit_stays_inside_window(
    app, page, shell, width, height, locale, theme, output_path
):
    page.set_viewport_size({"width": width, "height": height})
    ui = app(
        "overlay",
        config={
            "ui_language": locale,
            "theme": theme,
            "overlay": {"size": "s", "recipe": {"shell": shell}},
        },
    )
    ui.emit("recording-started", 42)
    ui.emit("recording-limit", {"session_id": 42, "remaining_seconds": 60})
    badge = page.locator(".ovs-limitb")
    expect(badge).to_be_visible()
    # The notch band enters from above the screen edge, so measure where it settles.
    bounds = wait_until_still(badge)
    assert bounds and bounds["x"] >= 0 and bounds["y"] >= 0
    assert bounds["x"] + bounds["width"] <= width
    assert bounds["y"] + bounds["height"] <= height
    page.screenshot(path=str(Path(output_path) / f"limit-{shell}-{locale}-{theme}.png"))
    page.get_by_test_id("overlay").hover()
    close = page.get_by_role(
        "button", name="Отменить запись" if locale == "ru" else "Cancel recording"
    )
    close.focus()
    page.keyboard.press("Enter")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 42


def test_data_elements_name_the_target_and_the_engine(app, page):
    page.set_viewport_size({"width": 308, "height": 64})
    ui = app(
        "overlay",
        config={
            "ai_processing": {"pipeline_mode": "cloud"},
            "overlay": {
                "recipe": {
                    "shell": "pill",
                    "slots": {"start": "engine", "center": "target", "end": "timer"},
                    "draw": {"timer": "flip"},
                }
            },
        },
    )
    ui.queue("paste_target_name", {"result": "Telegram"})
    ui.emit("recording-started", 42)
    scene = page.locator(".ovs")
    expect(scene.locator(".ovs-rg-center")).to_contain_text("Telegram")
    expect(scene.locator(".ovs-rg-start")).to_contain_text("облако")
    expect(scene.locator(".ovs-flip")).to_be_visible()
    assert len(ui.calls("paste_target_name")) == 1
    ui.queue("paste_target_name", {"result": "Code"})
    ui.emit("recording-started", 43)
    expect(scene.locator(".ovs-rg-center")).to_contain_text("Code")
    assert len(ui.calls("paste_target_name")) == 2


def test_a_late_target_reply_cannot_replace_the_next_recordings_target(app, page):
    ui = app(
        "overlay",
        config={
            "overlay": {"recipe": {"shell": "pill", "slots": {"center": "target"}}}
        },
    )
    ui.queue("paste_target_name", {"hold": True})
    ui.emit("recording-started", 42)
    page.wait_for_function("window.__sottoTest.pending('paste_target_name')")
    ui.queue("paste_target_name", {"result": "Code"})
    ui.emit("recording-started", 43)
    target = page.locator(".ovs-rg-center")
    expect(target).to_contain_text("Code")
    ui.settle("paste_target_name", result="Telegram")
    expect(target).to_contain_text("Code")
    assert len(ui.calls("paste_target_name")) == 2


def test_recipe_without_a_target_never_asks_for_the_application(app, page):
    ui = app(
        "overlay",
        config={"overlay": {"recipe": {"shell": "pill", "slots": {"center": "level"}}}},
    )
    ui.emit("recording-started", 43)
    expect(page.locator(".ovs")).to_have_attribute("data-phase", "recording")
    assert ui.calls("paste_target_name") == []


def test_notch_shell_ears_sit_either_side_of_the_native_notch(app, page):
    # A 186 pt notch under 38 pt of menu bar, medium ears of 88 pt each.
    page.set_viewport_size({"width": 362, "height": 38})
    ui = app(
        "overlay",
        config={
            "overlay": {
                "recipe": {
                    "shell": "notch",
                    "slots": {"earL": "level", "earR": "timer"},
                    "draw": {"level": "tide"},
                }
            }
        },
    )
    ui.emit("recording-started", 44)
    ui.emit("overlay-notch", {"width": 186, "height": 38})
    shell = page.locator(".ovs-shell")
    expect(shell).to_have_css("width", "362px")
    expect(shell).to_have_css("height", "38px")
    left = page.locator(".ovs-ear-l").bounding_box()
    right = page.locator(".ovs-ear-r").bounding_box()
    assert left and right
    assert left["x"] == 0 and left["width"] == 88
    assert right["x"] + right["width"] == 362 and right["width"] == 88
    assert (
        page.locator(".ovs-band").evaluate("e => getComputedStyle(e).backgroundColor")
        == "rgb(0, 0, 0)"
    )


def test_notch_shell_without_a_notch_uses_the_named_size(app, page):
    page.set_viewport_size({"width": 356, "height": 32})
    ui = app("overlay", config={"overlay": {"recipe": {"shell": "notch"}}})
    ui.emit("recording-started", 45)
    shell = page.locator(".ovs-shell")
    expect(shell).to_have_css("width", "356px")
    expect(shell).to_have_css("height", "32px")
    assert len(ui.calls("overlay_notch")) == 1


def test_a_late_notch_reply_cannot_replace_the_current_screen(app, page):
    ui = app(
        "overlay",
        config={"overlay": {"recipe": {"shell": "notch"}}},
        responses={"overlay_notch": [{"hold": True}]},
    )
    ui.emit("recording-started", 44)
    page.wait_for_function("window.__sottoTest.pending('overlay_notch')")
    ui.emit("overlay-notch", {"width": 186, "height": 38})
    shell = page.locator(".ovs-shell")
    expect(shell).to_have_css("width", "362px")
    ui.settle("overlay_notch", result=None)
    expect(shell).to_have_css("width", "362px")
    assert len(ui.calls("overlay_notch")) == 1


def test_notch_shell_follows_a_move_to_a_screen_without_a_notch(app, page):
    page.set_viewport_size({"width": 362, "height": 38})
    ui = app("overlay", config={"overlay": {"recipe": {"shell": "notch"}}})
    ui.emit("recording-started", 47)
    ui.emit("overlay-notch", {"width": 186, "height": 38})
    shell = page.locator(".ovs-shell")
    expect(shell).to_have_css("width", "362px")
    ui.emit("recording-started", 48)
    ui.emit("overlay-notch", None)
    expect(shell).to_have_css("width", "356px")
    expect(shell).to_have_css("height", "32px")


def test_notch_shell_stays_in_band_on_error(app, page):
    page.set_viewport_size({"width": 356, "height": 32})
    ui = app("overlay", config={"overlay": {"recipe": {"shell": "notch"}}})
    ui.emit("recording-started", 46)
    ui.emit("whisper-failed", {"session_id": 46, "message": "Synthetic failure"})
    expect(page.locator(".ovs")).to_have_attribute("data-phase", "error")
    expect(page.locator(".ovs")).to_have_attribute("data-needs-text", "0")
    expect(page.locator(".ovs-band")).to_have_count(1)
