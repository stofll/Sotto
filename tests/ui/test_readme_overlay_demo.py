"""Opt-in recording of the real overlay constructor with synthetic app state."""

import os
import re
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest
from playwright.sync_api import expect

pytestmark = pytest.mark.skipif(
    "SOTTO_OVERLAY_DEMO_DIR" not in os.environ,
    reason="set SOTTO_OVERLAY_DEMO_DIR to record the README overlay demo",
)


@pytest.fixture(scope="session")
def browser_context_args(browser_context_args):
    return {
        **browser_context_args,
        "viewport": {"width": 1280, "height": 820},
        "device_scale_factor": 1,
    }


@pytest.mark.parametrize("locale", ["ru", "en"])
def test_record_overlay_constructor(app, page, locale):
    output = Path(os.environ["SOTTO_OVERLAY_DEMO_DIR"])
    frames = output / locale
    frames.mkdir(parents=True)
    # Control the simulated voice and draft ticker independently of PNG encoding time.
    start = datetime(2026, 12, 1, 12, tzinfo=UTC)
    page.clock.install(time=start)
    page.clock.pause_at(start + timedelta(seconds=1))
    ui = app(
        config={
            "ui_language": locale,
            "theme": "dark",
            "overlay": {"palette": "copper"},
        }
    )

    def name(ru, en):
        return ru if locale == "ru" else en

    frame = 0

    def capture(ms):
        nonlocal frame
        for _ in range(ms // 50):
            page.clock.run_for(50)
            page.screenshot(path=frames / f"{frame:04d}.png", caret="hide")
            frame += 1

    # Browser screenshots omit the OS pointer. Mark the actual click briefly,
    # including inside modal dialogs, without changing layout or hit testing.
    page.evaluate("""() => {
        document.addEventListener("pointerdown", ({clientX, clientY}) => {
            const ring = document.createElement("div");
            Object.assign(ring.style, {
                position: "fixed", left: clientX + "px", top: clientY + "px",
                pointerEvents: "none", zIndex: "2147483647", borderRadius: "50%",
                border: "2px solid white", width: "32px", height: "32px",
                boxShadow: "0 0 0 2px #377bff, inset 0 0 0 2px #377bff"
            });
            (document.querySelector("dialog[open]") || document.body).append(ring);
            let step = 0;
            const timer = setInterval(() => {
                ring.style.transform = "translate(-50%, -50%) scale(" + (0.45 + step / 10) + ")";
                ring.style.opacity = 1 - step / 10;
                if (++step === 10) { clearInterval(timer); ring.remove(); }
            }, 50);
        }, true);
    }""")

    def click(locator, pause=1100):
        locator.hover()
        capture(200)
        locator.click()
        page.mouse.move(1260, 800)
        capture(pause)

    page.get_by_test_id("overlay-disclosure").locator("summary").click()
    page.get_by_role(
        "button", name=name("Открыть конструктор", "Open the constructor"), exact=True
    ).click()
    page.clock.run_for(600)
    editor = page.get_by_test_id("overlay-editor")
    expect(editor).to_be_visible()
    page.mouse.move(1260, 800)
    page.evaluate("() => document.fonts.ready.then(() => true)")
    # Start on a fully drawn preview, past lazy loading and the opening transition.
    page.clock.run_for(650)
    capture(1100)
    page.screenshot(path=str(output / f"overlay-{locale}-dark.png"))

    click(editor.locator(".ove-shell").filter(has_text=name("Бусина", "Bead")))
    expect(editor.locator(".ove-stage .ovs")).to_have_attribute("data-shell", "bead")
    click(
        editor.get_by_role(
            "button", name=re.compile(name(r"^Уровень: Матрица\.", r"^Level: Matrix\."))
        ),
        1800,
    )
    click(editor.get_by_role("button", name=name("Стиль", "Style"), exact=True), 500)
    click(
        editor.get_by_role("button", name=name("Графит", "Graphite"), exact=True),
        1800,
    )
    click(
        editor.get_by_role(
            "button", name=name("Сохранить как шаблон", "Save as template"), exact=True
        ),
        500,
    )
    dialog = page.get_by_role("dialog")

    def enter_name(title):
        dialog.get_by_role("textbox").fill("")
        for character in title:
            page.keyboard.insert_text(character)
            capture(50)
        capture(450)

    enter_name(name("Моя матрица", "My matrix"))
    click(dialog.get_by_role("button", name=name("Сохранить", "Save"), exact=True))
    assert len(ui.state()["config"]["overlay"]["templates"]) == 1

    click(editor.get_by_role("button", name=name("Сборка", "Build"), exact=True), 500)
    click(editor.locator(".ove-shell").filter(has_text=name("Пилюля", "Pill")))
    click(
        editor.get_by_role(
            "button", name=re.compile(name(r"^Уровень: Пиксели\.", r"^Level: Pixels\."))
        )
    )
    click(
        editor.get_by_role(
            "button",
            name=re.compile(name(r"^Черновик: Ровный текст\.", r"^Draft: Even text\.")),
        )
    )
    assert ui.state()["config"]["overlay"]["recipe"]["slots"]["below"] == "draft"
    click(
        editor.locator(".ove-phases").get_by_role(
            "button", name=name("Стриминг", "Streaming"), exact=True
        ),
        2600,
    )
    click(editor.get_by_role("button", name=name("Стиль", "Style"), exact=True), 500)
    click(editor.get_by_role("button", name=name("Светлая", "Light"), exact=True), 1800)
    page.screenshot(path=str(output / f"overlay-{locale}-card.png"))
    click(
        editor.locator(".ove-phases").get_by_role(
            "button", name=name("Обработка", "Processing"), exact=True
        ),
        1800,
    )
    click(
        editor.locator(".ove-phases").get_by_role(
            "button", name=name("Вставка", "Inserted"), exact=True
        ),
        1800,
    )
    click(
        editor.get_by_role(
            "button", name=name("Сохранить как шаблон", "Save as template"), exact=True
        ),
        500,
    )
    enter_name(name("Мои субтитры", "My captions"))
    click(dialog.get_by_role("button", name=name("Сохранить", "Save"), exact=True))
    assert len(ui.state()["config"]["overlay"]["templates"]) == 2
    click(editor.get_by_role("button", name=name("Готово", "Ready"), exact=True), 1200)
    expect(editor).not_to_be_visible()
    # Returning from the editor leaves the disclosure open.
    mine = page.get_by_test_id("overlay-disclosure")
    expect(mine).to_have_attribute("open", "")
    click(
        mine.get_by_role("button", name=name("Моя матрица", "My matrix"), exact=True),
        1800,
    )
    assert ui.state()["config"]["overlay"]["recipe"]["shell"] == "bead"
    click(
        mine.get_by_role(
            "button", name=name("Мои субтитры", "My captions"), exact=True
        ),
        1800,
    )
    assert ui.state()["config"]["overlay"]["recipe"]["slots"]["below"] == "draft"
    page.screenshot(path=str(output / f"overlay-{locale}-templates.png"))
    expect(page.locator("html")).to_have_attribute("data-theme", "dark")
