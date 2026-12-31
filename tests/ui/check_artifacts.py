"""Exercise the real Playwright recorder on a synthetic, offline page."""

import os
import sys
from pathlib import Path
from xml.etree import ElementTree
from zipfile import ZipFile

# Capture the real browser cache path before pytester overrides HOME on POSIX.
_DEFAULT_BROWSERS_PATH = os.environ.get("PLAYWRIGHT_BROWSERS_PATH") or (
    str(
        Path.home()
        / (
            "Library/Caches/ms-playwright"
            if sys.platform == "darwin"
            else ".cache/ms-playwright"
        )
    )
    if sys.platform != "win32"
    else None
)


def test_failure_artifacts(pytester, monkeypatch, browser_name):
    if _DEFAULT_BROWSERS_PATH:
        monkeypatch.setenv("PLAYWRIGHT_BROWSERS_PATH", _DEFAULT_BROWSERS_PATH)
    root = Path(__file__).parent
    pytester.makeconftest((root / "conftest.py").read_text(encoding="utf-8"))
    pytester.makepyfile("""
        import pytest

        @pytest.fixture
        def app(page, request):
            page.set_content("<button>Check</button>")
            if request.node.name.startswith("test_setup_error"):
                pytest.fail("setup error")
            yield page
            if request.node.name.startswith("test_teardown_error"):
                pytest.fail("teardown error")

        def test_clean(app, output_path):
            from pathlib import Path
            Path(output_path).mkdir(parents=True, exist_ok=True)
            app.screenshot(path=Path(output_path) / "layout.png")

        def test_setup_error(app): pass
        def test_call_error(app): pytest.fail("call error")
        def test_teardown_error(app): pass
        def test_last(app): pytest.fail("last error")
    """)
    run = pytester.runpytest_subprocess(
        "--browser",
        browser_name,
        "--output=artifacts",
        "--tracing=retain-on-failure",
        "--screenshot=only-on-failure",
        "--junitxml=report.xml",
    )
    run.assert_outcomes(passed=2, failed=2, errors=2)
    cases = ElementTree.parse(pytester.path / "report.xml").findall(".//testcase")
    assert len(cases) == 5
    for case in cases:
        files = {
            entry.attrib["name"]: pytester.path / entry.attrib["value"]
            for entry in case.findall("properties/property")
        }
        if case.attrib["name"].startswith("test_clean"):
            assert not files
            continue
        with ZipFile(files["playwright_trace"]) as trace:
            assert trace.read("trace.trace")
        assert files["playwright_screenshot"].read_bytes().startswith(b"\x89PNG")
    assert len(list((pytester.path / "artifacts").rglob("layout.png"))) == 1
