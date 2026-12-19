"""Layout smoke checks and reviewable screenshots, not pixel-diff baselines."""

import re
import time
from pathlib import Path

import pytest
from conftest import INTERFACE_LANGUAGES, interface_text
from playwright.sync_api import expect
from test_navigation import TABS


def banner_geometry(page, banner):
    # Observe the geometry we assert, without waiting on unrelated document
    # animations. Every snapshot is atomic, and a moving layout fails promptly.
    deadline = time.monotonic() + 7
    previous = None
    stable = 0
    while True:
        geometry = banner.evaluate("""element => {
          const rect = target => target.getBoundingClientRect().toJSON();
          return {
            fontsReady: document.fonts.status === 'loaded',
            card: rect(element),
            copy: rect(element.querySelector('.window-banner__copy')),
            actions: rect(element.querySelector('.window-banner__actions')),
            overflow: element.scrollWidth - element.clientWidth,
          };
        }""")
        stable = stable + 1 if geometry["fontsReady"] and geometry == previous else 0
        if stable >= 2:
            return geometry
        if time.monotonic() >= deadline:
            pytest.fail(f"Banner geometry did not settle: {geometry}")
        previous = geometry
        page.wait_for_timeout(50)


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_titlebar_controls_and_sidebar(
    app, page, pytestconfig, locale, theme, output_path
):
    page.set_viewport_size({"width": 1200, "height": 710})
    app(config={"ui_language": locale, "theme": theme})
    titlebar = page.locator(".titlebar")
    macos = pytestconfig.getoption("--ui-build-platform") == "macos"
    expect(titlebar.locator(".titlebar__button")).to_have_count(0 if macos else 3)
    toggle = titlebar.locator(".sidebar-brand__toggle")
    expect(toggle).to_be_visible()
    native_row = titlebar.locator(".titlebar__native")
    expect(native_row).to_have_count(1 if macos else 0)
    if macos:
        native = native_row.bounding_box()
        name = titlebar.locator(".sidebar-brand__name").bounding_box()
        assert native["y"] == 0 and native["height"] == 32
        assert native["width"] == 1200
        assert name["y"] >= native["y"] + native["height"]
        assert toggle.bounding_box()["y"] >= native["y"] + native["height"]
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(shots / "titlebar-expanded.png"), animations="disabled")
    toggle.focus()
    page.keyboard.press("Enter")
    page.set_viewport_size({"width": 1000, "height": 710})
    expect(page.locator(".win")).to_have_class("win collapsed")
    expect(toggle).to_be_visible()
    expect(toggle).to_be_focused()
    if macos:
        page.wait_for_function(
            "() => document.querySelector('.titlebar__rail').getBoundingClientRect().width <= 52"
        )
        native = native_row.bounding_box()
        assert native["width"] == 1000 and native["height"] == 32
        button = toggle.bounding_box()
        assert button["y"] >= native["y"] + native["height"]
        assert button["x"] + button["width"] <= 52
    expect(toggle).to_have_css("outline-style", "solid")
    page.screenshot(path=str(shots / "titlebar-collapsed.png"), animations="disabled")
    page.keyboard.press("Enter")
    expect(page.locator(".win")).to_have_class("win")
    expect(toggle).to_be_visible()
    expect(toggle).to_be_focused()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_onboarding_titlebar(app, page, pytestconfig, locale, theme):
    app(config={"onboarding_completed": False, "ui_language": locale, "theme": theme})
    expect(page.get_by_test_id("onboarding")).to_be_visible()
    titlebar = page.locator(".titlebar")
    macos = pytestconfig.getoption("--ui-build-platform") == "macos"
    expect(titlebar.locator(".titlebar__button")).to_have_count(0 if macos else 3)
    expect(titlebar.locator(".sidebar-brand__toggle")).to_have_count(0)
    if macos:
        native = titlebar.locator(".titlebar__native").bounding_box()
        name = titlebar.locator(".sidebar-brand__name").bounding_box()
        assert native["y"] == 0 and native["height"] == 32
        assert name["y"] >= native["y"] + native["height"]


@pytest.mark.parametrize("locale", INTERFACE_LANGUAGES)
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_minimum_window_layout(app, page, locale, theme, output_path):
    page.set_viewport_size({"width": 1000, "height": 710})
    ui = app(config={"ui_language": locale, "theme": theme})
    expect(page.locator("html")).to_have_attribute("lang", locale)
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    for tab in TABS:
        region = ui.nav(tab)
        expect(region.get_by_role("heading", level=1)).to_be_visible()
        expect(region).not_to_contain_text(
            re.compile(r"\{(?:p\d+|count|position|from|to|total)\}")
        )
        page.evaluate("() => document.fonts.ready.then(() => true)")
        # Font metrics differ between a developer machine and the CI image, so
        # report the page and the overflow: a bare boolean makes a CI-only
        # failure look like a mystery instead of a layout to widen.
        overflow = page.get_by_test_id("main-content").evaluate(
            "e => e.scrollWidth - e.clientWidth"
        )
        assert overflow <= 1, f"{tab} overflows by {overflow}px ({locale}, {theme})"
        page.screenshot(path=str(shots / f"{tab}.png"), animations="disabled")


@pytest.mark.ui_target(platform="macos")
def test_page_starts_under_the_macos_title_row(app, page):
    app()
    native = page.locator(".titlebar__native")
    expect(native).to_be_visible()
    row = native.bounding_box()
    main = page.get_by_test_id("main-content").bounding_box()
    assert abs(main["y"] - (row["y"] + row["height"])) <= 1
    brand = page.locator(".sidebar-brand__name").bounding_box()
    assert page.evaluate(
        "([x, y]) => !!document.elementFromPoint(x, y)?.closest('.titlebar__rail')",
        [brand["x"] + brand["width"] / 2, brand["y"] + brand["height"] / 2],
    )


@pytest.mark.parametrize("locale", INTERFACE_LANGUAGES)
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_telemetry_notice_layout(app, page, locale, theme, output_path, tab_key):
    page.set_viewport_size({"width": 1000, "height": 900})
    app(
        config={
            "ui_language": locale,
            "theme": theme,
            "telemetry_enabled": None,
        },
        stats={"total_transcriptions": 1},
    )
    banner = page.locator(".telemetry-consent")
    expect(banner).to_be_visible()
    geometry = banner_geometry(page, banner)
    copy, actions = geometry["copy"], geometry["actions"]
    assert actions["y"] >= copy["y"] + copy["height"]
    assert copy["width"] > geometry["card"]["width"] * 0.8
    buttons = banner.get_by_role("button")
    buttons.first.focus()
    for index in range(buttons.count()):
        expect(buttons.nth(index)).to_be_focused()
        page.keyboard.press(tab_key)
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    banner.screenshot(path=str(shots / "telemetry.png"))
    banner.get_by_role(
        "button", name=interface_text(locale, "Отключить", "Disable"), exact=True
    ).click()
    dialog = page.get_by_role("dialog")
    expect(dialog.get_by_role("checkbox")).to_have_count(0)
    expect(dialog).to_contain_text(
        interface_text(
            locale, "Ваш вклад в развитие Sotto:", "Your contribution to Sotto:"
        )
    )
    expect(dialog).not_to_contain_text(
        "последний отчёт" if locale == "ru" else "one final report"
    )
    assert dialog.evaluate("el => el.scrollWidth <= el.clientWidth")
    dialog.screenshot(path=str(shots / "opt-out.png"))
    page.keyboard.press("Escape")
    expect(dialog).to_have_count(0)
    banner.locator(".window-banner__close").click()
    expect(banner).to_have_count(0)


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_accessibility_notice_layout(app, page, locale, theme, output_path, tab_key):
    app(
        config={"ui_language": locale, "theme": theme},
        responses={"check_accessibility": [{"result": False}] * 8},
    )
    card = page.locator(".accessibility-notice")
    expect(card).to_be_visible()
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    for width in [1000, 1400]:
        page.set_viewport_size({"width": width, "height": 900})
        # Wait for the responsive state before observing its CSS transitions.
        expect(page.locator(".win")).to_have_class(
            "win collapsed" if width == 1000 else "win"
        )
        geometry = banner_geometry(page, card)
        copy, actions = geometry["copy"], geometry["actions"]
        assert actions["y"] >= copy["y"] + copy["height"]
        assert copy["width"] > geometry["card"]["width"] * 0.8
        assert geometry["overflow"] <= 1
        card.screenshot(path=str(shots / f"accessibility-{width}.png"))
    buttons = card.get_by_role("button")
    buttons.first.focus()
    for index in range(buttons.count()):
        expect(buttons.nth(index)).to_be_focused()
        page.keyboard.press(tab_key)
    card.locator(".window-banner__close").click()
    expect(card).to_have_count(0)


@pytest.mark.parametrize("locale", ["ru", "en"])
def test_overlay_error_layout(app, page, locale, output_path):
    page.set_viewport_size({"width": 600, "height": 170})
    ui = app("overlay", config={"ui_language": locale})
    ui.emit("whisper-failed", {"message": "Synthetic error: retry the recording"})
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_contain_text("Synthetic error")
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "overlay.png"), animations="disabled")


def test_overlay_native_geometry_and_preview(app, page, output_path):
    page.set_viewport_size({"width": 308, "height": 64})
    ui = app("overlay", config={"ui_language": "ru"})
    ui.emit("recording-started", 1)
    ui.emit("audio-level", {"level": 0.8})
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    shell = page.locator(".overlay-shell")
    expect(shell).to_have_css("height", "56px")
    assert shell.bounding_box()["width"] <= 308
    close = page.get_by_role("button")
    close.focus()
    expect(close).to_be_focused()
    page.screenshot(path=str(shots / "recording.png"), animations="disabled")
    page.set_viewport_size({"width": 600, "height": 150})
    ui.emit("live-preview-armed", {"session_id": 1, "armed": True})
    text = "Synthetic long draft. " * 80 + "LATEST WORDS"
    ui.emit("transcription-delta", {"session_id": 1, "text": text})
    expect(shell).to_have_css("height", "142px")
    preview = page.locator(".overlay-preview")
    expect(preview).to_contain_text("LATEST WORDS")
    assert (
        preview.evaluate("e => Math.abs(e.scrollHeight - e.clientHeight - e.scrollTop)")
        <= 1
    )
    page.screenshot(path=str(shots / "streaming.png"), animations="disabled")


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("form", ["pill", "bead", "glow"])
@pytest.mark.parametrize(
    "state", ["loading", "recording", "processing", "done", "pasted", "error"]
)
def test_overlay_forms_and_states(app, page, locale, form, state, output_path):
    if form == "glow":
        viewport, layout = {"width": 400, "height": 112}, "glow"
    elif form == "bead" and state != "error":
        viewport, layout = {"width": 72, "height": 72}, "bead"
    else:
        viewport, layout = {"width": 308, "height": 64}, "compact"
    page.set_viewport_size(viewport)
    ui = app(
        "overlay",
        config={
            "ui_language": locale,
            "overlay": {"form": form, "palette": "graphite"},
        },
    )
    ui.emit("recording-started", 1)
    ui.emit("overlay-state", state)
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-state", state)
    expect(overlay).to_have_attribute("data-layout", layout)
    shell = page.locator(".overlay-shell").bounding_box()
    assert shell["width"] <= page.viewport_size["width"]
    assert shell["height"] <= page.viewport_size["height"]
    page.mouse.move(0, 0)
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "overlay.png"), animations="disabled")


@pytest.mark.parametrize(
    "size,window,shell", [("s", 64, 56), ("m", 72, 64), ("l", 80, 72)]
)
def test_bead_sizes_hover_and_focus(app, page, size, window, shell, output_path):
    page.set_viewport_size({"width": window, "height": window})
    ui = app("overlay", config={"overlay": {"form": "bead", "size": size}})
    ui.emit("recording-started", 1)
    expect(page.locator(".overlay-shell")).to_have_css("width", f"{shell}px")
    button = page.get_by_role("button")
    button.focus()
    expect(button).to_be_focused()
    expect(button).to_have_css("opacity", "1")
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(
        path=str(Path(output_path) / "bead-focus.png"), animations="disabled"
    )


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("streaming", [False, True])
@pytest.mark.parametrize("size", ["s", "m", "l"])
def test_pill_sizes_and_long_content(app, page, locale, streaming, size, output_path):
    sizes = {
        "s": (520, 138) if streaming else (280, 60),
        "m": (600, 150) if streaming else (308, 64),
        "l": (680, 174) if streaming else (360, 72),
    }
    width, height = sizes[size]
    page.set_viewport_size({"width": width, "height": height})
    ui = app("overlay", config={"ui_language": locale, "overlay": {"size": size}})
    ui.emit("recording-started", 1)
    if streaming:
        ui.emit("live-preview-armed", {"session_id": 1, "armed": True})
        ui.emit(
            "transcription-delta",
            {"session_id": 1, "text": "Long synthetic draft. " * 80},
        )
        expect(page.locator(".overlay-preview")).to_be_visible()
        button = page.get_by_role("button").bounding_box()
        assert button["x"] >= 0 and button["x"] + button["width"] <= width
        assert button["y"] >= 0 and button["y"] + button["height"] <= height
    else:
        ui.emit(
            "paste-done",
            {
                "session_id": 1,
                "length": 128,
                "ai_processing": {
                    "fallback": True,
                    "skipped_reason": "provider_timeout",
                },
            },
        )
        expect(page.locator(".overlay-result")).to_be_visible()
        # The result appears before the timer column finishes collapsing.
        # Measure the final layout, after the transition and font loading.
        page.evaluate("() => document.fonts.ready.then(() => true)")
        page.locator(".overlay-row").evaluate(
            "e => Promise.all(e.getAnimations().map(animation => animation.finished))"
        )
        warning = page.locator(".overlay-result > div").last
        dimensions = warning.evaluate(
            "e => ({scroll: e.scrollHeight, client: e.clientHeight, width: e.clientWidth})"
        )
        assert dimensions["scroll"] <= dimensions["client"] + 1, dimensions
        # The inserted note leaves by itself: it has no control to fit.
        expect(page.get_by_role("button")).to_have_count(0)
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "content.png"), animations="disabled")


def rendered_contrast(element, color_property="color"):
    return element.evaluate(
        r"""(element, property) => {
            const rgb = color => color.match(/[\d.]+/g).map(Number);
            const luminance = channels => channels.slice(0, 3).map(channel => {
                const value = channel / 255;
                return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
            }).reduce((sum, value, index) => sum + value * [0.2126, 0.7152, 0.0722][index], 0);
            const ancestors = [];
            for (let node = element; node; node = node.parentElement) ancestors.unshift(node);
            let background = [255, 255, 255];
            for (const node of ancestors) {
                const color = rgb(getComputedStyle(node).backgroundColor);
                const alpha = color[3] ?? 1;
                background = background.map((value, index) => color[index] * alpha + value * (1 - alpha));
            }
            const foreground = luminance(rgb(getComputedStyle(element)[property]));
            const surface = luminance(background);
            return (Math.max(foreground, surface) + 0.05) / (Math.min(foreground, surface) + 0.05);
        }""",
        color_property,
    )


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("color", ["#102040", "#f2e14a", "#ff0000"])
def test_custom_accent_contrast_after_theme_switch(
    app, page, locale, color, output_path
):
    ui = app(config={"ui_accent": color, "ui_language": locale, "theme": "dark"})
    ui.nav("ai")
    selected = page.locator('.ai-mode-card[data-selected="true"]')
    title = selected.locator(".ai-mode-card__title")
    primary = page.locator(".btn--primary").first
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    for theme in ["dark", "light", "dark"]:
        if page.locator("html").get_attribute("data-theme") != theme:
            page.locator(".theme-toggle").click()
        expect(page.locator("html")).to_have_attribute("data-theme", theme)
        selected.focus()
        page.keyboard.press("Tab")
        page.keyboard.press("Shift+Tab")
        expect(selected).to_be_focused()
        expect(selected).to_have_css("outline-style", "solid")
        page.screenshot(path=str(shots / f"{theme}.png"), animations="disabled")
        assert rendered_contrast(title) >= 4.5
        assert rendered_contrast(selected, "outlineColor") >= 3
        assert rendered_contrast(primary) >= 4.5
        primary.hover()
        primary.evaluate("e => Promise.all(e.getAnimations().map(a => a.finished))")
        assert rendered_contrast(primary) >= 4.5
        page.mouse.move(0, 0)
