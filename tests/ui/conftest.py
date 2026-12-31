"""Browser-only UI tests. Never launch Tauri or access application data."""

import json
import mimetypes
import os
import re
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import weakref
from collections.abc import Callable
from contextlib import ExitStack, contextmanager
from fnmatch import fnmatch
from functools import cache
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit
from urllib.request import urlopen

import pytest
from filelock import FileLock
from playwright.sync_api import Error as PlaywrightError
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
    if "preview" in args:
        # Preview only serves the shared build. Keep its process locks local to
        # this worker's run so a stale lock can't block every test it receives.
        cache_dir = work / f"{log_prefix}-cache"
    else:
        # Sharing a dev cache swaps optimized dependencies under other servers
        # (504s). Keep one per worker between runs to avoid cold transforms.
        worker = os.environ.get("PYTEST_XDIST_WORKER", "main")
        shard = pytestconfig.getoption("--ui-shard")
        if shard != "all":
            worker = f"{worker}-shard{shard}"
        cache_dir = ROOT / "desktop/node_modules" / f".vite-tests-{log_prefix}-{worker}"
    env["SOTTO_VITE_CACHE_DIR"] = str(cache_dir)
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


def _pid_alive(pid):
    if pid <= 0:
        return False
    if sys.platform == "win32":
        result = subprocess.run(
            ["tasklist", "/FI", f"PID eq {pid}", "/NH"],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            check=False,
        )
        return str(pid) in result.stdout
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def _stop_pid(pid):
    if sys.platform == "win32":
        subprocess.run(
            ["taskkill", "/PID", str(pid), "/T", "/F"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
    else:
        try:
            os.killpg(pid, signal.SIGTERM)
        except OSError:
            return
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline and _pid_alive(pid):
            time.sleep(0.1)
        if _pid_alive(pid):
            try:
                os.killpg(pid, signal.SIGKILL)
            except OSError:
                pass


def _url_ready(url, timeout=1):
    try:
        with urlopen(url, timeout=timeout) as response:
            return response.status == 200
    except OSError:
        return False


@contextmanager
def _shared_vite_dev_server(
    tmp_path_factory,
    work,
    args,
    pytestconfig,
    *,
    env=None,
    log_prefix="vite",
    warm=None,
):
    """Run one Vite dev server per pytest session across all xdist workers."""
    if "PYTEST_XDIST_WORKER" not in os.environ:
        with _vite_server(
            work, args, pytestconfig, env=env, log_prefix=log_prefix
        ) as url:
            if warm is not None:
                warm(url)
            yield url
        return

    worker = os.environ["PYTEST_XDIST_WORKER"]
    root = tmp_path_factory.getbasetemp().parent / f"sotto-{log_prefix}-shared"
    workers_dir = root / "workers"
    meta_file = root / "server.json"
    lock = FileLock(f"{root}.lock")
    env = dict(os.environ if env is None else env)
    env["SOTTO_VITE_CACHE_DIR"] = str(root / "vite-cache")
    env["SOTTO_VITE_IMMUTABLE_DEV"] = "1"

    with lock:
        workers_dir.mkdir(parents=True, exist_ok=True)
        url = None
        if meta_file.exists():
            info = json.loads(meta_file.read_text(encoding="utf-8"))
            if _url_ready(info["url"]):
                url = info["url"]
        if url is None:
            failures = []
            for _ in range(3):
                port = _free_port()
                candidate = f"http://127.0.0.1:{port}"
                log_path = root / f"{log_prefix}-{port}.log"
                popen_kwargs = (
                    {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
                    if sys.platform == "win32"
                    else {"start_new_session": True}
                )
                with log_path.open("w+") as log:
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
                        **popen_kwargs,
                    )
                    if _serving(process, candidate):
                        if warm is not None:
                            try:
                                warm(candidate)
                            except BaseException:
                                _stop(process)
                                raise
                        meta_file.write_text(
                            json.dumps({"url": candidate, "pid": process.pid}),
                            encoding="utf-8",
                        )
                        url = candidate
                        break
                    _stop(process)
                    log.seek(0)
                    failures.append(f"port {port}:\n{log.read()}")
            if url is None:
                pytest.fail("Vite failed to start:\n" + "\n".join(failures))
        (workers_dir / worker).write_text(str(os.getpid()), encoding="utf-8")

    try:
        yield url
    finally:
        with lock:
            (workers_dir / worker).unlink(missing_ok=True)
            alive = False
            for entry in list(workers_dir.iterdir()):
                try:
                    other_pid = int(entry.read_text(encoding="utf-8").strip())
                except (OSError, ValueError):
                    entry.unlink(missing_ok=True)
                    continue
                if _pid_alive(other_pid):
                    alive = True
                else:
                    entry.unlink(missing_ok=True)
            if not alive and meta_file.exists():
                info = json.loads(meta_file.read_text(encoding="utf-8"))
                _stop_pid(info["pid"])
                meta_file.unlink(missing_ok=True)


@cache
def _app_csp():
    return json.loads(
        (ROOT / "desktop/src-tauri/tauri.conf.json").read_text(encoding="utf-8")
    )["app"]["security"]["csp"]


def _apply_csp_nonces(html_text, csp):
    nonces = []

    def authorize_style(match):
        nonce = secrets.token_urlsafe(16)
        nonces.append(f"'nonce-{nonce}'")
        return f'<style nonce="{nonce}"'

    body = re.sub(r"<style(?=[\s>])", authorize_style, html_text)
    policy = csp
    if nonces:
        policy = re.sub(
            r"(style-src\s+[^;]*)",
            lambda match: match[1] + " 'report-sample' " + " ".join(nonces),
            policy,
        )
    return body.encode("utf-8"), policy


_EXTRA_MIME_TYPES = {
    ".js": "application/javascript; charset=utf-8",
    ".mjs": "application/javascript; charset=utf-8",
    ".css": "text/css; charset=utf-8",
    ".html": "text/html; charset=utf-8",
    ".svg": "image/svg+xml",
    ".woff2": "font/woff2",
    ".woff": "font/woff",
    ".wasm": "application/wasm",
    ".json": "application/json; charset=utf-8",
}


@contextmanager
def _static_csp_server(dist_dir, *, csp=None):
    """Serve a built dist directory in-process with per-document Tauri CSP nonces."""
    root = Path(dist_dir).resolve()
    files = {}
    for file_path in root.rglob("*"):
        if not file_path.is_file():
            continue
        rel = "/" + file_path.relative_to(root).as_posix()
        suffix = file_path.suffix.lower()
        ctype = _EXTRA_MIME_TYPES.get(suffix) or (
            mimetypes.guess_type(file_path.name)[0] or "application/octet-stream"
        )
        raw = file_path.read_bytes()
        is_html = suffix == ".html"
        files[rel] = (
            raw.decode("utf-8") if is_html else raw,
            ctype,
            is_html,
            rel.startswith("/assets/"),
        )
    if "/index.html" in files:
        files["/"] = files["/index.html"]

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format, *args):
            return

        def do_GET(self):
            path = urlsplit(self.path).path
            entry = files.get(path)
            if entry is None:
                self.send_response(404)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            content, ctype, is_html, is_immutable = entry
            if is_html and csp is not None:
                body, policy = _apply_csp_nonces(content, csp)
            elif is_html:
                body, policy = content.encode("utf-8"), None
            else:
                body, policy = content, None
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(body)))
            if policy is not None:
                self.send_header("Content-Security-Policy", policy)
            if is_immutable:
                self.send_header("Cache-Control", "public, max-age=31536000, immutable")
            else:
                self.send_header("Cache-Control", "no-store")
            self.end_headers()
            try:
                self.wfile.write(body)
            except BrokenPipeError:
                pass

    class ReusableServer(ThreadingHTTPServer):
        daemon_threads = True
        allow_reuse_address = True

        def handle_error(self, request, client_address):
            exc = sys.exc_info()[1]
            if isinstance(
                exc, (ConnectionResetError, BrokenPipeError, ConnectionAbortedError)
            ):
                return
            super().handle_error(request, client_address)

    server = ReusableServer(("127.0.0.1", 0), Handler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield f"http://127.0.0.1:{port}"
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)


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
        # fresh Page and React root with an independent IPC seed.
        @cache
        def start(bundled):
            with ExitStack() as local:
                if not dev:
                    dist = shared_build(
                        tmp_path_factory,
                        "sotto-ui-dist",
                        lambda out: vite_build(out, env=env),
                    )
                    url = local.enter_context(_static_csp_server(dist, csp=_app_csp()))
                else:
                    args = (
                        [
                            "--config",
                            "../tests/ui/vite.bundled.mjs",
                            "--configLoader",
                            "native",
                        ]
                        if bundled
                        else []
                    )
                    prefix = "bundled-vite" if bundled else "vite"
                    url = local.enter_context(
                        _shared_vite_dev_server(
                            tmp_path_factory,
                            work,
                            args,
                            pytestconfig,
                            env=env,
                            log_prefix=prefix,
                            warm=lambda u: warm_dev_server(
                                browser,
                                u,
                                ["/", "/overlay.html"],
                                script + "\nSottoHarness.install({});",
                            ),
                        )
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
        # Block external network traffic at the proxy layer instead of
        # context.route(), which disables Playwright's browser HTTP cache.
        "proxy": {"server": "http://127.0.0.1:1", "bypass": "127.0.0.1,localhost"},
    }


_defer_close = pytest.StashKey[bool]()
_finish_context = pytest.StashKey[Callable[[bool], None]]()
_harness_installed_contexts: weakref.WeakSet = weakref.WeakSet()


def _supports_shared_context(request):
    option = request.config.getoption
    # Keep setup_app isolated on its own context so app's SottoHarness init
    # script never leaks into installer tests under --dist worksteal.
    return bool(
        "app" in request.fixturenames
        and option("--tracing") in ("retain-on-failure", "off")
        and option("--screenshot") in ("only-on-failure", "off")
        and option("--video") == "off"
        and not option("--playwright-debug", default=None)
        and not request.node.get_closest_marker("browser_context_args")
    )


@pytest.fixture(scope="session")
def _shared_context_holder(browser, browser_context_args, pytestconfig):
    """Lazily create one shared BrowserContext per worker for warm HTTP/JIT caches."""
    state = {"ctx": None, "tracing": False, "dirty": False}

    def close():
        ctx = state["ctx"]
        if ctx is not None:
            _harness_installed_contexts.discard(ctx)
            try:
                if state["tracing"]:
                    ctx.tracing.stop()
            except PlaywrightError:
                pass
            ctx.close()
            state["ctx"] = None
            state["tracing"] = False
            state["dirty"] = False

    def get():
        if state["dirty"]:
            close()
        if state["ctx"] is None:
            ctx = browser.new_context(**browser_context_args)
            if pytestconfig.getoption("--tracing") == "retain-on-failure":
                # Record action/console/network trace chunks without per-action
                # DOM snapshots or screenshots; failures still capture a full PNG.
                ctx.tracing.start(screenshots=False, snapshots=False, sources=False)
                state["tracing"] = True
            # page.clock is an alias for context.clock in Playwright; recycle the
            # shared context after any test that installs or alters a fake clock.
            for method in ("install", "set_fixed_time", "pause_at", "set_system_time"):
                orig = getattr(ctx.clock, method)

                def wrapped(*args, _orig=orig, **kwargs):
                    state["dirty"] = True
                    return _orig(*args, **kwargs)

                setattr(ctx.clock, method, wrapped)
            state["ctx"] = ctx
        return state["ctx"], state["tracing"]

    yield get
    close()


@pytest.hookimpl(wrapper=True, tryfirst=True)
def pytest_runtest_teardown(item, nextitem):
    # The last teardown closes the session browser. Use the plugin's normal
    # capture path there and on any setup or test failure.
    report = getattr(item, "rep_call", None)
    if nextitem is None or report is None or not report.passed:
        return (yield)
    item.stash[_defer_close] = True
    passed = False
    try:
        yield
        passed = True
    finally:
        del item.stash[_defer_close]
        if finish := item.stash.get(_finish_context, None):
            del item.stash[_finish_context]
            finish(passed)


@pytest.fixture
def context(
    request,
    new_context,
    _artifacts_recorder,
    _shared_context_holder,
    _pw_artifacts_folder,
):
    # Reuse one BrowserContext per worker so HTTP and bytecode caches stay warm
    # across tests. Each test still gets a fresh Page and isolated trace chunk.
    if not _supports_shared_context(request):
        yield new_context()
        return

    ctx, tracing = _shared_context_holder()
    if tracing:
        ctx.tracing.start_chunk(title=request.node.nodeid)

    def finish(passed):
        try:
            if not passed:
                if request.config.getoption("--screenshot") == "only-on-failure":
                    for page in list(ctx.pages):
                        try:
                            shot_path = (
                                Path(_pw_artifacts_folder.name)
                                / f"{secrets.token_hex(8)}.png"
                            )
                            page.screenshot(
                                timeout=5000,
                                path=shot_path,
                                type="png",
                                full_page=request.config.getoption(
                                    "--full-page-screenshot"
                                ),
                            )
                            _artifacts_recorder._screenshots.append(str(shot_path))
                        except PlaywrightError:
                            pass
                if tracing:
                    trace_path = (
                        Path(_pw_artifacts_folder.name) / f"{secrets.token_hex(8)}.zip"
                    )
                    ctx.tracing.stop_chunk(path=trace_path)
                    _artifacts_recorder._traces.append(str(trace_path))
            elif tracing:
                ctx.tracing.stop_chunk()
        finally:
            for page in list(ctx.pages):
                try:
                    page.close()
                except PlaywrightError:
                    pass

    yield ctx
    if request.node.stash.get(_defer_close, False):
        request.node.stash[_finish_context] = finish
    else:
        finish(False)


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
        # Usually the listener is ready. Check and dispatch in the same browser
        # turn, and only cross the bridge again for a pending registration.
        delivered = self.page.evaluate(
            """async ([event, payload]) => {
                const test = window.__sottoTest;
                if (!(test.subscriptions[event] > 0)) return false;
                await test.emit(event, payload);
                return true;
            }""",
            [event, payload],
        )
        if not delivered:
            self.page.wait_for_function(
                "e => window.__sottoTest.subscriptions[e] > 0", arg=event
            )
            self.page.evaluate(
                "([e,p]) => window.__sottoTest.emit(e,p)", [event, payload]
            )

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


_CSP_LISTENER_SCRIPT = """window.addEventListener('securitypolicyviolation', event => {
    window.__sottoReportCspViolation?.({
        directive: event.effectiveDirective,
        blocked: event.blockedURI,
        sample: event.sample,
    });
});"""


@pytest.fixture
def app(page, context, ui_server, pytestconfig, monkeypatch, browser_name):
    url, harness = ui_server
    # WebKit's software WebGL shader compile for the overlay glow tile can take
    # >7s under 3-worker CPU load on Linux CI; give WebKit action timeouts extra headroom.
    page.set_default_timeout(12000 if browser_name == "webkit" else 7000)
    page.set_default_navigation_timeout(30000)
    errors = []
    asset_failures = []
    allowed_asset_failures = []
    csp_violations = []
    production = pytestconfig.getoption("--ui-mode") == "production"
    if production:
        # Playwright's wait_for_function uses eval on animation frames; WebKit
        # applies script-src to those retries. Poll through the automation API
        # instead of relaxing the application's CSP or bypassing it entirely.
        def wait_for_function(expression, *, arg=None, timeout=7000, polling=None):
            deadline = time.monotonic() + timeout / 1000
            step = polling if isinstance(polling, (int, float)) else 5
            adaptive = not isinstance(polling, (int, float))
            while True:
                handle = page.evaluate_handle(expression, arg=arg)
                if handle.evaluate("value => Boolean(value)"):
                    return handle
                handle.dispose()
                if time.monotonic() >= deadline:
                    raise PlaywrightTimeoutError(
                        f"Predicate did not become true: {expression}"
                    )
                page.wait_for_timeout(step)
                if adaptive and step < 50:
                    step = min(50, step * 2)

        monkeypatch.setattr(page, "wait_for_function", wait_for_function)
    page.on("pageerror", lambda error: errors.append(str(error)))

    def report_csp_violation(violation):
        # Playwright's WebKit screenshot preparation inserts this empty rule
        # to synchronize animations. Ignore only that known tooling violation.
        if (
            browser_name == "webkit"
            and violation.get("directive") == "style-src-elem"
            and violation.get("blocked") == "inline"
            and violation.get("sample") == "body {}"
        ):
            return
        csp_violations.append(violation)

    page.expose_function("__sottoReportCspViolation", report_csp_violation)

    external = []
    if context not in _harness_installed_contexts:
        context.add_init_script(
            _CSP_LISTENER_SCRIPT
            + "\n"
            + harness
            + "\nwindow.SottoHarness = SottoHarness;"
        )
        _harness_installed_contexts.add(context)

    def check_request(request):
        req_url = request.url
        if not (
            req_url.startswith((url + "/", "blob:" + url + "/", "data:"))
            or req_url == "about:blank"
        ):
            external.append(req_url)

    page.on("request", check_request)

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

    opened = []

    def open_app(window="main", **seed):
        # One harness per test. Init scripts accumulate across navigations, so a
        # second call would install the harness twice in the new document and
        # silently keep the first seed. Exercise another window in its own test.
        assert not opened, f"already opened the {opened[0]} window in this test"
        opened.append(window)
        page.add_init_script("SottoHarness.install(" + json.dumps(seed) + ");")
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

    try:
        yield open_app
        unknown = page.evaluate("""() => {
            const out = window.__sottoTest?.unknown ?? [];
            try { localStorage.clear(); } catch {}
            return out;
        }""")
    except BaseException:
        try:
            page.evaluate("() => { try { localStorage.clear(); } catch {} }")
        except PlaywrightError:
            pass
        raise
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
