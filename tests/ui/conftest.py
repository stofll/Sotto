"""Browser-only UI tests. Never launch Tauri or access application data."""

import json
import os
import re
import secrets
import shutil
import socket
import subprocess
import sys
import time
from contextlib import ExitStack, contextmanager
from fnmatch import fnmatch
from functools import cache
from pathlib import Path
from urllib.request import urlopen

import pytest
from filelock import FileLock
from playwright.sync_api import Page, expect
from playwright.sync_api import TimeoutError as PlaywrightTimeoutError

ROOT = Path(__file__).resolve().parents[2]
LOCALE_DIR = ROOT / "desktop/src/i18n/locales"
INTERFACE_LANGUAGES = ["ru", "en", *sorted(p.stem for p in LOCALE_DIR.glob("*.json"))]


def interface_text(locale, key, english):
    if locale == "ru":
        return key
    if locale == "en":
        return english
    return json.loads((LOCALE_DIR / f"{locale}.json").read_text(encoding="utf-8"))[key]


UI_TARGETS = {
    "mode": ("production", "dev"),
    "platform": ("windows", "macos"),
    "exclude_browser": ("chromium", "webkit"),
}

# These suites have dedicated commands. Explicit file paths still collect them.
collect_ignore = [
    "test_readme_overlay_demo.py",
    "test_readme_screenshots.py",
    "test_site_browser.py",
]


def pytest_addoption(parser):
    parser.addoption(
        "--strict-ui",
        action="store_true",
        help="Fail on skips other than declared browser, platform or build exclusions.",
    )
    parser.addoption(
        "--ui-shard",
        choices=["all", "1", "2"],
        default="all",
        help="Run the full selection or one of its two complementary halves.",
    )
    parser.addoption(
        "--ui-mode",
        choices=UI_TARGETS["mode"],
        default="production",
        help="Test a fresh release build (default) or Vite's development server.",
    )
    parser.addoption(
        "--ui-bundled",
        action="store_true",
        help="Bundle application modules in dev, except when testing source requests.",
    )
    parser.addoption(
        "--ui-build-platform",
        choices=UI_TARGETS["platform"],
        default="windows",
        help="Tauri frontend target platform for the build or dev server; "
        "does not emulate native OS behavior.",
    )


class _OtherTarget(pytest.skip.Exception):
    """The test belongs to a different cell of the browser matrix."""


def pytest_runtest_setup(item):
    targets = list(item.iter_markers("ui_target"))
    if not targets:
        return
    # A typo or contradictory filters could otherwise skip every CI configuration.
    if len(targets) != 1 or targets[0].args or len(targets[0].kwargs) != 1:
        pytest.fail("Specify one ui_target condition")
    ((key, value),) = targets[0].kwargs.items()
    if value not in UI_TARGETS.get(key, ()):
        pytest.fail(f"Invalid ui_target: {key}={value}")
    if key == "exclude_browser":
        if item.callspec.params["browser_name"] == value:
            raise _OtherTarget(f"Unsupported by Playwright {value}")
    else:
        option = "--ui-mode" if key == "mode" else "--ui-build-platform"
        if item.config.getoption(option) != value:
            raise _OtherTarget(f"Requires {key} {value}")


def reject_skip(report, config):
    if report.skipped and config.getoption("--strict-ui"):
        report.outcome = "failed"
        report.longrepr = f"Unexpected UI skip: {report.longrepr}"


@pytest.hookimpl(wrapper=True, tryfirst=True)
def pytest_runtest_makereport(item, call):
    report = yield
    if not (call.excinfo and isinstance(call.excinfo.value, _OtherTarget)):
        reject_skip(report, item.config)
    return report


@pytest.hookimpl(wrapper=True)
def pytest_make_collect_report(collector):
    report = yield
    reject_skip(report, collector.config)
    return report


@pytest.hookimpl(trylast=True)
def pytest_collection_modifyitems(config, items):
    shard = config.getoption("--ui-shard")
    if shard == "all":
        return
    # Adjacent cases usually share the same expensive browser interaction.
    # Stripe those cases across runners, then let xdist group each half by file.
    start = int(shard) - 1
    config.hook.pytest_deselected(items=items[1 - start :: 2])
    items[:] = items[start::2]


def pytest_configure(config):
    if config.getoption("--ui-bundled") and config.getoption("--ui-mode") != "dev":
        raise pytest.UsageError("--ui-bundled requires --ui-mode dev")
    worker = getattr(config, "workerinput", None)
    if worker is not None:
        # pytest-playwright clears --output at session start; each worker needs
        # its own directory so one cannot erase another's traces or screenshots.
        config.option.output = str(
            Path(config.getoption("--output")) / worker["workerid"]
        )


# The sidebar group each tab lives in; a collapsed group hides its tabs.
NAV_GROUPS = {
    "settings": "core",
    "models": "core",
    "text": "processing",
    "ai": "processing",
    "integrations": "integrations",
    "history": "data",
    "stats": "data",
    "info": "help",
}


def _free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def _serving(process, url, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if process.poll() is not None:
            return False
        try:
            with urlopen(url, timeout=1) as response:
                if response.status == 200:
                    return True
        except OSError:
            time.sleep(0.1)
    return False


def _stop(process):
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def shared_build(tmp_path_factory, name, build):
    """Run `build(out_dir)` once per test run and return `out_dir`.

    xdist workers share the parent of their base temp directories, so the first
    worker builds there and the others wait for its result instead of repeating
    the same minified build.
    """
    if "PYTEST_XDIST_WORKER" not in os.environ:
        out = tmp_path_factory.mktemp(name) / "dist"
        build(out)
        return out
    root = tmp_path_factory.getbasetemp().parent / name
    out = root / "dist"
    with FileLock(f"{root}.lock"):
        if not (root / "complete").exists():
            # A failed attempt by another worker is rebuilt, not reused.
            shutil.rmtree(root, ignore_errors=True)
            build(out)
            (root / "complete").touch()
    return out


def vite_build(out, args=(), env=None):
    subprocess.run(
        ["bun", "node_modules/vite/bin/vite.js", "build", *args, "--outDir", str(out)],
        cwd=ROOT / "desktop",
        env=env,
        check=True,
    )


def build_env(pytestconfig=None):
    env = dict(os.environ)
    # A developer's debug environment must not silently disable minification.
    env.pop("TAURI_ENV_DEBUG", None)
    if pytestconfig is not None:
        platform = pytestconfig.getoption("--ui-build-platform")
        env["TAURI_ENV_PLATFORM"] = "darwin" if platform == "macos" else platform
    return env


@contextmanager
def _vite_server(work, args, pytestconfig, *, env=None, log_prefix="vite"):
    env = dict(os.environ if env is None else env)
    # Dev servers sharing a dependency cache, with each other or with a running
    # `bun run dev`, swap optimized dependencies under one another (504s). Keep one
    # per worker between runs: a cold cache can outlast the first page load.
    worker = os.environ.get("PYTEST_XDIST_WORKER", "main")
    shard = pytestconfig.getoption("--ui-shard")
    if shard != "all":
        worker = f"{worker}-shard{shard}"
    env["SOTTO_VITE_CACHE_DIR"] = str(
        ROOT / "desktop/node_modules" / f".vite-tests-{log_prefix}-{worker}"
    )
    failures = []
    for _ in range(3):
        port = _free_port()
        url = f"http://127.0.0.1:{port}"
        with (work / f"{log_prefix}-{port}.log").open("w+") as log:
            process = subprocess.Popen(
                [
                    "bun",
                    "node_modules/vite/bin/vite.js",
                    *args,
                    "--host",
                    "127.0.0.1",
                    "--port",
                    str(port),
                    "--strictPort",
                ],
                cwd=ROOT / "desktop",
                stdout=log,
                stderr=subprocess.STDOUT,
                env=env,
            )
            try:
                if _serving(process, url):
                    yield url
                    return
                log.seek(0)
                failures.append(f"port {port}:\n{log.read()}")
            finally:
                _stop(process)
    pytest.fail("Vite failed to start:\n" + "\n".join(failures))


def warm_dev_server(browser, url, entries, init_script=None):
    """Load each entry once before the tests use a fresh dev server.

    Vite transforms modules on first request. With one server per worker, the
    first page of each can outlast a test's navigation timeout.
    """
    context = browser.new_context()
    try:
        if init_script:
            context.add_init_script(init_script)
        page = context.new_page()
        for entry in entries:
            page.goto(url + entry, timeout=180_000)
            page.wait_for_load_state("networkidle", timeout=180_000)
    finally:
        context.close()


@pytest.fixture(scope="session")
def ui_servers(tmp_path_factory, pytestconfig, browser):
    work = tmp_path_factory.mktemp("sotto-ui")
    harness = work / "harness.js"
    subprocess.run(
        ["bun", str(ROOT / "tests/ui/harness/build.mjs"), str(harness)], check=True
    )
    script = harness.read_text(encoding="utf-8")
    dev = pytestconfig.getoption("--ui-mode") == "dev"
    env = build_env(pytestconfig)
    with ExitStack() as servers:
        # Keep the mock and servers warm. Each test still gets its own document,
        # browser context and React root with an independent IPC seed.
        @cache
        def start(bundled):
            args = []
            if not dev:
                dist = shared_build(
                    tmp_path_factory,
                    "sotto-ui-dist",
                    lambda out: vite_build(out, env=env),
                )
                args = ["preview", "--outDir", str(dist)]
            elif bundled:
                args = [
                    "--config",
                    "../tests/ui/vite.bundled.mjs",
                    "--configLoader",
                    "native",
                ]
            prefix = "bundled-vite" if bundled else "vite"
            with ExitStack() as local:
                url = local.enter_context(
                    _vite_server(work, args, pytestconfig, env=env, log_prefix=prefix)
                )
                if dev:
                    warm_dev_server(
                        browser,
                        url,
                        ["/", "/overlay.html"],
                        script + "\nSottoHarness.install({});",
                    )
                servers.push(local.pop_all())
            return url, script

        yield start


@pytest.fixture
def ui_server(request, pytestconfig, ui_servers):
    # Bundled dev may inline a lazy chunk after the first request. Network
    # failure tests need the original module URL on every navigation.
    bundled = pytestconfig.getoption("--ui-bundled")
    if request.node.get_closest_marker("source_modules"):
        bundled = False
    return ui_servers(bundled)


@pytest.fixture
def tab_key(browser_name):
    """macOS WebKit uses Option-Tab to include buttons without changing the
    host's keyboard navigation preference."""
    return "Alt+Tab" if sys.platform == "darwin" and browser_name == "webkit" else "Tab"


@pytest.fixture(scope="session")
def browser_context_args(browser_context_args):
    return {
        **browser_context_args,
        "viewport": {"width": 1280, "height": 1000},
        "locale": "ru-RU",
    }


class App:
    def __init__(self, page: Page, allowed_asset_failures):
        self.page = page
        self.allowed_asset_failures = allowed_asset_failures

    def allow_asset_failure(self, pattern):
        """Explicitly allow only the resource a failure-path test interrupts."""
        self.allowed_asset_failures.append(pattern)

    def nav(self, tab):
        # Collapsing group labels can briefly remain visible during the transition.
        group = self.page.locator(".win__layout:not(.collapsed)").get_by_test_id(
            f"nav-group-{NAV_GROUPS[tab]}"
        )
        if group.is_visible() and group.get_attribute("aria-expanded") == "false":
            group.click()
            # The items slide open under `overflow: hidden`; a click during that
            # transition can land between rows and leave the tab unchanged.
            group.locator("xpath=following-sibling::div[1]").evaluate(
                "async el => { await Promise.all(el.getAnimations().map(a => a.finished)); }"
            )
        self.page.get_by_test_id(f"nav-{tab}").click()
        expect(self.page.get_by_test_id(f"page-{tab}")).to_be_visible()
        return self.page.get_by_test_id(f"page-{tab}")

    def queue(self, command, *answers):
        self.page.evaluate(
            "([c,a]) => window.__sottoTest.queue(c,a)", [command, list(answers)]
        )

    def clear_queue(self, command):
        self.page.evaluate("c => window.__sottoTest.clearQueue(c)", command)

    def emit(self, event, payload=None):
        self.page.wait_for_function(
            "e => window.__sottoTest.subscriptions[e] > 0", arg=event
        )
        self.page.evaluate("([e,p]) => window.__sottoTest.emit(e,p)", [event, payload])

    def settle(self, command, **answer):
        self.page.wait_for_function("c => window.__sottoTest.pending(c)", arg=command)
        self.page.evaluate(
            "([c,a]) => window.__sottoTest.settle(c,a)", [command, answer]
        )

    def state(self):
        return self.page.evaluate("window.__sottoTest.state")

    def calls(self, command):
        return self.page.evaluate(
            "c => window.__sottoTest.calls.filter(x => x.command === c)", command
        )

    def saved(self, field, value):
        self.page.wait_for_function(
            "([f,v]) => JSON.stringify(window.__sottoTest.state.config[f]) === JSON.stringify(v)",
            arg=[field, value],
        )


@pytest.fixture
def app(page, ui_server, pytestconfig, monkeypatch, browser_name):
    url, harness = ui_server
    page.set_default_timeout(7000)
    page.set_default_navigation_timeout(30000)
    errors = []
    external = []
    asset_failures = []
    allowed_asset_failures = []
    csp_violations = []
    production = pytestconfig.getoption("--ui-mode") == "production"
    if production:
        # Playwright's wait_for_function uses eval on animation frames; WebKit
        # applies script-src to those retries. Poll through the automation API
        # instead of relaxing the application's CSP or bypassing it entirely.
        def wait_for_function(expression, *, arg=None, timeout=7000, polling=50):
            deadline = time.monotonic() + timeout / 1000
            while True:
                handle = page.evaluate_handle(expression, arg=arg)
                if handle.evaluate("value => Boolean(value)"):
                    return handle
                handle.dispose()
                if time.monotonic() >= deadline:
                    raise PlaywrightTimeoutError(
                        f"Predicate did not become true: {expression}"
                    )
                page.wait_for_timeout(
                    polling if isinstance(polling, (int, float)) else 50
                )

        monkeypatch.setattr(page, "wait_for_function", wait_for_function)
    csp = json.loads((ROOT / "desktop/src-tauri/tauri.conf.json").read_text())["app"][
        "security"
    ]["csp"]
    page.on("pageerror", lambda error: errors.append(str(error)))

    def report_csp_violation(violation):
        # Playwright's WebKit screenshot preparation inserts this empty rule
        # to synchronize animations. Ignore only that known tooling violation.
        if (
            browser_name == "webkit"
            and violation["directive"] == "style-src-elem"
            and violation["blocked"] == "inline"
            and violation["sample"] == "body {}"
        ):
            return
        csp_violations.append(violation)

    page.expose_function("__sottoReportCspViolation", report_csp_violation)
    page.add_init_script("""window.addEventListener('securitypolicyviolation', event => {
        window.__sottoReportCspViolation({
            directive: event.effectiveDirective, blocked: event.blockedURI,
            sample: event.sample
        });
    });""")

    asset_types = {"script", "stylesheet", "font", "image"}
    page.on(
        "requestfailed",
        lambda request: (
            asset_failures.append((request.url, request.failure))
            if request.resource_type in asset_types
            else None
        ),
    )
    page.on(
        "response",
        lambda response: (
            asset_failures.append((response.url, response.status))
            if response.status >= 400 and response.request.resource_type in asset_types
            else None
        ),
    )

    def route(request_route):
        # WebKit routes a page's own blob: URLs too, such as the History
        # player's audio; they never leave the page.
        if request_route.request.url.startswith("blob:" + url + "/"):
            request_route.continue_()
        elif request_route.request.url.startswith(url + "/"):
            if production and request_route.request.resource_type == "document":
                response = request_route.fetch()
                # Tauri authorizes bundled <style> blocks with per-document
                # nonces. A nonce makes CSP ignore unsafe-inline, including
                # for styles React creates after the document loads.
                nonces = []

                def authorize_style(match):
                    nonce = secrets.token_urlsafe(16)
                    nonces.append(f"'nonce-{nonce}'")
                    return f'<style nonce="{nonce}"'

                body = re.sub(r"<style(?=[\s>])", authorize_style, response.text())
                policy = csp
                if nonces:
                    policy = re.sub(
                        r"(style-src\s+[^;]*)",
                        lambda match: match[1] + " 'report-sample' " + " ".join(nonces),
                        policy,
                    )
                request_route.fulfill(
                    response=response,
                    body=body,
                    headers={**response.headers, "Content-Security-Policy": policy},
                )
            else:
                request_route.continue_()
        else:
            external.append(request_route.request.url)
            request_route.abort()

    # Let the driver pass local Vite imports through without a Python round trip.
    # Production documents still need CSP injection. Both modes block other origins.
    pattern = "**/*" if production else re.compile(rf"^(?!{re.escape(url)}/)")
    page.route(pattern, route)

    opened = []

    def open_app(window="main", **seed):
        # One harness per test. Init scripts accumulate across navigations, so a
        # second call would install the harness twice in the new document and
        # silently keep the first seed. Exercise another window in its own test.
        assert not opened, f"already opened the {opened[0]} window in this test"
        opened.append(window)
        page.add_init_script(
            harness + "\nSottoHarness.install(" + json.dumps(seed) + ");"
        )
        page.goto(url + ("/" if window == "main" else f"/{window}.html"))
        # Translations load asynchronously after the window first renders
        # in Russian; clicking before they arrive can hit a shifting layout.
        locale = seed.get("config", {}).get("ui_language", "ru")
        expect(page.locator("html")).to_have_attribute("lang", locale)
        if window == "main":
            expect(page.get_by_test_id("startup-loading")).not_to_be_visible()
            initial_region = (
                "onboarding"
                if seed.get("config", {}).get("onboarding_completed") is False
                else "page-settings"
            )
            expect(page.get_by_test_id(initial_region)).to_be_visible()
        return App(page, allowed_asset_failures)

    yield open_app
    unknown = page.evaluate("window.__sottoTest?.unknown ?? []")
    assert not unknown, f"Unhandled IPC commands: {unknown}"
    assert not errors, f"Uncaught browser errors: {errors}"
    assert not external, f"Unexpected external requests: {external}"
    assert not csp_violations, f"Content Security Policy violations: {csp_violations}"
    unexpected_assets = [
        failure
        for failure in asset_failures
        if not any(fnmatch(failure[0], pattern) for pattern in allowed_asset_failures)
    ]
    assert not unexpected_assets, f"Failed application assets: {unexpected_assets}"
