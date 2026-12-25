"""Observable idle-work regressions, not native CPU or frame-time benchmarks."""

import re

import pytest
from playwright.sync_api import expect

BEAM_RECIPE = {
    "shell": "card",
    "slots": {"edge": "level", "footL": "timer"},
    "draw": {"level": "beam"},
    "processing": {"draw": "matrix"},
}


def observe_preview_work(page):
    page.add_init_script("""(() => {
      const work = window.__previewWork = { frames: 0, intervals: 0, beamWrites: 0 };
      const pendingFrames = window.__previewPendingFrames = new Set();
      window.__previewWorkAt = performance.now();
      const record = key => { work[key]++; window.__previewWorkAt = performance.now(); };
      const frame = window.requestAnimationFrame;
      window.requestAnimationFrame = callback => {
        const id = frame.call(window, now => {
          pendingFrames.delete(id);
          record('frames');
          callback(now);
        });
        pendingFrames.add(id);
        return id;
      };
      const cancelFrame = window.cancelAnimationFrame;
      window.cancelAnimationFrame = id => {
        pendingFrames.delete(id);
        return cancelFrame.call(window, id);
      };
      const interval = window.setInterval;
      window.setInterval = (callback, delay, ...args) => interval.call(window,
        typeof callback === 'function' ? (...values) => {
          record('intervals');
          callback(...values);
        } : callback, delay, ...args);
      const setProperty = CSSStyleDeclaration.prototype.setProperty;
      CSSStyleDeclaration.prototype.setProperty = function (name, ...args) {
        if (name.startsWith('--vb-')) record('beamWrites');
        return setProperty.call(this, name, ...args);
      };
    })();""")


def preview_work(page):
    before = page.evaluate("({...window.__previewWork})")
    # Count recurring work after settling; no assertion depends on machine speed.
    page.wait_for_timeout(250)
    after = page.evaluate("({...window.__previewWork})")
    return {key: after[key] - before[key] for key in before}


def expect_animated_preview(page):
    # Require new frames and paint writes, not cumulative work from mounting or
    # a short fixed sample that can land before a throttled browser resumes.
    before = page.evaluate("({...window.__previewWork})")
    page.wait_for_function(
        "before => window.__previewWork.frames >= before.frames + 3 && "
        "window.__previewWork.beamWrites >= before.beamWrites + 100",
        arg=before,
        polling=50,
        timeout=10000,
    )


def expect_idle_preview(page):
    # A throttled browser can deliver the final 600 ms settling frame late.
    # Quiet counters alone can miss a queued frame: require its delivery or
    # cancellation, then a quiet period and exactly zero further work.
    page.wait_for_function(
        "() => window.__previewPendingFrames.size === 0 && "
        "performance.now() - window.__previewWorkAt >= 750",
        polling=50,
        timeout=10000,
    )
    assert preview_work(page) == {"frames": 0, "intervals": 0, "beamWrites": 0}


def open_editor(page):
    page.get_by_test_id("overlay-disclosure").locator("summary").click()
    page.get_by_role("button", name="Открыть конструктор", exact=True).click()
    editor = page.get_by_test_id("overlay-editor")
    expect(editor).to_be_visible()
    return editor


@pytest.mark.source_modules
def test_collapsed_settings_do_not_load_glow_and_open_thumbnails_stay_idle(app, page):
    observe_preview_work(page)
    requests = []
    page.on("request", lambda request: requests.append(request.url))
    app()
    disclosure = page.get_by_test_id("overlay-disclosure")
    expect(disclosure).not_to_have_attribute("open", "")
    expect(page.locator("[data-voice-beam]")).to_have_count(0)
    expect_idle_preview(page)
    assert not any("/OverlayGlow" in url for url in requests)

    for _ in range(2):
        disclosure.locator("summary").click()
        beam = disclosure.locator("[data-voice-beam]")
        expect(beam).to_be_visible()
        page.wait_for_function("""() => {
          const canvas = document.querySelector('[data-voice-beam-band]');
          return canvas && canvas.width > 0 && canvas.height > 0;
        }""")
        expect_idle_preview(page)
        disclosure.locator("summary").click()
        expect(beam).to_have_count(0)
        expect_idle_preview(page)


@pytest.mark.parametrize("processing", [False, True])
def test_constructor_pauses_on_native_blur_and_resumes_without_losing_recipe(
    app, page, processing
):
    observe_preview_work(page)
    ui = app(config={"overlay": {"recipe": BEAM_RECIPE}})
    editor = open_editor(page)
    if processing:
        editor.locator(".ove-phases").get_by_role(
            "button", name="Обработка", exact=True
        ).click()
    expect(editor.locator(".ove-stage [data-voice-beam]")).to_be_visible()
    expect_animated_preview(page)
    recipe = ui.state()["config"]["overlay"]["recipe"]

    ui.emit("tauri://blur")
    assert page.evaluate("document.visibilityState") == "visible"
    expect_idle_preview(page)
    # Pausing the drawing must preserve the constructor's interactive targets.
    expect(editor.locator(".ove-stage button[data-cancel]")).to_have_count(1)
    assert ui.state()["config"]["overlay"]["recipe"] == recipe

    ui.emit("tauri://focus")
    expect(editor.locator(".ove-stage .ovs")).not_to_have_class(
        re.compile(r".*ovs--still.*")
    )
    expect_animated_preview(page)
    assert ui.state()["config"]["overlay"]["recipe"] == recipe


@pytest.mark.parametrize(
    "seed", [{"window_visible": False}, {"window_minimized": True}]
)
def test_constructor_stays_idle_when_native_window_is_hidden(app, page, seed):
    observe_preview_work(page)
    app(config={"overlay": {"recipe": BEAM_RECIPE}}, **seed)
    open_editor(page)
    assert page.evaluate("document.visibilityState") == "visible"
    expect_idle_preview(page)


@pytest.mark.parametrize("recipe", [False, True])
def test_unfocused_real_overlay_keeps_animating_and_stops_after_reset(
    app, page, recipe
):
    observe_preview_work(page)
    ui = app(
        "overlay",
        window_focused=False,
        config={"overlay": {"recipe": BEAM_RECIPE} if recipe else {"form": "glow"}},
    )
    ui.emit("recording-started", 42)
    expect(page.locator("[data-voice-beam]")).to_be_visible()
    ui.emit("audio-level", {"level": 0.7})
    expect_animated_preview(page)
    ui.emit("overlay-reset")
    expect(page.locator("[data-voice-beam]")).to_have_count(0)
    expect_idle_preview(page)


@pytest.mark.parametrize("form", ["pill", "bead"])
def test_active_bars_keep_their_glow_without_per_bar_blur(app, page, form):
    ui = app("overlay", config={"overlay": {"form": form}})
    ui.emit("recording-started", 42)
    ui.emit("audio-level", {"level": 1})
    bar = page.locator(".overlay-waveform > span").last
    expect(bar).to_have_attribute("data-active", "true")
    expect(bar).to_have_css("height", "26px" if form == "pill" else "12px")
    layers = bar.evaluate("""bar => [null, '::before', '::after'].map(pseudo => {
        const style = getComputedStyle(bar, pseudo);
        return [style.boxShadow, style.filter, style.backgroundImage];
    })""")
    assert all(shadow == "none" and "blur(" not in fx for shadow, fx, _ in layers)
    assert any("radial-gradient" in background for _, _, background in layers)
    halo = """bar => {
        const style = getComputedStyle(bar, '::before');
        return [style.backgroundImage, style.backgroundSize];
    }"""
    image, loud = bar.evaluate(halo)
    ui.emit("audio-level", {"level": 0.25})
    expect(bar).to_have_css("height", "16px" if form == "pill" else "7.5px")
    same_image, quiet = bar.evaluate(halo)
    assert same_image == image
    assert quiet != loud
    ui.emit("audio-level", {"level": 0})
    expect(bar).to_have_attribute("data-active", "false")


@pytest.mark.parametrize("form", ["pill", "bead"])
def test_settled_waveform_sleeps_during_silence_and_wakes_on_speech(app, page, form):
    observe_preview_work(page)
    ui = app("overlay", config={"overlay": {"form": form, "show_timer": False}})
    ui.emit("recording-started", 42)
    bars = page.locator(".overlay-waveform > span")
    expect(bars.last).to_be_visible()
    ui.emit("audio-level", {"level": 1})
    expect(bars.last).to_have_attribute("data-active", "true")
    page.evaluate("""() => {
        const count = document.querySelectorAll('.overlay-waveform > span').length;
        for (let i = 0; i < count; i++) window.__sottoTest.emit('audio-level', {level: 0});
    }""")
    expect(bars.last).to_have_attribute("data-active", "false")
    expect_idle_preview(page)
    before = page.evaluate("window.__previewWork.frames")
    ui.emit("audio-level", {"level": 0})
    page.wait_for_timeout(150)
    assert page.evaluate("window.__previewWork.frames") == before
    ui.emit("audio-level", {"level": 1})
    expect(bars.last).to_have_attribute("data-active", "true")


def test_pill_clears_peak_after_limit_timer_shrinks_waveform(app, page):
    observe_preview_work(page)
    page.set_viewport_size({"width": 310, "height": 56})
    page.emulate_media(reduced_motion="reduce")
    ui = app("overlay", config={"overlay": {"form": "pill", "show_timer": False}})
    ui.emit("recording-started", 42)
    bars = page.locator(".overlay-waveform > span")
    expect(bars.last).to_be_visible()
    silence = """bars => {
        for (const _ of bars) window.__sottoTest.emit('audio-level', {level: 0});
    }"""
    bars.evaluate_all(silence)
    expect_idle_preview(page)
    ui.emit("audio-level", {"level": 1})
    expect(bars.last).to_have_css("height", "26px")
    # Let the animation stop so the resize paints the peak before the next sample.
    expect_idle_preview(page)
    count = bars.count()
    ui.emit("recording-limit", {"session_id": 42, "remaining_seconds": 15})
    page.wait_for_function(
        "n => document.querySelectorAll('.overlay-waveform > span').length < n",
        arg=count,
    )
    expect(bars.last).to_have_attribute("data-active", "true")
    bars.evaluate_all(silence)
    active = page.locator('.overlay-waveform > span[data-active="true"]')
    expect(active).to_have_count(0)
    expect(bars.last).to_have_css("height", "5px")


def test_reduced_motion_glow_responds_without_animating_distortion(app, page):
    page.emulate_media(reduced_motion="reduce")
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    ui.emit("recording-started", 42)
    beam = page.locator("[data-voice-beam]")
    expect(beam).to_be_visible()
    ui.emit("audio-level", {"level": 0.8})
    page.wait_for_function("""() => {
        const el = document.querySelector('[data-voice-beam]');
        return parseFloat(el.style.getPropertyValue('--vb-bh-' + el.dataset.voiceBeam)) > 1;
    }""")
    expect(beam.locator("[data-voice-beam-warp]:visible")).to_have_count(0)


def test_glow_keeps_the_rim_separate_and_groups_bloom_on_chromium(
    app, page, browser_name
):
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    ui.emit("recording-started", 42)
    beam = page.locator("[data-voice-beam]")
    expect(beam).to_be_visible()
    ui.emit("audio-level", {"level": 1})
    expect(beam.locator("[data-voice-beam-warp]:visible")).to_have_count(2)
    layers = beam.evaluate("""el => [
        getComputedStyle(el, '::after'), getComputedStyle(el, '::before'),
        getComputedStyle(el.querySelector('[data-voice-beam-warp="inner"]')),
        getComputedStyle(el.querySelector('[data-voice-beam-bloom]')),
        getComputedStyle(el.querySelector('[data-voice-beam-warp="bloom"]'))
    ].map(style => style.willChange)""")
    assert layers[:3] == ["transform"] * 3
    assert layers[3:] == ["transform" if browser_name == "webkit" else "auto"] * 2


def test_glow_only_paints_distortion_when_the_band_reaches_the_card(app, page):
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    ui.emit("recording-started", 42)
    beam = page.locator("[data-voice-beam]")
    expect(beam).to_be_visible()
    layers = beam.locator("[data-voice-beam-warp]:visible")
    expect(layers).to_have_count(0)
    ui.emit("audio-level", {"level": 1})
    expect(layers).to_have_count(2)
    ui.emit("audio-level", {"level": 0})
    expect(layers).to_have_count(0)
    ui.emit("audio-level", {"level": 1})
    expect(layers).to_have_count(2)


def test_glow_batches_blurred_strokes(app, page):
    page.add_init_script("""(() => {
        const ctx = CanvasRenderingContext2D.prototype;
        const gradient = ctx.createLinearGradient;
        window.bandGradients = 0;
        ctx.createLinearGradient = function(...args) {
            if (this.canvas.hasAttribute('data-voice-beam-band')) window.bandGradients++;
            return gradient.apply(this, args);
        };
        const clear = ctx.clearRect;
        ctx.clearRect = function(...args) {
            if (this.canvas.hasAttribute('data-voice-beam-band')) {
                window.bandFrames.push(0);
            }
            return clear.apply(this, args);
        };
        window.bandFrames = [];
        for (const name of ['stroke', 'drawImage']) {
            const draw = ctx[name];
            ctx[name] = function(...args) {
                if (this.canvas.hasAttribute('data-voice-beam-band') &&
                    this.filter?.includes('blur(')) {
                    window.bandFrames[window.bandFrames.length - 1]++;
                }
                return draw.apply(this, args);
            };
        }
    })()""")
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    ui.emit("recording-started", 42)
    beam = page.locator("[data-voice-beam]")
    expect(beam).to_be_visible()
    ui.emit("audio-level", {"level": 0.8})
    warp = beam.locator('[data-voice-beam-warp="inner"]')
    # Silent frames can accumulate before the first audio event.
    expect(warp).to_have_css("clip-path", re.compile(r"^path\("))
    clip = warp.evaluate("el => getComputedStyle(el).clipPath")
    gradients = page.evaluate("window.bandGradients")
    assert 0 < gradients <= 4
    ui.emit("audio-level", {"level": 0.3})
    frames = page.evaluate("window.bandFrames.length")
    page.wait_for_function("start => window.bandFrames.length >= start + 5", arg=frames)
    assert page.evaluate("window.bandGradients") == gradients
    assert warp.evaluate("el => getComputedStyle(el).clipPath") != clip
    beam.evaluate("el => el.style.width = '280px'")
    page.wait_for_function("count => window.bandGradients > count", arg=gradients)
    if page.evaluate("'filter' in CanvasRenderingContext2D.prototype"):
        assert 0 < page.evaluate("Math.max(...window.bandFrames)") <= 5
    else:
        expect(page.locator("[data-voice-beam-band-halo]")).to_be_visible()


def test_glow_recovers_full_cadence_after_slow_start(app, page):
    ui = app("overlay", config={"overlay": {"form": "glow"}})
    page.evaluate("""() => {
        const queue = new Map();
        let id = 0, now = 100;
        window.requestAnimationFrame = cb => { queue.set(++id, cb); return id; };
        window.cancelAnimationFrame = key => queue.delete(key);
        window.advanceFrames = (count, ms) => {
            const beam = document.querySelector('[data-voice-beam]');
            let changes = 0;
            for (let i = 0; i < count; i++) {
                const previous = beam.getAttribute('style');
                const pending = Array.from(queue.values());
                queue.clear();
                now += ms;
                pending.forEach(cb => cb(now));
                if (beam.getAttribute('style') !== previous) changes++;
            }
            return changes;
        };
    }""")
    ui.emit("recording-started", 42)
    expect(page.locator("[data-voice-beam]")).to_be_visible()
    ui.emit("audio-level", {"level": 0.8})
    page.evaluate("advanceFrames(25, 30)")
    assert 4 <= page.evaluate("advanceFrames(10, 30)") <= 6
    page.evaluate("advanceFrames(30, 1000 / 60)")
    assert page.evaluate("advanceFrames(30, 1000 / 60)") >= 29
