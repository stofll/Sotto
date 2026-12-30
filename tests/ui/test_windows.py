from pathlib import Path

import pytest
from conftest import INTERFACE_LANGUAGES, interface_text
from playwright.sync_api import expect

# Bar plus gap in overlay.css, the pitch OverlayWaveform.tsx counts bars by.
BAR_PITCH = 6


def ring_mark(page):
    """Where the tallest ring bar sits, relative to the ring's centre."""
    return page.locator(".overlay-waveform--circular").evaluate(
        "el => { const box = el.getBoundingClientRect();"
        " const tallest = [...el.children].reduce((a, b) =>"
        "   (parseFloat(b.style.height) > parseFloat(a.style.height) ? b : a));"
        " const mark = tallest.getBoundingClientRect();"
        " return { dx: mark.x + mark.width / 2 - box.x - box.width / 2,"
        "          dy: mark.y + mark.height / 2 - box.y - box.height / 2 }; }"
    )


def settled_bar_count(page):
    """Wait for the width-derived bar count and return it."""
    return page.wait_for_function(
        "pitch => { const wave = document.querySelector('.overlay-waveform');"
        " if (!wave) return null;"
        " const fit = Math.max(12, Math.floor((wave.clientWidth + pitch / 2) / pitch));"
        " return wave.children.length === fit ? fit : null; }",
        arg=BAR_PITCH,
    ).json_value()


def native_pointer_inside(ui, page):
    bounds = page.locator(".overlay-shell").bounding_box()
    ui.emit(
        "overlay-pointer",
        {
            "x": bounds["x"] + bounds["width"] / 2,
            "y": bounds["y"] + bounds["height"] / 2,
        },
    )


@pytest.mark.source_modules
def test_glow_module_failure_keeps_cancel_available(app, page, pytestconfig):
    production = pytestconfig.getoption("--ui-mode") == "production"
    module_url = (
        "**/assets/OverlayGlow-*.js"
        if production
        else "**/src/overlay/OverlayGlow.tsx*"
    )
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    ui.allow_asset_failure(module_url)
    page.route(module_url, lambda route: route.abort())
    ui.emit("recording-started", 42)
    expect(page.get_by_test_id("overlay")).to_be_visible()
    expect(page.locator(".overlay-glow")).to_be_attached()
    page.locator(".overlay-shell").hover()
    page.get_by_role("button", name="Отменить запись").click()
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 42
    ui.emit("recording-started", 43)
    expect(page.get_by_test_id("overlay")).to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["light", "dark"])
@pytest.mark.parametrize(
    "destination,ru,en",
    [
        ("clipboard", "Текст скопирован в буфер", "Text copied to clipboard"),
        ("history", "Текст сохранён в истории", "Text saved to History"),
    ],
)
def test_overlay_delivery_destination(app, page, locale, theme, destination, ru, en):
    ui = app(
        "overlay",
        config={
            "overlay": {"form": "bead"},
            "auto_paste": True,
            "ui_language": locale,
            "theme": theme,
        },
    )
    overlay = page.get_by_test_id("overlay")
    for session, warning in [(1, False), (2, True)]:
        ui.emit("recording-started", session)
        expect(overlay).to_have_attribute("data-layout", "bead")
        ui.emit(
            "paste-done",
            {
                "session_id": session,
                "destination": destination,
                "length": None,
                "ai_processing": {"fallback": warning},
            },
        )
        expect(overlay).to_have_attribute("data-layout", "compact")
        expect(overlay).to_contain_text(ru if locale == "ru" else en)
        if warning:
            expect(overlay).to_contain_text("LLM")
        for incorrect in ["вставлен", "inserted", "pasted"]:
            expect(overlay).not_to_contain_text(incorrect)
        ui.emit("overlay-reset")


@pytest.mark.parametrize("locale", INTERFACE_LANGUAGES)
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_overlay_full_lifecycle_and_stale_events(app, page, locale, theme):
    ui = app("overlay", config={"ui_language": locale, "theme": theme})
    expect(page.locator("html")).to_have_attribute("lang", locale)
    overlay = page.get_by_test_id("overlay")
    expect(overlay).not_to_be_visible()
    ui.emit("recording-started", 10)
    expect(overlay).to_have_attribute("data-state", "recording")
    ui.emit("paste-done", {"session_id": 9, "length": 999})
    expect(overlay).to_have_attribute("data-state", "recording")
    ui.emit("recording-stopped", 10)
    expect(overlay).to_have_attribute("data-state", "processing")
    ui.emit("whisper-done", {"session_id": 10, "text": "Synthetic speech"})
    expect(overlay).to_have_attribute("data-state", "done")
    ui.emit("paste-done", {"session_id": 10, "length": 16})
    expect(overlay).to_have_attribute("data-state", "pasted")
    expected = interface_text(
        locale, "На вставку отправлено {p0} симв.", "Sent for paste: {p0} chars"
    )
    expect(overlay).to_contain_text(expected.format(p0=16))
    ui.emit("overlay-reset")
    expect(overlay).not_to_be_visible()
    ui.emit("recording-started", 11)
    expect(overlay).to_have_attribute("data-state", "recording")
    expect(overlay).not_to_contain_text("999")


@pytest.mark.parametrize("event", ["whisper-empty", "whisper-cancelled"])
def test_overlay_terminal_event_allows_next_recording(app, page, event):
    ui = app("overlay")
    ui.emit("recording-started", 1)
    ui.emit("recording-stopped", 1)
    ui.emit(event, 1)
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    ui.emit("overlay-state", {"state": "processing", "session_id": 1})
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    ui.emit("recording-started", 2)
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")


@pytest.mark.parametrize("event", ["whisper-failed", "paste-failed"])
def test_overlay_error_and_recovery(app, page, event):
    ui = app("overlay")
    ui.emit("recording-started", 1)
    ui.emit(event, {"session_id": 1, "message": "Synthetic pipeline failure"})
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "error")
    expect(page.get_by_test_id("overlay")).to_contain_text("Synthetic pipeline failure")
    ui.emit("recording-started", 2)
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")
    expect(page.get_by_test_id("overlay")).not_to_contain_text(
        "Synthetic pipeline failure"
    )


def test_background_load_failure_does_not_hide_active_capture(app, page):
    ui = app("overlay")
    ui.emit("recording-started", 19)
    page.evaluate("window.__sottoTest.emit('whisper-load-failed', {name:'tiny'})")
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")
    page.keyboard.press("Escape")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 19


def test_accepted_cancel_dismisses_processing_before_terminal_event(app, page):
    ui = app("overlay")
    ui.emit("recording-started", 19)
    ui.emit("recording-stopped", 19)
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-state", "processing")
    # The decoder can acknowledge cancellation while a native fragment is running.
    ui.queue("cancel_recording", {"result": True})
    page.keyboard.press("Escape")
    assert ui.calls("cancel_recording")[-1]["args"] == {"sessionId": 19}
    assert ui.calls("hide")[-1]["args"] == {"sessionId": 19, "entryId": None}
    ui.emit("overlay-reset")
    ui.emit("recording-started", 20)
    ui.emit("whisper-cancelled", 19)
    expect(overlay).to_have_attribute("data-state", "recording")


def test_late_cancel_response_never_hides_a_new_recording(app, page):
    ui = app("overlay")
    ui.emit("recording-started", 19)
    ui.queue("cancel_recording", {"hold": True})
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")
    page.keyboard.press("Escape")
    page.wait_for_function("window.__sottoTest.pending('cancel_recording')")
    ui.emit("whisper-cancelled", 19)
    ui.emit("recording-started", 20)
    before = len(ui.calls("hide"))
    ui.settle("cancel_recording", result=True)
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")
    assert len(ui.calls("hide")) == before


def test_overlay_escape_cancels_active_session(app, page):
    ui = app("overlay")
    ui.emit("recording-started", 42)
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")
    page.keyboard.press("Escape")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 42


def test_overlay_streaming_preview(app, page):
    ui = app("overlay")
    ui.emit("recording-started", 1)
    ui.emit("live-preview-armed", {"session_id": 1, "armed": True})
    ui.emit("transcription-delta", {"session_id": 1, "text": "Synthetic live preview"})
    expect(page.get_by_test_id("overlay")).to_contain_text("Synthetic live preview")
    ui.emit("transcription-delta", {"session_id": 1, "text": ""})
    expect(page.get_by_test_id("overlay")).not_to_contain_text("Synthetic live preview")
    ui.emit("transcription-delta", {"session_id": 1, "text": "Updated draft"})
    expect(page.get_by_test_id("overlay")).to_contain_text("Updated draft")
    ui.emit("recording-stopped", 1)
    expect(page.get_by_test_id("overlay")).not_to_contain_text("Updated draft")


@pytest.mark.parametrize("phase", ["recording", "processing", "loading", "done"])
def test_cold_overlay_cancels_the_recovered_session(app, page, phase):
    ui = app("overlay", overlay_state={"state": phase, "session_id": 78})
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", phase)
    page.keyboard.press("Escape")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 78


def test_cold_overlay_restores_delivery_and_warning(app, page):
    app(
        "overlay",
        config={"auto_paste": True},
        overlay_state={
            "session_id": 41,
            "state": "pasted",
            "destination": "history",
            "ai_processing": {"fallback": True},
        },
    )
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_contain_text("Текст сохранён в истории")
    expect(overlay).to_contain_text("Ошибка LLM")


def test_overlay_reports_failed_open_before_recording(app, page):
    ui = app("overlay")
    failure = {
        "start_failed": True,
        "session_id": 4,
        "message": "Synthetic device failure",
    }
    ui.emit("whisper-failed", failure)
    expect(page.get_by_test_id("overlay")).to_contain_text(failure["message"])
    ui.emit("recording-started", 5)
    ui.emit("whisper-failed", failure)
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")


def test_overlay_late_mount_reads_current_state(app, page):
    app("overlay", overlay_state="processing")
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "processing")


def test_overlay_audio_lifetime_and_reduced_motion(app, page):
    page.emulate_media(reduced_motion="reduce")
    ui = app("overlay")
    ui.emit("recording-started", 1)
    ui.emit("audio-level", {"level": 1})
    bars = page.locator(".overlay-waveform > span")
    expect(bars).to_have_count(settled_bar_count(page))
    expect(bars.last).to_have_css("transition-duration", "0s")
    # The newest reading takes the last place, so the trace fills at the
    # right edge of the pill and runs left from there.
    expect(bars.last).to_have_css("height", "26px")
    ui.emit("audio-level", {"level": -1})
    expect(bars.last).to_have_css("height", "5px")
    ui.emit("recording-stopped", 1)
    page.wait_for_function("window.__sottoTest.subscriptions['audio-level'] === 0")
    assert (
        page.locator(".overlay-shell").evaluate(
            "e => getComputedStyle(e, '::before').animationName"
        )
        == "none"
    )
    ui.emit("overlay-reset")
    ui.emit("recording-started", 2)
    expect(bars).to_have_count(settled_bar_count(page))
    ui.emit("audio-level", {"level": 0.25})
    expect(bars.last).to_have_css("height", "16px")


def test_bead_traces_the_voice_clockwise_from_the_top(app, page):
    ui = app("overlay", config={"overlay": {"form": "bead"}})
    ui.emit("recording-started", 1)
    ui.emit("audio-level", {"level": 1})
    # The newest reading is drawn at twelve o'clock, once a frame has painted it.
    expect(page.locator(".overlay-waveform--circular > span").last).to_have_css(
        "height", "12px"
    )
    newest = ring_mark(page)
    assert abs(newest["dx"]) < 2
    assert newest["dy"] < -8
    # The next one takes its place, so that reading moves on clockwise.
    ui.emit("audio-level", {"level": 0})
    expect(page.locator(".overlay-waveform--circular > span").last).to_have_css(
        "height", "3px"
    )
    moved = ring_mark(page)
    assert moved["dx"] > 1
    assert moved["dy"] < 0


def test_overlay_hides_timer_when_disabled(app, page):
    page.set_viewport_size({"width": 308, "height": 64})
    ui = app("overlay", config={"overlay": {"show_timer": False}})
    ui.emit("recording-started", 1)
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-timer", "off")
    expect(page.locator(".overlay-timer")).to_have_count(0)


def test_overlay_timer_stops_after_recording_and_reset(app, page):
    page.clock.install()
    ui = app("overlay")
    ui.emit("recording-started", 1)
    page.clock.run_for(2000)
    expect(page.locator(".overlay-timer")).to_have_text("00:02")
    ui.emit("recording-stopped", 1)
    page.clock.run_for(5000)
    expect(page.locator(".overlay-timer")).to_have_count(0)
    ui.emit("overlay-reset")
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    page.clock.run_for(5000)
    ui.emit("recording-started", 2)
    expect(page.locator(".overlay-timer")).to_have_text("00:00")


def test_mini_word_counter_tracks_retracted_draft(app, page):
    recipe = {"shell": "mini", "slots": {"start": "timer", "end": "words"}}
    ui = app("overlay", config={"overlay": {"recipe": recipe}})
    ui.emit("recording-started", 1)
    ui.emit("live-preview-armed", {"session_id": 1, "armed": True})
    counter = page.locator('[data-filled="words"] b')
    ui.emit("transcription-delta", {"session_id": 1, "text": "Two words"})
    expect(counter).to_have_text("2")
    ui.emit("transcription-delta", {"session_id": 1, "text": ""})
    expect(counter).to_have_text("0")


def test_glow_hides_placeholder_without_live_preview(app, page):
    page.set_viewport_size({"width": 400, "height": 112})
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    ui.emit("recording-started", 1)
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-layout", "glow")
    expect(page.locator(".overlay-preview")).to_have_count(0)
    expect(overlay).not_to_contain_text("Говорите")
    expect(page.locator(".overlay-beam")).to_have_count(1)


def test_glow_keeps_live_text_and_errors(app, page):
    page.set_viewport_size({"width": 400, "height": 112})
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    overlay = page.get_by_test_id("overlay")
    ui.emit("recording-started", 1)
    ui.emit("live-preview-armed", {"session_id": 1, "armed": True})
    ui.emit("transcription-delta", {"session_id": 1, "text": "Visible live draft"})
    expect(overlay).to_have_attribute("data-layout", "glow")
    expect(page.locator(".overlay-preview")).to_contain_text("Visible live draft")
    expect(page.locator(".overlay-beam")).to_have_count(1)
    expect(page.locator(".overlay-timer")).to_be_visible()
    ui.emit("whisper-failed", {"session_id": 1, "message": "Synthetic glow error"})
    expect(overlay).to_have_attribute("data-layout", "glow")
    expect(overlay).to_contain_text("Synthetic glow error")


def test_bead_suppresses_live_text_and_recovers_after_warning(app, page):
    ui = app("overlay", config={"overlay": {"form": "bead"}})
    overlay = page.get_by_test_id("overlay")
    ui.emit("recording-started", 1)
    ui.emit("live-preview-armed", {"session_id": 1, "armed": True})
    ui.emit("transcription-delta", {"session_id": 1, "text": "Hidden live draft"})
    expect(overlay).to_have_attribute("data-layout", "bead")
    expect(page.locator(".overlay-preview")).to_have_count(0)
    expect(page.locator(".overlay-timer")).to_have_count(0)
    ui.emit("recording-stopped", 1)
    expect(overlay).to_have_attribute("data-layout", "bead")
    ui.emit(
        "paste-done",
        {"session_id": 1, "length": 12, "ai_processing": {"fallback": True}},
    )
    expect(overlay).to_have_attribute("data-layout", "compact")
    expect(overlay).to_contain_text("Ошибка LLM")
    ui.emit("overlay-reset")
    ui.emit("recording-started", 2)
    expect(overlay).to_have_attribute("data-layout", "bead")
    expect(overlay).not_to_contain_text("Ошибка LLM")


@pytest.mark.parametrize(
    "form,viewport",
    [
        ("pill", {"width": 308, "height": 64}),
        ("glow", {"width": 400, "height": 112}),
        ("bead", {"width": 72, "height": 72}),
    ],
)
def test_overlay_close_hidden_until_hover(app, page, form, viewport):
    # Pad the page so (0, 0) sits outside `.overlay-shell`. The overlay root
    # fills the viewport, and a synthetic pointerleave is immediately followed
    # by a real pointerenter while the cursor is still over it.
    page.set_viewport_size(
        {"width": viewport["width"] + 80, "height": viewport["height"] + 80}
    )
    page.mouse.move(0, 0)
    ui = app("overlay", config={"overlay": {"form": form}})
    ui.emit("recording-started", 1)
    button = page.get_by_role("button", name="Отменить запись", exact=True)
    overlay = page.get_by_test_id("overlay")
    if form == "glow":
        expect(page.locator(".overlay-beam")).to_have_count(1)
    page.mouse.move(0, 0)
    expect(overlay).to_have_attribute("data-hovered", "false")
    expect(button).to_have_css("opacity", "0")
    page.locator(".overlay-shell").hover()
    expect(overlay).to_have_attribute("data-hovered", "true")
    expect(button).to_have_css("opacity", "1")
    button.click()
    expect(overlay).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 1


def test_overlay_close_shows_on_native_pointer_event(app, page):
    page.set_viewport_size({"width": 388, "height": 144})
    page.mouse.move(0, 0)
    ui = app("overlay")
    ui.emit("recording-started", 1)
    overlay = page.get_by_test_id("overlay")
    button = page.get_by_role("button", name="Отменить запись", exact=True)
    page.mouse.move(0, 0)
    expect(overlay).to_have_attribute("data-hovered", "false")
    expect(button).to_have_css("opacity", "0")
    native_pointer_inside(ui, page)
    expect(overlay).to_have_attribute("data-hovered", "true")
    expect(button).to_have_css("opacity", "1")


@pytest.mark.parametrize("state", ["recording", "loading", "processing", "done"])
def test_bead_hover_cancels_active_session(app, page, state):
    page.set_viewport_size({"width": 72, "height": 72})
    ui = app("overlay", config={"overlay": {"form": "bead"}})
    ui.emit("recording-started", 21)
    ui.emit("overlay-state", state)
    button = page.get_by_role("button", name="Отменить запись", exact=True)
    page.get_by_test_id("overlay").hover()
    expect(button).to_have_css("opacity", "1")
    button.click()
    expect(page.get_by_test_id("overlay")).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 21


@pytest.mark.parametrize(
    "answer", [{"result": False}, {"error": "Synthetic cancel failure"}]
)
def test_bead_failed_cancel_releases_button_and_allows_next_session(app, page, answer):
    ui = app("overlay", config={"overlay": {"form": "bead"}})
    ui.emit("recording-started", 1)
    ui.queue("cancel_recording", answer)
    button = page.get_by_role("button", name="Отменить запись", exact=True)
    page.get_by_test_id("overlay").hover()
    button.click()
    expect(button).to_be_enabled()
    page.wait_for_function(
        "window.__sottoTest.calls.filter(c => c.command === 'hide').length >= 2"
    )
    ui.emit("overlay-reset")
    ui.emit("recording-started", 2)
    page.get_by_test_id("overlay").hover()
    button.click()
    expect(page.get_by_test_id("overlay")).not_to_be_visible()


def test_overlay_config_event_wins_over_slow_initial_read(app, page):
    ui = app("overlay", responses={"get_config": [{"hold": True}, {"hold": True}]})
    ui.emit(
        "config-updated",
        {"ui_language": "en", "overlay": {"form": "bead", "size": "l"}},
    )
    ui.settle("get_config", result={"ui_language": "ru", "overlay": {"form": "pill"}})
    ui.emit("recording-started", 1)
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-layout", "bead")
    expect(overlay).to_have_attribute("data-size", "l")
    expect(
        page.get_by_role("button", name="Cancel recording", exact=True)
    ).to_have_count(1)


def test_processing_label_stays_while_only_counter_is_delayed(app, page):
    page.clock.install()
    ui = app("overlay")
    ui.emit("recording-started", 1)
    ui.emit("recording-stopped", 1)
    label = page.locator(".overlay-progress > span").first
    expect(label).to_have_text("Обрабатываю")
    label.evaluate("e => e.dataset.identity = 'preserved'")
    ui.emit("whisper-done", {"session_id": 1})
    page.clock.run_for(200)
    expect(label).to_have_attribute("data-identity", "preserved")
    expect(page.locator(".overlay-counter")).to_have_count(0)
    page.clock.run_for(2000)
    expect(page.locator(".overlay-counter")).to_contain_text("2")


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["light", "dark"])
def test_pill_processing_is_centred(app, page, locale, theme):
    page.set_viewport_size({"width": 308, "height": 64})
    ui = app("overlay", config={"ui_language": locale, "theme": theme})
    ui.emit("recording-started", 8)
    ui.emit("recording-stopped", 8)
    ui.emit("whisper-done", {"session_id": 8, "text": "Synthetic speech"})
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "done")
    progress = page.locator(".overlay-progress")
    expect(progress).to_be_visible()
    page.wait_for_timeout(250)  # Wait for the grid's 200 ms size transition.
    surface = page.locator(".overlay-surface").bounding_box()
    bounds = progress.bounding_box()
    assert (
        abs(bounds["x"] + bounds["width"] / 2 - surface["x"] - surface["width"] / 2) < 1
    )


def test_native_pointer_leave_overrides_stale_css_hover(app, page):
    page.set_viewport_size({"width": 388, "height": 144})
    ui = app("overlay")
    ui.emit("recording-started", 1)
    shell = page.locator(".overlay-shell")
    shell.hover()
    button = page.get_by_role("button", name="Отменить запись", exact=True)
    expect(button).to_have_css("opacity", "1")
    # WKWebView can keep :hover after the native window has moved/hidden.
    ui.emit("overlay-pointer", None)
    expect(button).to_have_css("opacity", "0")
    ui.emit("overlay-reset")
    page.mouse.move(0, 0)
    ui.emit("recording-started", 2)
    expect(button).to_have_css("opacity", "0")
    native_pointer_inside(ui, page)
    expect(button).to_have_css("opacity", "1")


@pytest.mark.parametrize(
    "size,width,height", [("s", 280, 60), ("m", 308, 64), ("l", 360, 72)]
)
@pytest.mark.parametrize("timer", [False, True])
def test_pill_cancel_overlays_waveform_without_shifting_bars(
    app, page, size, width, height, timer, output_path
):
    page.set_viewport_size({"width": width + 80, "height": height + 80})
    page.mouse.move(0, 0)
    ui = app(
        "overlay",
        config={"overlay": {"form": "pill", "size": size, "show_timer": timer}},
    )
    ui.emit("recording-started", 1)
    page.locator(".overlay-shell").evaluate(
        "(el, width) => el.style.maxWidth = `${width}px`", width
    )
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-hovered", "false")
    expect(page.locator(".overlay-shell")).to_have_css("transform", "none")
    wave = page.locator(".overlay-waveform")
    bars = wave.locator("span")
    bounds = wave.bounding_box()
    first, last = bars.first.bounding_box(), bars.last.bounding_box()
    assert abs(first["x"] - bounds["x"]) < 1
    assert abs(last["x"] + last["width"] - bounds["x"] - bounds["width"]) < 1
    # The count follows the width, so the bars keep their spacing instead of
    # being stretched apart over whatever room the row has.
    assert bars.count() == settled_bar_count(page)
    widest_pitch = wave.evaluate(
        "el => { const xs = [...el.children].map(b => b.getBoundingClientRect().x);"
        " return Math.max(...xs.slice(1).map((x, i) => x - xs[i])); }"
    )
    assert widest_pitch <= BAR_PITCH + 1
    if not timer:
        row = page.locator(".overlay-row").bounding_box()
        assert abs(bounds["width"] - row["width"]) < 1
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(path=str(Path(output_path) / "waveform.png"))
    page.locator(".overlay-shell").hover()
    cancel = page.get_by_role("button", name="Отменить запись", exact=True)
    expect(cancel).to_have_css("opacity", "1")
    page.wait_for_timeout(250)
    hovered, button = wave.bounding_box(), cancel.bounding_box()
    assert hovered == bounds
    assert bars.first.bounding_box() == first
    assert bars.last.bounding_box() == last
    assert button["x"] < hovered["x"] + hovered["width"]
    page.screenshot(path=str(Path(output_path) / "waveform-hover.png"))
    page.mouse.move(0, 0)
    cancel.focus()
    expect(cancel).to_have_css("opacity", "1")
    page.wait_for_timeout(250)
    assert wave.bounding_box() == bounds
    cancel.click()
    expect(overlay).not_to_be_visible()
    assert ui.calls("cancel_recording")[-1]["args"]["sessionId"] == 1


@pytest.mark.parametrize(
    "size,width,height", [("s", 360, 100), ("m", 400, 112), ("l", 440, 124)]
)
@pytest.mark.parametrize("reduced", [False, True])
def test_original_glow_colors_and_full_width_processing(
    app, page, output_path, size, width, height, reduced
):
    page.set_viewport_size({"width": width, "height": height})
    page.emulate_media(reduced_motion="reduce" if reduced else "no-preference")
    page.clock.install()
    ui = app(
        "overlay",
        config={
            "overlay": {
                "form": "glow",
                "size": size,
                "palette": "graphite",
                "show_timer": False,
            }
        },
    )
    beam = page.locator(".overlay-beam")
    shots = Path(output_path)
    shots.mkdir(parents=True, exist_ok=True)
    for session in [1, 2]:
        ui.emit("recording-started", session)
        expect(beam).to_be_visible()
        ui.emit("audio-level", {"level": 0.85})
        page.clock.run_for(800)
        for pseudo in ["::before", None]:
            layer = beam if pseudo else beam.locator('[data-voice-beam-warp="inner"]')
            assert "radial-gradient" in layer.evaluate(
                "(el, pseudo) => getComputedStyle(el, pseudo).backgroundImage", pseudo
            )
        page.screenshot(path=str(shots / f"recording-{session}.png"))
        ui.emit("recording-stopped", session)
        expect(beam).to_have_attribute("data-processing", "")
        page.clock.run_for(3000)
        centers = []
        for frame in range(16):
            page.clock.run_for(200)
            center = beam.evaluate("""el => {
                const id = el.dataset.voiceBeam, s = el.style;
                return .5 + parseFloat(s.getPropertyValue(`--vb-cx-${id}`)) * parseFloat(s.getPropertyValue(`--vb-w-${id}`)) / el.clientWidth;
            }""")
            centers.append(center)
            if frame in [0, 4, 8]:
                page.screenshot(path=str(shots / f"processing-{session}-{frame}.png"))
        if reduced:
            assert max(centers) - min(centers) < 0.001
        else:
            assert min(centers) < 0.15 and max(centers) > 0.85, centers
        assert min(centers) > 0.04 and max(centers) < 0.96, centers
        ui.emit("overlay-reset")
        expect(beam).to_have_count(0)


@pytest.mark.parametrize(
    "command,label",
    [
        ("copy_history_entry", "Копировать"),
        ("open_history_entry", "Открыть в истории"),
    ],
)
def test_late_answer_action_cannot_hide_new_recording(app, page, command, label):
    ui = app("overlay")
    ui.emit("overlay-state", {"state": "late", "entry_id": 41})
    ui.queue(command, {"hold": True})
    before = len(ui.calls("hide"))
    page.get_by_role("button", name=label, exact=True).click()
    page.wait_for_function("c => window.__sottoTest.pending(c)", arg=command)
    assert len(ui.calls("hide")) == before
    ui.emit("recording-started", 42)
    expect(page.get_by_test_id("overlay")).to_have_attribute("data-state", "recording")
    ui.settle(command, result=True)
    assert len(ui.calls("hide")) == before


def test_background_load_failure_keeps_late_answer_dismissible(app, page):
    ui = app("overlay")
    ui.emit("overlay-state", {"state": "late", "entry_id": 41})
    overlay = page.get_by_test_id("overlay")
    expect(overlay).to_have_attribute("data-state", "late")
    page.evaluate("window.__sottoTest.emit('whisper-load-failed', {name:'tiny'})")
    expect(overlay).to_have_attribute("data-state", "late")
    page.keyboard.press("Escape")
    assert ui.calls("hide")[-1]["args"] == {"entryId": 41, "sessionId": None}


def test_late_answer_waits_for_successful_copy(app, page):
    ui = app("overlay")
    ui.emit("overlay-state", {"state": "late", "entry_id": 41})
    button = page.get_by_role("button", name="Копировать", exact=True)
    expect(button).to_be_visible()
    before = len(ui.calls("hide"))
    for success in [False, True]:
        ui.queue("copy_history_entry", {"hold": True})
        button.click()
        page.wait_for_function("window.__sottoTest.pending('copy_history_entry')")
        assert len(ui.calls("hide")) == before
        if not success:
            ui.settle("copy_history_entry", error="Synthetic clipboard failure")
            assert len(ui.calls("hide")) == before
        else:
            ui.settle("copy_history_entry", result=True)
            page.wait_for_function(
                "n => window.__sottoTest.calls.filter(c => c.command === 'hide').length > n",
                arg=before,
            )

    assert ui.calls("hide")[-1]["args"] == {"entryId": 41, "sessionId": None}


def test_overlay_late_answer_note_copies_and_opens_the_entry(app, page):
    ui = app("overlay")
    overlay = page.get_by_test_id("overlay")
    for action, command, entry_id in [
        ("Копировать", "copy_history_entry", 7),
        ("Открыть в истории", "open_history_entry", 8),
    ]:
        ui.emit("overlay-state", {"state": "late", "entry_id": entry_id})
        # Another late answer cannot retarget the visible notification.
        page.evaluate("window.__sottoTest.emit('llm-late-answer', {entry_id: 999})")
        expect(overlay).to_have_attribute("data-state", "late")
        expect(overlay).to_contain_text("LLM ответила позже — результат в истории")
        page.get_by_role("button", name=action, exact=True).click()
        # The harness `hide` is a no-op, so the call is what can be checked.
        page.wait_for_function(
            "c => window.__sottoTest.calls.some(x => x.command === c)", arg=command
        )
        assert ui.calls(command)[-1]["args"]["id"] == entry_id


def test_paste_note_says_a_late_answer_is_still_coming(app, page):
    ui = app("overlay")
    ui.emit("recording-started", 3)
    ui.emit("whisper-done", {"session_id": 3, "text": "Synthetic speech"})
    ui.emit(
        "paste-done",
        {
            "session_id": 3,
            "length": 16,
            "ai_processing": {
                "fallback": True,
                "skipped_reason": "provider_timeout",
                "late_pending": True,
            },
        },
    )
    expect(page.get_by_test_id("overlay")).to_contain_text(
        "LLM не успела. Поздний ответ сохранится в истории"
    )


def test_pixel_pill_listens_circles_and_sheds_its_lit_pixels(app, page):
    page.clock.install(time="2026-01-01T00:00:00Z")
    recipe = {"shell": "pill", "slots": {"edge": "level"}, "draw": {"level": "dither"}}
    ui = app("overlay", config={"overlay": {"size": "s", "recipe": recipe}})
    ui.emit("recording-started", 19)
    canvas = page.locator("canvas.ovs-pill-highlight")
    expect(canvas).to_be_visible()
    pixels = """el => {
      const rgba = el.getContext('2d').getImageData(0, 0, el.width, el.height).data;
      let lit = 0, y = 0;
      for (let i = 3; i < rgba.length; i += 4) {
        if (rgba[i] > 28) { lit++; y += Math.floor(i / 4 / el.width); }
      }
      return { lit, y: y / Math.max(1, lit) };
    }"""
    page.clock.pause_at("2026-01-01T00:01:00Z")
    ui.emit("audio-level", {"level": 0})
    quiet = canvas.evaluate(pixels)["lit"]
    for _ in range(4):
        ui.emit("audio-level", {"level": 1})
    page.clock.run_for(112)
    assert canvas.evaluate(pixels)["lit"] > quiet * 1.4
    ui.emit("recording-stopped", 19)
    # Freeze the sweep at the upper edge before releasing its pixels.
    for _ in range(40):
        page.clock.run_for(80)
        if canvas.evaluate(f"(el) => ({pixels})(el).y < el.height * .4"):
            break
    else:
        pytest.fail("The processing highlight never reached the upper edge")
    ui.emit("paste-done", {"session_id": 19, "length": 16})
    start = canvas.evaluate(pixels)
    assert start["lit"] > 0
    # Sample mid-fall even when the CI runner stalls between browser calls.
    page.clock.run_for(576)
    falling = canvas.evaluate(pixels)
    assert falling["lit"] > 0 and falling["y"] > start["y"] + 3
    page.clock.run_for(448)
    assert canvas.evaluate(pixels)["lit"] == 0


def test_listening_stays_on_lower_edge_and_rotation_keeps_the_tail_attached(app, page):
    ui = app(
        "overlay",
        config={
            "overlay": {
                "size": "s",
                "recipe": {
                    "shell": "pill",
                    "slots": {"edge": "level"},
                    "draw": {"level": "dither"},
                },
            }
        },
    )
    ui.emit("recording-started", 21)
    canvas = page.locator("canvas.ovs-pill-highlight")
    expect(canvas).to_be_visible()
    regions = """el => {
      const w = el.width, h = el.height;
      const data = el.getContext('2d').getImageData(0, 0, w, h).data;
      let upperEdge = 0, interior = 0, bottom = 0;
      for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
        if (data[(y*w+x)*4+3] < 28) continue;
        if (y < h*.32 && x > w*.18 && x < w*.82) upperEdge++;
        if (y >= h*.65) bottom++;
        if (x > w*.22 && x < w*.78 && y > h*.27 && y < h*.73) interior++;
      }
      return {upperEdge, interior, bottom};
    }"""
    for _ in range(10):
        ui.emit("audio-level", {"level": 1})
        page.wait_for_timeout(40)
        assert canvas.evaluate(regions)["upperEdge"] == 0
    assert canvas.evaluate(regions)["bottom"] > 10
    ui.emit("recording-stopped", 21)
    # Wait for the 0.9 s handoff from the taller listening wave into the steady perimeter sweep.
    page.wait_for_timeout(950)
    # Sample a whole lap, including the upper edge where loose pixels would fall inside.
    for _ in range(26):
        page.wait_for_timeout(95)
        assert canvas.evaluate(regions)["interior"] == 0


def assert_no_pixel_fall(ui, canvas, session_id):
    # A later Playwright round trip can miss a stale first frame.
    canvas.evaluate("""el => {
        const scene = el.closest('.ovs');
        const observer = new MutationObserver(() => {
            if (scene.dataset.phase !== 'pasted') return;
            observer.disconnect();
            const pixels = el.getContext('2d').getImageData(0, 0, el.width, el.height);
            el.firstPasteFrameClear = !pixels.data.some(Boolean);
        });
        observer.observe(scene, { attributes: true, attributeFilter: ['data-phase'] });
    }""")
    ui.emit("paste-done", {"session_id": session_id, "length": 1})
    expect(canvas).to_have_js_property("firstPasteFrameClear", True)


def test_pixel_pill_reduced_motion_holds_the_edge_and_skips_the_fall(app, page):
    ui = app(
        "overlay",
        config={
            "overlay": {
                "recipe": {
                    "shell": "pill",
                    "slots": {"edge": "level"},
                    "draw": {"level": "dither"},
                }
            }
        },
    )
    ui.emit("recording-started", 20)
    ui.emit("recording-stopped", 20)
    canvas = page.locator("canvas.ovs-pill-highlight")
    expect(canvas).to_be_visible()
    page.emulate_media(reduced_motion="reduce")
    page.wait_for_timeout(70)
    frame = canvas.evaluate("el => el.toDataURL()")
    page.wait_for_timeout(120)
    assert canvas.evaluate("el => el.toDataURL()") == frame
    assert_no_pixel_fall(ui, canvas, 20)


def test_pixel_mini_stays_compact_on_error_and_crumbles_red_pixels(app, page):
    recipe = {
        "shell": "mini",
        "slots": {"start": "timer", "edge": "level"},
        "draw": {"level": "dither"},
    }
    ui = app("overlay", config={"overlay": {"size": "s", "recipe": recipe}})
    ui.emit("recording-started", 22)
    shell = page.locator(".ovs-shell")
    before_width = shell.evaluate("el => el.offsetWidth")
    ui.emit(
        "whisper-failed",
        {"session_id": 22, "message": "Very long technical failure message"},
    )
    expect(page.locator(".ovs")).to_have_attribute("data-phase", "error")
    assert shell.evaluate("el => el.offsetWidth") == before_width
    expect(page.locator(".ovs-lbl--err")).to_have_text("Ошибка")
    canvas = page.locator("canvas.ovs-pill-highlight")
    expect(canvas).to_have_attribute("data-error", "1")
    page.wait_for_function(
        "el => !el.getContext('2d').getImageData(0,0,el.width,el.height).data.some(Boolean)",
        arg=canvas.element_handle(),
    )


def test_pixel_quiet_motion_skips_pasted_fall(app, page):
    recipe = {
        "shell": "pill",
        "slots": {"edge": "level"},
        "draw": {"level": "dither"},
        "motion": "quiet",
    }
    ui = app("overlay", config={"overlay": {"size": "s", "recipe": recipe}})
    ui.emit("recording-started", 23)
    ui.emit("recording-stopped", 23)
    canvas = page.locator("canvas.ovs-pill-highlight")
    expect(canvas).to_be_visible()
    assert_no_pixel_fall(ui, canvas, 23)
