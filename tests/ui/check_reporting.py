"""Exercise CI reporting on synthetic tests, without a browser or app server."""

import json
from pathlib import Path

import pytest


@pytest.fixture
def suite(pytester):
    root = Path(__file__).parent
    pytester.makeconftest((root / "conftest.py").read_text(encoding="utf-8"))
    pytester.makepyfile(variants=(root / "variants.py").read_text(encoding="utf-8"))
    return pytester


def test_strict_skips(suite):
    suite.makepyfile("""
        import pytest

        @pytest.mark.ui_target(platform="macos")
        def test_macos(): pass

        @pytest.mark.skip(reason="disabled")
        def test_disabled(): pass

        def test_runtime(): pytest.skip("missing data")

        @pytest.mark.ui_target(platform="macso")
        def test_typo(): pass

        @pytest.mark.ui_target(platform="windows")
        @pytest.mark.ui_target(mode="dev")
        def test_stacked(): pass
    """)
    run = suite.runpytest_subprocess(
        "--strict-ui", "--ui-build-platform=windows", "-n1"
    )
    run.assert_outcomes(skipped=1, errors=3, failed=1)
    run.stdout.fnmatch_lines(
        ["*Invalid ui_target*macso*", "*Specify one ui_target condition*"]
    )
    assert run.ret == pytest.ExitCode.TESTS_FAILED


def test_collection_skip(suite):
    suite.makepyfile("""
        import pytest
        pytest.skip("missing dependency", allow_module_level=True)
    """)
    run = suite.runpytest_subprocess("--strict-ui")
    run.stdout.fnmatch_lines(["*Unexpected UI skip*missing dependency*"])
    assert run.ret == pytest.ExitCode.INTERRUPTED


def test_failed_variants_do_not_hide_later_results(suite):
    suite.makepyfile("""
        from variants import variants

        def test_group(output_path):
            with variants(output_path) as check:
                for name in ("first", "second", "third"):
                    with check(name):
                        assert name == "second"
    """)
    run = suite.runpytest_subprocess("--strict-ui", "--output=artifacts", "-n1")
    run.assert_outcomes(failed=1)
    run.stdout.fnmatch_lines(["*UI variant: first*", "*UI variant: third*"])
    (report,) = (suite.path / "artifacts").rglob("variants.json")
    rows = json.loads(report.read_text(encoding="utf-8"))
    assert [(row["name"], row["outcome"]) for row in rows] == [
        ("first", "failed"),
        ("second", "passed"),
        ("third", "failed"),
    ]


def test_outer_error_keeps_earlier_variant_failures(suite):
    suite.makepyfile("""
        from variants import variants

        def test_group(output_path):
            with variants(output_path) as check:
                with check("first"):
                    assert False, "first failed"
                raise RuntimeError("outer failure")
    """)
    run = suite.runpytest_subprocess("--strict-ui", "--output=artifacts", "-n1")
    run.assert_outcomes(failed=1)
    run.stdout.fnmatch_lines(["*UI variant: first*", "*outer failure*"])
    (report,) = (suite.path / "artifacts").rglob("variants.json")
    rows = json.loads(report.read_text(encoding="utf-8"))
    assert [(row["name"], row["outcome"]) for row in rows] == [("first", "failed")]
