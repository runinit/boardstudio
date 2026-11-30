#!/usr/bin/env python3
"""Measure packaged Split 42 workspace paint and interaction latency in Chrome."""

from __future__ import annotations

import argparse
import fcntl
import importlib
import json
import os
from pathlib import Path

import browser_tools

SITE = Path(__file__).resolve().parents[1] / "web/target/site"
TABS = ("Layout", "PCB", "Keymap", "Keycaps", "Case", "Parts")
CANVAS = 'canvas[data-renderer-state="active"][data-render-submissions]'
DESIGN_CANVAS = f'#stage-3d {CANVAS}'
CASE_CANVAS = f'{CANVAS}[data-case-viewer-canvas]'
KEY = 'svg g[role="button"][aria-label^="Edit key "]'
NET = '[aria-label="Board nets"] button'
VIEW_3D = '[title="3D view"]'
VIEW_2D = '[title="2D view"]'

# A paint opportunity follows the first frame that observes the expected state.
# Keep all timing in the page clock so WebDriver round-trip time is excluded.
MEASURE = """
const [selector, ready, enter3D, targetState, done] = arguments;
const pick = selector => [...document.querySelectorAll(selector)]
    .find(el => el.getClientRects().length && !el.disabled && !el.closest('[inert]'));
const start = performance.now();
let toggled = false;
let target;
const click = target => target.dispatchEvent(new MouseEvent(
    'click', {bubbles: true, cancelable: true, view: window}));
function poll() {
    if (enter3D && !toggled && !document.querySelector('#stage-3d')) {
        const toggle = pick('[title="3D view"]');
        if (toggle) {
            toggled = true;
            click(toggle);
        }
    }
    const result = targetState ? (target?.matches(ready) ? target : null) : pick(ready);
    const count = Number(result?.dataset.sceneSubmissions || 0);
    if (result) {
        requestAnimationFrame(() => done({ms: performance.now() - start, sceneSubmissions: count}));
    } else if (performance.now() - start > 45000) {
        done({error: 'Timed out waiting for ' + ready});
    } else {
        requestAnimationFrame(poll);
    }
}
if (selector) {
    target = pick(selector);
    if (!target) {
        done({error: 'Missing target ' + selector});
        return;
    }
    click(target);
}
requestAnimationFrame(poll);
"""

PAN_PROBE = """
const done = arguments[0];
import(new URL('assets/renderer/boardstudio_renderer_wasm.js', document.baseURI))
    .then(({Renderer}) => {
        const pan = Renderer.prototype.pan;
        if (typeof pan !== 'function') throw new Error('Packaged renderer has no pan API');
        const probe = window.workspaceBenchPan = {end: null};
        const count = () => Number(document.querySelector('#stage-3d canvas')?.dataset.sceneSubmissions || 0);
        document.addEventListener('pointerdown', event => {
            if (event.isTrusted && event.button === 2 && event.target.closest('#stage-3d canvas')) {
                probe.start = performance.now();
                probe.submissions = count();
            }
        }, true);
        Renderer.prototype.pan = function (...args) {
            if (probe.start === undefined) return pan.apply(this, args);
            probe.before ??= Array.from(this.cameraPose()).slice(0, 3);
            const result = pan.apply(this, args);
            probe.after = Array.from(this.cameraPose()).slice(0, 3);
            requestAnimationFrame(() => requestAnimationFrame(() => {
                probe.end ??= performance.now();
                probe.submissionsAfter = count();
            }));
            return result;
        };
        done(null);
    }).catch(error => done(String(error)));
"""


def tab(name):
    return f'#m1-workspace-{name}'


def active(name):
    return f'{tab(name)}[aria-current="page"]'


def measure(browser, selector, ready, *, enter_3d=False, target_state=False):
    result = browser.execute_async(MEASURE, selector, ready, enter_3d, target_state, timeout=50)
    if "error" in result:
        raise RuntimeError(result["error"])
    return result


def pan(browser):
    error = browser.execute_async(PAN_PROBE)
    if error:
        raise RuntimeError(error)
    x, y = browser.execute_sync("""
        const bounds = document.querySelector(arguments[0]).getBoundingClientRect();
        return [Math.round(bounds.x + bounds.width / 2), Math.round(bounds.y + bounds.height / 2)];
    """, DESIGN_CANVAS)
    browser.actions({"actions": [{
        "type": "pointer", "id": "pan", "parameters": {"pointerType": "mouse"},
        "actions": [
            {"type": "pointerMove", "origin": "viewport", "x": x, "y": y, "duration": 0},
            {"type": "pointerDown", "button": 2},
            {"type": "pointerMove", "origin": "viewport", "x": x + 42, "y": y + 28, "duration": 100},
            {"type": "pointerUp", "button": 2},
        ],
    }]})
    result = browser.execute_async("""
        const done = arguments[0];
        requestAnimationFrame(() => requestAnimationFrame(() => done(window.workspaceBenchPan)));
    """)
    if not result["end"] or result.get("before") == result.get("after"):
        raise RuntimeError(f"Right-drag did not move the camera target: {result}")
    if result["submissions"] != result["submissionsAfter"]:
        raise RuntimeError(f"Right-drag resubmitted the scene: {result}")
    return {"ms": result["end"] - result["start"], "sceneSubmissions": result["submissionsAfter"],
            "targetBefore": result["before"], "targetAfter": result["after"]}


def run(browser, url):
    browser.get(url + "/boardstudio/")
    demo = 'button[aria-controls="library-demo-tray"]'
    measure(browser, None, demo)
    if not browser.execute_sync(
        "return Boolean(document.querySelector('#library-demo-tray .library-demo-card button'));"
    ):
        measure(browser, demo, '#library-demo-tray .library-demo-card button')
    split = '.library-demo-card:has(h3)'
    name = browser.execute_sync("""
        const card = [...document.querySelectorAll(arguments[0])]
            .find(el => el.querySelector('h3').textContent.trim() === 'Split 42');
        if (!card) return null;
        card.setAttribute('data-bench-demo', 'split42');
        return card.querySelector('h3').textContent.trim();
    """, split)
    if name != "Split 42":
        raise RuntimeError("Split 42 demo card is missing")
    measure(browser, '[data-bench-demo="split42"] button', active("Layout"))

    results = []

    def record(phase, action, result):
        results.append({"phase": phase, "action": action, **result})

    for cycle in ("cold tabs", "warm tabs"):
        for previous, following in zip(TABS, (*TABS[1:], TABS[0])):
            record(cycle, f"{previous} → {following}", measure(browser, tab(following), active(following)))

    # The demo leaves profiles unassigned. Select a real mesh workload for the
    # 3D roundtrip after measuring the untouched demo's tab cycle.
    cherry = '[aria-label="Common profiles"] button:first-child'
    measure(browser, tab("Keycaps"), cherry)
    measure(browser, cherry, '[aria-pressed="true"]', target_state=True)
    measure(browser, tab("Layout"), active("Layout"))

    record("3D", "Layout 2D → 3D", measure(browser, VIEW_3D, DESIGN_CANVAS))
    record("3D", "Layout 3D → Case", measure(browser, tab("Case"), CASE_CANVAS))
    record("3D", "Case → Layout 3D",
           measure(browser, tab("Layout"), f"body:has({active('Layout')}) {DESIGN_CANVAS}", enter_3d=True))
    record("interaction", "Layout 3D right-drag pan", pan(browser))
    record("3D", "Layout 3D → Keycaps 3D",
           measure(browser, tab("Keycaps"), f"body:has({active('Keycaps')}) {DESIGN_CANVAS}", enter_3d=True))
    measure(browser, VIEW_2D, KEY)
    selected = '[aria-pressed="true"]'
    record("interaction", "Keycaps key click",
           measure(browser, f"{KEY}:not({selected})", selected, target_state=True))

    measure(browser, tab("Keymap"), active("Keymap"))
    if browser.execute_sync("return Boolean(document.querySelector('#stage-3d'))"):
        measure(browser, VIEW_2D, KEY)
    keymap_selected = '[class~="[&>rect]:fill-selected"]'
    record("interaction", "Keymap key click",
           measure(browser, f"{KEY}:not({keymap_selected})", keymap_selected, target_state=True))
    measure(browser, tab("PCB"), active("PCB"))
    if browser.execute_sync("return Boolean(document.querySelector('#stage-3d'))"):
        measure(browser, VIEW_2D, '#stage-2d svg')
    if browser.execute_sync("""
        const btn = [...document.querySelectorAll('button,[role="button"]')]
            .find(el => el.textContent.trim().startsWith('Nets') && el.getAttribute('aria-expanded') === 'false');
        if (btn) btn.click();
        const el = document.querySelector(arguments[0]);
        return Boolean(el && el.getClientRects().length);
    """, f"{NET}:not({selected})"):
        record("interaction", "PCB net click",
               measure(browser, f"{NET}:not({selected})", selected, target_state=True))
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--site", type=Path, default=SITE, help="packaged site directory")
    args = parser.parse_args()
    site = args.site.resolve()
    if not (site / "site-subpath/boardstudio/index.html").is_file():
        parser.error(f"packaged site missing under {site}; run python3 scripts/check.py build first")
    handler = importlib.import_module("serve-web").handler_for(site)
    # Holding the lock in this process also bounds the server and driver lifetime.
    if "BOARDSTUDIO_BUILD_LOCK_FD" in os.environ:
        results = benchmark(handler)
    else:
        shallow = Path.home() / ".cache/tmp"
        shallow.mkdir(parents=True, exist_ok=True)
        with (shallow / "boardstudio-build.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            os.environ["BOARDSTUDIO_BUILD_LOCK_FD"] = str(lock.fileno())
            os.environ["TMPDIR"] = str(shallow)
            results = benchmark(handler)
    print(json.dumps(results, ensure_ascii=False))
    print("\n| Phase | Action | ms | Scene submissions |")
    print("| --- | --- | ---: | ---: |")
    for row in results:
        print(f'| {row["phase"]} | {row["action"]} | {row["ms"]:.2f} | {row["sceneSubmissions"] or "—"} |')


def benchmark(handler):
    with browser_tools.serve(handler) as url, browser_tools.WebDriverSession(timeout=600) as browser:
        results = run(browser, url)
        browser.check_page_errors()
        return results


if __name__ == "__main__":
    main()
