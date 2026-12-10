#!/usr/bin/env python3
"""Exercise the real packaged offline service worker in Chrome.

Serves a tiny `/boardstudio/` shell with the worker bootstrap that `build-web.py` embeds and checks
install -> precache -> offline navigation, then the opt-in Update Now adoption handshake
(`boardstudio-adopt-waiting-v1`) for a newer waiting worker.
"""
from __future__ import annotations

import importlib
from http.server import SimpleHTTPRequestHandler
from pathlib import Path
import re
import sys
import tempfile
import time
from urllib.parse import urlsplit

import browser_tools

ROOT = Path(__file__).resolve().parents[1]
OFFLINE_RS = ROOT / "web/crates/worker-host/src/offline.rs"
SCOPE = "/boardstudio/"
INDEX = """<!doctype html><title>offline smoke</title><h1 id="marker">BoardStudio offline shell</h1>
<script type="module">
navigator.serviceWorker.register("/boardstudio/service-worker.js", {scope: "/boardstudio/", type: "module"});
</script>
"""
ASSET = "shell asset"
RUNTIME_ASSET = "assets/mechanical-worker/generation.txt"
ADOPT_ASYNC = """
const [message, done] = arguments;
(async () => {
    const registration = await navigator.serviceWorker.getRegistration("/boardstudio/");
    if (!registration?.waiting) return {error: "no waiting worker"};
    const channel = new MessageChannel();
    const answer = new Promise(resolve => { channel.port1.onmessage = event => resolve(event.data); });
    registration.waiting.postMessage(message, [channel.port2]);
    return {value: await answer};
})().then(done, error => done({error: String(error)}));
"""


def protocol(source=OFFLINE_RS):
    """The adoption message names, read from the Rust constants that the worker implements."""
    text = Path(source).read_text()
    names = {}
    for constant in ("ADOPT_WAITING_MESSAGE", "ADOPT_ACCEPTED", "ADOPT_DECLINED"):
        match = re.search(rf'pub const {constant}: &str = "([^"]+)";', text)
        if match is None:
            raise RuntimeError(f"offline.rs no longer defines {constant}")
        names[constant] = match.group(1)
    return names


def stage(directory: Path, build, asset=ASSET) -> None:
    """Write the shell and (re)embed a worker with a fresh manifest version."""
    site = directory / "boardstudio"
    site.mkdir(parents=True, exist_ok=True)
    (site / "index.html").write_text(INDEX)
    (site / "app.txt").write_text(asset)
    runtime = site / RUNTIME_ASSET
    runtime.parent.mkdir(parents=True, exist_ok=True)
    runtime.write_text(asset)
    build.embed_offline_worker(site)


class Network:
    """Shared switch and request log for the handler: `offline` drops every connection."""

    def __init__(self):
        self.offline = False
        self.requests = []


def handler_for(directory: Path, network: Network):
    class Handler(SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(directory), **kwargs)

        def do_GET(self):
            network.requests.append((urlsplit(self.path).path, network.offline))
            if network.offline:
                self.close_connection = True
                return
            super().do_GET()

        def end_headers(self):
            cacheable = urlsplit(self.path).path in (SCOPE + "app.txt", SCOPE + RUNTIME_ASSET)
            browser_tools.send_isolation_headers(self, resource=False, no_store=not cacheable)
            if cacheable:
                self.send_header("Cache-Control", "public, max-age=3600")
            super().end_headers()

        def log_message(self, *_args):
            pass

    return Handler


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def wait_for(probe, label, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if result := probe():
            return result
        time.sleep(0.05)
    raise RuntimeError(f"timed out waiting for {label}")


def cache_state(browser):
    value = browser.execute_async("""
        const done = arguments[0];
        (async () => {
            const names = await caches.keys();
            const urls = [];
            for (const name of names) urls.push(...(await (await caches.open(name)).keys()).map(r => new URL(r.url).pathname));
            return {names, urls};
        })().then(done, error => done({error: String(error)}));
        """)
    require("error" not in value, value.get("error"))
    return value


def adopt(browser, names):
    value = browser.execute_async(ADOPT_ASYNC, names["ADOPT_WAITING_MESSAGE"])
    require("error" not in value, value.get("error"))
    return value["value"]


def smoke(browser, url, directory, network, build, names):
    page = url + SCOPE
    browser.get(page)
    wait_for(lambda: browser.execute_sync("return !!navigator.serviceWorker.controller;"), "the worker to claim the page")
    first = cache_state(browser)
    require(len(first["names"]) == 1 and {SCOPE + "index.html", SCOPE + "app.txt"} <= set(first["urls"]),
            f"install did not precache the shell: {first}")
    print("PASS install precaches the shell", flush=True)

    def fetch_runtime():
        return browser.execute_async("""
            const [url, done] = arguments;
            fetch(url).then(r => r.text()).then(done, error => done(String(error)));
            """, SCOPE + RUNTIME_ASSET)

    require(fetch_runtime() == ASSET, "the original on-demand worker asset must load")
    wait_for(lambda: SCOPE + RUNTIME_ASSET in cache_state(browser)["urls"], "on-demand caching")
    network.offline = True
    try:
        mark = len(network.requests)
        browser.get(page)
        wait_for(lambda: browser.execute_sync("return document.getElementById('marker')?.textContent;")
                 == "BoardStudio offline shell", "the cached shell while offline")
        text = browser.execute_async("const done = arguments[0]; fetch('/boardstudio/app.txt')"
                                     ".then(r => r.text()).then(done, e => done('ERR ' + e));")
        require(text == ASSET, f"offline asset fetch returned {text!r}")
        reached = [path for path, _ in network.requests[mark:] if path.endswith(("/", "index.html", "app.txt"))]
        require(not reached, f"offline navigation reached the network for {reached}")
    finally:
        network.offline = False
    print("PASS offline navigation and fetch come from the cache", flush=True)

    updated_asset = "updated shell asset"
    stage(directory, build, updated_asset)
    browser.execute_async("const done = arguments[0]; navigator.serviceWorker.getRegistration('/boardstudio/')"
                          ".then(r => r.update()).then(() => done(true), e => done(String(e)));")
    wait_for(lambda: browser.execute_async("""const done = arguments[0];
        navigator.serviceWorker.getRegistration('/boardstudio/').then(r => done(!!r.waiting));"""),
             "the new worker to wait")
    old_names = cache_state(browser)["names"]
    require(len(old_names) == 2, f"the waiting build must keep the active cache: {old_names}")
    new_names = [name for name in old_names if name != first["names"][0]]
    cached_asset = browser.execute_async("""
        const [cacheName, assetUrl, done] = arguments;
        caches.open(cacheName).then(cache => cache.match(assetUrl))
            .then(response => response?.text()).then(done, error => done(String(error)));
        """, new_names[0], SCOPE + "app.txt")
    require(cached_asset == updated_asset, f"update precached stale shell asset {cached_asset!r}")
    print("PASS update precaches fresh bytes for the same HTTP-cacheable URL", flush=True)

    # A second window blocks adoption; the waiting worker keeps waiting.
    first_window = browser.command("GET", "/window")
    second = browser.command("POST", "/window/new", {"type": "tab"})["handle"]
    browser.command("POST", "/window", {"handle": second})
    browser.get(page)
    wait_for(lambda: browser.execute_sync("return !!navigator.serviceWorker.controller;"), "the second window")
    browser.command("POST", "/window", {"handle": first_window})
    answer = adopt(browser, names)
    require(answer == names["ADOPT_DECLINED"], f"another open window must decline adoption, got {answer!r}")
    print("PASS Update Now declines while another window is open", flush=True)

    browser.command("POST", "/window", {"handle": second})
    browser.command("DELETE", "/window")
    browser.command("POST", "/window", {"handle": first_window})

    def accepted():
        if adopt(browser, names) == names["ADOPT_ACCEPTED"]:
            return True
        time.sleep(0.2)  # the closed window may not have left the client list yet
        return False

    wait_for(accepted, "the sole window to be allowed to adopt")
    wait_for(lambda: cache_state(browser)["names"] == new_names, "old caches to be cleaned after adoption")
    print("PASS Update Now adopts the waiting worker and prunes the old cache", flush=True)
    require(fetch_runtime() == updated_asset, "updated worker served stale on-demand bytes")
    print("PASS the new release loads fresh on-demand mechanical assets", flush=True)


def run():
    build = importlib.import_module("build-web")
    if not (build.OFFLINE_WORKER / "boardstudio_offline_worker_bg.wasm").is_file():
        raise RuntimeError(f"offline worker missing in {build.OFFLINE_WORKER}; run python3 scripts/check.py build first")
    names = protocol()
    network = Network()
    with tempfile.TemporaryDirectory(prefix="bs-offline-") as directory:
        directory = Path(directory)
        stage(directory, build)
        with browser_tools.serve(handler_for(directory, network)) as url, \
                browser_tools.WebDriverSession(timeout=180) as browser:
            try:
                smoke(browser, url, directory, network, build, names)
            finally:
                try:
                    browser.check_page_errors()
                except (OSError, RuntimeError) as error:
                    print(f"note: {error}", file=sys.stderr)


def main():
    try:
        run()
    except (OSError, RuntimeError, ValueError) as error:
        print(f"FAIL {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
