"""Report related checks that intentionally share one browser session."""

import json
import time
from contextlib import contextmanager
from pathlib import Path

from playwright.sync_api import Error as PlaywrightError


@contextmanager
def variants(output_path):
    """Run every variant and fail the parent test before Playwright saves traces."""
    results = []
    failures = []

    @contextmanager
    def check(name):
        start = time.monotonic()
        result = {"name": name, "outcome": "interrupted"}
        results.append(result)
        try:
            yield
        except (AssertionError, PlaywrightError) as error:
            error.add_note(f"UI variant: {name}")
            failures.append(error)
            result["outcome"] = "failed"
        else:
            result["outcome"] = "passed"
        finally:
            result["seconds"] = round(time.monotonic() - start, 3)

    try:
        yield check
    except Exception as error:
        if failures:
            raise ExceptionGroup("Failed UI variants", [*failures, error]) from None
        raise
    finally:
        path = Path(output_path) / "variants.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            json.dumps(results, indent=2, ensure_ascii=False), encoding="utf-8"
        )
    if failures:
        raise ExceptionGroup("Failed UI variants", failures)
