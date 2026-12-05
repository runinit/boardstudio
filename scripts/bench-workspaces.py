#!/usr/bin/env python3
"""Measure packaged workspace paint, phase, LoAF, and interaction latency in Chrome."""

from __future__ import annotations

import argparse
from collections import defaultdict
import fcntl
import importlib
import json
import os
from pathlib import Path
import re
import statistics
import sys
import tempfile
import time

import browser_tools

SITE = Path(__file__).resolve().parents[1] / "web/target/site"
REPO_ROOT = Path(__file__).resolve().parents[1]
TABS = ("Layout", "PCB", "Keymap", "Keycaps", "Case", "Parts")
TAB_PHASES = ("cold tabs", "warm tabs")
SCENARIOS = ("default", "boot", "edit-to-case", "gasket-drag", "all")
DEMOS = ("Split 42", "Studio 60", "Macro 12")
STRESS_DEMOS = ("Stress 200", "Stress 625")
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
TRACE_CATEGORIES = (
    "devtools.timeline,disabled-by-default-devtools.timeline.frame,"
    "disabled-by-default-v8.cpu_profiler,gpu,cc,viz,blink.user_timing"
)
TRACE_START_MARK = "__bench_trace_start"
TRACE_END_MARK = "__bench_trace_end"

INSTALL_LOAF_OBSERVER = """
if (typeof performance.clearMarks === 'function') performance.clearMarks();
if (typeof performance.clearMeasures === 'function') performance.clearMeasures();
if (!window.__benchLoaf) {
    const state = window.__benchLoaf = {kind: 'none', entries: [], drain: () => {}};
    const supported = PerformanceObserver.supportedEntryTypes || [];
    const kind = supported.includes('long-animation-frame')
        ? 'long-animation-frame'
        : (supported.includes('longtask') ? 'longtask' : null);
    if (kind) {
        state.kind = kind;
        const shortUrl = url => {
            if (!url) return '';
            const clean = String(url).split('?')[0];
            const parts = clean.split('/');
            return parts[parts.length - 1] || clean;
        };
        const push = entries => {
            for (const entry of entries) {
                const rawScripts = Array.isArray(entry.scripts) ? entry.scripts : [];
                const scripts = rawScripts
                    .map(s => ({
                        invoker: s.invoker || s.name || '',
                        sourceURL: shortUrl(s.sourceURL),
                        startTime: s.startTime,
                        duration: s.duration,
                        forcedStyleAndLayoutDuration: typeof s.forcedStyleAndLayoutDuration === 'number'
                            ? s.forcedStyleAndLayoutDuration : 0,
                    }))
                    .sort((a, b) => b.duration - a.duration)
                    .slice(0, 5);
                state.entries.push({
                    startTime: entry.startTime,
                    duration: entry.duration,
                    blockingDuration: typeof entry.blockingDuration === 'number'
                        ? entry.blockingDuration
                        : Math.max(0, entry.duration - 50),
                    renderStart: typeof entry.renderStart === 'number' ? entry.renderStart : 0,
                    styleAndLayoutStart: typeof entry.styleAndLayoutStart === 'number'
                        ? entry.styleAndLayoutStart : 0,
                    scripts,
                });
            }
        };
        const obs = new PerformanceObserver(list => push(list.getEntries()));
        obs.observe({type: kind, buffered: true});
        // Entries of a frame that already ended but whose observer callback
        // has not run yet are only reachable through takeRecords().
        state.drain = () => push(obs.takeRecords());
    }
} else {
    window.__benchLoaf.entries.length = 0;
}
return window.__benchLoaf.kind;
"""

QUERY_GL_RENDERER = """
try {
    const c = document.createElement('canvas');
    const gl = c.getContext('webgl2') || c.getContext('webgl');
    if (!gl) return 'webgl-unavailable';
    const ext = gl.getExtension('WEBGL_debug_renderer_info');
    const renderer = ext
        ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)
        : gl.getParameter(gl.RENDERER);
    return String(renderer || 'unknown');
} catch (e) {
    return 'error:' + String(e);
}
"""

# Shared JS helpers injected into MEASURE and settle_with_loaf:
# - `computeUnattributedMs(entry)`: computes non-script LoAF frame duration
#   outside JS scripts for one LoAF entry (this includes browser style, layout,
#   paint, compositor back-pressure, and GPU/SwiftShader raster wait):
#     * If `scripts` is empty, the entire LoAF `duration` is unattributed.
#     * Otherwise, sum:
#       1) pre-render non-script time before `renderStart`:
#          `max(0, renderStart - lastPreRenderScriptEnd)` (when `renderStart > startTime`)
#       2) post-script tail through `frameEnd = startTime + duration`:
#          `max(0, frameEnd - max(renderStart || startTime, lastScriptEnd))`
# - Window attribution (avoids double-counting across [start, endTime],
#   (endTime, stableAt], and (settleStart, settleEnd]):
#     * Primary action window (`strictStart = false`): matches entries with
#       `end >= windowStart && startTime <= windowEnd`; spans spilling past
#       `windowEnd` are included here and flagged `afterEnd: true`.
#     * Post-paint / settle windows (`strictStart = true`): match entries with
#       `startTime > windowStart && startTime <= windowEnd`, so entries already
#       attributed to an earlier window are never double-counted.
LOAF_AND_PHASES_HELPERS = """
function computeUnattributedMs(e) {
    const scripts = Array.isArray(e.scripts) ? e.scripts : [];
    const frameEnd = e.startTime + e.duration;
    if (!scripts.length) return e.duration;
    let lastScriptEnd = e.startTime;
    let lastPreRenderEnd = e.startTime;
    const hasRenderStart = typeof e.renderStart === 'number' && e.renderStart > e.startTime;
    for (const s of scripts) {
        const sEnd = s.startTime + s.duration;
        if (sEnd > lastScriptEnd) lastScriptEnd = sEnd;
        if (hasRenderStart && s.startTime < e.renderStart && sEnd > lastPreRenderEnd) {
            lastPreRenderEnd = Math.min(sEnd, e.renderStart);
        }
    }
    const preRenderWait = hasRenderStart ? Math.max(0, e.renderStart - lastPreRenderEnd) : 0;
    const tailAnchor = hasRenderStart ? Math.max(e.renderStart, lastScriptEnd) : lastScriptEnd;
    const postScriptWait = Math.max(0, frameEnd - tailAnchor);
    return Math.min(e.duration, preRenderWait + postScriptWait);
}
function summarizeLoafWindow(windowStart, windowEnd, strictStart = false) {
    const entries = (window.__benchLoaf?.entries || []).filter(e => {
        if (strictStart) {
            return e.startTime > windowStart && e.startTime <= windowEnd;
        }
        return e.startTime + e.duration >= windowStart && e.startTime <= windowEnd;
    });
    let maxLoafMs = 0;
    let totalBlockingMs = 0;
    let unattributedMs = 0;
    const allScripts = [];
    for (const e of entries) {
        if (e.duration > maxLoafMs) maxLoafMs = e.duration;
        totalBlockingMs += e.blockingDuration;
        unattributedMs += computeUnattributedMs(e);
        for (const s of (e.scripts || [])) {
            if (s.duration >= 5) {
                allScripts.push({
                    invoker: s.invoker,
                    sourceURL: s.sourceURL,
                    duration: Math.round(s.duration * 100) / 100,
                    forcedStyleAndLayoutDuration: Math.round(s.forcedStyleAndLayoutDuration * 100) / 100,
                });
            }
        }
    }
    allScripts.sort((a, b) => b.duration - a.duration);
    return {
        maxLoafMs,
        totalBlockingMs,
        unattributedMs,
        loafScripts: allScripts.slice(0, 3),
    };
}
function summarizePhasesWindow(windowStart, windowEnd, strictStart = false) {
    const entries = (typeof performance.getEntriesByType === 'function')
        ? performance.getEntriesByType('measure')
        : [];
    const grouped = {};
    for (const e of entries) {
        const eEnd = e.startTime + e.duration;
        const matches = strictStart
            ? (e.startTime > windowStart && e.startTime <= windowEnd)
            : (eEnd >= windowStart && e.startTime <= windowEnd);
        if (!matches) continue;
        let bucket = grouped[e.name];
        if (!bucket) {
            bucket = grouped[e.name] = {sum: 0, count: 0, maxEnd: -Infinity};
        }
        bucket.sum += e.duration;
        bucket.count += 1;
        if (eEnd > bucket.maxEnd) bucket.maxEnd = eEnd;
    }
    const phases = {};
    for (const key of Object.keys(grouped).sort()) {
        const b = grouped[key];
        phases[key] = {
            sum: Math.round(b.sum * 100) / 100,
            count: b.count,
            maxEndRelMs: Math.round((b.maxEnd - windowStart) * 100) / 100,
            afterEnd: b.maxEnd > windowEnd,
        };
    }
    return phases;
}
"""

# A paint opportunity follows the first frame that observes the expected state.
# Keep all timing in the page clock so WebDriver round-trip time is excluded.
MEASURE = LOAF_AND_PHASES_HELPERS + """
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
// All primary latencies are fixed at `endTime` (inside the presenting rAF).
// The frame containing that rAF is reported as a LoAF only after it ends, so
// the LoAF summary waits for the next frame boundary and drains pending records
// first; the window still ends at `endTime`, excluding later frames.
// After capturing `postReadyInputMs` and the `endTime` LoAF/phases snapshot,
// we observe rAF spacing until 3 consecutive callbacks arrive < 20 ms apart
// (capped at 2000 ms after `endTime`) to report `stableMs`.
function readSceneSubmissions(fallbackEl, readySel, contentReadySel) {
    const el = (contentReadySel ? pick(contentReadySel) : null)
        || (readySel ? pick(readySel) : null)
        || pick('canvas[data-renderer-state="active"][data-case-viewer-canvas]')
        || pick('#stage-3d canvas[data-renderer-state="active"][data-render-submissions]')
        || (fallbackEl && fallbackEl.isConnected ? fallbackEl : null);
    return Number(el?.dataset?.sceneSubmissions || fallbackEl?.dataset?.sceneSubmissions || 0);
}
function finish(contentEl, endTime) {
    const count = readSceneSubmissions(contentEl, ready, contentReady);
    const probeStart = performance.now();
    const channel = new MessageChannel();
    channel.port1.onmessage = () => {
        const postReadyInputMs = performance.now() - probeStart;
        requestAnimationFrame(() => {
            const firstAfterEnd = performance.now();
            const after = new MessageChannel();
            after.port1.onmessage = () => {
                window.__benchLoaf?.drain();
                const loaf = summarizeLoafWindow(start, endTime, false);
                const phases = summarizePhasesWindow(start, endTime, false);
                let lastRaf = firstAfterEnd;
                let streak = (firstAfterEnd - endTime) < 20 ? 1 : 0;
                const emit = (stableMs, stableAt) => {
                    window.__benchLoaf?.drain();
                    const postLoaf = summarizeLoafWindow(endTime, stableAt, true);
                    const postPhases = summarizePhasesWindow(endTime, stableAt, true);
                    const stableSceneSubmissions = readSceneSubmissions(contentEl, ready, contentReady);
                    const payload = {
                        ms: activePaintMs ?? (endTime - start),
                        raf1Ms: activeMatchMs ?? (endTime - start),
                        afterMatchMs: (activePaintMs ?? (endTime - start)) - (activeMatchMs ?? (endTime - start)),
                        contentMs: contentReady ? (endTime - start) : (activePaintMs ?? (endTime - start)),
                        postReadyInputMs,
                        maxLoafMs: loaf.maxLoafMs,
                        totalBlockingMs: loaf.totalBlockingMs,
                        unattributedMs: loaf.unattributedMs,
                        stableMs,
                        postPaintMaxLoafMs: postLoaf.maxLoafMs,
                        postPaintTbtMs: postLoaf.totalBlockingMs,
                        postPaintUnattributedMs: postLoaf.unattributedMs,
                        sceneSubmissions: count,
                        stableSceneSubmissions,
                    };
                    if (loaf.loafScripts.length) payload.loafScripts = loaf.loafScripts;
                    if (Object.keys(phases).length) payload.phases = phases;
                    if (postLoaf.loafScripts.length) payload.postPaintLoafScripts = postLoaf.loafScripts;
                    if (Object.keys(postPhases).length) payload.postPaintPhases = postPhases;
                    done(payload);
                };
                function waitStable() {
                    const now = performance.now();
                    if (now - lastRaf < 20) {
                        streak += 1;
                    } else {
                        streak = 0;
                    }
                    lastRaf = now;
                    if (streak >= 3) {
                        emit(now - start, now);
                    } else if (now - endTime >= 2000) {
                        emit(null, now);
                    } else {
                        requestAnimationFrame(waitStable);
                    }
                }
                requestAnimationFrame(waitStable);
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

SETTLE_SCRIPT = LOAF_AND_PHASES_HELPERS + """
const start = arguments[0];
const end = performance.now();
window.__benchLoaf?.drain();
const loaf = summarizeLoafWindow(start, end, true);
const phases = summarizePhasesWindow(start, end, true);
const out = {
    settleMaxLoafMs: loaf.maxLoafMs,
    settleTotalBlockingMs: loaf.totalBlockingMs,
    settleUnattributedMs: loaf.unattributedMs,
};
if (Object.keys(phases).length) out.settlePhases = phases;
return out;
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

MEASURE_BOOT = LOAF_AND_PHASES_HELPERS + """
const done = arguments[0];
const pick = selector => [...document.querySelectorAll(selector)]
    .find(el => el.getClientRects().length && !el.disabled && !el.closest('[inert]'));
if (!window.__benchLoaf) {
    const state = window.__benchLoaf = {kind: 'none', entries: [], drain: () => {}};
    const supported = PerformanceObserver.supportedEntryTypes || [];
    const kind = supported.includes('long-animation-frame')
        ? 'long-animation-frame'
        : (supported.includes('longtask') ? 'longtask' : null);
    if (kind) {
        state.kind = kind;
        const shortUrl = url => {
            if (!url) return '';
            const clean = String(url).split('?')[0];
            const parts = clean.split('/');
            return parts[parts.length - 1] || clean;
        };
        const push = entries => {
            for (const entry of entries) {
                const rawScripts = Array.isArray(entry.scripts) ? entry.scripts : [];
                const scripts = rawScripts
                    .map(s => ({
                        invoker: s.invoker || s.name || '',
                        sourceURL: shortUrl(s.sourceURL),
                        startTime: s.startTime,
                        duration: s.duration,
                        forcedStyleAndLayoutDuration: typeof s.forcedStyleAndLayoutDuration === 'number'
                            ? s.forcedStyleAndLayoutDuration : 0,
                    }))
                    .sort((a, b) => b.duration - a.duration)
                    .slice(0, 5);
                state.entries.push({
                    startTime: entry.startTime,
                    duration: entry.duration,
                    blockingDuration: typeof entry.blockingDuration === 'number'
                        ? entry.blockingDuration
                        : Math.max(0, entry.duration - 50),
                    renderStart: typeof entry.renderStart === 'number' ? entry.renderStart : 0,
                    styleAndLayoutStart: typeof entry.styleAndLayoutStart === 'number'
                        ? entry.styleAndLayoutStart : 0,
                    scripts,
                });
            }
        };
        const obs = new PerformanceObserver(list => push(list.getEntries()));
        obs.observe({type: kind, buffered: true});
        state.drain = () => push(obs.takeRecords());
    }
}
const bootPollStart = performance.now();
let toggledTray = false;
function finishBoot(raf1Ms, endTime) {
    const channel = new MessageChannel();
    channel.port1.onmessage = () => {
        requestAnimationFrame(() => {
            const after = new MessageChannel();
            after.port1.onmessage = () => {
                window.__benchLoaf?.drain();
                const loaf = summarizeLoafWindow(0, endTime, false);
                const phases = summarizePhasesWindow(0, endTime, false);
                const bootSpans = {};
                for (const [key, value] of Object.entries(phases)) {
                    if (key.startsWith('bs:boot_')) bootSpans[key] = value;
                }
                const wasmResources = (typeof performance.getEntriesByType === 'function'
                    ? performance.getEntriesByType('resource')
                    : [])
                    .filter(e => typeof e.name === 'string' && e.name.includes('_bg.wasm'))
                    .map(e => ({
                        name: e.name.split('?')[0].split('/').pop() || e.name,
                        transferSize: e.transferSize ?? 0,
                        encodedBodySize: e.encodedBodySize ?? 0,
                        decodedBodySize: e.decodedBodySize ?? 0,
                        durationMs: Math.round((e.duration ?? 0) * 100) / 100,
                        fetchMs: e.responseStart > 0 && e.fetchStart >= 0
                            ? Math.round((e.responseStart - e.fetchStart) * 100) / 100
                            : 0,
                        responseMs: e.responseEnd >= e.responseStart
                            ? Math.round((e.responseEnd - e.responseStart) * 100) / 100
                            : 0,
                    }));
                const payload = {
                    ms: endTime,
                    raf1Ms,
                    afterMatchMs: endTime - raf1Ms,
                    contentMs: endTime,
                    maxLoafMs: loaf.maxLoafMs,
                    totalBlockingMs: loaf.totalBlockingMs,
                    unattributedMs: loaf.unattributedMs,
                };
                if (loaf.loafScripts.length) payload.loafScripts = loaf.loafScripts;
                if (Object.keys(phases).length) payload.phases = phases;
                if (Object.keys(bootSpans).length) payload.bootSpans = bootSpans;
                if (wasmResources.length) {
                    payload.wasm = wasmResources[0];
                    payload.wasmResources = wasmResources;
                }
                done(payload);
            };
            after.port2.postMessage(null);
        });
    };
    channel.port2.postMessage(null);
}
(function pollBoot() {
    const demoCardBtn = pick('#library-demo-tray .library-demo-card button');
    if (demoCardBtn) {
        const raf1Ms = performance.now();
        requestAnimationFrame(() => finishBoot(raf1Ms, performance.now()));
        return;
    }
    if (!toggledTray && !document.querySelector('#m1-library-landing-content p[role="status"]')) {
        const trayBtn = pick('button[aria-controls="library-demo-tray"]');
        if (trayBtn && document.querySelector('#projectGrid .project-card button')) {
            toggledTray = true;
            trayBtn.dispatchEvent(new MouseEvent('click', {bubbles: true, cancelable: true, view: window}));
        }
    }
    if (performance.now() - bootPollStart > 45000) {
        done({error: 'Timed out waiting for Library demo cards to become interactive'});
    } else {
        requestAnimationFrame(pollBoot);
    }
})();
"""

GASKET_DRAG_PROBE = """
const done = arguments[0];
import(new URL('assets/renderer/boardstudio_renderer_wasm.js', document.baseURI))
    .then(({Renderer}) => {
        const proto = Renderer.prototype;
        if (!proto.__benchGasketOrigSetHandles) {
            proto.__benchGasketOrigSetHandles = proto.setHandles;
            proto.__benchGasketOrigSetLivePreview = proto.setLivePreview;
        }
        const origSetHandles = proto.__benchGasketOrigSetHandles;
        const origSetLivePreview = proto.__benchGasketOrigSetLivePreview;
        const probe = window.workspaceBenchGasketDrag = {
            armed: false,
            down: false,
            renderer: null,
            latestHandles: [],
            moveStart: undefined,
            moveEnd: undefined,
            sawHandles: false,
            sawLivePreview: false,
        };
        if (!window.__benchGasketDragListeners) {
            window.__benchGasketDragListeners = true;
            document.addEventListener('pointerdown', event => {
                const state = window.workspaceBenchGasketDrag;
                if (state?.armed && event.isTrusted && event.button === 0
                    && event.target.closest('canvas[data-case-viewer-canvas]')) {
                    state.down = true;
                }
            }, true);
            document.addEventListener('pointermove', event => {
                const state = window.workspaceBenchGasketDrag;
                // Pointer capture retargets `pointermove` to the capturing
                // viewport wrapper `<div>`, whose `.closest('canvas...')` is
                // null; once `state.down` fired on the Case canvas, the next
                // trusted primary-button `pointermove` starts the drag frame.
                if (state?.armed && state.down && state.moveStart === undefined && event.isTrusted
                    && (event.buttons & 1) !== 0) {
                    state.moveStart = performance.now();
                }
            }, true);
        }
        const scheduleMoveEnd = state => {
            if (state.moveStart === undefined || state.moveScheduled) return;
            state.moveScheduled = true;
            requestAnimationFrame(() => requestAnimationFrame(() => {
                state.moveEnd ??= performance.now();
            }));
        };
        proto.setHandles = function (handles, ...rest) {
            const state = window.workspaceBenchGasketDrag;
            if (state && Array.isArray(handles)) {
                state.renderer = this;
                state.latestHandles = handles;
                if (state.moveStart !== undefined) {
                    state.sawHandles = true;
                    scheduleMoveEnd(state);
                }
            }
            return origSetHandles.call(this, handles, ...rest);
        };
        proto.setLivePreview = function (preview, ...rest) {
            const state = window.workspaceBenchGasketDrag;
            if (state && state.moveStart !== undefined && preview !== null && preview !== undefined) {
                state.sawLivePreview = true;
                scheduleMoveEnd(state);
            }
            return origSetLivePreview.call(this, preview, ...rest);
        };
        done(null);
    }).catch(error => done(String(error)));
"""


def target_url(base_url: str, *, stress: bool = False) -> str:
    url = f"{base_url.rstrip('/')}/boardstudio/"
    return f"{url}?fixtures=stress" if stress else url


def resolve_demos(*, demo=None, all_demos: bool = False, stress: bool = False) -> list[str]:
    if all_demos:
        return list(DEMOS) + (list(STRESS_DEMOS) if stress else [])
    if demo:
        return list(demo)
    if stress:
        return list(STRESS_DEMOS)
    return ["Split 42"]


def stress_enabled_for(*, stress: bool = False, demos=()) -> bool:
    return stress or any(name in STRESS_DEMOS for name in demos)


def measure_boot(browser):
    result = browser.execute_async(MEASURE_BOOT, timeout=50)
    if "error" in result:
        raise RuntimeError(result["error"])
    return result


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
    return browser.execute_sync(SETTLE_SCRIPT, start_ms)


def matches_trace_target(trace_target: str | None, phase: str, action: str) -> bool:
    if not trace_target:
        return False
    qualified = f"{phase}:{action}"
    return trace_target == qualified or trace_target == action or trace_target in qualified


def slugify(text: str) -> str:
    slug = re.sub(r"[^a-zA-Z0-9]+", "-", text).strip("-").lower()
    return slug or "trace"


def extract_trace_events(perf_log_entries) -> list[dict]:
    events = []
    for entry in perf_log_entries:
        raw = entry.get("message")
        if not isinstance(raw, str):
            continue
        try:
            outer = json.loads(raw)
        except ValueError:
            continue
        msg = outer.get("message", outer)
        if msg.get("method") == "Tracing.dataCollected":
            params = msg.get("params")
            if isinstance(params, dict):
                events.append(params)
            elif isinstance(params, list):
                events.extend(item for item in params if isinstance(item, dict))
    return events


def slice_trace_window(events: list[dict]) -> list[dict]:
    """Slice trace events to [__bench_trace_start, __bench_trace_end] while preserving metadata."""
    starts = [e["ts"] for e in events if e.get("name") == TRACE_START_MARK and isinstance(e.get("ts"), (int, float))]
    ends = [e["ts"] for e in events if e.get("name") == TRACE_END_MARK and isinstance(e.get("ts"), (int, float))]
    if not starts or not ends:
        return events
    t0, t1 = starts[-1], ends[-1]
    if t1 < t0:
        return events
    sliced = []
    for event in events:
        if event.get("ph") == "M" or event.get("name") == "Profile":
            sliced.append(event)
            continue
        ts = event.get("ts")
        if not isinstance(ts, (int, float)):
            continue
        if event.get("name") == "ProfileChunk" and ts <= t1:
            sliced.append(event)
            continue
        dur = event.get("dur")
        end_ts = ts + dur if isinstance(dur, (int, float)) and dur > 0 else ts
        if end_ts >= t0 and ts <= t1:
            sliced.append(event)
    return sliced


def summarize_trace_events(events: list[dict], *, top_n: int = 12) -> tuple[list[tuple[str, float, int]], list[tuple[str, float]]]:
    by_name: dict[str, list[float]] = defaultdict(list)
    by_cat: dict[str, float] = defaultdict(float)
    for event in events:
        dur_us = event.get("dur")
        if not isinstance(dur_us, (int, float)) or dur_us <= 0:
            continue
        dur_ms = dur_us / 1000.0
        name = str(event.get("name") or "unknown")
        by_name[name].append(dur_ms)
        cats = str(event.get("cat") or "uncategorized").split(",")
        primary = cats[0].strip() or "uncategorized"
        by_cat[primary] += dur_ms
    top_events = sorted(
        ((name, sum(vals), len(vals)) for name, vals in by_name.items()),
        key=lambda item: item[1],
        reverse=True,
    )[:top_n]
    top_cats = sorted(by_cat.items(), key=lambda item: item[1], reverse=True)
    return top_events, top_cats


def save_trace(events: list[dict], out_path: Path, label: str) -> None:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps({"traceEvents": events}, ensure_ascii=False))
    top_events, top_cats = summarize_trace_events(events)
    print(f"[trace] {label}: {len(events)} events -> {out_path}", file=sys.stderr)
    if top_cats:
        cat_str = ", ".join(f"{cat}={ms:.1f}ms" for cat, ms in top_cats[:8])
        print(f"[trace] categories: {cat_str}", file=sys.stderr)
    for name, total_ms, count in top_events:
        print(f"[trace]   {total_ms:8.2f} ms ({count:4d}x) {name}", file=sys.stderr)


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


# Layout selects a part on `pointerdown` (not `click`), so press and release the
# primary pointer at the centre of the part's hit area and wait for selection.
SELECT_PART_SCRIPT = """
const [hitSelector, selectedSelector, done] = arguments;
const hit = [...document.querySelectorAll(hitSelector)].find(el => el.getClientRects().length);
if (!hit) {
    done({error: 'Missing target ' + hitSelector});
    return;
}
const part = hit.closest('[data-geometry="scene-part"]');
const rect = hit.getBoundingClientRect();
const init = {
    bubbles: true, cancelable: true, composed: true, view: window,
    pointerId: 1, pointerType: 'mouse', isPrimary: true, button: 0,
    clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 2,
};
hit.dispatchEvent(new PointerEvent('pointerdown', {...init, buttons: 1}));
hit.dispatchEvent(new PointerEvent('pointerup', {...init, buttons: 0}));
const start = performance.now();
(function poll() {
    if (document.querySelector(selectedSelector)) {
        done({partId: part?.dataset?.partId ?? null});
    } else if (performance.now() - start > 10000) {
        done({error: 'Timed out waiting for ' + selectedSelector});
    } else {
        requestAnimationFrame(poll);
    }
})();
"""

# Nudge the selection with ArrowRight and wait until the part's SVG transform
# actually changes, so the Case switch is timed against a real edit.
NUDGE_PART_SCRIPT = """
const [partId, done] = arguments;
const svg = document.querySelector('#stage-2d svg[role="group"]');
const partSelector = `#stage-2d svg [data-geometry="scene-part"][data-part-id="${CSS.escape(partId)}"]`;
const transformOf = () => document.querySelector(partSelector)?.getAttribute('transform') ?? null;
const before = transformOf();
if (!svg || before === null) {
    done({error: 'Layout 2D SVG canvas or selected part missing for edit-to-case scenario'});
    return;
}
svg.focus();
for (const type of ['keydown', 'keyup']) {
    svg.dispatchEvent(new KeyboardEvent(type, {
        key: 'ArrowRight', code: 'ArrowRight', bubbles: true, cancelable: true,
    }));
}
const start = performance.now();
(function poll() {
    const after = transformOf();
    if (after !== null && after !== before) {
        done({before, after});
    } else if (performance.now() - start > 10000) {
        done({error: 'ArrowRight did not move the selected part: ' + before});
    } else {
        requestAnimationFrame(poll);
    }
})();
"""


def select_part(browser, hit_selector, selected_selector):
    result = browser.execute_async(SELECT_PART_SCRIPT, hit_selector, selected_selector, timeout=15)
    if "error" in result:
        raise RuntimeError(result["error"])
    if not result.get("partId"):
        raise RuntimeError("Selected Layout part has no data-part-id")
    return result["partId"]


def nudge_part(browser, part_id):
    result = browser.execute_async(NUDGE_PART_SCRIPT, part_id, timeout=15)
    if "error" in result:
        raise RuntimeError(result["error"])
    return result


def gasket_drag_events(x1, y1, x2, y2, *, steps=5, step_duration_ms=25):
    """One WebDriver pointer sequence: move to the handle, down, drag through.

    The down and all moves MUST stay in a single performActions call:
    splitting them across separate calls drops pointer capture and the Case
    canvas never starts the gesture (see `drag_legs` in run-drag-browser.py).
    """
    events = [
        {"type": "pointerMove", "origin": "viewport", "x": x1, "y": y1, "duration": 0},
        {"type": "pointerDown", "button": 0},
    ]
    for index in range(1, steps + 1):
        events.append({
            "type": "pointerMove",
            "origin": "viewport",
            "x": round(x1 + (x2 - x1) * index / steps),
            "y": round(y1 + (y2 - y1) * index / steps),
            "duration": step_duration_ms,
        })
    return events


def gasket_drag(browser):
    error = browser.execute_async(GASKET_DRAG_PROBE)
    if error:
        raise RuntimeError(error)
    if not browser.execute_sync(
        'return Boolean(document.querySelector(\'button[aria-label="Edit gaskets"][aria-pressed="true"]\'));'
    ):
        measure(
            browser,
            'button[aria-label="Edit gaskets"]',
            'button[aria-label="Edit gaskets"][aria-pressed="true"]',
            target_state=True,
        )
    coords = browser.execute_async("""
        const done = arguments[0];
        const start = performance.now();
        (function poll() {
            const state = window.workspaceBenchGasketDrag;
            const canvas = document.querySelector('canvas[data-case-viewer-canvas]');
            const handles = state?.latestHandles || [];
            const renderer = state?.renderer;
            const handle = handles.find(h => typeof h.id === 'string' && h.id.startsWith('gasket-handle:'));
            if (canvas && renderer && handle) {
                const rect = canvas.getBoundingClientRect();
                const dprW = canvas.width > 0 ? rect.width / canvas.width : 1;
                const dprH = canvas.height > 0 ? rect.height / canvas.height : 1;
                const proj = renderer.projectPoints(new Float32Array([handle.at.x, handle.at.y, handle.z]));
                if (proj[2] > 0.5 && renderer.pick(proj[0], proj[1]) === handle.id) {
                    let stepMm = 6.0;
                    let proj2 = renderer.projectPoints(new Float32Array([
                        handle.at.x + handle.tangent.x * stepMm,
                        handle.at.y + handle.tangent.y * stepMm,
                        handle.z,
                    ]));
                    const x1 = Math.round(rect.left + proj[0] * dprW);
                    const y1 = Math.round(rect.top + proj[1] * dprH);
                    let x2 = Math.round(rect.left + proj2[0] * dprW);
                    let y2 = Math.round(rect.top + proj2[1] * dprH);
                    if (Math.hypot(x2 - x1, y2 - y1) < 8) {
                        stepMm = 12.0;
                        proj2 = renderer.projectPoints(new Float32Array([
                            handle.at.x + handle.tangent.x * stepMm,
                            handle.at.y + handle.tangent.y * stepMm,
                            handle.z,
                        ]));
                        x2 = Math.round(rect.left + proj2[0] * dprW);
                        y2 = Math.round(rect.top + proj2[1] * dprH);
                    }
                    state.beforeAt = {x: handle.at.x, y: handle.at.y};
                    state.handleId = handle.id;
                    state.armed = true;
                    done({x1, y1, x2, y2, handleId: handle.id});
                    return;
                }
            }
            if (performance.now() - start > 10000) {
                done({error: 'Timed out waiting for a pickable gasket handle'});
            } else {
                requestAnimationFrame(poll);
            }
        })();
    """, timeout=15)
    if "error" in coords:
        raise RuntimeError(coords["error"])
    # Single action sequence (down + interpolated moves): a separate down
    # call followed by a move call drops pointer capture, so the Case canvas
    # never starts the gasket gesture and the first-Move frame never arrives.
    # The 25 ms step pacing gives the canvas time to arm the gesture after
    # pointer-down, exactly like run-drag-browser.py's drag_legs.
    try:
        browser.actions({"actions": [{
            "type": "pointer", "id": "gasket", "parameters": {"pointerType": "mouse"},
            "actions": gasket_drag_events(coords["x1"], coords["y1"], coords["x2"], coords["y2"]),
        }]})
        result = browser.execute_async(LOAF_AND_PHASES_HELPERS + """
        const done = arguments[0];
        const start = performance.now();
        (function waitMove() {
            const state = window.workspaceBenchGasketDrag;
            if (state?.moveEnd !== undefined) {
                const ch = new MessageChannel();
                ch.port1.onmessage = () => {
                    window.__benchLoaf?.drain();
                    const loaf = summarizeLoafWindow(state.moveStart, state.moveEnd, false);
                    const phases = summarizePhasesWindow(state.moveStart, state.moveEnd, false);
                    const after = (state.latestHandles || []).find(h => h.id === state.handleId);
                    const payload = {
                        ms: state.moveEnd - state.moveStart,
                        maxLoafMs: loaf.maxLoafMs,
                        totalBlockingMs: loaf.totalBlockingMs,
                        unattributedMs: loaf.unattributedMs,
                        sawHandles: Boolean(state.sawHandles),
                        sawLivePreview: Boolean(state.sawLivePreview),
                        beforeAt: state.beforeAt,
                        afterAt: after ? {x: after.at.x, y: after.at.y} : null,
                    };
                    if (loaf.loafScripts.length) payload.loafScripts = loaf.loafScripts;
                    if (Object.keys(phases).length) payload.phases = phases;
                    done(payload);
                };
                ch.port2.postMessage(null);
                return;
            }
            if (performance.now() - start > 10000) {
                done({
                    error: 'Timed out waiting for gasket drag first-Move frame: '
                        + JSON.stringify({
                            armed: state?.armed,
                            down: state?.down,
                            moveStart: state?.moveStart !== undefined,
                            sawHandles: state?.sawHandles,
                            sawLivePreview: state?.sawLivePreview,
                            moveScheduled: state?.moveScheduled,
                        }),
                });
            } else {
                requestAnimationFrame(waitMove);
            }
        })();
    """, timeout=15)
    finally:
        browser.actions({"actions": [{
            "type": "pointer", "id": "gasket", "parameters": {"pointerType": "mouse"},
            "actions": [
                {"type": "pointerUp", "button": 0},
            ],
        }]})
    if "error" in result:
        raise RuntimeError(result["error"])
    if not (result.get("sawHandles") or result.get("sawLivePreview")):
        raise RuntimeError(f"Gasket drag first-Move produced no renderer update: {result}")
    return result


def run_case_gasket_drag(browser, run_action, prep_step, settle_ms, *, required=True):
    if not browser.execute_sync(f"return Boolean(document.querySelector({json.dumps(CASE_CANVAS)}));"):
        prep_step(lambda: measure(browser, tab("Case"), active("Case"), content_ready=TAB_READY["Case"]))
    has_gaskets = browser.execute_async("""
        const [requireEdit, done] = arguments;
        const start = performance.now();
        (function poll() {
            const btn = document.querySelector('button[aria-label="Edit gaskets"]');
            if (btn && btn.getClientRects().length && !btn.disabled) {
                done(true);
                return;
            }
            if (!requireEdit && performance.now() - start > 1500) {
                done(false);
                return;
            }
            if (performance.now() - start > 15000) {
                done(false);
                return;
            }
            requestAnimationFrame(poll);
        })();
    """, required, timeout=20)
    if not has_gaskets:
        if required:
            raise RuntimeError("Case gasket drag requires an 'Edit gaskets' button")
        return
    run_action("interaction", "Case gasket drag first-Move", lambda: gasket_drag(browser))


def run_layout_edit_to_case(browser, run_action, prep_step, settle_ms):
    """Edit a key in Layout (kicking off a mechanical job) and immediately open Case."""
    prep_step(lambda: measure(browser, tab("Layout"), active("Layout")))
    if browser.execute_sync("return Boolean(document.querySelector('#stage-3d'))"):
        prep_step(lambda: measure(browser, VIEW_2D, "#stage-2d svg"))
    # Wait for any prior mechanical job to finish so the edit triggers a fresh one.
    settle_with_loaf(browser, max(settle_ms, 1000))
    key_hit = '#stage-2d svg [data-geometry="scene-part"]:has([data-geometry="keycap"]) [data-geometry="part-hit-area"]'
    key_selected = '#stage-2d svg [data-geometry="keycap"][data-selected="true"]'
    selected = {}

    def select_key():
        selected["part_id"] = select_part(browser, key_hit, key_selected)

    prep_step(select_key)

    def edit_and_open_case():
        nudge_part(browser, selected["part_id"])
        return measure(
            browser,
            tab("Case"),
            active("Case"),
            content_ready=TAB_READY["Case"],
        )

    run_action("edit-to-case", "Layout edit → Case", edit_and_open_case)


def run(
    browser,
    url,
    *,
    demo_name="Split 42",
    settle_ms=0,
    include_open=False,
    scenario="default",
    stress=False,
    trace_target=None,
    trace_out=None,
    expect_gpu=False,
):
    browser.get(target_url(url, stress=stress))
    gl_renderer = browser.execute_sync(QUERY_GL_RENDERER)
    print(f"[bench] demo={demo_name!r} glRenderer={gl_renderer!r}", file=sys.stderr)
    if expect_gpu and "SwiftShader" in str(gl_renderer):
        raise RuntimeError(f"--gpu requested but Chrome fell back to {gl_renderer!r}")

    results = []
    traced_once = False

    def run_action(phase, action, fn, *, record_row=True):
        nonlocal traced_once
        tracing = (not traced_once) and matches_trace_target(trace_target, phase, action)
        if tracing:
            browser.execute_sync("performance.mark(arguments[0]);", TRACE_START_MARK)
        res = fn()
        # Settle windows follow the measured action, so `settle*` columns report
        # the work that action deferred past its paint, and every subsequent
        # switch starts from the same settled (or, at 0 ms, back-to-back) state.
        res.update(settle_with_loaf(browser, settle_ms))
        if tracing:
            traced_once = True
            browser.execute_sync("performance.mark(arguments[0]);", TRACE_END_MARK)
            events = slice_trace_window(extract_trace_events(browser.get_log("performance")))
            out = trace_out or (REPO_ROOT / ".evidence" / f"trace-{slugify(f'{demo_name}-{phase}-{action}')}.json")
            save_trace(events, out, f"{demo_name} / {phase}:{action}")
        if record_row:
            results.append({"phase": phase, "action": action, "settleMs": settle_ms, **res})
        return res

    if scenario in ("boot", "all"):
        run_action("boot", "Cold boot → Library", lambda: measure_boot(browser))
        if scenario == "boot":
            return results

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

    def prep_step(fn):
        fn()
        settle_with_loaf(browser, settle_ms)

    run_action(
        "open",
        f"Library → {demo_name}",
        lambda: measure(browser, '[data-bench-demo="target"] button', active("Layout")),
        record_row=include_open,
    )

    if scenario in ("default", "all"):
        for cycle in TAB_PHASES:
            for previous, following in zip(TABS, (*TABS[1:], TABS[0])):
                run_action(
                    cycle,
                    f"{previous} → {following}",
                    lambda following=following: measure(
                        browser,
                        tab(following),
                        active(following),
                        content_ready=TAB_READY.get(following),
                    ),
                )

        # The demo leaves profiles unassigned. Select a real mesh workload for the
        # 3D roundtrip after measuring the untouched demo's tab cycle.
        cherry = '[aria-label="Common profiles"] button:first-child'
        prep_step(lambda: measure(browser, tab("Keycaps"), cherry))
        prep_step(lambda: measure(browser, cherry, '[aria-pressed="true"]', target_state=True))
        prep_step(lambda: measure(browser, tab("Layout"), active("Layout")))

        run_action("3D", "Layout 2D → 3D", lambda: measure(browser, VIEW_3D, DESIGN_CANVAS))
        run_action("3D", "Layout 3D → Case", lambda: measure(browser, tab("Case"), CASE_CANVAS))
        run_action(
            "3D",
            "Case → Layout 3D",
            lambda: measure(browser, tab("Layout"), f"body:has({active('Layout')}) {DESIGN_CANVAS}", enter_3d=True),
        )
        run_action("interaction", "Layout 3D right-drag pan", lambda: pan(browser))
        run_action(
            "3D",
            "Layout 3D → Keycaps 3D",
            lambda: measure(browser, tab("Keycaps"), f"body:has({active('Keycaps')}) {DESIGN_CANVAS}", enter_3d=True),
        )
        prep_step(lambda: measure(browser, VIEW_2D, KEY))
        selected = '[aria-pressed="true"]'
        run_action(
            "interaction",
            "Keycaps key click",
            lambda: measure(browser, f"{KEY}:not({selected})", selected, target_state=True),
        )

        prep_step(lambda: measure(browser, tab("Keymap"), active("Keymap")))
        if browser.execute_sync("return Boolean(document.querySelector('#stage-3d'))"):
            prep_step(lambda: measure(browser, VIEW_2D, KEY))
        keymap_selected = '[class~="[&>rect]:fill-selected"]'
        run_action(
            "interaction",
            "Keymap key click",
            lambda: measure(browser, f"{KEY}:not({keymap_selected})", keymap_selected, target_state=True),
        )
        prep_step(lambda: measure(browser, tab("PCB"), active("PCB")))
        if browser.execute_sync("return Boolean(document.querySelector('#stage-3d'))"):
            prep_step(lambda: measure(browser, VIEW_2D, '#stage-2d svg'))
        if browser.execute_sync("""
            const btn = [...document.querySelectorAll('button,[role="button"]')]
                .find(el => el.textContent.trim().startsWith('Nets') && el.getAttribute('aria-expanded') === 'false');
            if (btn) btn.click();
            const el = document.querySelector(arguments[0]);
            return Boolean(el && el.getClientRects().length);
        """, f"{NET}:not({selected})"):
            settle_with_loaf(browser, settle_ms)
            run_action(
                "interaction",
                "PCB net click",
                lambda: measure(browser, f"{NET}:not({selected})", selected, target_state=True),
            )
    if scenario in ("edit-to-case", "all"):
        run_layout_edit_to_case(browser, run_action, prep_step, settle_ms)
    if scenario in ("gasket-drag", "all"):
        run_case_gasket_drag(browser, run_action, prep_step, settle_ms, required=(scenario == "gasket-drag"))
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


NUMERIC = (
    "raf1Ms", "ms", "contentMs", "adjMs", "stableMs", "postReadyInputMs",
    "maxLoafMs", "totalBlockingMs", "unattributedMs",
    "postPaintMaxLoafMs", "postPaintTbtMs", "postPaintUnattributedMs",
    "settleMaxLoafMs", "settleTotalBlockingMs", "settleUnattributedMs",
    "sceneSubmissions", "stableSceneSubmissions",
)


def median_phase_entry(entries, total_runs):
    sums = [e["sum"] if isinstance(e, dict) else float(e or 0.0) for e in entries]
    counts = [e["count"] if isinstance(e, dict) else (1 if e else 0) for e in entries]
    max_ends = [e["maxEndRelMs"] if isinstance(e, dict) else 0.0 for e in entries]
    after_count = sum(1 for e in entries if isinstance(e, dict) and e.get("afterEnd"))
    med_count = statistics.median(counts)
    return {
        "sum": round(statistics.median(sums), 2),
        "count": int(med_count) if float(med_count).is_integer() else round(med_count, 2),
        "maxEndRelMs": round(statistics.median(max_ends), 2),
        "afterEnd": after_count * 2 >= total_runs,
    }


def median_rows(runs):
    """Median of each numeric field (and per-phase User Timing summaries) per (demo, phase, action)."""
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
        for phase_field in ("phases", "postPaintPhases", "settlePhases", "bootSpans"):
            all_keys = sorted({k for entry in rows for k in (entry.get(phase_field) or {})})
            if all_keys:
                row[phase_field] = {
                    k: median_phase_entry([(entry.get(phase_field) or {}).get(k) for entry in rows], len(rows))
                    for k in all_keys
                }
        wasm_entries = [entry["wasm"] for entry in rows if isinstance(entry.get("wasm"), dict)]
        if wasm_entries:
            wasm_med = {}
            for key in ("name",):
                if wasm_entries[0].get(key) is not None:
                    wasm_med[key] = wasm_entries[0][key]
            for key in ("transferSize", "encodedBodySize", "decodedBodySize", "durationMs", "fetchMs", "responseMs"):
                vals = [entry[key] for entry in wasm_entries if entry.get(key) is not None]
                if vals:
                    med = statistics.median(vals)
                    wasm_med[key] = int(med) if key.endswith("Size") and float(med).is_integer() else round(med, 2)
            row["wasm"] = wasm_med
        medians.append(row)
    return medians


def print_table(rows, *, with_demo, repeats, settle_ms):
    columns = [
        ("raf1Ms", "raf1Ms"),
        ("ms", "ms (raf2)"),
        ("contentMs", "contentMs"),
        ("adjMs", "adjMs"),
        ("stableMs", "stableMs"),
        ("postReadyInputMs", "postInputMs"),
        ("maxLoafMs", "maxLoafMs"),
        ("totalBlockingMs", "totalBlockingMs"),
        ("unattributedMs", "unattributedMs"),
        ("postPaintMaxLoafMs", "postMaxLoafMs"),
        ("postPaintTbtMs", "postTbtMs"),
        ("settleMaxLoafMs", "settleMaxLoafMs"),
        ("settleTotalBlockingMs", "settleTotalBlockingMs"),
        ("sceneSubmissions", "Scene subs"),
        ("stableSceneSubmissions", "Stable subs"),
    ]
    head = (["Demo"] if with_demo else []) + ["Phase", "Action"] + [title for _, title in columns]
    align = (["---"] if with_demo else []) + ["---", "---"] + ["---:"] * len(columns)
    if repeats > 1:
        print(f"\nMedians over {repeats} runs.")
    if settle_ms > 0:
        print(f"Each action is followed by a {settle_ms} ms settle; settle* columns report work it deferred past stable.")
    else:
        print("Back-to-back switches (--settle-ms 0): a row can include the previous switch's deferred work; compare adjMs.")
    print("adjMs = this tab switch + the next one; spillover past raf2 raises it even when this row's ms drops.")
    print("unattributedMs = non-script LoAF frame duration (style/layout/paint/GPU wait); post* = (endTime, stableMs] before settle.")
    print("\n| " + " | ".join(head) + " |")
    print("| " + " | ".join(align) + " |")
    for row in rows:
        cells = ([row["demo"]] if with_demo else []) + [row["phase"], row["action"]]
        for field, _ in columns:
            value = row.get(field)
            if field in ("sceneSubmissions", "stableSceneSubmissions"):
                cells.append(f"{value:g}" if value else "—")
            else:
                cells.append("—" if value is None else f"{value:.2f}")
        print("| " + " | ".join(cells) + " |")


def trace_capabilities() -> dict:
    return {
        "goog:loggingPrefs": {"browser": "ALL", "performance": "ALL"},
        "goog:chromeOptions": {
            "perfLoggingPrefs": {
                "traceCategories": TRACE_CATEGORIES,
                "enableNetwork": False,
                "enablePage": False,
            }
        },
    }


def warmup_profile(handler, *, profile_dir: Path, demo_name: str, chrome_args=(), use_swiftshader=True, stress=False):
    """Populate HTTP/WASM/shader disk caches in `profile_dir` via a throwaway session."""
    with browser_tools.serve(handler) as url, browser_tools.WebDriverSession(
        timeout=600,
        chrome_args=chrome_args,
        profile_dir=profile_dir,
        use_swiftshader=use_swiftshader,
    ) as browser:
        run(browser, url, demo_name=demo_name, settle_ms=0, include_open=False, stress=stress)
        browser.check_page_errors()


def benchmark(
    handler,
    *,
    demo_name="Split 42",
    settle_ms=0,
    include_open=False,
    scenario="default",
    stress=False,
    chrome_args=(),
    profile_dir=None,
    use_swiftshader=True,
    trace_target=None,
    trace_out=None,
):
    extra_caps = trace_capabilities() if trace_target else None
    with browser_tools.serve(handler) as url, browser_tools.WebDriverSession(
        timeout=600,
        chrome_args=chrome_args,
        profile_dir=profile_dir,
        use_swiftshader=use_swiftshader,
        extra_capabilities=extra_caps,
    ) as browser:
        results = run(
            browser,
            url,
            demo_name=demo_name,
            settle_ms=settle_ms,
            include_open=include_open,
            scenario=scenario,
            stress=stress,
            trace_target=trace_target,
            trace_out=trace_out,
            expect_gpu=not use_swiftshader,
        )
        browser.check_page_errors()
        return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--site", type=Path, default=SITE, help="packaged site directory")
    parser.add_argument("--demo", action="append", help="demo keyboard name to benchmark (repeatable; default: Split 42)")
    parser.add_argument("--all-demos", action="store_true", help="benchmark Split 42, Studio 60, and Macro 12 (plus Stress demos with --stress)")
    parser.add_argument("--stress", action="store_true", help="enable ?fixtures=stress (Stress 200 and Stress 625)")
    parser.add_argument("--settle-ms", type=int, default=0, help="milliseconds to settle after each action (default: 0; e.g. 300 for real dwell)")
    parser.add_argument("--scenario", choices=SCENARIOS, default="default", help="benchmark scenario: default, boot, edit-to-case, gasket-drag, or all")
    parser.add_argument("--repeats", type=int, default=1, help="fresh-browser runs per demo; >1 prints per-row medians (default: 1)")
    parser.add_argument("--disable-gpu-rasterization", action="store_true", help="launch Chrome with --disable-gpu-rasterization (CPU 2D Skia)")
    parser.add_argument("--gpu", action="store_true", help="use real GPU instead of SwiftShader (omits --use-angle=swiftshader, adds --ignore-gpu-blocklist --enable-gpu; fails on SwiftShader fallback)")
    parser.add_argument("--warm-profile", action="store_true", help="run a throwaway warmup session to populate a reused Chrome profile")
    parser.add_argument("--trace", metavar="ACTION", help="capture Chrome trace events for one matching action (phase:action or substring)")
    parser.add_argument("--trace-out", type=Path, help="output path for --trace JSON (default: .evidence/trace-<slug>.json)")
    parser.add_argument("--include-open", action="store_true", help="include initial demo open latency row")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be at least 1")
    site = args.site.resolve()
    if not (site / "site-subpath/boardstudio/index.html").is_file():
        parser.error(f"packaged site missing under {site}; run python3 scripts/build-web.py first")
    demos = resolve_demos(demo=args.demo, all_demos=args.all_demos, stress=args.stress)
    stress = stress_enabled_for(stress=args.stress, demos=demos)
    chrome_args = ("--disable-gpu-rasterization",) if args.disable_gpu_rasterization else ()
    if args.gpu:
        # Headless Chrome under ChromeDriver blocklists/disables real GPUs and
        # silently falls back to SwiftShader without both switches.
        chrome_args += ("--ignore-gpu-blocklist", "--enable-gpu")
    use_swiftshader = not args.gpu
    handler = importlib.import_module("serve-web").handler_for(site)

    def run_all():
        profile_ctx = (
            tempfile.TemporaryDirectory(prefix="bs-prof-", dir=browser_tools.session_tmpdir_root("bs-prof-"))
            if args.warm_profile
            else None
        )
        try:
            profile_dir = Path(profile_ctx.name) if profile_ctx is not None else None
            if profile_dir is not None:
                print(f"[bench] warming Chrome profile for {demos[0]!r}...", file=sys.stderr)
                warmup_profile(
                    handler,
                    profile_dir=profile_dir,
                    demo_name=demos[0],
                    chrome_args=chrome_args,
                    use_swiftshader=use_swiftshader,
                    stress=stress,
                )
            runs = []
            for run_index in range(args.repeats):
                all_results = []
                for demo_name in demos:
                    rows = benchmark(
                        handler,
                        demo_name=demo_name,
                        settle_ms=args.settle_ms,
                        include_open=args.include_open,
                        scenario=args.scenario,
                        stress=stress,
                        chrome_args=chrome_args,
                        profile_dir=profile_dir,
                        use_swiftshader=use_swiftshader,
                        trace_target=args.trace if run_index == 0 else None,
                        trace_out=args.trace_out,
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
        finally:
            if profile_ctx is not None:
                profile_ctx.cleanup()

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


if __name__ == "__main__":
    main()
