import re
from datetime import datetime, timedelta
from itertools import pairwise
from pathlib import Path

import pytest
from playwright.sync_api import expect
from variants import variants


def heatmap_rgba(page):
    return page.locator(".heatmap-cell").evaluate_all("""cells => {
        const canvas = document.createElement('canvas');
        canvas.width = canvas.height = 1;
        const context = canvas.getContext('2d');
        return [cells[0], ...cells.slice(-4)].map(cell => {
            context.clearRect(0, 0, 1, 1);
            context.fillStyle = getComputedStyle(cell).backgroundColor;
            context.fillRect(0, 0, 1, 1);
            return [...context.getImageData(0, 0, 1, 1).data];
        });
    }""")


def contrast(first, second):
    def luminance(rgb):
        channels = [value / 255 for value in rgb[:3]]
        linear = [
            value / 12.92 if value <= 0.04045 else ((value + 0.055) / 1.055) ** 2.4
            for value in channels
        ]
        return sum(
            value * weight for value, weight in zip(linear, [0.2126, 0.7152, 0.0722])
        )

    a, b = luminance(first), luminance(second)
    return (max(a, b) + 0.05) / (min(a, b) + 0.05)


def test_update_current_error_retry(app, page):
    ui = app()
    ui.nav("info")
    expect(
        page.get_by_text("Установлена последняя версия.", exact=True)
    ).to_be_visible()
    ui.queue("check_update", {"error": "Synthetic update failure"})
    page.get_by_role("button", name="Проверить обновления", exact=True).click()
    expect(page.get_by_text("Synthetic update failure", exact=False)).to_be_visible()
    page.get_by_role("button", name="Проверить обновления", exact=True).click()
    expect(
        page.get_by_text("Установлена последняя версия.", exact=True)
    ).to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "de"])
def test_update_available_and_install_failure(app, page, locale):
    ui = app(config={"ui_language": locale})
    german = locale == "de"
    ui.nav("info")
    expect(
        page.get_by_text(
            "Die neueste Version ist installiert."
            if german
            else "Установлена последняя версия.",
            exact=True,
        )
    ).to_be_visible()
    ui.queue(
        "check_update",
        {
            "result": {
                "available": True,
                "current_version": "0.0.5",
                "version": "0.0.6",
                "notes": "Synthetic release notes",
            }
        },
    )
    page.get_by_role(
        "button",
        name="Nach Updates suchen" if german else "Проверить обновления",
        exact=True,
    ).click()
    expect(page.get_by_text("Synthetic release notes", exact=True)).to_be_visible()
    ui.queue("install_update", {"hold": True})
    page.get_by_role(
        "button",
        name="Aktualisieren auf 0.0.6" if german else "Обновить до 0.0.6",
        exact=True,
    ).click()
    expect(
        page.get_by_role(
            "button",
            name="Betaversionen erhalten" if german else "Получать бета-сборки",
            exact=True,
        )
    ).to_be_disabled()
    progress = {"downloaded": 2**20}
    ui.emit("update-download-progress", progress)
    expect(
        page.get_by_text("1,0 MB heruntergeladen" if german else "Скачано 1,0 МБ.")
    ).to_be_visible()
    ui.emit("update-download-progress", {**progress, "total": 2**21})
    expect(
        page.get_by_text("1,0 MB von 2,0 MB" if german else "1,0 МБ из 2,0 МБ")
    ).to_be_visible()
    ui.settle("install_update", error="Synthetic signature failure")
    expect(page.get_by_text("Synthetic signature failure", exact=False)).to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_beta_preference_defaults_off_and_persists_with_keyboard(
    app, page, locale, theme, output_path
):
    ui = app(config={"ui_language": locale, "theme": theme})
    ui.nav("info")
    label = "Получать бета-сборки" if locale == "ru" else "Receive beta builds"
    toggle = page.get_by_role("button", name=label, exact=True)
    expect(toggle).to_have_attribute("aria-pressed", "false")
    toggle.focus()
    expect(toggle).to_be_focused()
    page.keyboard.press("Space")
    ui.saved("receive_beta_updates", True)
    expect(toggle).to_have_attribute("aria-pressed", "true")
    page.reload()
    ui.nav("info")
    expect(toggle).to_have_attribute("aria-pressed", "true")
    toggle.focus()
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(
        path=str(Path(output_path) / "beta-updates.png"), animations="disabled"
    )
    toggle.click()
    ui.saved("receive_beta_updates", False)
    expect(toggle).to_have_attribute("aria-pressed", "false")


def test_disabling_beta_clears_the_available_beta_and_checks_stable(app, page):
    ui = app()
    ui.nav("info")
    ui.queue(
        "check_update",
        {
            "result": {
                "available": True,
                "current_version": "0.2.0",
                "version": "0.2.1-beta.1",
            }
        },
    )
    toggle = page.get_by_role("button", name="Получать бета-сборки", exact=True)
    toggle.click()
    expect(
        page.get_by_role("button", name="Обновить до 0.2.1-beta.1", exact=True)
    ).to_be_visible()
    toggle.click()
    ui.saved("receive_beta_updates", False)
    expect(
        page.get_by_role("button", name="Обновить до 0.2.1-beta.1", exact=True)
    ).not_to_be_visible()
    expect(
        page.get_by_text("Установлена последняя версия.", exact=True)
    ).to_be_visible()


def test_beta_save_failure_leaves_stable_selected_and_can_retry(app, page):
    ui = app()
    ui.nav("info")
    ui.queue("save_config", {"error": "Synthetic channel save failure"})
    toggle = page.get_by_role("button", name="Получать бета-сборки", exact=True)
    toggle.click()
    # The reason is shown on the updates card, next to the switch, not in the
    # window banner.
    expect(
        page.get_by_text("Synthetic channel save failure", exact=False)
    ).to_have_count(1)
    expect(
        page.get_by_role("alert").filter(has_text="Synthetic channel save failure")
    ).to_have_count(0)
    expect(toggle).to_have_attribute("aria-pressed", "false")
    expect(toggle).to_be_enabled()
    toggle.click()
    ui.saved("receive_beta_updates", True)
    expect(toggle).to_have_attribute("aria-pressed", "true")


def test_late_beta_check_cannot_restore_an_update_after_opt_out(app, page):
    ui = app(config={"receive_beta_updates": True})
    ui.nav("info")
    expect(
        page.get_by_text("Установлена последняя версия.", exact=True)
    ).to_be_visible()
    ui.queue("check_update", {"hold": True})
    page.get_by_role("button", name="Проверить обновления", exact=True).click()
    page.get_by_role("button", name="Получать бета-сборки", exact=True).click()
    ui.saved("receive_beta_updates", False)
    expect(
        page.get_by_text("Установлена последняя версия.", exact=True)
    ).to_be_visible()
    ui.settle(
        "check_update",
        result={
            "available": True,
            "current_version": "0.2.0",
            "version": "0.2.1-beta.1",
        },
    )
    expect(
        page.get_by_role("button", name="Обновить до 0.2.1-beta.1", exact=True)
    ).not_to_be_visible()
    expect(
        page.get_by_text("Установлена последняя версия.", exact=True)
    ).to_be_visible()


def test_clear_logs_confirmation_cancel_and_apply(app, page):
    ui = app()
    ui.nav("info")
    page.get_by_role("button", name="Очистить логи", exact=True).click()
    dialog = page.get_by_role("alertdialog")
    expect(dialog.get_by_role("button", name="Отмена", exact=True)).to_be_focused()
    page.keyboard.press("Escape")
    expect(dialog).not_to_be_visible()
    assert not ui.calls("clear_logs")
    page.get_by_role("button", name="Очистить логи", exact=True).click()
    dialog.get_by_role("button", name="Очистить", exact=True).click()
    expect(page.get_by_text("0 КБ", exact=True)).to_be_visible()


def test_stats_periods_and_refresh(app, page):
    ui = app(stats={"total_transcriptions": 1234, "total_characters": 5678})
    ui.nav("stats")
    page.get_by_role("button", name="Всё время", exact=True).click()
    expect(page.get_by_test_id("page-stats")).to_contain_text(re.compile(r"1\s*234"))
    for period in ["Неделя", "Месяц", "Год"]:
        button = page.get_by_role("button", name=period, exact=True)
        button.click()
        expect(button).to_have_attribute("aria-pressed", "true")
    next_stats = {**ui.state()["stats"], "total_transcriptions": 4321}
    ui.queue("get_stats", {"result": next_stats})
    page.get_by_role("button", name="Обновить", exact=True).click()
    page.get_by_role("button", name="Всё время", exact=True).click()
    expect(page.get_by_test_id("page-stats")).to_contain_text(re.compile(r"4\s*321"))


@pytest.mark.parametrize("locale", ["ru", "en", "pt-BR", "zh-Hant"])
def test_heatmap_weekdays_follow_actual_dates(app, page, locale):
    ui = app(config={"ui_language": locale})
    region = ui.nav("stats")
    expect(page.locator("html")).to_have_attribute("lang", locale)
    duration = {"ru": "30 дней", "en": "30 days", "pt-BR": "30 dias", "zh-Hant": "30天"}
    expect(region).to_contain_text(duration[locale])
    cells = region.locator(".heatmap-week").first.locator(".heatmap-cell")
    expect(cells).to_have_count(7)
    for row in [0, 2, 4]:
        day = cells.nth(row).evaluate(
            """(cell, row) => {
          const date = new Date();
          date.setDate(date.getDate() - 83 + row);
          return new Intl.DateTimeFormat(document.documentElement.lang, {weekday: 'short'}).format(date);
        }""",
            row,
        )
        expect(
            region.get_by_test_id("heatmap-weekdays").locator("span").nth(row)
        ).to_have_text(day)


@pytest.mark.parametrize("theme", ["light", "dark"])
def test_heatmap_levels_remain_distinct_for_interface_colors(
    app, page, theme, output_path
):
    today = datetime.now().astimezone().date()
    accents = [
        "#ffffff",
        "#000000",
        "#f2e14a",
        "#102040",
        "#ff00ff",
        "#e68a3d",
        "#3463d8",
    ]
    ui = app(
        config={"theme": theme, "ui_accent": accents[0]},
        stats={
            "daily_history": [
                {
                    "date": (today - timedelta(days=3 - index)).isoformat(),
                    "count": index + 1,
                }
                for index in range(4)
            ]
        },
    )
    region = ui.nav("stats")
    config = ui.state()["config"]
    with variants(output_path) as check:
        for accent in accents:
            with check(accent):
                if accent != accents[0]:
                    ui.emit("config-updated", {**config, "ui_accent": accent})
                expect(page.locator("html")).to_have_css("--accent", accent)
                expect(region.locator(".heatmap-cell")).to_have_count(84)
                check_heatmap_contrast(page, theme, accent)
                if (theme, accent) in {
                    ("light", "#ffffff"),
                    ("dark", "#000000"),
                    ("light", "#f2e14a"),
                    ("dark", "#102040"),
                }:
                    region.locator(".stats-bottom .chart-card").first.screenshot(
                        path=str(Path(output_path) / f"heatmap-{accent[1:]}.png"),
                        animations="disabled",
                    )


def check_heatmap_contrast(page, theme, accent):
    colors = heatmap_rgba(page)
    assert all(color[3] == 255 for color in colors)
    ratios = [contrast(colors[0], color) for color in colors[1:]]
    assert ratios[0] >= 1.25, (theme, accent, colors, ratios)
    assert ratios[-1] >= 4.0, (theme, accent, colors, ratios)
    assert all(second > first + 0.15 for first, second in pairwise(ratios)), (
        theme,
        accent,
        colors,
        ratios,
    )


@pytest.mark.parametrize("theme", ["light", "dark"])
def test_heatmap_updates_with_interface_color(app, page, theme):
    today = datetime.now().astimezone().date()
    ui = app(
        config={"theme": theme, "ui_accent": "#e68a3d"},
        stats={"daily_history": [{"date": today.isoformat(), "count": 4}]},
    )
    ui.nav("stats")
    before = heatmap_rgba(page)
    ui.emit("config-updated", {**ui.state()["config"], "ui_accent": "#5b8def"})
    expect(page.locator("html")).to_have_css("--accent", "#5b8def")
    after = heatmap_rgba(page)
    assert after[0] == before[0]
    assert after[-1] != before[-1]
    assert contrast(after[0], after[-1]) >= 4.0


def test_paste_test_waits_before_pasting_and_reports_dispatch(app, page):
    # The countdown is the whole point of the control: pasting on the click
    # itself would deliver the text into this settings window.
    ui = app()
    ui.nav("info")
    ui.queue(
        "test_paste",
        {
            "result": "Команда вставки отправлена. Проверьте, появился ли в поле текст «Тест вставки Sotto — 1»."
        },
    )
    button = page.get_by_test_id("paste-test")
    button.focus()
    button.press("Enter")
    expect(button).to_be_disabled()
    assert not ui.calls("test_paste")
    expect(page.get_by_test_id("paste-test-result")).to_contain_text(
        "Проверьте, появился ли в поле текст", timeout=10_000
    )
    assert len(ui.calls("test_paste")) == 1
    expect(button).to_be_enabled()


def test_paste_test_shows_the_failure_reason(app, page):
    ui = app()
    ui.nav("info")
    ui.queue("test_paste", {"error": "Paste FAILED: all paste strategies failed"})
    page.get_by_test_id("paste-test").click()
    expect(page.get_by_test_id("paste-test-result")).to_contain_text(
        "all paste strategies failed", timeout=10_000
    )
    expect(page.get_by_test_id("paste-test")).to_be_enabled()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_stats_silence_estimate_and_legacy_fallback(
    app, page, locale, theme, output_path
):
    page.set_viewport_size({"width": 1000, "height": 710})
    today = datetime.now().astimezone().date().isoformat()
    ui = app(
        config={"ui_language": locale, "theme": theme, "typing_speed_cpm": 240},
        stats={
            "total_transcriptions": 16,
            "total_characters": 1133,
            "total_audio_seconds": 399,
            "total_processing_seconds": 19,
            "total_excluded_silence_seconds": 180,
            "total_speech_timed_transcriptions": 15,
            "daily_history": [
                {
                    "date": today,
                    "count": 16,
                    "chars": 1133,
                    "audio_seconds": 399,
                    "processing_seconds": 19,
                    "excluded_silence_seconds": 180,
                    "speech_timed_count": 15,
                }
            ],
        },
    )
    region = ui.nav("stats")
    label = "Оценка экономии" if locale == "ru" else "Estimated savings"
    card = region.locator(".stat").filter(has=page.get_by_text(label, exact=True))
    expect(card.locator(".stat__value")).to_have_text(
        "1 м" if locale == "ru" else "1 m"
    )
    expect(card.locator(".stat__sub")).to_have_text(
        "паузы учтены частично" if locale == "ru" else "pauses partially accounted for"
    )
    page.mouse.move(0, 0)
    card.locator(".hint").focus()
    expect(
        page.locator(".hint-bubble").filter(
            has_text="Из аудио исключено:" if locale == "ru" else "Excluded from audio:"
        )
    ).to_contain_text("короткими паузами" if locale == "ru" else "short pauses")
    assert region.evaluate("e => e.scrollWidth - e.clientWidth") <= 1
    Path(output_path).mkdir(parents=True, exist_ok=True)
    page.screenshot(
        path=str(Path(output_path) / "stats-silence.png"), animations="disabled"
    )
    page.keyboard.press("Escape")
    for period in (
        ["Неделя", "Год", "Всё время"]
        if locale == "ru"
        else ["Week", "Year", "All time"]
    ):
        page.get_by_role("button", name=period, exact=True).click()
        expect(card.locator(".stat__value")).to_have_text(
            "1 м" if locale == "ru" else "1 m"
        )
    # A refresh from an older backend has no silence fields: retain the old estimate.
    legacy = {**ui.state()["stats"]}
    legacy.pop("total_excluded_silence_seconds")
    legacy.pop("total_speech_timed_transcriptions")
    ui.queue("get_stats", {"result": legacy})
    page.get_by_role(
        "button", name="Обновить" if locale == "ru" else "Refresh", exact=True
    ).click()
    expect(card.locator(".stat__value")).to_have_text(
        "-2 м" if locale == "ru" else "-2 m"
    )


def test_stats_no_detection_and_empty_period(app, page):
    ui = app(
        stats={
            "total_transcriptions": 1,
            "total_characters": 40,
            "total_audio_seconds": 15,
            "total_processing_seconds": 1,
            "total_excluded_silence_seconds": 0,
            "total_speech_timed_transcriptions": 0,
            "daily_history": [],
        }
    )
    ui.nav("stats")
    card = page.locator(".stat").filter(
        has=page.get_by_text("Оценка экономии", exact=True)
    )
    expect(card.locator(".stat__value")).to_have_text("0 м")
    expect(
        page.get_by_text("Записей без оценки пауз:", exact=False)
    ).not_to_be_visible()

    page.get_by_role("button", name="Всё время", exact=True).click()
    # A small negative estimate should round to 0, never '-0'.
    expect(card.locator(".stat__value")).to_have_text("0 м")
    expect(
        page.get_by_text("Записей без оценки пауз:", exact=False)
    ).not_to_be_visible()


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("timed", [0, 1, 501])
def test_stats_hint_explains_measurement_coverage(app, page, locale, timed):
    ui = app(
        config={"ui_language": locale},
        stats={
            "total_transcriptions": 501,
            "total_speech_timed_transcriptions": timed,
            "total_audio_seconds": 1000,
            "total_excluded_silence_seconds": 10 if timed else 0,
            "daily_history": [],
        },
    )
    ui.nav("stats")
    page.get_by_role(
        "button", name="Всё время" if locale == "ru" else "All time", exact=True
    ).click()
    card = page.locator(".stat").filter(
        has=page.get_by_text(
            "Оценка экономии" if locale == "ru" else "Estimated savings", exact=True
        )
    )
    expected = {
        0: ("минус аудио и обработка", "minus audio and processing"),
        1: ("паузы учтены частично", "pauses partially accounted for"),
        501: ("без длительных пауз", "excluding long pauses"),
    }[timed][locale == "en"]
    expect(card.locator(".stat__sub")).to_have_text(expected)
    card.locator(".hint").focus()
    hint = page.locator(".hint-bubble")
    if timed == 0:
        expect(hint).to_contain_text(
            "Замеров речи за этот период нет"
            if locale == "ru"
            else "No speech measurements for this period"
        )
        expect(hint).not_to_contain_text(
            "Из аудио исключено" if locale == "ru" else "Excluded from audio"
        )
    elif timed == 1:
        expect(hint).to_contain_text("1 из 501" if locale == "ru" else "1 of 501")
    else:
        expect(hint).to_contain_text(
            "Длинные паузы исключаются"
            if locale == "ru"
            else "Long pauses are excluded"
        )


@pytest.mark.parametrize("locale", ["ru", "en"])
@pytest.mark.parametrize("theme", ["dark", "light"])
def test_stats_smooth_timing_chart(app, page, locale, theme, output_path):
    page.set_viewport_size({"width": 1000, "height": 710})
    today = datetime.now().astimezone().date()
    stt = [
        1,
        0,
        0,
        1,
        0,
        0,
        17,
        4,
        10,
        13,
        4,
        1,
        4,
        12,
        4,
        2,
        5,
        4,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        12,
        5,
        4,
        0,
    ]
    llm = [
        2,
        0,
        0,
        9,
        0,
        0,
        76,
        23,
        49,
        44,
        32,
        7,
        50,
        70,
        21,
        34,
        39,
        36,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        81,
        19,
        36,
        0,
    ]
    ui = app(
        config={"ui_language": locale, "theme": theme},
        stats={
            "daily_history": [
                {
                    "date": (today - timedelta(days=29 - i)).isoformat(),
                    "count": 1,
                    "chars": 100,
                    "speech_timed_count": 1,
                    "whisper_seconds": stt[i],
                    "llm_seconds": llm[i],
                }
                for i in range(30)
            ],
        },
    )
    region = ui.nav("stats")
    chart = region.get_by_role(
        "img", name="Время этапа по дням" if locale == "ru" else "Stage time per day"
    )
    chart.scroll_into_view_if_needed()
    curves = chart.locator('path[fill="none"]')
    expect(curves).to_have_count(2)
    # Inspect the actual SVG geometry in both engines, including gradient resolution.
    geometry = chart.evaluate("""svg => [...svg.querySelectorAll('path[fill="none"]')].map(path => ({
        length: path.getTotalLength(), bounds: {y: path.getBBox().y, height: path.getBBox().height},
        dash: getComputedStyle(path).strokeDasharray,
    }))""")
    for curve in geometry:
        assert curve["length"] > 100
        assert curve["bounds"]["y"] >= 9.99
        assert curve["bounds"]["y"] + curve["bounds"]["height"] <= 100.01
        assert curve["dash"] == "none"
    assert chart.evaluate("""svg => [...svg.querySelectorAll('path[fill^="url"]')].every(path => {
        const id = path.getAttribute('fill').slice(5, -1);
        return svg.querySelectorAll('linearGradient').length === 2 && document.getElementById(id);
    })""")
    Path(output_path).mkdir(parents=True, exist_ok=True)
    region.locator(".chart-card").first.screenshot(
        path=str(Path(output_path) / "timing-chart.png")
    )
    for label in ["Неделя", "Год"] if locale == "ru" else ["Week", "Year"]:
        page.get_by_role("button", name=label, exact=True).click()
        expect(chart).to_be_visible()
    ui.queue("get_stats", {"result": {**ui.state()["stats"], "daily_history": []}})
    page.get_by_role(
        "button", name="Обновить" if locale == "ru" else "Refresh", exact=True
    ).click()
    expect(curves.first).to_have_attribute(
        "d",
        re.compile(
            r"^M0\.0000,100\.0000(?: C[\d.]+,100\.0000 [\d.]+,100\.0000 [\d.]+,100\.0000)+$"
        ),
    )
    assert chart.evaluate("""svg => [...svg.querySelectorAll('path[fill="none"]')].every(path => {
        const box = path.getBBox(); return Math.abs(box.y-100)<0.001 && box.height<0.001;
    })""")
