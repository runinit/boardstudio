#!/usr/bin/env python3
"""Measure packaged Split 42 workspace paint and interaction latency in Chrome."""

from __future__ import annotations

import argparse
import fcntl
import importlib
import json
import os
from pathlib import Path
import time

import browser_tools

SITE = Path(__file__).resolve().parents[1] / "web/target/site"
TABS = ("Layout", "PCB", "Keymap", "Keycaps", "Case", "Parts")
DEMOS = ("Split 42", "Studio 60", "Macro 12")
CANVAS = 'canvas[data-renderer-state="active"][data-render-submissions]'
DESIGN_CANVAS = f'#stage-3d {CANVAS}'
CASE_CANVAS = f'{CANVAS}[data-case-viewer-canvas]'
KEY = 'svg g[role="button"][aria-label^="Edit key "]'
NET = '[aria-label="Board nets"] button'
VIEW_3D = '[title="3D view"]'
VIEW_2D = '[title="2D view"]'
TAB_READY = {
    "Layout": "#stage-2d svg",
    "PCB": "#stage-2d svg defs g, #stage-2d svg",
    "Keymap": f"#stage-2d svg {KEY}, #stage-2d svg",
    "Keycaps": f"#stage-2d svg {KEY}, #stage-2d svg",
    "Case": CASE_CANVAS,
    "Parts": 'svg[role="img"][aria-label$=" footprint preview"], #stage-2d svg, [role="status"]',
}

INSTALL_LOAF_OBSERVER = """
if (!window.__benchLoaf) {
    const state = window.__benchLoaf = {kind: 'none', entries: []};
    const supported = PerformanceObserver.supportedEntryTypes || [];
    const kind = supported.includes('long-animation-frame')
        ? 'long-animation-frame'
        : (supported.includes('longtask') ? 'longtask' : null);
    if (kind) {
        state.kind = kind;
        const obs = new PerformanceObserver(list => {
            for (const entry of list.getEntries()) {
                state.entries.push({
                    startTime: entry.startTime,
                    duration: entry.duration,
                    blockingDuration: typeof entry.blockingDuration === 'number'
                        ? entry.blockingDuration
                        : Math.max(0, entry.duration - 50),
                });
            }
        });
        obs.observe({type: kind, buffered: true});
    }
}
return window.__benchLoaf.kind;
"""

# A paint opportunity follows the first frame that observes the expected state.
# Keep all timing in the page clock so WebDriver round-trip time is excluded.
MEASURE = """
const [selector, ready, contentReady, enter3D, targetState, done] = arguments;
const pick = selector => [...document.querySelectorAll(selector)]
    .find(el => el.getClientRects().length && !el.disabled && !el.closest('[inert]'));
const start = performance.now();
let toggled = false;
let target;
let activeMatchMs = null;
let activePaintMs = null;
let contentMatchMs = null;
const click = target => target.dispatchEvent(new MouseEvent(
    'click', {bubbles: true, cancelable: true, view: window}));
function summarizeLoaf(endTime) {
    const entries = (window.__benchLoaf?.entries || [])
        .filter(e => e.startTime + e.duration >= start && e.startTime <= endTime);
    let maxLoafMs = 0;
    let totalBlockingMs = 0;
    for (const e of entries) {
        if (e.duration > maxLoafMs) maxLoafMs = e.duration;
        totalBlockingMs += e.blockingDuration;
    }
    return {maxLoafMs, totalBlockingMs};
}
function finish(contentEl, endTime) {
    const count = Number(contentEl?.dataset.sceneSubmissions || 0);
    const loaf = summarizeLoaf(endTime);
    const probeStart = performance.now();
    const channel = new MessageChannel();
    channel.port1.onmessage = () => {
        const postReadyInputMs = performance.now() - probeStart;
        done({
            ms: activePaintMs ?? (endTime - start),
            raf1Ms: activeMatchMs ?? (endTime - start),
            afterMatchMs: (activePaintMs ?? (endTime - start)) - (activeMatchMs ?? (endTime - start)),
            contentMs: contentReady ? (endTime - start) : (activePaintMs ?? (endTime - start)),
            postReadyInputMs,
            maxLoafMs: loaf.maxLoafMs,
            totalBlockingMs: loaf.totalBlockingMs,
            sceneSubmissions: count,
        });
    };
    channel.port2.postMessage(null);
}
function poll() {
    if (enter3D && !toggled && !document.querySelector('#stage-3d')) {
        const toggle = pick('[title="3D view"]');
        if (toggle) {
            toggled = true;
            click(toggle);
        }
    }
    if (activeMatchMs === null) {
        const result = targetState ? (target?.matches(ready) ? target : null) : pick(ready);
        if (result) {
            activeMatchMs = performance.now() - start;
            requestAnimationFrame(() => {
                activePaintMs = performance.now() - start;
                if (!contentReady) {
                    finish(result, performance.now());
                }
            });
        }
    }
    if (contentReady && activeMatchMs !== null && contentMatchMs === null) {
        const contentEl = pick(contentReady);
        if (contentEl) {
            contentMatchMs = performance.now() - start;
            requestAnimationFrame(() => {
                finish(contentEl, performance.now());
            });
            return;
        }
    }
    if (activeMatchMs !== null && !contentReady) {
        return;
    }
    if (performance.now() - start > 45000) {
        done({error: 'Timed out waiting for ' + (activeMatchMs === null ? ready : contentReady)});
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


def measure(browser, selector, ready, *, content_ready=None, enter_3d=False, target_state=False):
    result = browser.execute_async(MEASURE, selector, ready, content_ready, enter_3d, target_state, timeout=50)
    if "error" in result:
        raise RuntimeError(result["error"])
    return result


def settle_with_loaf(browser, settle_ms):
    if settle_ms <= 0:
        return {}
    start_ms = browser.execute_sync("return performance.now();")
    time.sleep(settle_ms / 1000.0)
    return browser.execute_sync("""
        const start = arguments[0];
        const end = performance.now();
        const entries = (window.__benchLoaf?.entries || [])
            .filter(e => e.startTime + e.duration >= start && e.startTime <= end);
        let maxLoafMs = 0;
        let totalBlockingMs = 0;
        for (const e of entries) {
            if (e.duration > maxLoafMs) maxLoafMs = e.duration;
            totalBlockingMs += e.blockingDuration;
        }
        return {settleMaxLoafMs: maxLoafMs, settleTotalBlockingMs: totalBlockingMs};
    """, start_ms)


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


def run(browser, url, *, demo_name="Split 42", settle_ms=0, include_open=False):
    browser.get(url + "/boardstudio/")
    browser.execute_sync(INSTALL_LOAF_OBSERVER)
    demo = 'button[aria-controls="library-demo-tray"]'
    measure(browser, None, demo)
    if not browser.execute_sync(
        "return Boolean(document.querySelector('#library-demo-tray .library-demo-card button'));"
    ):
        measure(browser, demo, '#library-demo-tray .library-demo-card button')
    split = '.library-demo-card:has(h3)'
    name = browser.execute_sync("""
        const card = [...document.querySelectorAll(arguments[0])]
            .find(el => el.querySelector('h3').textContent.trim() === arguments[1]);
        if (!card) return null;
        card.setAttribute('data-bench-demo', 'target');
        return card.querySelector('h3').textContent.trim();
    """, split, demo_name)
    if name != demo_name:
        raise RuntimeError(f"{demo_name} demo card is missing")
    opened = measure(browser, '[data-bench-demo="target"] button', active("Layout"))

    results = []

    def record(phase, action, result):
        results.append({"phase": phase, "action": action, **result})

    if include_open:
        record("open", f"Library → {demo_name}", opened)

    for cycle in ("cold tabs", "warm tabs"):
        for previous, following in zip(TABS, (*TABS[1:], TABS[0])):
            settle_stats = settle_with_loaf(browser, settle_ms)
            res = measure(
                browser,
                tab(following),
                active(following),
                content_ready=TAB_READY.get(following),
            )
            res.update(settle_stats)
            record(cycle, f"{previous} → {following}", res)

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
    parser.add_argument("--demo", action="append", help="demo keyboard name to benchmark (repeatable; default: Split 42)")
    parser.add_argument("--all-demos", action="store_true", help="benchmark Split 42, Studio 60, and Macro 12")
    parser.add_argument("--settle-ms", type=int, default=0, help="milliseconds to settle between tab clicks (default: 0)")
    parser.add_argument("--disable-gpu-rasterization", action="store_true", help="launch Chrome with --disable-gpu-rasterization (CPU 2D Skia)")
    parser.add_argument("--include-open", action="store_true", help="include initial demo open latency row")
    args = parser.parse_args()
    site = args.site.resolve()
    if not (site / "site-subpath/boardstudio/index.html").is_file():
        parser.error(f"packaged site missing under {site}; run python3 scripts/check.py build first")
    demos = list(DEMOS) if args.all_demos else (args.demo or ["Split 42"])
    chrome_args = ("--disable-gpu-rasterization",) if args.disable_gpu_rasterization else ()
    handler = importlib.import_module("serve-web").handler_for(site)

    def run_all():
        all_results = []
        for demo_name in demos:
            rows = benchmark(
                handler,
                demo_name=demo_name,
                settle_ms=args.settle_ms,
                chrome_args=chrome_args,
                include_open=args.include_open,
            )
            if len(demos) > 1:
                for row in rows:
                    row["demo"] = demo_name
            all_results.extend(rows)
        return all_results

    # Holding the lock in this process also bounds the server and driver lifetime.
    if "BOARDSTUDIO_BUILD_LOCK_FD" in os.environ:
        results = run_all()
    else:
        shallow = Path.home() / ".cache/tmp"
        shallow.mkdir(parents=True, exist_ok=True)
        with (shallow / "boardstudio-build.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            os.environ["BOARDSTUDIO_BUILD_LOCK_FD"] = str(lock.fileno())
            os.environ["TMPDIR"] = str(shallow)
            results = run_all()
    print(json.dumps(results, ensure_ascii=False))
    if len(demos) > 1:
        print("\n| Demo | Phase | Action | ms | contentMs | postInputMs | maxLoafMs | totalBlockingMs | Scene submissions |")
        print("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    else:
        print("\n| Phase | Action | ms | contentMs | postInputMs | maxLoafMs | totalBlockingMs | Scene submissions |")
        print("| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    for row in results:
        content = f'{row["contentMs"]:.2f}' if "contentMs" in row else "—"
        probe = f'{row["postReadyInputMs"]:.2f}' if "postReadyInputMs" in row else "—"
        loaf = f'{row["maxLoafMs"]:.2f}' if "maxLoafMs" in row else "—"
        tbt = f'{row["totalBlockingMs"]:.2f}' if "totalBlockingMs" in row else "—"
        subs = row["sceneSubmissions"] or "—"
        if len(demos) > 1:
            print(f'| {row["demo"]} | {row["phase"]} | {row["action"]} | {row["ms"]:.2f} | {content} | {probe} | {loaf} | {tbt} | {subs} |')
        else:
            print(f'| {row["phase"]} | {row["action"]} | {row["ms"]:.2f} | {content} | {probe} | {loaf} | {tbt} | {subs} |')


def benchmark(handler, *, demo_name="Split 42", settle_ms=0, chrome_args=(), include_open=False):
    with browser_tools.serve(handler) as url, browser_tools.WebDriverSession(timeout=600, chrome_args=chrome_args) as browser:
        results = run(browser, url, demo_name=demo_name, settle_ms=settle_ms, include_open=include_open)
        browser.check_page_errors()
        return results


if __name__ == "__main__":
    main()
