"""Verify the actual pytest collection without launching any browsers."""

import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


def collect(output, *args):
    result = subprocess.run(
        [
            sys.executable,
            "-m",
            "pytest",
            "--collect-only",
            "-q",
            "--color=no",
            "--output",
            output,
            *args,
        ],
        cwd=Path(__file__).parent,
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    )
    return [line for line in result.stdout.splitlines() if ".py::" in line]


if __name__ == "__main__":
    with TemporaryDirectory() as output:
        full = collect(output)
        separate = {
            "test_readme_overlay_demo.py",
            "test_readme_screenshots.py",
            "test_site_browser.py",
        }
        explicit = collect(output, *sorted(separate))
        assert {case.split("::")[0] for case in explicit} == separate
        assert not any(case.split("::")[0] in separate for case in full)
        first = collect(output, "--ui-shard=1")
        second = collect(output, "--ui-shard=2")
        assert first and second and not set(first).intersection(second)
        assert sorted(first + second) == sorted(full)
        dev = collect(output, "--ui-mode=dev")
        bundled = collect(output, "--ui-mode=dev", "--ui-bundled")
        assert dev == bundled, (
            "Bundled dev must collect the same cases in the same order"
        )
        print(f"Verified {len(explicit)} separately invoked site and README cases.")
        print(f"Verified {len(first)} + {len(second)} = {len(full)} test cases.")
        print(f"Both dev modes collected the same {len(dev)} cases.")
