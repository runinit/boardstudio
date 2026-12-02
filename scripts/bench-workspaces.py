#!/usr/bin/env python3
"""Measure packaged Split 42 workspace paint and interaction latency in Chrome."""

from __future__ import annotations

import argparse
import fcntl
import importlib
import json
import os
from pathlib import Path
import statistics
import time

import browser_tools

SITE = Path(__file__).resolve().parents[1] / "web/target/site"
TABS = ("Layout", "PCB", "Keymap", "Keycaps", "Case", "Parts")
TAB_PHASES = ("cold tabs", "warm tabs")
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
    const state = window.__benchLoaf = {kind: 'none', entries: [], drain: () => {}};
    const supported = PerformanceObserver.supportedEntryTypes || [];
    const kind = supported.includes('long-animation-frame')
        ? 'long-animation-frame'
        : (supported.includes('longtask') ? 'longtask' : null);
    if (kind) {
        state.kind = kind;
        const push = entries => {
            for (const entry of entries) {
                state.entries.push({
                    startTime: entry.startTime,
                    duration: entry.duration,
                    blockingDuration: typeof entry.blockingDuration === 'number'
                        ? entry.blockingDuration
                        : Math.max(0, entry.duration - 50),
                });
            }
        };
        const obs = new PerformanceObserver(list => push(list.getEntries()));
        obs.observe({type: kind, buffered: true});
        // Entries of a frame that already ended but whose observer callback
        // has not run yet are only reachable through takeRecords().
        state.drain = () => push(obs.takeRecords());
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
// All latencies are fixed at `endTime` (inside the presenting rAF). The frame
// containing that rAF is reported as a LoAF only after it ends, so the LoAF
// summary waits for the next frame boundary and drains pending records first;
// the window still ends at `endTime`, excluding later frames.
function finish(contentEl, endTime) {
    const count = Number(contentEl?.dataset.sceneSubmissions || 0);
    const probeStart = performance.now();
    const channel = new MessageChannel();
    channel.port1.onmessage = () => {
        const postReadyInputMs = performance.now() - probeStart;
        requestAnimationFrame(() => {
            const after = new MessageChannel();
            after.port1.onmessage = () => {
                window.__benchLoaf?.drain();
                const loaf = summarizeLoaf(endTime);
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
            after.port2.postMessage(null);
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
        window.__benchLoaf?.drain();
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
    # Settle windows follow the measured action, so `settle*` columns report
    # the work that action deferred past its paint, and every switch starts
    # from the same settled (or, at 0 ms, back-to-back) state.
    opened.update(settle_with_loaf(browser, settle_ms))

    results = []

    def record(phase, action, result):
        results.append({"phase": phase, "action": action, "settleMs": settle_ms, **result})

    if include_open:
        record("open", f"Library → {demo_name}", opened)

    for cycle in TAB_PHASES:
        for previous, following in zip(TABS, (*TABS[1:], TABS[0])):
            res = measure(
                browser,
                tab(following),
                active(following),
                content_ready=TAB_READY.get(following),
            )
            res.update(settle_with_loaf(browser, settle_ms))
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


def add_adjacent_sums(rows):
    """Add `adjMs`: a tab switch's `ms` plus the next consecutive switch's `ms`.

    Work deferred past one switch's paint lands in the next switch, so a fix
    that only moves work shows up here even when its own row gets faster.
    """
    tabs = [row for row in rows if row["phase"] in TAB_PHASES]
    for row, following in zip(tabs, tabs[1:]):
        if row.get("demo") == following.get("demo"):
            row["adjMs"] = row["ms"] + following["ms"]


NUMERIC = ("raf1Ms", "ms", "contentMs", "adjMs", "postReadyInputMs", "maxLoafMs",
           "totalBlockingMs", "settleMaxLoafMs", "settleTotalBlockingMs", "sceneSubmissions")


def median_rows(runs):
    """Median of each numeric field per (demo, phase, action) across runs."""
    groups = {}
    for rows in runs:
        for row in rows:
            key = (row.get("demo"), row["phase"], row["action"])
            groups.setdefault(key, []).append(row)
    medians = []
    for (demo, phase, action), rows in groups.items():
        row = {"phase": phase, "action": action, "runs": len(rows)}
        if demo is not None:
            row["demo"] = demo
        for field in NUMERIC:
            values = [entry[field] for entry in rows if entry.get(field) is not None]
            if values:
                row[field] = statistics.median(values)
        medians.append(row)
    return medians


def print_table(rows, *, with_demo, repeats, settle_ms):
    columns = [("raf1Ms", "raf1Ms"), ("ms", "ms (raf2)"), ("contentMs", "contentMs"),
               ("adjMs", "adjMs"), ("postReadyInputMs", "postInputMs"), ("maxLoafMs", "maxLoafMs"),
               ("totalBlockingMs", "totalBlockingMs"), ("settleMaxLoafMs", "settleMaxLoafMs"),
               ("settleTotalBlockingMs", "settleTotalBlockingMs"), ("sceneSubmissions", "Scene submissions")]
    head = (["Demo"] if with_demo else []) + ["Phase", "Action"] + [title for _, title in columns]
    align = (["---"] if with_demo else []) + ["---", "---"] + ["---:"] * len(columns)
    if repeats > 1:
        print(f"\nMedians over {repeats} runs.")
    if settle_ms > 0:
        print(f"Each action is followed by a {settle_ms} ms settle; settle* columns report work it deferred past its paint.")
    else:
        print("Back-to-back switches (--settle-ms 0): a row can include the previous switch's deferred work; compare adjMs.")
    print("adjMs = this tab switch + the next one; spillover past raf2 raises it even when this row's ms drops.")
    print("\n| " + " | ".join(head) + " |")
    print("| " + " | ".join(align) + " |")
    for row in rows:
        cells = ([row["demo"]] if with_demo else []) + [row["phase"], row["action"]]
        for field, _ in columns:
            value = row.get(field)
            if field == "sceneSubmissions":
                cells.append(f"{value:g}" if value else "—")
            else:
                cells.append("—" if value is None else f"{value:.2f}")
        print("| " + " | ".join(cells) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--site", type=Path, default=SITE, help="packaged site directory")
    parser.add_argument("--demo", action="append", help="demo keyboard name to benchmark (repeatable; default: Split 42)")
    parser.add_argument("--all-demos", action="store_true", help="benchmark Split 42, Studio 60, and Macro 12")
    parser.add_argument("--settle-ms", type=int, default=0, help="milliseconds to settle after each measured tab switch (default: 0)")
    parser.add_argument("--repeats", type=int, default=1, help="fresh-browser runs per demo; >1 prints per-row medians (default: 1)")
    parser.add_argument("--disable-gpu-rasterization", action="store_true", help="launch Chrome with --disable-gpu-rasterization (CPU 2D Skia)")
    parser.add_argument("--include-open", action="store_true", help="include initial demo open latency row")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be at least 1")
    site = args.site.resolve()
    if not (site / "site-subpath/boardstudio/index.html").is_file():
        parser.error(f"packaged site missing under {site}; run python3 scripts/check.py build first")
    demos = list(DEMOS) if args.all_demos else (args.demo or ["Split 42"])
    chrome_args = ("--disable-gpu-rasterization",) if args.disable_gpu_rasterization else ()
    handler = importlib.import_module("serve-web").handler_for(site)

    def run_all():
        runs = []
        for run_index in range(args.repeats):
            all_results = []
            for demo_name in demos:
                rows = benchmark(
                    handler,
                    demo_name=demo_name,
                    settle_ms=args.settle_ms,
                    chrome_args=chrome_args,
                    include_open=args.include_open,
                )
                for row in rows:
                    if len(demos) > 1:
                        row["demo"] = demo_name
                    if args.repeats > 1:
                        row["run"] = run_index + 1
                all_results.extend(rows)
            add_adjacent_sums(all_results)
            runs.append(all_results)
        return runs

    # Holding the lock in this process also bounds the server and driver lifetime.
    if "BOARDSTUDIO_BUILD_LOCK_FD" in os.environ:
        runs = run_all()
    else:
        shallow = Path.home() / ".cache/tmp"
        shallow.mkdir(parents=True, exist_ok=True)
        with (shallow / "boardstudio-build.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            os.environ["BOARDSTUDIO_BUILD_LOCK_FD"] = str(lock.fileno())
            os.environ["TMPDIR"] = str(shallow)
            runs = run_all()
    print(json.dumps([row for rows in runs for row in rows], ensure_ascii=False))
    rows = runs[0] if args.repeats == 1 else median_rows(runs)
    print_table(rows, with_demo=len(demos) > 1, repeats=args.repeats, settle_ms=args.settle_ms)


def benchmark(handler, *, demo_name="Split 42", settle_ms=0, chrome_args=(), include_open=False):
    with browser_tools.serve(handler) as url, browser_tools.WebDriverSession(timeout=600, chrome_args=chrome_args) as browser:
        results = run(browser, url, demo_name=demo_name, settle_ms=settle_ms, include_open=include_open)
        browser.check_page_errors()
        return results


if __name__ == "__main__":
    main()
