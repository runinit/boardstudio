#!/usr/bin/env python3
"""Exercise packaged BoardStudio drags, Undo and Case collision findings in Chrome."""
from __future__ import annotations

import argparse
import importlib
import json
import os
from pathlib import Path
import re
import sys
import time
from urllib.parse import urlsplit

import browser_tools

SITE = Path(__file__).resolve().parents[1] / "web/target/site"
CONTROL = "\ue009"
ENTER = "\ue007"
ESCAPE = "\ue00c"
ARROW_LEFT = "\ue012"
ARROW_UP = "\ue013"
ARROW_RIGHT = "\ue014"
ARROW_DOWN = "\ue015"
PLACEMENT_PANEL = '[data-testid="hardware-placement-panel"]'
PLACEMENT_BLOCKER_ROW = '[data-testid="placement-blocker-row"]'
PLACEMENT_TOGGLE_PIN = '[data-testid="placement-toggle-pin"]'
PLACEMENT_SUGGEST = '[data-testid="placement-suggest-locations"]'
PLACEMENT_NUDGE_RIGHT = '[data-testid="placement-nudge-right"]'
PLACEMENT_DIFF = '[data-testid="placement-diff-summary"]'
PLACEMENT_STALE = '[data-testid="placement-stale-banner"]'
PLACEMENT_APPLY = '[data-testid="placement-apply"]'
PLACEMENT_CANCEL = '[data-testid="placement-cancel"]'
GASKET_LENGTH = '[data-testid="placement-gasket-length"]'
RAIL_LENGTH = '[data-testid="placement-rail-length"]'
RAIL_FILL_RUN = '[data-testid="placement-rail-fill-run"]'
RAIL_REMOVE = '[data-testid="placement-rail-remove"]'
BATTERY_FIND = '[data-testid="battery-find-placement"]'
BATTERY_PROPOSAL_CARD = '[data-testid="battery-proposal-card"]'
BATTERY_PROPOSAL_ACCEPT = '[data-testid="battery-proposal-accept"]'
BATTERY_PROPOSAL_DISMISS = '[data-testid="battery-proposal-dismiss"]'
BATTERY_HEIGHT_MAP_TOGGLE = '[data-testid="battery-height-map-toggle"] button'
BATTERY_HEIGHT_MAP_LEGEND = '[data-testid="battery-height-map-legend"]'
BATTERY_SECTION_TOGGLE = '[data-testid="battery-section-toggle"]'
BATTERY_SECTION_SVG = '[data-testid="battery-section-svg"]'
BATTERY_SECTION_TEXT = '[data-testid="battery-section-text"]'
# Wave 4 construction tours: shared Exterior joint (Flush/Overlapping),
# Sandwich top-case height, and MCU mounting selectors. Slider labels follow
# `ParametricSliderField` ("{label} slider"); the mounting section carries
# `data-case-finding="mounting"`.
OVERLAP_JOINT_GROUP = '[role="group"][aria-label="Exterior joint"]'
OVERLAP_DROP_SLIDER = '[role="slider"][aria-label="Skirt drop slider"]'
OVERLAP_THICKNESS_SLIDER = '[role="slider"][aria-label="Skirt thickness slider"]'
OVERLAP_RADIAL_SLIDER = '[role="slider"][aria-label="Radial clearance slider"]'
OVERLAP_EDGE_SLIDER = '[role="slider"][aria-label="Edge clearance slider"]'
SEAM_GASKET_THICKNESS_SLIDER = '[role="slider"][aria-label="Gasket thickness slider"]'
SEAM_GASKET_WIDTH_SLIDER = '[role="slider"][aria-label="Gasket width slider"]'
SANDWICH_HEIGHT_SLIDER = '[role="slider"][aria-label="Top case height slider"]'
CONSTRUCTION_PREVIEW = '[aria-label="Construction preview"]'
MOUNTING_SECTION = '[data-case-finding="mounting"]'
# MCU fixture selectors for the socket tour: Parts catalog search/filter plus the
# Layout placement pill. Catalog rows carry no per-row testid; the Controllers
# group (`aria-label="Controllers"`) holds `mcu nice nano` rows matched by text.
PARTS_CATALOG_SECTION = '[aria-label="Parts catalog"]'
PARTS_SEARCH = '[aria-label="Search footprints"]'
PARTS_FILTER_GROUP = '[role="group"][aria-label="Filter parts"]'
PARTS_CONTROLLERS_GROUP = '[role="group"][aria-label="Controllers"]'
PARTS_PLACE_CONTROLLER = "+ Place on board"
MCU_SEARCH_TEXT = "nice nano"
LAYOUT_PLACEMENT_HINT = "Click or Enter to place"
MOUNT_STYLE_KINDS = {"Tray": "tray", "Top mount": "top-mount", "Bottom mount": "bottom-mount",
                     "Gasket": "gasket", "Rigid": "rigid", "Sandwich": "sandwich",
                     "Clamped": "two-piece"}
SOCKET_LABELS = {"assembly-mill-max315": "Mill-Max 315 + pins (2.41 mm)",
                 "assembly-low-profile45": "4.5 mm machined + pins",
                 "direct": "Direct solder (0 mm)"}
PIN_LABELS = {"machined-round-pin": "Machined round pins", "spring-pin": "Spring pins"}
CASE_EDIT_HANDLE_PREFIXES = ("gasket-handle:", "case-mount:", "mag-rail-handle:")
CASE_EDIT_HANDLE_EXACT_IDS = ("case-battery", "case-battery-rotate")
# Locked CMR-2B choice labels (plan: Continuous Magnetic Rails).
CLOSURE_LABELS = {"screws": "Screws", "magnets": "Magnets", "magnetic-rails": "Magnetic rails"}
RAIL_PROFILE_LABELS = {"bar": "Bar strip", "disc-array": "Circular disc array"}
RAIL_END_CAP_LABELS = ("Auto", "Rounded", "Square")
SAVED = "document.querySelector('.workspace-save-trigger')?.dataset.state === 'saved'"
SCENE = """[...document.querySelectorAll('[data-geometry="scene-part"]')]
    .map(el => [el.dataset.partId, el.getAttribute('transform')]).sort()"""
PART = '[data-geometry="scene-part"][data-part-id^="matrix/"][data-part-id$="/r1c1"]'
HIT_AREA = PART + ' [data-geometry="part-hit-area"]'
ROWS = '[role="slider"][aria-label="Rows"]'
COLUMNS = '[role="slider"][aria-label="Columns"]'
FINDINGS = ('document.querySelector("[data-case-collision-findings]") ?? '
            """document.querySelector('[data-slot="collapsible"]:has(> [aria-label="Collision check"])')""")
VIEWER = ('document.querySelector("[data-case-viewer-canvas]") ?? '
          """document.querySelector('canvas[aria-label^="Interactive 3D Case preview"]')""")
PCB_PAIR = re.compile(r'\[(?:plate|bottom)[^\]]*\] ↔ PCB \[pcb-reference\].*'
                      r'\(surface (?:intersection (?:near|observed)|separation [0-9])')
READ_PROJECT = """
const done = arguments[0];
const request = indexedDB.open('boardstudio-m1-boardstudio');
request.onerror = () => done({error: String(request.error)});
request.onblocked = () => done({error: 'IndexedDB project read blocked'});
request.onsuccess = () => {
    const db = request.result;
    try {
        const query = db.transaction('projects').objectStore('projects').getAll();
        query.onsuccess = () => { db.close(); done({projects: query.result}); };
        query.onerror = () => { db.close(); done({error: String(query.error)}); };
    } catch (error) {
        db.close();
        done({error: String(error)});
    }
};
"""


def handler_for(site, served):
    base = importlib.import_module("serve-web").handler_for(site)

    class Handler(base):
        def send_head(self):
            path = urlsplit(self.path).path
            if path == "/boardstudio/service-worker.js":
                # Keep the packaged bootstrap while bypassing its bulk precache.
                self.send_response(200)
                self.send_header("Content-Type", "text/javascript")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return None
            source = super().send_head()
            if source and self.command == "GET":
                served.add(path)
            return source

        def log_message(self, *_args):
            pass

    return Handler


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


WAIT_LOG_THRESHOLD_S = 0.5


def wait_for(probe, label, timeout=20):
    started = time.monotonic()
    deadline = started + timeout
    delay = 0.01
    while time.monotonic() < deadline:
        if result := probe():
            elapsed = time.monotonic() - started
            if elapsed >= WAIT_LOG_THRESHOLD_S or os.environ.get("BOARDSTUDIO_WAIT_TIMINGS"):
                print(f"WAIT {elapsed:.2f}s {label}", flush=True)
            return result
        time.sleep(delay)
        delay = min(delay * 2, 0.04)
    elapsed = time.monotonic() - started
    raise RuntimeError(f"timed out waiting for {label} after {elapsed:.2f}s")


def input_source(kind, *events):
    device = {"type": kind, "id": kind, "actions": list(events)}
    if kind == "pointer":
        device["parameters"] = {"pointerType": "mouse"}
    return device


def input_actions(browser, kind, *events):
    browser.actions({"actions": [input_source(kind, *events)]})


def move(x, y, duration=0):
    return {"type": "pointerMove", "origin": "viewport", "x": x, "y": y, "duration": duration}


DOWN = {"type": "pointerDown", "button": 0}
UP = {"type": "pointerUp", "button": 0}


def key(browser, value, *types):
    input_actions(browser, "key", *({"type": kind, "value": value} for kind in types))


class Smoke:
    def __init__(self, browser):
        self.browser = browser

    def evaluate(self, expression, *args):
        return self.browser.execute_sync(f"return ({expression});", *args)

    def button(self, name, selector='button,[role="button"]'):
        return self.click(selector, name)

    def click(self, selector, name=None):
        x, y = self.point(selector, name, scroll=True)
        input_actions(self.browser, "pointer", move(x, y), DOWN, UP)

    def select_option(self, name, option):
        self.button(name)
        self.click(f'[role="listbox"][aria-label="{name}"] [role="option"]', option)
        wait_for(lambda: self.evaluate("""(() => {
            const trigger = [...document.querySelectorAll('button')].find(el => el.getAttribute('aria-label') === arguments[0]);
            return trigger?.textContent.trim() === arguments[1] && trigger.getAttribute('aria-expanded') === 'false';
        })()""", name, option), f"{name} selected {option}")

    def point(self, selector, name=None, *, scroll=False):
        previous = [None, 0.0]

        def stable():
            pos = self.browser.execute_sync("""
            const [selector, name, scroll] = arguments;
            for (const el of document.querySelectorAll(selector)) {
                const label = el.getAttribute('aria-label') || el.textContent.trim();
                if ((name !== null && label !== name) || !el.getClientRects().length ||
                    el.matches(':disabled,[aria-disabled=true]') || getComputedStyle(el).visibility !== 'visible') continue;
                if (scroll) el.scrollIntoView({block: 'nearest', inline: 'nearest'});
                const box = el.getBoundingClientRect();
                const x = Math.round(box.x + box.width / 2), y = Math.round(box.y + box.height / 2);
                if (el.contains(document.elementFromPoint(x, y))) return [x, y];
            }
            return null;
            """, selector, name, scroll)
            now = time.monotonic()
            if pos is not None and pos == previous[0]:
                if now - previous[1] >= 0.05:
                    return pos
                return None
            previous[0] = pos
            previous[1] = now
            return None

        return wait_for(stable, name or selector, 60)

    def set_slider(self, selector, target):
        raw = wait_for(lambda: self.evaluate("""(() => {
            const el = document.querySelector(arguments[0]);
            if (!el || !el.getClientRects().length || getComputedStyle(el).visibility !== 'visible') return null;
            return el.getAttribute('aria-valuenow');
        })()""", selector), f"slider {selector}", 60)
        current = int(raw)
        wait_for(lambda: self.evaluate("""(() => {
            const el = document.querySelector(arguments[0]);
            if (!el || getComputedStyle(el).visibility !== 'visible') return false;
            el.focus();
            return document.activeElement === el;
        })()""", selector), f"focus {selector}", 10)
        if current > target:
            key(self.browser, ARROW_LEFT, *(("keyDown", "keyUp") * (current - target)))
        wait_for(lambda: self.evaluate(
            "document.querySelector(arguments[0])?.getAttribute('aria-valuenow') === arguments[1]",
            selector, str(target)), f"slider {selector} -> {target}", 10)

    def onboarding(self, url):
        self.browser.get(url)
        self.point('button,[role="button"]', "Import project")
        self.button("Create new keyboard")
        self.button("Continue to layout")
        # Keep a 2×2 Choc matrix so the combined drag and Case collision smoke finishes well inside budget.
        self.set_slider(ROWS, 2)
        self.set_slider(COLUMNS, 2)
        # Choc is covered by the packaged baked STEP inventory.
        self.click('[aria-label="New matrix assembly"] button:nth-of-type(2)')
        self.button("Create matrix")
        self.wait_for_selector(HIT_AREA, "created matrix", 60)
        self.button("Hide guide")
        self.saved()
        require(any((m["rows"], m["columns"]) == (2, 2) for m in self.project()["matrices"]),
                "onboarding did not persist a 2×2 matrix")

    def saved(self):
        wait_for(lambda: self.evaluate(SAVED), "project save")

    def project(self):
        value = self.browser.execute_async(READ_PROJECT, timeout=10)
        require("error" not in value, value.get("error"))
        require(len(value["projects"]) == 1, "expected one project in IndexedDB")
        return value["projects"][0]

    def persisted_after(self, revision):
        project = self.project()
        return project if project["revision"] > revision and self.evaluate(SAVED) else None

    def scope(self, name):
        self.click('[data-dock-menu="select"]')
        self.click('[data-dock-flyout="select"] [role="menuitemradio"]', name)
        self.click(HIT_AREA)
        wait_for(lambda: self.evaluate(
            "(() => { const f = document.querySelector('[data-dock-flyout=\"select\"]'); "
            "return !f || f.hidden || f.getBoundingClientRect().height < 1; })()"),
            "tool-dock select flyout collapse", 5)

    def menu_expanded(self, trigger):
        """Whether a menu trigger currently reports expanded."""
        return self.evaluate(
            "document.querySelector(arguments[0])?.getAttribute('aria-expanded')",
            trigger) == "true"

    def menu_action(self, trigger, flyout_selector, item_selector, name, collapse_label):
        """Click a menu item through its trigger, opening the popover when
        collapsed, then wait for the flyout to collapse."""
        if not self.menu_expanded(trigger):
            self.click(trigger)
        self.click(item_selector, name)
        wait_for(lambda: self.evaluate(
            f"(() => {{ const f = document.querySelector('{flyout_selector}'); "
            "return !f || f.hidden || f.hasAttribute('inert')"
            " || f.getBoundingClientRect().height < 1; })()"),
            collapse_label, 5)

    def undo(self):
        self.menu_action('button[aria-label="Project"][aria-haspopup="menu"]',
                         '[role="menu"][aria-label="Project"]',
                         '[role="menu"][aria-label="Project"] [role="menuitem"]',
                         "Undo", "Project menu collapse after Undo")

    def view_menu(self, name):
        self.menu_action('[data-dock-menu="view"]', '[data-dock-flyout="view"]',
                         '[data-dock-flyout="view"] [role^="menuitem"]',
                         name, "tool-dock view flyout collapse")

    def gesture(self, name, selector, scene, *, ctrl=False, cancel=False):
        self.browser.execute_sync("""
            window.dragEvents = [];
            if (window.dragObserver) return;
            window.dragObserver = true;
            for (const type of ['pointerdown', 'pointermove', 'pointerup', 'keydown', 'keyup']) {
                document.addEventListener(type, event => window.dragEvents.push({
                    type, trusted: event.isTrusted, key: event.key, ctrl: event.ctrlKey,
                    id: event.pointerId, pointer: event.pointerType, buttons: event.buttons,
                    part: event.target.closest?.('[data-part-id]')?.dataset.partId,
                    handle: event.target.closest?.('[data-transform-handle]')?.getAttribute('aria-label')
                }), true);
            }
            """)
        if ctrl:
            key(self.browser, CONTROL, "keyDown")
        x, y = self.point(selector)
        # ChromeDriver retains pointer capture when down and movement share one action sequence.
        pause = {"type": "pause", "duration": 0}
        start = [move(x, y), DOWN]
        keys = []
        if ctrl:
            # Release Ctrl just after pointerdown so the movement tests the latched parameter.
            start.append(pause)
            keys.append(input_source("key", pause, pause, {"type": "keyUp", "value": CONTROL}))
        steps = [move(x + dx, y + dy, 40) for dx, dy in ((12, 8), (24, 16), (36, 26), (48, 36))]
        self.browser.actions({"actions": [input_source("pointer", *start, *steps), *keys]})
        wait_for(lambda: self.evaluate(SCENE) != scene, f"{name} live preview", 10)
        captured = self.evaluate("""(() => {
            const down = window.dragEvents.find(event => event.type === 'pointerdown');
            return !!down && [...document.querySelectorAll('svg,[data-transform-handle]')]
                .some(el => el.hasPointerCapture(down.id));
        })()""")
        if cancel:
            key(self.browser, ESCAPE, "keyDown", "keyUp")
        input_actions(self.browser, "pointer", UP)
        events = self.evaluate("window.dragEvents")
        require(captured, f"{name}: missing pointer capture during preview")
        down = next((event for event in events if event["type"] == "pointerdown"), {})
        moves = [event for event in events if event["type"] == "pointermove" and event["buttons"] == 1]
        require(down.get("trusted") and down.get("pointer") == "mouse" and down.get("ctrl") == ctrl,
                f"{name}: expected trusted mouse pointerdown with Ctrl={ctrl}")
        target = (self.evaluate("document.querySelector(arguments[0]).dataset.partId", PART)
                  if selector == HIT_AREA else selector.split('"')[1])
        require(down.get("part" if selector == HIT_AREA else "handle") == target,
                f"{name}: pointerdown missed {target} (got {down})")
        require(len(moves) >= 2 and all(event["trusted"] and not event["ctrl"] for event in moves)
                and any(event["type"] == "pointerup" and event["trusted"] for event in events),
                f"{name}: incomplete trusted pointer gesture")
        if cancel:
            require(any(event["type"] == "keydown" and event["key"] == "Escape" and event["trusted"]
                        for event in events), f"{name}: trusted Escape was not observed")

    def commit_and_undo(self, name, selector, matrix_id, field, *, ctrl=False):
        before = self.project()
        scene = self.evaluate(SCENE)
        self.gesture(name, selector, scene, ctrl=ctrl)
        after = wait_for(lambda: self.persisted_after(before["revision"]), f"{name} durable revision")
        changed = next(matrix for matrix in after["matrices"] if matrix["id"] == matrix_id)
        original = next(matrix for matrix in before["matrices"] if matrix["id"] == matrix_id)
        verify_edit(name, field, original, changed)
        require(self.evaluate(SCENE) != scene, f"{name}: saved edit did not reach the scene")
        print(f"PASS {name}", flush=True)
        self.undo()
        undone = wait_for(lambda: self.persisted_after(after["revision"]), f"{name} durable Undo")
        require(without_revision(undone) == without_revision(before), f"{name}: Undo changed saved project content")
        wait_for(lambda: self.evaluate(SCENE) == scene, f"{name} Undo restoring the scene")
        print(f"PASS {name} undo", flush=True)

    def observe_3d_drag(self):
        result = self.browser.execute_async("""
            const done = arguments[0];
            import(new URL('assets/renderer/boardstudio_renderer_wasm.js', document.baseURI))
                .then(({Renderer}) => {
                    const probe = window.layoutDrag3d = {frames: [], released: false};
                    const submissions = () => Number(document.querySelector('#stage-3d canvas')
                        ?.dataset.sceneSubmissions || 0);
                    const center = body => {
                        const p = body.mesh.positions;
                        const min = [Infinity, Infinity], max = [-Infinity, -Infinity, -Infinity];
                        for (let i = 0; i < p.length; i += 3) {
                            for (let axis = 0; axis < 2; axis++) {
                                min[axis] = Math.min(min[axis], p[i+axis]);
                                max[axis] = Math.max(max[axis], p[i+axis]);
                            }
                            max[2] = Math.max(max[2], p[i+2]);
                        }
                        return [(min[0]+max[0])/2, (min[1]+max[1])/2, max[2]];
                    };
                    const pick = (renderer, point) => {
                        const [x, y, visible] = renderer.projectPoints(new Float32Array(point));
                        const id = visible ? renderer.pick(x, y) : null;
                        return id?.replace(/^keycap-prism:/, '') ?? null;
                    };
                    document.addEventListener('pointerup', event => {
                        if (probe.armed && event.isTrusted) probe.released = true;
                    }, true);
                    const setScene = Renderer.prototype.setScene;
                    Renderer.prototype.setScene = function(packet) {
                        // Sample the old GPU scene at the last possible moment before
                        // canonical upload, even if delivery settles within one frame.
                        const next = Boolean(packet.board?.surfaces?.length || packet.board?.holes?.length || packet.board?.prebuilt);
                        const moved = probe.moved;
                        if (probe.armed && !probe.handoff) {
                            probe.hold = {count: submissions(), released: probe.released,
                                pick: moved ? pick(this, moved.point) : null};
                        }
                        const accepted = setScene.call(this, packet);
                        if (accepted) {
                            probe.packet = packet;
                            probe.canonical = next;
                            if (probe.armed && !probe.handoff)
                                probe.handoff = {canonical: next, id: moved?.id ?? null,
                                    pick: moved ? pick(this, moved.point) : null};
                        }
                        return accepted;
                    };
                    const setState = Renderer.prototype.setState;
                    if (typeof setState === 'function') {
                        Renderer.prototype.setState = function(state) {
                            probe.renderer = this;
                            probe.lastState = state ? {...state} : null;
                            return setState.call(this, state);
                        };
                    }
                    const setLivePreview = Renderer.prototype.setLivePreview;
                    Renderer.prototype.setLivePreview = function(packet) {
                        const result = setLivePreview.call(this, packet);
                        if (!probe.armed || !packet) return result;
                        for (const [i, id] of packet.ids.entries()) {
                            if (!id.startsWith('keycap-prism:')) continue;
                            const body = probe.packet.bodies.find(body => body.id === id);
                            if (!body) continue;
                            const [x, y, z] = center(body);
                            const m = packet.matrices.subarray(16*i, 16*i+16);
                            const point = [0, 1, 2].map(j => m[j]*x + m[4+j]*y + m[8+j]*z + m[12+j]);
                            if (Math.hypot(point[0]-x, point[1]-y) < 0.1) continue;
                            const part = id.replace(/^keycap-prism:/, '');
                            probe.moved = {id: part, point};
                            probe.frames.push({count: submissions(), pick: pick(this, point), id: part});
                            break;
                        }
                        return result;
                    };
                    done(null);
                }).catch(error => done(String(error)));
        """)
        require(result is None, f"Installing packaged renderer probe failed: {result}")

    def select_transform(self, name):
        self.click("button.dock-transform", name)
        wait_for(lambda: self.evaluate("""[...document.querySelectorAll(
            'button.dock-transform[aria-pressed="true"]')].map(el => el.getAttribute('aria-label'))""")
            == [name], f"{name} active in the Layout dock")

    def drag(self):
        self.view_menu("Fit board")
        self.scope("Part")
        part_id = self.evaluate("document.querySelector(arguments[0]).dataset.partId", PART)
        matrix_id = part_id.removeprefix("matrix/").rsplit("/", 1)[0]
        before_cancel = self.project()
        cancel_scene = self.evaluate(SCENE)
        self.gesture("Part drag cancel", HIT_AREA, cancel_scene, cancel=True)
        wait_for(lambda: self.evaluate(SCENE) == cancel_scene, "Escape restoring the scene")
        self.saved()
        require(self.project() == before_cancel, "Part drag cancel wrote an IndexedDB revision")
        print("PASS Part drag cancel", flush=True)
        self.commit_and_undo("Part drag", HIT_AREA, matrix_id, "cells")
        self.scope("Column")
        before = self.project()
        scene = self.evaluate(SCENE)
        # Dock selection does not wire a Stagger transform to the part hit area.
        # Check activation separately from the ordinary column drag and Escape.
        self.select_transform("Stagger")
        self.gesture("Column drag cancel", HIT_AREA, scene, cancel=True)
        wait_for(lambda: self.evaluate(SCENE) == scene, "Escape restoring the scene")
        self.saved()
        require(self.project() == before, "Column drag cancel wrote an IndexedDB revision")
        print("PASS Column drag cancel", flush=True)
        self.select_transform("Offset")
        self.commit_and_undo("Column drag", HIT_AREA,
                             matrix_id, "columnCells")
        before_3d = self.project()
        self.observe_3d_drag()
        self.view_menu("3D")
        wait_for(lambda: self.evaluate("""(() => {
            if (document.querySelector('#stage-2d')) return false;
            const canvas = document.querySelector('#stage-3d .viewport-3d-canvas-wrap canvas[data-renderer-state="active"]');
            if (!canvas || getComputedStyle(canvas).visibility !== 'visible') return false;
            const box = canvas.getBoundingClientRect();
            return box.width > 0 && box.height > 0
                && Boolean(window.layoutDrag3d?.canonical)
                && Number(canvas.dataset.sceneSubmissions || 0) >= 1;
        })()"""), "Layout 3D canonical stage active", 30)
        require(self.project() == before_3d, "Switching Layout to 3D wrote an IndexedDB revision")
        self.view_menu("Fit board")
        before_2d = self.project()
        self.view_menu("2D")
        wait_for(lambda: self.evaluate(
            "Boolean(document.querySelector('#stage-2d') && !document.querySelector('#stage-3d'))"),
            "Layout 2D stage return", 15)
        require(self.project() == before_2d, "Switching Layout back to 2D wrote an IndexedDB revision")
        print("PASS Layout 2D/3D view parity", flush=True)

    def enter_case_settings(self):
        """Enter the Case workspace from wherever the app currently sits
        (Layout after onboarding, the Setup Guide, or full Case settings)
        and open the Build settings. Always waits for the entry probe so a
        still-rendering workspace switcher is never misread as absent."""
        probe = """(() => {
            const live = document.querySelector('[aria-label="Live preview"]');
            if (live && live.getClientRects().length && !live.closest('[inert]')) {
                return 'build_open';
            }
            const buttons = [...document.querySelectorAll('button,[role="button"]')]
                .filter(button => button.getClientRects().length && !button.disabled && !button.closest('[inert]'));
            if (buttons.some(button => button.closest('[aria-label="Case construction"], [aria-label="Mounting style"]'))) {
                return 'open';
            }
            if (buttons.some(button => button.textContent.trim() === 'Open full case settings')) {
                return 'guide';
            }
            if (buttons.some(button =>
                button.textContent.trim() === 'Open Case workspace' ||
                button.getAttribute('aria-label') === 'Open Case workspace'
            )) {
                return 'closed';
            }
            return null;
        })()"""
        settings = wait_for(lambda: self.evaluate(probe), "Case workspace entry state")
        if settings == "closed":
            self.button("Open Case workspace")
            settings = wait_for(
                lambda: (state if (state := self.evaluate(probe)) in ("guide", "open", "build_open") else None),
                "Auto Case or Setup Guide settings")
        if settings == "guide":
            self.button("Open full case settings")
        if settings != "build_open":
            self.open_case_build_menu()

    def open_case_build_menu(self):
        trigger = '[data-dock-menu="build"]'
        # A trigger click while a dropdown is releasing focus or layout is shifting
        # can land before the menu state settles; retry cleanly on timeout.
        for attempt in range(3):
            if not self.menu_expanded(trigger):
                self.button("Build")
            try:
                wait_for(lambda: self.menu_expanded(trigger), "Build menu open", 5)
                return
            except RuntimeError:
                if attempt == 2:
                    raise

    def close_case_build_menu(self):
        trigger = '[data-dock-menu="build"]'
        if self.menu_expanded(trigger):
            self.button("Build")

    def set_case_live_preview(self, enabled):
        selector = '[aria-label="Live preview"], [data-dock-flyout="build"] [role="menuitemcheckbox"]'
        state = """[...document.querySelectorAll(arguments[0])]
            .find(el => el.checkVisibility() && !el.closest('[inert]')
                && (el.getAttribute('aria-label') === 'Live preview'
                    || el.textContent.trim() === 'Live preview'))?.getAttribute('aria-checked')"""
        expected = str(enabled).lower()
        checked = wait_for(lambda: self.evaluate(state, selector), "Live preview switch state")
        if checked != expected:
            if not enabled:
                # Generation changes the Build flyout's actions and the dock's
                # edit groups. Let its first result land before targeting the switch.
                wait_for(self.exact_geometry_ready, "initial Case geometry before disabling Live preview", 120)
            self.click(selector, "Live preview")
            wait_for(lambda: self.evaluate(state, selector) == expected, "Live preview switch updated")

    def prepare_collision(self):
        self.enter_case_settings()
        self.set_case_live_preview(False)
        before = self.project()
        if mechanical_mounts(before) != ["rigid"]:
            self.select_option("Mounting style", "Rigid")
            wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                              and mechanical_mounts(project) == ["rigid"] else None),
                     "rigid mount save", 60)
        # Wait for readiness instead of treating an initially disabled button as no action.
        self.open_case_build_menu()
        self.button("Update preview")

    def collision(self):
        self.prepare_collision()
        wait_for(lambda: self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""), "exact Case geometry", 120)
        self.open_case_build_menu()
        self.button("Check collisions")
        layout = wait_for(lambda: self.evaluate(f"""(() => {{
            const panel = {FINDINGS};
            const viewer = {VIEWER};
            const assembly = document.querySelector('section[aria-label="Case assembly"]');
            if (!panel || !viewer || !assembly || panel.querySelector('[role="status"]')) return null;
            const alerts = [...panel.querySelectorAll('[role="alert"]')].map(el => el.textContent);
            const findings = [...panel.querySelectorAll('p:not([role="alert"])')]
                .filter(el => !el.closest('[data-slot="collapsible"]:has(> [aria-label="Witness identity"])'))
                .map(el => el.textContent).filter(text => text.includes('↔'));
            if (!findings.length && !alerts.length) return null;
            const rect = el => el.getBoundingClientRect().toJSON();
            panel.scrollTop = panel.scrollHeight;
            const scrolled = panel.scrollTop > 0;
            panel.scrollTop = 0;
            const popover = panel.closest('[data-slot="popover-content"][data-dock-flyout="build"]');
            return {{alerts, findings, scrolled, overflow: getComputedStyle(panel).overflowY, popover: popover && rect(popover),
                visible: getComputedStyle(viewer).visibility === 'visible',
                panel: rect(panel), viewer: rect(viewer), assembly: rect(assembly),
                viewport: [innerWidth, innerHeight]}};
        }})()"""), "completed collision findings", 120)
        require(not layout["alerts"], f"collision alerts: {layout['alerts']}")
        require(any(PCB_PAIR.search(text) for text in layout["findings"]),
                f"no generated case-body/PCB mesh observation in {len(layout['findings'])} findings")
        print("PASS Default collision PCB pair", flush=True)
        require(layout["scrolled"] and layout["overflow"] in ("scroll", "auto"),
                "Case findings did not overflow and scroll within their panel")
        panel, viewer, assembly = (layout[name] for name in ("panel", "viewer", "assembly"))
        width, height = layout["viewport"]
        require(layout["visible"] and viewer["width"] > 0 and viewer["height"] > 0
                and 0 <= viewer["left"] < viewer["right"] <= width
                and 0 <= viewer["top"] < viewer["bottom"] <= height,
                f"Case canvas was not visible inside the viewport: {viewer}")
        popover = layout["popover"]
        require(popover and 0 <= popover["left"] < popover["right"] <= width
                and 0 <= popover["top"] < popover["bottom"] <= height,
                f"Case Build popover exceeds the viewport: {popover}")
        self.close_case_build_menu()
        wait_for(lambda: self.evaluate("!document.querySelector('[data-dock-flyout=build]')"),
                 "Case Build popover removed after close")
        self.open_case_build_menu()
        wait_for(lambda: self.evaluate(f"""(() => {{
            const panel = {FINDINGS};
            return !!panel?.checkVisibility() && panel.textContent.includes('PCB [pcb-reference]');
        }})()"""), "collision results survive reopening Build")
        print("PASS Case viewer with overflowing collision findings", flush=True)

    def observe_case_live(self):
        result = self.browser.execute_async("""
            const done = arguments[0];
            import(new URL('assets/renderer/boardstudio_renderer_wasm.js', document.baseURI))
                .then(({Renderer}) => {
                    if (window.caseLive) { done(null); return; }
                    const probe = window.caseLive = {frames: [], scenes: 0, armed: false,
                        renderer: null, lastMoveAt: 0, lastPointer: null, lastState: null};
                    const submissions = () => Number(document
                        .querySelector('canvas[data-scene-submissions]')?.dataset.sceneSubmissions || 0);
                    document.addEventListener('pointermove', event => {
                        if (event.isTrusted && event.buttons === 1) {
                            probe.lastMoveAt = performance.now();
                            probe.lastPointer = [Math.round(event.clientX), Math.round(event.clientY)];
                        }
                    }, true);
                    const setScene = Renderer.prototype.setScene;
                    Renderer.prototype.setScene = function(packet) {
                        const accepted = setScene.call(this, packet);
                        probe.renderer = this;
                        if (accepted && probe.armed) probe.scenes += 1;
                        return accepted;
                    };
                    const patchBodies = Renderer.prototype.patchBodies;
                    if (typeof patchBodies === 'function') {
                        Renderer.prototype.patchBodies = function(packet) {
                            const accepted = patchBodies.call(this, packet);
                            probe.renderer = this;
                            if (accepted && probe.armed) probe.scenes += 1;
                            return accepted;
                        };
                    }
                    const setSceneWithRetainedModels = Renderer.prototype.setSceneWithRetainedModels;
                    if (typeof setSceneWithRetainedModels === 'function') {
                        Renderer.prototype.setSceneWithRetainedModels = function(packet) {
                            const accepted = setSceneWithRetainedModels.call(this, packet);
                            probe.renderer = this;
                            if (accepted && probe.armed) probe.scenes += 1;
                            return accepted;
                        };
                    }
                    const setState = Renderer.prototype.setState;
                    if (typeof setState === 'function') {
                        Renderer.prototype.setState = function(state) {
                            probe.renderer = this;
                            probe.lastState = state ? {...state} : null;
                            return setState.call(this, state);
                        };
                    }
                    // Placement entry uploads the proxy set. Start can be a
                    // tint-only packet before the first motion matrix.
                    const retained = new WeakMap();
                    const setLivePreview = Renderer.prototype.setLivePreview;
                    Renderer.prototype.setLivePreview = function(packet) {
                        const started = performance.now();
                        const result = setLivePreview.call(this, packet);
                        probe.renderer = this;
                        if (!packet) retained.delete(this);
                        if (packet?.proxies) retained.set(this, [...packet.proxies].map(p => p.id));
                        if (!probe.armed) return result;
                        const calloutEl = document.querySelector('[data-case-live-callout]');
                        const guidanceEl = document.querySelector('[aria-label="Case edit guidance"]');
                        probe.frames.push({
                            cleared: !packet,
                            ids: packet ? [...packet.ids] : [],
                            // Only obstruction colors count toward clearance checks.
                            // Cyan focus and muted peers remain tinted on a clear move.
                            highlights: (packet?.highlights ?? []).filter(h => h.color[0] > h.color[2]).map(h => h.id),
                            active: (packet?.highlights ?? []).filter(h => h.color[2] > 0.9 && h.color[0] < 0.2).map(h => h.id),
                            proxies: retained.get(this) ?? [],
                            uploaded: !!packet?.proxies,
                            pose: packet?.matrices?.length >= 16
                                ? [packet.matrices[12], packet.matrices[13]] : null,
                            pointer: probe.lastPointer,
                            callout: calloutEl ? {text: calloutEl.textContent.trim(),
                                severity: calloutEl.dataset.severity} : null,
                            guidance: guidanceEl?.textContent.trim() ?? null,
                            submissions: submissions(),
                            moveMs: probe.lastMoveAt ? started - probe.lastMoveAt : null,
                            callMs: performance.now() - started,
                        });
                        return result;
                    };
                    done(null);
                }).catch(error => done(String(error)));
        """)
        require(result is None, f"Installing Case live probe failed: {result}")

    def arm_case_live(self):
        self.evaluate("(() => { window.caseLive.frames = []; window.caseLive.scenes = 0; "
                      "window.caseLive.lastMoveAt = 0; window.caseLive.armed = true; return true; })()")

    def case_live_state(self):
        return self.evaluate("""(() => {
            const probe = window.caseLive;
            const callout = document.querySelector('[data-case-live-callout]');
            const guidance = document.querySelector('[aria-label="Case edit guidance"]');
            const cameraPose = typeof probe.renderer?.cameraPose === 'function'
                ? [...probe.renderer.cameraPose()] : null;
            return {
                frames: probe.frames, scenes: probe.scenes,
                submissions: Number(document.querySelector('canvas[data-scene-submissions]')
                    ?.dataset.sceneSubmissions || 0),
                state: probe.lastState,
                cameraPose,
                callout: callout && {text: callout.textContent.trim(),
                    severity: callout.dataset.severity},
                guidance: guidance?.textContent.trim() ?? null,
            };
        })()""")

    def case_canvas_rect(self):
        return wait_for(lambda: self.evaluate("""(() => {
            const canvas = document.querySelector('canvas[data-scene-submissions]');
            if (!canvas || !canvas.getClientRects().length) return null;
            const rect = canvas.getBoundingClientRect();
            return rect.width > 50 && rect.height > 50
                ? {left: rect.left, top: rect.top, width: rect.width, height: rect.height} : null;
        })()"""), "Case renderer canvas", 60)

    def case_handle_point(self, prefixes, exact=False):
        prefix_list = [prefixes] if isinstance(prefixes, str) else list(prefixes)
        label = " or ".join(prefix_list)

        def probe():
            return self.evaluate("""(() => {
            const probe = window.caseLive, prefixes = arguments[0], exact = Boolean(arguments[1]);
            const canvas = document.querySelector('canvas[data-scene-submissions]');
            if (!probe?.renderer || !canvas) return null;
            const rect = canvas.getBoundingClientRect();
            if (rect.width <= 0 || rect.height <= 0) return null;
            const dpr = Math.max(1, window.devicePixelRatio || 1);
            const expectedW = Math.max(1, Math.round(rect.width * dpr));
            const expectedH = Math.max(1, Math.round(rect.height * dpr));
            if (canvas.width !== expectedW || canvas.height !== expectedH) return null;
            const scaleX = canvas.width / rect.width;
            const scaleY = canvas.height / rect.height;
            for (let y = 5; y < rect.height; y += 8) {
                for (let x = 5; x < rect.width; x += 8) {
                    if (document.elementFromPoint(rect.left + x, rect.top + y) !== canvas) continue;
                    let id = null;
                    try { id = probe.renderer.pick(x * scaleX, y * scaleY); } catch { return null; }
                    if (id && (exact ? prefixes.includes(id) : prefixes.some(prefix => id.startsWith(prefix)))) {
                        let sumX = 0, sumY = 0, count = 0;
                        for (let dy = -12; dy <= 12; dy += 3) {
                            for (let dx = -12; dx <= 12; dx += 3) {
                                const px = x + dx, py = y + dy;
                                if (px < 0 || py < 0 || px >= rect.width || py >= rect.height) continue;
                                if (document.elementFromPoint(rect.left + px, rect.top + py) !== canvas) continue;
                                try {
                                    if (probe.renderer.pick(px * scaleX, py * scaleY) === id) {
                                        sumX += px; sumY += py; count += 1;
                                    }
                                } catch {}
                            }
                        }
                        const cx = count ? sumX / count : x;
                        const cy = count ? sumY / count : y;
                        const rx = Math.round(rect.left + cx);
                        const ry = Math.round(rect.top + cy);
                        const useCentroid = (() => {
                            try { return probe.renderer.pick((rx - rect.left) * scaleX, (ry - rect.top) * scaleY) === id; } catch { return false; }
                        })();
                        const submissions = Number(canvas.dataset.sceneSubmissions || 0);
                        const box = [Math.round(rect.left), Math.round(rect.top),
                                     Math.round(rect.width), Math.round(rect.height)];
                        if (useCentroid) {
                            return {id, x: rx, y: ry, box, submissions};
                        }
                        return {id, x: Math.round(rect.left + x), y: Math.round(rect.top + y), box, submissions};
                    }
                }
            }
            return null;
        })()""", prefix_list, bool(exact))

        prev = [None]

        def settled():
            hit = probe()
            if hit is None:
                prev[0] = None
                return None
            if prev[0] == hit:
                return hit
            prev[0] = hit
            time.sleep(0.25)
            return None

        return wait_for(settled, f"pickable {label} handle", 60)

    def exact_geometry_ready(self):
        return self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))""")

    def suggested_mount_points(self):
        """Engine-rendered Position X/Y pairs, if the settings show any.

        With an empty mount collection the Suspension mounts section displays
        the clearance-tested suggested mounts resolved against the plate, so a
        scraped point is valid by construction. Anything missing (section
        closed, no suggestions, a fresh battery section) yields no candidates
        and the caller falls back to geometry-derived points; every candidate
        is validated against the resolved plate before it is kept.
        """
        try:
            pairs = self.evaluate("""(() => {
                const pairs = [];
                const inputs = [...document.querySelectorAll('input')];
                for (let i = 0; i < inputs.length && pairs.length < 4; i++) {
                    if (inputs[i].getAttribute('aria-label') !== 'Position X') continue;
                    const y = inputs.slice(i + 1).find(el =>
                        el.getAttribute('aria-label') === 'Position Y');
                    if (!y) break;
                    const x = parseFloat(inputs[i].value), yy = parseFloat(y.value);
                    if (Number.isFinite(x) && Number.isFinite(yy)) pairs.push([x, yy]);
                }
                return pairs;
            })()""")
        except Exception:
            return []
        points = []
        for pair in pairs or []:
            try:
                points.append((float(pair[0]), float(pair[1])))
            except (IndexError, TypeError, ValueError):
                continue
        return points

    def set_dimension(self, label, value):
        self.evaluate("""(() => {
            const [label, val] = arguments;
            const input = [...document.querySelectorAll('input')]
                .find(el => el.getAttribute('aria-label') === label
                    || el.closest('label')?.textContent?.includes(label));
            if (!input) throw new Error('missing input ' + label);
            input.scrollIntoView({block: 'nearest', inline: 'nearest'});
            input.focus();
            const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
            setter.call(input, val);
            input.dispatchEvent(new Event('input', {bubbles: true}));
            input.dispatchEvent(new Event('change', {bubbles: true}));
            input.blur();
        })()""", label, value)

    def place_mount_validated(self, added_doc, mount_id, candidates):
        """Move a fresh mount through candidates until the plate accepts one.

        Each candidate sets Position X/Y through the same inputs a user edits
        and the kernel validates it when exact geometry rebuilds. The first
        candidate that yields exact geometry with the mount persisted at the
        tried coordinate wins, so the saved fixture is guaranteed a valid,
        non-cutout mount point. Anything else fails loudly with the tried list
        instead of timing out on a stale hardcoded coordinate.
        """
        require(candidates, "no mount-point candidates for the case-live fixture")
        tried = []
        doc = added_doc
        for x, y in candidates:
            current = mount_position(doc, mount_id)
            for axis, label, value in ((0, "Position X", x), (1, "Position Y", y)):
                if current is not None and abs(current[axis] - float(value)) < 1e-6:
                    continue
                prev_rev = doc["revision"]
                self.set_dimension(label, value)
                doc = wait_for(lambda: self.persisted_after(prev_rev),
                               f"mount {label} save", 60)
                current = mount_position(doc, mount_id)
            at = mount_position(doc, mount_id)
            tried.append(((x, y), at))
            if at != (float(x), float(y)):
                continue
            try:
                wait_for(lambda: self.exact_geometry_ready(),
                         f"exact geometry for mount at ({x}, {y})", 120)
            except RuntimeError:
                continue
            print(f"PASS Case live mount fixture placed at ({x}, {y})", flush=True)
            return doc
        require(False, f"no candidate survived the resolved plate: {tried}")

    def drag_legs(self, start, legs, steps=3, step_duration_ms=20):
        """Pointer-down at `start` and drag continuously through every leg
        endpoint in one WebDriver action sequence (splitting pointer moves
        across separate ChromeDriver action calls drops pointer capture).
        Pointer stays down at the end; per-frame callout/guidance samples
        are recorded directly by the live-preview probe."""
        events = [move(start[0], start[1]), DOWN]
        current = start
        for target in legs:
            for index in range(1, steps + 1):
                events.append(move(
                    round(current[0] + (target[0] - current[0]) * index / steps),
                    round(current[1] + (target[1] - current[1]) * index / steps), step_duration_ms))
            current = target
        input_actions(self.browser, "pointer", *events)
        try:
            state = wait_for(lambda: (state if (state := self.case_live_state())
                                      and len(state["frames"]) >= 2 else None),
                             "live frames for drag tour", 20)
        except RuntimeError as exc:
            exc.add_note(f"drag_legs start={start} legs={legs} state={self.case_live_state()}")
            raise
        return [{"at": tuple(frame["pointer"]) if frame.get("pointer") else start,
                 "frame_count": idx + 1,
                 "callout": frame.get("callout"),
                 "guidance": frame.get("guidance"),
                 "last": frame}
                for idx, frame in enumerate(state["frames"]) if not frame["cleared"]]

    def prepare_case_live(self, *, mount="gasket"):
        # After onboarding the app sits in Layout, not Case: enter through
        # the same waited entry helper the collision suite uses.
        self.enter_case_settings()
        self.set_case_live_preview(True)
        before = self.project()
        mount_button = "Gasket" if mount == "gasket" else "Rigid"
        if mechanical_mounts(before) != [mount]:
            self.select_option("Mounting style", mount_button)
            wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                              and mechanical_mounts(project) == [mount] else None),
                     f"{mount} mount save", 60)
        self.open_case_build_menu()
        self.button("Update preview")
        self.close_case_build_menu()
        wait_for(lambda: self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""), "exact Case geometry", 120)

    def prepare_rigid_mount_fixture(self):
        """Ensure Rigid mount style and add one validated suspension mount fixture."""
        before_preset = self.project()
        # Dragging a gasket selects it in the inspector; return to Assembly
        # settings so Architecture controls are visible, then switch to Rigid so
        # draggable mount handles exist on the 2x2 Choc fixture.
        if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Assembly settings'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Assembly settings")
        if mechanical_mounts(before_preset) != ["rigid"]:
            self.select_option("Mounting style", "Rigid")
            rigid_doc = wait_for(lambda: (project if (project := self.persisted_after(before_preset["revision"]))
                                          and mechanical_mounts(project) == ["rigid"] else None),
                                 "rigid mount save", 60)
            wait_for(lambda: self.evaluate(
                """[...document.querySelectorAll('[role="status"]')].some(el =>
                    el.textContent.includes('Exact case geometry ready.'))"""),
                "exact geometry for Rigid mount", 120)
        else:
            rigid_doc = before_preset
        # Expand "Openings, battery & hardware", add a Rigid suspension mount, and place
        # it at a fixture coordinate derived from the resolved plate so exact
        # geometry builds cleanly and Edit mounts handles appear.
        self.click('details[aria-label="Openings, battery & hardware"] > summary')
        # Engine-rendered suggestion points are clearance-tested against the
        # resolved plate; rim midpoints between the fixture switch cutouts
        # follow. The kernel validates each candidate below and the first
        # accepted one is kept, so the saved coordinate is guaranteed valid.
        candidates = self.suggested_mount_points()
        candidates += [point for point in mount_candidates_from_matrices(self.project()["matrices"])
                       if point not in candidates]
        self.button("Add suspension mount")
        added_doc = wait_for(lambda: self.persisted_after(rigid_doc["revision"]),
                             "add suspension mount save", 60)
        mount_id = new_suspension_mount_id(rigid_doc, added_doc)
        for label, value in (("Hole diameter", "1.0"), ("Boss diameter", "3.6")):
            prev_rev = added_doc["revision"]
            self.set_dimension(label, value)
            added_doc = wait_for(lambda: self.persisted_after(prev_rev),
                                 f"mount {label} save", 60)
        added_doc = self.place_mount_validated(added_doc, mount_id, candidates)
        wait_for(lambda: self.evaluate(
            """['exact', 'fast-2.5d'].includes(
                document.querySelector('[data-cad-preview-mode]')?.dataset.cadPreviewMode
            ) && [...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""),
            "exact geometry after adding mount", 120)
        return mount_id

    def assert_idle_handles_hidden(self, label="outside edit mode"):
        # Outside any active edit mode (49323b32a), Case edit handles stay hidden and unpickable.
        idle_handles = self.evaluate("""(() => {
            const [prefixes, exactIds] = arguments;
            const probe = window.caseLive;
            const canvas = document.querySelector('canvas[data-scene-submissions]');
            if (!probe?.renderer || !canvas) return null;
            const rect = canvas.getBoundingClientRect();
            const scaleX = canvas.width / Math.max(1, rect.width);
            const scaleY = canvas.height / Math.max(1, rect.height);
            const found = [];
            for (let y = 5; y < rect.height; y += 8) {
                for (let x = 5; x < rect.width; x += 8) {
                    if (document.elementFromPoint(rect.left + x, rect.top + y) !== canvas) continue;
                    let id = null;
                    try { id = probe.renderer.pick(x * scaleX, y * scaleY); } catch { return null; }
                    if (id && (prefixes.some(prefix => id.startsWith(prefix)) || exactIds.includes(id))) {
                        found.push(id);
                    }
                }
            }
            return found;
        })()""", list(CASE_EDIT_HANDLE_PREFIXES), list(CASE_EDIT_HANDLE_EXACT_IDS))
        require(idle_handles == [],
                f"expected hidden edit handles {label}, picked {idle_handles}")
        print(f"PASS Case idle handles stay hidden {label}", flush=True)

    def case_live_drag(self):
        self.observe_case_live()
        self.prepare_case_live()
        self.case_canvas_rect()
        # Stash a renderer instance for pick scans via one canonical upload.
        wait_for(lambda: self.evaluate("!!window.caseLive.renderer"), "Case renderer instance", 30)

        self.assert_idle_handles_hidden("outside edit mode")

        # --- Gasket drag: red over a blocker before pointer-up, clear, save.
        self.button("Edit gaskets")
        wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{PLACEMENT_PANEL}')"), "gasket placement panel", 30)
        before = self.project()
        handle = self.case_handle_point("gasket-handle:")
        support_id = handle["id"].removeprefix("gasket-handle:")
        rect = self.case_canvas_rect()
        left, top = round(rect["left"] + 60), round(rect["top"] + 80)
        right = round(rect["left"] + rect["width"] - 60)
        bottom = round(rect["top"] + rect["height"] - 60)
        center = (round((left + right) / 2), round((top + bottom) / 2))
        quarter_x = round(left + (right - left) / 4)
        three_quarter_x = round(left + 3 * (right - left) / 4)
        quarter_y = round(top + (bottom - top) / 4)
        three_quarter_y = round(top + 3 * (bottom - top) / 4)
        # Non-redundant sweep across corners, center, midpoints and quarter points:
        # samples >= 10 live frames, both a highlighted blocker pose and a clear moved pose.
        tour = [(left, top), (right, top), center, (right, bottom),
                (quarter_x, three_quarter_y), (left, center[1]),
                (three_quarter_x, quarter_y)]
        self.arm_case_live()
        start = (handle["x"], handle["y"])
        # End the gasket tour on a slightly shifted clear pose near the track
        # start so release triggers exact CAD + a single canonical handoff
        # (releasing on a red corner intentionally blocks gasket generation).
        gasket_tour = tour + [(start[0] + 12, start[1] + 4)]
        samples = self.drag_legs(start, gasket_tour, steps=3)
        state = self.case_live_state()
        frames = [frame for frame in state["frames"] if not frame["cleared"]]
        require(len(frames) >= 2, f"expected live frames during gasket drag: {len(frames)}")
        start_proxies = frames[0]["proxies"]
        require(any(proxy.startswith("live-proxy:gasket:") for proxy in start_proxies),
                f"Start frame must have uploaded or retained gasket proxies: {frames[0]}")
        require(all(frame["proxies"] == start_proxies and not frame["uploaded"] for frame in frames[1:]),
                f"proxy set changed or re-uploaded during drag: {frames[:3]}")
        require(all(frame["submissions"] == state["submissions"] for frame in frames)
                and state["scenes"] == 0,
                f"scene submissions changed during live drag: {state['scenes']} setScene calls")
        severities = [sample["callout"]["severity"] for sample in samples if sample["callout"]]
        highlighted = [frame for frame in frames if frame["highlights"]]
        require(highlighted, f"gasket tour never highlighted a blocker: {frames[-3:]}")
        deficit = re.compile(r"-\d+\.\d mm")
        red_texts = [sample["callout"]["text"] for sample in samples
                     if sample["callout"] and deficit.search(sample["callout"]["text"])]
        require("red" in severities and red_texts,
                f"gasket drag never reached a red deficit callout: severities={severities} texts={red_texts}")
        require(any(sample["guidance"] and "Overlaps" in sample["guidance"] for sample in samples),
                f"guidance never named the overlap: {[s['guidance'] for s in samples]}")
        print("PASS Case live gasket red highlight before pointer-up", flush=True)

        # Verify the tour also cleared highlights on a genuinely moved pose
        # before pointer-up, check the < 8 ms renderer budget, then release
        # directly (a second WebDriver move call would drop pointer capture).
        start_pose = frames[0]["pose"]
        clear_moved = [frame for frame in frames[1:]
                       if frame["pose"] != start_pose
                       and any(pid in frame["active"] for pid in frame["ids"])
                       and not any(pid in frame["highlights"] for pid in frame["ids"])]
        require(clear_moved,
                f"gasket tour never sampled a clear moved pose before release: {frames}")
        durations = [frame["callMs"] for frame in frames]
        require(len(durations) >= 10,
                f"too few live frames to judge renderer duration: {len(durations)}")
        require(p95(durations) < 8.0,
                f"live frame renderer duration p95 {p95(durations):.2f} ms exceeds 8 ms "
                f"over {len(durations)} frames")
        input_actions(self.browser, "pointer", UP)
        # Wave UI-4b: pointer-up updates the scoped placement draft without
        # committing until Apply is clicked.
        require(self.project()["revision"] == before["revision"],
                "gasket drag pointer-up must not commit before Apply")
        self.click('[data-testid="placement-apply"]')
        after = wait_for(lambda: self.persisted_after(before["revision"]),
                         "gasket live drag durable revision", 60)
        require(after["revision"] == before["revision"] + 1,
                f"gasket live drag Apply did not land as a single revision: {before['revision']} -> {after['revision']}")
        # Wait for exact geometry to land, then verify bounded post-release
        # handoff (instant draft + async PCB/keycap settle + exact CAD).
        wait_for(lambda: self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""),
            "exact geometry after gasket save", 120)
        scenes = self.case_live_state()["scenes"]
        require(1 <= scenes <= 4, f"expected bounded handoff setScene calls, got {scenes}")
        before_anchors, after_anchors = gasket_anchors(before), gasket_anchors(after)
        require(after_anchors.get(support_id) is not None
                and after_anchors[support_id] != before_anchors.get(support_id),
                f"saved anchor for {support_id} did not move: {before_anchors} -> {after_anchors}")
        print("PASS Case live gasket release, canonical handoff and saved anchor", flush=True)
        self.undo()
        undone = wait_for(lambda: self.persisted_after(after["revision"]), "gasket drag durable Undo", 60)
        require(without_revision(undone) == without_revision(before),
                "gasket live drag Undo changed saved content")

        # --- Mount drag toward wall/MCU: amber/red live, release still saves.
        wait_for(lambda: self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""),
            "exact geometry after gasket Undo", 120)
        mount_id = self.prepare_rigid_mount_fixture()
        self.button("Edit mounts")
        wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{PLACEMENT_PANEL}')"), "mount placement panel", 30)
        before = self.project()
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        mount_handle = self.case_handle_point(f"case-mount:suspension/{mount_id}")
        self.arm_case_live()
        # End the mount tour slightly shifted inside the valid board region so
        # move_case_mount accepts the drop while the tour still proves live
        # amber/red highlights against switches and walls.
        mount_tour = tour + [(mount_handle["x"] + 8, mount_handle["y"] + 4)]
        samples = self.drag_legs((mount_handle["x"], mount_handle["y"]), mount_tour, steps=3)
        state = self.case_live_state()
        frames = [frame for frame in state["frames"] if not frame["cleared"]]
        require(state["scenes"] == 0, "scene submissions changed during mount live drag")
        require(any(frame["highlights"] for frame in frames),
                f"mount tour never highlighted the wall/MCU: {frames[-3:]}")
        severities = [sample["callout"]["severity"] for sample in samples if sample["callout"]]
        require(any(severity in ("amber", "red") for severity in severities),
                f"mount drag showed no amber/red callout: {severities}")
        input_actions(self.browser, "pointer", UP)
        # Wave UI-4b: pointer-up updates the scoped placement draft; Apply
        # commits if clear, otherwise Cancel exits without mutating the doc.
        require(self.project()["revision"] == before["revision"],
                "mount drag pointer-up must not commit before Apply")
        can_apply = self.evaluate("""(() => {
            const btn = document.querySelector('[data-testid="placement-apply"]');
            return !!(btn && !btn.disabled);
        })()""")
        if can_apply:
            self.click('[data-testid="placement-apply"]')
            after = wait_for(lambda: self.persisted_after(before["revision"]),
                             "mount placement Apply durable revision", 60)
            wait_for(lambda: self.evaluate(
                """[...document.querySelectorAll('[role="status"]')].some(el =>
                    el.textContent.includes('Exact case geometry ready.'))"""),
                "exact geometry after mount save", 120)
            print("PASS Case live mount highlight and placement Apply", flush=True)
            self.undo()
            undone = wait_for(lambda: self.persisted_after(after["revision"]), "mount drag durable Undo", 60)
            require(without_revision(undone) == without_revision(before),
                    "mount live drag Undo changed saved content")
        else:
            self.click('[data-testid="placement-cancel"]')
            require(self.project()["revision"] == before["revision"],
                    "mount cancel must not write a revision")
            print("PASS Case live mount highlight blocked Apply and Cancel preserved doc", flush=True)

        # --- Esc cancel: no revision, no setScene, highlights cleared.
        wait_for(lambda: self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""),
            "exact geometry after Undo", 120)
        self.placement_open()
        handle = self.case_handle_point(("gasket-handle:", "case-mount:"))
        require(handle is not None, "no Case handle available for the cancel check")
        before = self.project()
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        self.arm_case_live()
        x, y = handle["x"], handle["y"]
        input_actions(self.browser, "pointer", move(x, y), DOWN,
                      move(x + 40, y + 20, 60), move(x + 80, y + 40, 60))
        wait_for(lambda: len(self.case_live_state()["frames"]) >= 1, "cancel-check live frames", 20)
        key(self.browser, ESCAPE, "keyDown", "keyUp")
        input_actions(self.browser, "pointer", UP)
        state = wait_for(lambda: (state if (state := self.case_live_state())
                                  and state["frames"] and state["frames"][-1]["cleared"]
                                  else None), "live preview cleared on cancel", 20)
        require(state["scenes"] == 0, f"cancel submitted a scene: {state}")
        require(state["callout"] is None, f"callout leaked after cancel: {state['callout']}")
        self.saved()
        require(self.project() == before, "Esc cancel wrote an IndexedDB revision")
        print("PASS Case live drag Esc cancel", flush=True)

    def select_closure(self, kind):
        """Switch the gasket Case closure to `kind` (`screws`, `magnets`, or
        `magnetic-rails`) through the Case closure dropdown and wait for
        the persisted architecture to carry that closure kind."""
        label = CLOSURE_LABELS[kind]
        before = self.project()
        if closure_kind_of(before) == kind:
            return before
        self.select_option("Case closure", label)
        return wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                                 and closure_kind_of(project) == kind else None),
                        f"closure switch to {label}", 60)

    def select_rail_profile(self, profile):
        """Switch the magnetic-rail profile (`bar` or `disc-array`) through
        its locked label and wait for the persisted profile kind."""
        label = RAIL_PROFILE_LABELS[profile]
        before = self.project()
        if rail_profile_of(before) == profile:
            return before
        self.button(label)
        return wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                                 and rail_profile_of(project) == profile else None),
                        f"rail profile switch to {label}", 60)

    def select_gasket_style(self, style, label):
        """Switch the gasket style (`poron-strip`, `o-ring`, ...) through the
        Gasket style dropdown and wait for the persisted architecture."""
        before = self.project()
        if gasket_style_of(before) == style:
            return before
        self.select_option("Gasket style", label)
        return wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                                 and gasket_style_of(project) == style else None),
                        f"gasket style switch to {label}", 60)

    def set_testid_value(self, selector, value):
        """Set a `data-testid` numeric input (or wrapper containing one) through
        the native setter so change handlers observe the edit."""
        self.evaluate("""(() => {
            const [selector, val] = arguments;
            const root = document.querySelector(selector);
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            if (!input) throw new Error('missing input ' + selector);
            input.scrollIntoView({block: 'nearest', inline: 'nearest'});
            input.focus();
            const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
            setter.call(input, val);
            input.dispatchEvent(new Event('input', {bubbles: true}));
            input.dispatchEvent(new Event('change', {bubbles: true}));
            input.blur();
        })()""", selector, str(value))
        wait_for(lambda: self.evaluate("""(() => {
            const [selector, expected] = arguments;
            const root = document.querySelector(selector);
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            const parsed = input ? parseFloat(input.value) : NaN;
            return Number.isFinite(parsed) && Math.abs(parsed - Number(expected)) < 0.05;
        })()""", selector, str(value)), f"{selector} -> {value}", 10)

    def wall_thickness_value(self):
        return self.evaluate("""(() => {
            const input = [...document.querySelectorAll('input')]
                .find(el => el.getAttribute('aria-label') === 'Wall thickness'
                    || el.closest('label')?.textContent?.includes('Wall thickness'));
            const value = input ? parseFloat(input.value) : NaN;
            return Number.isFinite(value) ? value : null;
        })()""")

    def gasket_lifecycle(self):
        """Retro sequence on the synthetic fixture: shorten a gasket support,
        change wall thickness, regenerate, reset to defaults, then Undo.

        Asserts the saved cut length and wall value after every step so a
        regression in generation, reset, or Undo fails here instead of only
        surviving in a manual verification log.
        """
        self.observe_case_live()
        self.prepare_case_live(mount="gasket")
        self.case_canvas_rect()
        wait_for(lambda: self.evaluate("!!window.caseLive.renderer"), "Case renderer instance", 30)
        self.button("Edit gaskets")
        wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{PLACEMENT_PANEL}')"), "gasket placement panel", 30)
        handle = self.case_handle_point("gasket-handle:")
        support_id = handle["id"].removeprefix("gasket-handle:")
        input_actions(self.browser, "pointer", move(handle["x"], handle["y"]), DOWN, UP)
        current = wait_for(lambda: self.evaluate(f"""(() => {{
            const root = document.querySelector('{GASKET_LENGTH}');
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            const value = input ? parseFloat(input.value) : NaN;
            return Number.isFinite(value) ? value : null;
        }})()"""), "gasket Cut length input", 30)
        target = round(current - 10.0, 2) if current >= 30.0 else round(current + 10.0, 2)
        self.set_testid_value(GASKET_LENGTH, target)
        wait_for(lambda: self.evaluate(
            f"(() => {{ const btn = document.querySelector('{PLACEMENT_APPLY}'); return !!btn && !btn.disabled; }})()"),
            "gasket Apply enabled after cut-length edit", 10)
        before = self.project()
        self.evaluate(f"document.querySelector('{PLACEMENT_APPLY}')?.click()")
        applied = wait_for(lambda: self.persisted_after(before["revision"]),
                           "gasket cut-length Apply durable revision", 60)
        require(applied["revision"] == before["revision"] + 1,
                "gasket cut-length Apply did not land as a single revision")
        saved_lengths = gasket_lengths(applied)
        require(saved_lengths.get(support_id) is not None
                and abs(saved_lengths[support_id] - target) < 0.25,
                f"saved cut length for {support_id} is not {target}: {saved_lengths}")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry after cut-length Apply", 120)
        print("PASS Case gasket cut-length edit saved and regenerated", flush=True)

        if self.evaluate(f"!!document.querySelector('{PLACEMENT_PANEL}')"):
            self.evaluate(f"document.querySelector('{PLACEMENT_CANCEL}')?.click()")
            self.placement_close_panel()
        if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Assembly settings'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Assembly settings")
        dimensions = 'details[aria-label="Dimensions & clearances"]'
        if not self.evaluate("document.querySelector(arguments[0])?.open", dimensions):
            self.click(dimensions + " > summary")
        wait_for(lambda: self.evaluate("""[...document.querySelectorAll(arguments[0] + ' input')]
            .some(el => el.getAttribute('aria-label') === 'Wall thickness' && el.getClientRects().length)""",
            dimensions), "visible wall thickness control")
        wall_before = wait_for(lambda: self.wall_thickness_value(), "Wall thickness input", 30)
        edited_wall = round(wall_before + 0.1, 2)

        def saved_wall(project):
            configs = [project.get("mechanical")]
            configs.extend(i.get("mechanical") for i in (project.get("hardware") or {}).get("instances", []))
            [wall] = [config["wallThickness"] for config in configs if config]
            return wall

        before_wall = self.project()
        self.set_dimension("Wall thickness", str(edited_wall))
        walled = wait_for(lambda: self.persisted_after(before_wall["revision"]),
                          "wall thickness durable revision", 60)
        require(abs(saved_wall(walled) - edited_wall) < 0.05
                and abs((self.wall_thickness_value() or 0) - edited_wall) < 0.05,
                f"Wall thickness did not settle at {edited_wall}")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry after wall change", 120)
        print("PASS Case wall change regenerated exact geometry", flush=True)

        before_reset = self.project()
        if not self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Reset case to defaults'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Construction")
        self.button("Reset case to defaults")
        reset = wait_for(lambda: self.persisted_after(before_reset["revision"]),
                         "case reset durable revision", 60)
        # Board reset removes the saved override. The UI resolves the automatic wall.
        require(mechanical_mounts(reset) == [], "Reset retained a saved mechanical override")
        require(abs((self.wall_thickness_value() or 0) - wall_before) < 0.05,
                f"Reset did not restore wall thickness {wall_before}")
        reset_lengths = gasket_lengths(reset)
        require(reset_lengths.get(support_id) is None
                or abs(reset_lengths[support_id] - target) >= 0.25,
                f"Reset kept the edited cut length for {support_id}: {reset_lengths}")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry after case reset", 120)
        print("PASS Case reset restored automatic defaults", flush=True)

        self.undo()
        undone = wait_for(lambda: self.persisted_after(reset["revision"]),
                          "case reset durable Undo", 60)
        require(abs(saved_wall(undone) - edited_wall) < 0.05, "Undo lost the saved wall thickness")
        require(without_revision(undone) == without_revision(walled),
                "single Undo did not restore the pre-reset case settings")
        require(abs((gasket_lengths(undone).get(support_id) or 0) - target) < 0.25,
                f"Undo did not restore cut length {target}: {gasket_lengths(undone)}")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry after reset Undo", 120)
        print("PASS Case reset single-Undo revert", flush=True)

    def case_magnetic_tour(self):
        """Magnetic closure tour (Wave CMR-2C): switch to O-ring perimeter
        so all 4 compact 2x2 runs fit uninterrupted magnetic rails, test
        Bar strip / Circular disc array / discrete Magnets switching, verify
        the translucent dual-half 3D preview, resize/drag a rail handle with zero
        canonical commits, inspect blocker rows when present, Fill run, Apply as
        a single Undo step (or Cancel if blocked), and restore with Escape.
        Runs after `case_placement_tour`."""
        if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Assembly settings'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Assembly settings")
        if mechanical_mounts(self.project()) != ["gasket"]:
            self.prepare_case_live(mount="gasket")
            if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                    .some(el => el.textContent.trim() === 'Assembly settings'
                        && el.getClientRects().length && !el.disabled)"""):
                self.button("Assembly settings")
        self.select_gasket_style("o-ring", "O-ring")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry for O-ring gasket", 120)

        # --- Closure switching: Magnetic rails (Bar), DiscArray, Magnets.
        self.select_closure("magnetic-rails")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry for magnetic rails", 120)
        print("PASS Case magnetic closure switch to Magnetic rails", flush=True)
        self.select_rail_profile("disc-array")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry for disc-array rails", 120)
        require(rail_profile_of(self.project()) == "disc-array", "disc-array profile did not persist")
        print("PASS Case magnetic rail Circular disc array profile", flush=True)
        self.select_rail_profile("bar")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry for bar rails", 120)
        print("PASS Case magnetic rail Bar strip profile", flush=True)
        self.select_closure("magnets")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry for discrete magnets", 120)
        require(closure_kind_of(self.project()) == "magnets", "discrete Magnets did not persist")
        print("PASS Case magnetic closure switch to discrete Magnets", flush=True)
        self.select_closure("magnetic-rails")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry back on magnetic rails", 120)
        wait_for(lambda: self.evaluate("!!window.caseLive.renderer"), "Case renderer instance", 30)
        self.assert_idle_handles_hidden("with magnetic rails outside edit mode")
        placement_before = self.project()

        # --- Translucent dual-half preview plus rail resize/drag/highlight.
        self.placement_open(target="Edit mounts")
        both = self.evaluate(f"""(() => {{
            const panel = document.querySelector('{PLACEMENT_PANEL}');
            const canvas = document.querySelector('canvas[data-scene-submissions]');
            if (!panel || !canvas) return null;
            const visible = el => {{
                const box = el.getBoundingClientRect();
                return box.width > 0 && box.height > 0
                    && getComputedStyle(el).visibility === 'visible';
            }};
            return visible(panel) && visible(canvas);
        }})()""")
        require(both, "magnetic placement did not overlay the 3D canvas")
        self.require_placement_slice()
        self.button("Slice layer")
        translucent_state = wait_for(lambda: (
            state if isinstance((state := self.case_live_state().get("state")), dict)
            and state.get("translucentAssembly") is True
            and state.get("sectionZMm") is None
            and state.get("dimNonSelected") is True
            and state.get("forceShowHardware") is True else None
        ), "magnetic translucent placement display state", 15)
        require(translucent_state["translucentAssembly"] is True
                and translucent_state["forceShowHardware"] is True,
                f"expected translucentAssembly && forceShowHardware: {translucent_state}")
        print("PASS Case magnetic translucent dual-half preview", flush=True)
        handle = self.case_handle_point(("mag-rail-handle:",))
        require(handle is not None, "no magnetic rail handle available for the drag check")
        rail_handle_id = handle["id"]
        revision_before_drag = self.project()["revision"]

        # Select the rail handle and shorten its length first so it has slide slack.
        input_actions(self.browser, "pointer", move(handle["x"], handle["y"]), DOWN, UP)
        length_state = wait_for(lambda: self.evaluate(f"""(() => {{
            const root = document.querySelector('{RAIL_LENGTH}');
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            if (!input) return null;
            const value = parseFloat(input.value);
            const min = input.min ? parseFloat(input.min) : value;
            const max = input.max ? parseFloat(input.max) : value;
            return Number.isFinite(value) ? {{value, min, max}} : null;
        }})()"""), "placement-rail-length input", 10)
        cur_len = length_state["value"]
        min_len = length_state["min"]
        max_len = length_state["max"]
        if cur_len - min_len >= 2.0:
            target_len = round(max(min_len, cur_len - 6.0), 2)
        elif max_len - cur_len >= 2.0:
            target_len = round(min(max_len, cur_len + 2.0), 2)
        else:
            target_len = round((min_len + max_len) / 2.0, 2)
        self.set_testid_value(RAIL_LENGTH, target_len)
        require(self.project()["revision"] == revision_before_drag,
                "rail length edit committed before Apply")

        # Drag the selected rail handle through a multi-leg perimeter sweep
        # without premature commit (horizontal + vertical legs ensure both
        # X-aligned and Y-aligned rails emit >= 2 live frames).
        handle = self.case_handle_point(rail_handle_id)
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        self.arm_case_live()
        rect = self.case_canvas_rect()
        left = round(rect["left"] + 60)
        top = round(rect["top"] + 80)
        right = round(rect["left"] + rect["width"] - 60)
        bottom = round(rect["top"] + rect["height"] - 80)
        self.drag_legs(
            (handle["x"], handle["y"]),
            [(left, top), (right, top), (right, bottom)],
            steps=4,
            step_duration_ms=50,
        )
        state = self.case_live_state()
        frames = [frame for frame in state["frames"] if not frame["cleared"]]
        require(len(frames) >= 2, f"expected live frames during rail drag: {len(frames)}")
        require(state["scenes"] == 0, "rail drag submitted a canonical scene before Apply")
        proxies = [proxy for frame in frames for proxy in (frame["proxies"] or frame["ids"] or [])]
        require(any("mag" in proxy for proxy in proxies),
                f"rail drag carried no magnetic rail proxies: {proxies[:4]}")
        input_actions(self.browser, "pointer", UP)
        self.saved()
        require(self.project()["revision"] == revision_before_drag,
                "releasing the rail drag committed before Apply")
        print("PASS Case magnetic rail drag without premature commit", flush=True)

        # Obstacle highlight surfaces as blocker rows naming the rail/pocket.
        rows = self.evaluate(f"""(() => {{
            const rows = [...document.querySelectorAll('{PLACEMENT_BLOCKER_ROW}')];
            return rows.map(row => row.textContent.trim());
        }})()""")
        require(rows, "expected magnetic obstacle highlight blocker rows after perimeter sweep")
        require(any("Magnetic rail at" in text or "Magnet pocket at" in text for text in rows),
                f"blocker rows did not name the magnetic item: {rows}")
        print("PASS Case magnetic obstacle highlight blocker rows", flush=True)

        # Cancel the dragged-into-sibling session cleanly without saving, then
        # reopen cleanly to test length edit, Fill run, Apply, and single Undo.
        self.evaluate(f"document.querySelector('{PLACEMENT_CANCEL}')?.click()")
        self.placement_close_panel()
        require(self.project()["revision"] == revision_before_drag,
                "cancelling magnetic drag wrote a revision")

        self.placement_open(target="Edit mounts")
        fill_handle = self.case_handle_point(("mag-rail-handle:",))
        require(fill_handle is not None, "no magnetic rail handle after reopen")
        selected_rail_id = fill_handle["id"].removeprefix("mag-rail-handle:")
        input_actions(self.browser, "pointer", move(fill_handle["x"], fill_handle["y"]), DOWN, UP)
        length_state2 = wait_for(lambda: self.evaluate(f"""(() => {{
            const root = document.querySelector('{RAIL_LENGTH}');
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            if (!input) return null;
            const value = parseFloat(input.value);
            const min = input.min ? parseFloat(input.min) : value;
            const max = input.max ? parseFloat(input.max) : value;
            return Number.isFinite(value) ? {{value, min, max}} : null;
        }})()"""), "reopened placement-rail-length input", 10)
        cur_len2 = length_state2["value"]
        min_len2 = length_state2["min"]
        max_len2 = length_state2["max"]
        if cur_len2 - min_len2 >= 2.0:
            target_len2 = round(max(min_len2, cur_len2 - 6.0), 2)
        elif max_len2 - cur_len2 >= 2.0:
            target_len2 = round(min(max_len2, cur_len2 + 2.0), 2)
        else:
            target_len2 = round((min_len2 + max_len2) / 2.0, 2)
        self.set_testid_value(RAIL_LENGTH, target_len2)
        wait_for(lambda: self.evaluate(f"""(() => {{
            const root = document.querySelector('{RAIL_LENGTH}');
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            const value = input ? parseFloat(input.value) : NaN;
            return Number.isFinite(value) && Math.abs(value - {target_len2}) < 0.25;
        }})()"""), "shortened placement-rail-length input", 10)
        wait_for(lambda: self.evaluate(
            f"(() => {{ const btn = document.querySelector('{RAIL_FILL_RUN}'); return !!btn && !btn.disabled; }})()"),
            "Fill run button enabled", 10)
        self.click(RAIL_FILL_RUN)
        filled_state = wait_for(lambda: self.evaluate(f"""(() => {{
            const root = document.querySelector('{RAIL_LENGTH}');
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            const value = input ? parseFloat(input.value) : NaN;
            return Number.isFinite(value) && value > {target_len2 + 0.5} ? value : null;
        }})()"""), "Fill run restored rail length", 10)
        require(filled_state >= cur_len2 - 0.5,
                f"Fill run did not restore length toward {cur_len2}: {filled_state}")
        require(self.project()["revision"] == revision_before_drag,
                "Fill run committed before Apply")
        clean_delta = round(max(min_len2, cur_len2 - 2.0), 2)
        if abs(clean_delta - filled_state) < 0.05 and clean_delta > min_len2 + 1.0:
            clean_delta = round(clean_delta - 1.0, 2)
        self.set_testid_value(RAIL_LENGTH, clean_delta)
        wait_for(lambda: self.evaluate(f"""(() => {{
            const root = document.querySelector('{RAIL_LENGTH}');
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            const value = input ? parseFloat(input.value) : NaN;
            return Number.isFinite(value) && Math.abs(value - {clean_delta}) < 0.25;
        }})()"""), "clean placement-rail-length delta", 10)
        print("PASS Case magnetic rail length edit and Fill run", flush=True)

        # Apply lands as one revision and reverts with one Undo.
        apply_base = self.project()
        require(apply_base["revision"] == revision_before_drag,
                "unexpected revision bump before magnetic Apply")
        apply_disabled = self.evaluate(f"document.querySelector('{PLACEMENT_APPLY}')?.disabled ?? true")
        require(not apply_disabled, "magnetic Apply remained disabled on clean length edit")
        self.evaluate(f"document.querySelector('{PLACEMENT_APPLY}')?.click()")
        applied = wait_for(lambda: self.persisted_after(apply_base["revision"]),
                           "magnetic placement Apply durable revision", 60)
        require(applied["revision"] == apply_base["revision"] + 1,
                "magnetic Apply did not land as a single revision")
        applied_anchors = magnetic_rail_anchors(applied)
        persisted_rail = next((anchor for anchor in applied_anchors
                               if anchor.get("id") == selected_rail_id), None)
        require(persisted_rail is not None and persisted_rail.get("length") is not None
                and abs(persisted_rail["length"] - clean_delta) < 0.25,
                f"expected persisted rail {selected_rail_id} length ~ {clean_delta}, got {applied_anchors}")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry after magnetic Apply", 120)
        print("PASS Case magnetic single-revision Apply", flush=True)
        self.undo()
        undone = wait_for(lambda: self.persisted_after(applied["revision"]),
                          "magnetic Apply durable Undo", 60)
        require(without_revision(undone) == without_revision(apply_base),
                "single Undo did not revert the magnetic Apply")
        require(magnetic_rail_anchors(undone) == magnetic_rail_anchors(apply_base),
                f"single Undo did not revert magnetic rail {selected_rail_id}")
        print("PASS Case magnetic single-Undo revert", flush=True)

        # Escape restores the fixture exactly (camera, visibility, content).
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry before Escape restore", 120)
        canvas_before = self.case_canvas_rect()
        pose_before = self.case_live_state().get("cameraPose")
        require(isinstance(pose_before, list) and len(pose_before) >= 6,
                f"missing renderer cameraPose before Escape test: {pose_before}")
        self.placement_open(target="Edit mounts")
        self.require_placement_slice()
        esc_handle = self.case_handle_point(("mag-rail-handle:",))
        if esc_handle is not None:
            input_actions(self.browser, "pointer", move(esc_handle["x"], esc_handle["y"]), DOWN, UP)
        self.evaluate("(() => { window.caseLive.renderer?.orbit?.(0.25, 0.15); return true; })()")
        pose_orbited = self.case_live_state().get("cameraPose")
        require(isinstance(pose_orbited, list)
                and len(pose_orbited) == len(pose_before)
                and any(abs(a - b) > 1e-3 for a, b in zip(pose_orbited, pose_before)),
                f"orbit did not move cameraPose before Escape test: before={pose_before}, orbited={pose_orbited}")
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        self.arm_case_live()
        key(self.browser, ESCAPE, "keyDown", "keyUp")
        input_actions(self.browser, "pointer", UP)
        self.placement_close_panel()
        require(self.case_canvas_rect() == canvas_before, "Escape moved the magnetic 3D viewport")
        restored_state = wait_for(lambda: (
            state if isinstance((state := self.case_live_state().get("state")), dict)
            and state.get("sectionZMm") is None
            and state.get("dimNonSelected") is False
            and state.get("translucentAssembly") is False else None
        ), "Escape restored opaque assembly display state", 15)
        require(restored_state["translucentAssembly"] is False,
                f"Escape left translucentAssembly active: {restored_state}")
        pose_after = wait_for(lambda: (
            pose if isinstance((pose := self.case_live_state().get("cameraPose")), list)
            and len(pose) == len(pose_before)
            and all(abs(a - b) <= 1e-3 for a, b in zip(pose, pose_before)) else None
        ), "Escape restored cameraPose", 15)
        require(all(abs(a - b) <= 1e-3 for a, b in zip(pose_after, pose_before)),
                f"Escape did not restore cameraPose within 1e-3: before={pose_before}, after={pose_after}")
        self.saved()
        require(without_revision(self.project()) == without_revision(placement_before),
                "magnetic tour Escape changed saved project content")
        print("PASS Case magnetic Escape restore", flush=True)

    def _toggle_battery_envelope(self, expected_enabled):
        if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Assembly settings'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Assembly settings")
        self.evaluate("""(() => {
            const details = document.querySelector('details[aria-label="Openings, battery & hardware"]');
            if (details && !details.open) {
                details.querySelector('summary')?.click();
            }
        })()""")
        state_js = """(() => {
            const labels = [...document.querySelectorAll('label')];
            const lbl = labels.find(el => (el.textContent || '').includes('Include a battery envelope'));
            if (!lbl) return null;
            const ctrl = (lbl.htmlFor && document.getElementById(lbl.htmlFor))
                || lbl.closest('div')?.querySelector('[role="checkbox"],input[type="checkbox"]');
            if (!ctrl) return null;
            return ctrl.matches('input[type="checkbox"]')
                ? String(Boolean(ctrl.checked))
                : ctrl.getAttribute('aria-checked');
        })()"""
        expected = str(expected_enabled).lower()
        current = wait_for(lambda: self.evaluate(state_js), "battery envelope toggle state", 20)
        if current != expected:
            before = self.project()
            self.evaluate("""(() => {
                const labels = [...document.querySelectorAll('label')];
                const lbl = labels.find(el => (el.textContent || '').includes('Include a battery envelope'));
                const ctrl = lbl && ((lbl.htmlFor && document.getElementById(lbl.htmlFor))
                    || lbl.closest('div')?.querySelector('[role="checkbox"],input[type="checkbox"]'));
                if (!ctrl) throw new Error('missing Include a battery envelope control');
                ctrl.scrollIntoView({block: 'nearest', inline: 'nearest'});
                ctrl.click();
            })()""")
            wait_for(lambda: self.persisted_after(before["revision"]),
                     f"battery envelope enabled={expected}", 60)
            wait_for(lambda: self.evaluate(state_js) == expected,
                     f"battery toggle aria state={expected}", 15)

    def case_battery_tour(self):
        """Exercise battery placement search preview, height-map overlay, and vertical section."""
        before_battery = self.project()
        self._toggle_battery_envelope(True)
        wait_for(lambda: self.exact_geometry_ready(),
                 "exact geometry after enabling battery", 120)
        enabled_project = self.project()

        self.placement_open(target="Edit battery")
        wait_for(lambda: self.evaluate(f"!!document.querySelector('{BATTERY_FIND}')"),
                 "battery Find button", 15)
        wait_for(lambda: self.evaluate(f"!!document.querySelector('{BATTERY_HEIGHT_MAP_TOGGLE}')"),
                 "battery Height map toggle", 15)
        wait_for(lambda: self.evaluate(f"!!document.querySelector('{BATTERY_SECTION_TOGGLE}')"),
                 "battery vertical section toggle", 15)
        self.arm_case_live()

        def latest_active_proxies():
            frames = [f for f in self.case_live_state()["frames"] if not f.get("cleared")]
            return frames[-1].get("proxies", []) if frames else []

        # Collapsible section uses keep_mounted=false, emits/removes cut-plane proxy,
        # and preserves XY slice + camera when opened.
        require(not self.evaluate(f"!!document.querySelector('{BATTERY_SECTION_SVG}')"),
                "collapsed vertical section must not mount SVG before opening")
        require("live-proxy:battery-section-cut" not in latest_active_proxies(),
                "collapsed vertical section must not emit cut-plane proxy")
        slice_before = self.case_live_state().get("state", {}).get("sectionZMm")
        pose_before = self.case_live_state().get("cameraPose")
        self.evaluate(f"document.querySelector('{BATTERY_SECTION_TOGGLE}')?.click()")
        wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{BATTERY_SECTION_SVG}') && !!document.querySelector('{BATTERY_SECTION_TEXT}')"),
            "expanded vertical section SVG and accessible summary", 15)
        wait_for(lambda: "live-proxy:battery-section-cut" in latest_active_proxies(),
                 "vertical section cut-plane proxy visible", 15)
        open_state = self.case_live_state()
        require(open_state.get("state", {}).get("sectionPlane") == "XY"
                and open_state.get("state", {}).get("sectionZMm") == slice_before,
                f"opening vertical section modified XY slice: before={slice_before} state={open_state.get('state')}")
        pose_open = open_state.get("cameraPose")
        if isinstance(pose_before, list) and isinstance(pose_open, list):
            require(all(abs(a - b) <= 1e-3 for a, b in zip(pose_before, pose_open)),
                    f"opening vertical section moved camera: before={pose_before} after={pose_open}")
        self.evaluate(f"document.querySelector('{BATTERY_SECTION_TOGGLE}')?.click()")
        wait_for(lambda: not self.evaluate(f"!!document.querySelector('{BATTERY_SECTION_SVG}')"),
                 "collapsed vertical section unmounted SVG", 15)
        wait_for(lambda: "live-proxy:battery-section-cut" not in latest_active_proxies(),
                 "collapsed vertical section cleared cut-plane proxy", 15)
        print("PASS Case battery vertical section toggle, cut proxy, and slice independence", flush=True)

        # Height-map toggle reaches full completion, renders proxy, and clears cleanly on toggle off.
        self.evaluate(f"document.querySelector('{BATTERY_HEIGHT_MAP_TOGGLE}')?.click()")
        wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{BATTERY_HEIGHT_MAP_LEGEND}') && "
            f"document.querySelector('{BATTERY_HEIGHT_MAP_TOGGLE}')?.getAttribute('aria-pressed') === 'true'"),
            "battery height-map legend visible", 15)
        wait_for(lambda: self.evaluate(f"""(() => {{
            const el = document.querySelector('{BATTERY_HEIGHT_MAP_LEGEND}');
            if (!el) return false;
            const txt = el.textContent || '';
            return txt.includes('cells sampled') && !txt.includes('Sampling');
        }})()"""), "battery height-map completion", 30)
        wait_for(lambda: "live-proxy:battery-height-map" in latest_active_proxies(),
                 "battery height-map proxy rendered", 15)
        require(self.project()["revision"] == enabled_project["revision"],
                "toggling height map wrote an IndexedDB revision")
        self.evaluate(f"document.querySelector('{BATTERY_HEIGHT_MAP_TOGGLE}')?.click()")
        wait_for(lambda: self.evaluate(
            f"!document.querySelector('{BATTERY_HEIGHT_MAP_LEGEND}') && "
            f"document.querySelector('{BATTERY_HEIGHT_MAP_TOGGLE}')?.getAttribute('aria-pressed') === 'false'"),
            "battery height-map cleared on toggle off", 15)
        wait_for(lambda: "live-proxy:battery-height-map" not in latest_active_proxies(),
                 "battery height-map proxy removed on toggle off", 15)
        print("PASS Case battery height-map completion, proxy, and cleanup", flush=True)

        # Drag battery handle toward the outer edge/corner of the canvas so the draft battery
        # becomes blocked ("Find a fit"), ensuring explicit Find proposes a real feasible recovery,
        # test Accept without premature revision, and Cancel cleans up proxies.
        handle = self.case_handle_point(("case-battery",), exact=True)
        require(handle is not None and handle.get("id") == "case-battery",
                f"expected exact case-battery translation handle, got {handle}")
        rect = self.case_canvas_rect()
        target_x = round(
            rect["left"] + 40
            if handle["x"] > rect["left"] + rect["width"] * 0.5
            else rect["left"] + rect["width"] - 40
        )
        target_y = round(
            rect["top"] + 40
            if handle["y"] > rect["top"] + rect["height"] * 0.5
            else rect["top"] + rect["height"] - 40
        )
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        self.arm_case_live()
        self.drag_legs((handle["x"], handle["y"]), [(target_x, target_y)], steps=4, step_duration_ms=40)
        input_actions(self.browser, "pointer", UP)
        wait_for(lambda: self.evaluate(
            f"(document.querySelector('{BATTERY_FIND}')?.textContent || '').includes('Find a fit')"),
            "battery Find copy switched to Find a fit after blocked drag", 15)
        require(self.project()["revision"] == enabled_project["revision"],
                "dragging battery handle wrote an IndexedDB revision before Apply")

        self.evaluate(f"document.querySelector('{BATTERY_FIND}')?.click()")
        wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{BATTERY_PROPOSAL_CARD}') && "
            f"!!document.querySelector('{BATTERY_PROPOSAL_ACCEPT}')"),
            "feasible battery placement proposal card with Accept button", 15)
        wait_for(lambda: "live-proxy:battery-proposal" in latest_active_proxies(),
                 "battery proposal ghost proxy rendered", 15)
        require(self.project()["revision"] == enabled_project["revision"],
                "Find placement committed before Accept/Apply")

        self.evaluate(f"document.querySelector('{BATTERY_PROPOSAL_ACCEPT}')?.click()")
        wait_for(lambda: self.evaluate(
            f"!document.querySelector('{BATTERY_PROPOSAL_CARD}') && "
            f"(document.querySelector('{BATTERY_FIND}')?.textContent || '').includes('Find thinner placement')"),
            "Accept closed proposal card and cleared blocked battery state", 15)
        wait_for(lambda: "live-proxy:battery-proposal" not in latest_active_proxies(),
                 "Accept removed proposal ghost proxy", 15)
        require(self.project()["revision"] == enabled_project["revision"],
                "Accept proposal committed before Apply")

        frames_before_cancel = len(self.case_live_state().get("frames") or [])
        self.evaluate(f"document.querySelector('{PLACEMENT_CANCEL}')?.click()")
        self.placement_close_panel()
        wait_for(lambda: (
            (frames := self.case_live_state().get("frames") or [])
            and len(frames) > frames_before_cancel
            and frames[-1].get("cleared") is True
            and not any(
                p == "live-proxy:battery"
                or p == "live-proxy:mirror:battery"
                or p.startswith("live-proxy:battery-")
                for p in (frames[-1].get("proxies") or [])
            )
        ), "Cancel emitted a new cleared frame with no battery live proxies", 15)
        require(without_revision(self.project()) == without_revision(enabled_project),
                "Cancel after battery Accept changed saved project content")

        self._toggle_battery_envelope(False)
        wait_for(lambda: without_revision(self.project()) == without_revision(before_battery),
                 "restored fixture after battery tour", 30)
        wait_for(lambda: self.exact_geometry_ready(),
                 "exact geometry restored after battery tour", 120)
        print("PASS Case battery placement tour, proposal Accept, and clean restore", flush=True)

    def open_construction_settings(self):
        """Expand Assembly settings when the compact inspector hides Construction controls."""
        if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Assembly settings'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Assembly settings")

    def select_mounting_style(self, style):
        """Switch Mounting style, applying the staged Construction preview when Core stages one.

        Small switches (Gasket <-> Rigid) commit directly; larger ones (Gasket <->
        Sandwich) stage a dependent-changes draft whose Apply lands the single revision.
        """
        kind = MOUNT_STYLE_KINDS[style]
        before = self.project()
        if mechanical_mounts(before) == [kind]:
            return before
        self.select_option("Mounting style", style)
        wait_for(lambda: (self.persisted_after(before["revision"])
                          or self.selector_present(CONSTRUCTION_PREVIEW)),
                 f"mounting style {style} save or construction preview", 60)
        if self.selector_present(CONSTRUCTION_PREVIEW):
            self.click(f"{CONSTRUCTION_PREVIEW} button", "Apply")
        return wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                                  and mechanical_mounts(project) == [kind] else None),
                        f"mounting style switch to {style}", 60)

    def choice_pressed(self, group_selector):
        """Text of the pressed option in a ChoiceRow group (None when missing)."""
        return self.evaluate("""(() => {
            const group = document.querySelector(arguments[0]);
            return group?.querySelector('button[aria-pressed="true"]')?.textContent.trim() ?? null;
        })()""", group_selector)

    def click_choice(self, group_selector, option):
        self.click(f"{group_selector} button", option)

    def selector_present(self, selector):
        """Whether `selector` currently matches an element (no waiting)."""
        return self.evaluate("!!document.querySelector(arguments[0])", selector)

    def wait_for_selector(self, selector, label, timeout=15):
        """Wait until `selector` matches an element."""
        return wait_for(lambda: self.selector_present(selector), label, timeout)

    def slider_wait_value(self, selector, target, label, *, moved=False):
        """Wait until a parametric slider reads `target` (or moves away from
        it when `moved`), returning the settled value."""
        def matches(value):
            delta = abs(value - target)
            return delta > 1e-9 if moved else delta < 1e-9
        return wait_for(lambda: (value if (value := self.slider_value_now(selector))
                                  is not None and matches(value) else None),
                        label, 15)

    def slider_value_now(self, selector):
        """One-shot parametric slider value (None while the slider is missing)."""
        raw = self.evaluate(
            "document.querySelector(arguments[0])?.getAttribute('aria-valuenow')", selector)
        try:
            return None if raw is None else float(raw)
        except (TypeError, ValueError):
            return None

    def slider_value(self, selector):
        return wait_for(lambda: self.slider_value_now(selector),
                        f"slider {selector} value", 15)

    def focus_slider(self, selector):
        wait_for(lambda: self.evaluate("""(() => {
            const el = document.querySelector(arguments[0]);
            if (!el || !el.getClientRects().length) return false;
            el.scrollIntoView({block: 'nearest', inline: 'nearest'});
            el.focus();
            return document.activeElement === el;
        })()""", selector), f"focus {selector}", 15)

    def slider_preview(self, selector, steps):
        """Arrow-key preview on a parametric slider: the value moves through the
        Tier 1 overlay without committing (the persisted revision never moves)."""
        revision = self.project()["revision"]
        before = self.slider_value(selector)
        self.focus_slider(selector)
        key(self.browser, ARROW_RIGHT, *(("keyDown", "keyUp") * steps))
        previewed = self.slider_wait_value(selector, before,
                                           f"slider {selector} preview", moved=True)
        require(self.project()["revision"] == revision,
                f"slider {selector} preview committed before Enter")
        return before, previewed

    def slider_commit_enter(self, selector, before_revision):
        """Commit a previewed parametric scrub with Enter (exactly one revision)."""
        key(self.browser, ENTER, "keyDown", "keyUp")
        committed = wait_for(lambda: self.persisted_after(before_revision),
                             f"slider {selector} Enter commit", 60)
        require(committed["revision"] == before_revision + 1,
                f"slider {selector} Enter did not land as a single revision")
        return committed

    def set_toggle_field(self, label, enabled):
        """Set a labeled ToggleField (checkbox) through its label association,
        waiting for both the aria state and the persisted revision."""
        state_js = """(() => {
            const labels = [...document.querySelectorAll('label')];
            const lbl = labels.find(el => (el.textContent || '').includes(arguments[0]));
            if (!lbl) return null;
            const ctrl = (lbl.htmlFor && document.getElementById(lbl.htmlFor))
                || lbl.closest('div')?.querySelector('[role="checkbox"],input[type="checkbox"]');
            if (!ctrl) return null;
            return ctrl.matches('input[type="checkbox"]')
                ? String(Boolean(ctrl.checked))
                : ctrl.getAttribute('aria-checked');
        })()"""
        expected = str(enabled).lower()
        current = wait_for(lambda: self.evaluate(state_js, label), f"{label} toggle state", 20)
        if current == expected:
            return self.project()
        before = self.project()
        self.evaluate("""(() => {
            const labels = [...document.querySelectorAll('label')];
            const lbl = labels.find(el => (el.textContent || '').includes(arguments[0]));
            const ctrl = lbl && ((lbl.htmlFor && document.getElementById(lbl.htmlFor))
                || lbl.closest('div')?.querySelector('[role="checkbox"],input[type="checkbox"]'));
            if (!ctrl) throw new Error('missing toggle control ' + arguments[0]);
            ctrl.scrollIntoView({block: 'nearest', inline: 'nearest'});
            ctrl.click();
        })()""", label)
        wait_for(lambda: self.evaluate(state_js, label) == expected,
                 f"{label} toggle aria state={expected}", 15)
        return wait_for(lambda: self.persisted_after(before["revision"]),
                        f"{label} toggle save", 60)

    def kv_value(self, label, root=None):
        """Text of a KeyValueRow value by label (None when missing)."""
        return self.evaluate("""(() => {
            const [label, root] = arguments;
            const scope = root ? document.querySelector(root) : document;
            const row = [...(scope?.querySelectorAll('.od-kv') ?? [])]
                .find(el => el.children[0]?.textContent.trim() === label);
            return row?.children[1]?.textContent.trim() ?? null;
        })()""", label, root)

    def select_text(self, name):
        """Current text of a SelectField trigger by its aria-label."""
        return self.evaluate("""(() => {
            const trigger = [...document.querySelectorAll('button')]
                .find(el => el.getAttribute('aria-label') === arguments[0]);
            return trigger?.textContent.trim() ?? null;
        })()""", name)

    def open_openings_section(self):
        """Expand the Openings, battery & hardware accordion (owns MCU mounting)."""
        self.open_construction_settings()
        self.evaluate("""(() => {
            const details = document.querySelector('details[aria-label="Openings, battery & hardware"]');
            if (details && !details.open) {
                details.querySelector('summary')?.click();
            }
        })()""")

    def open_workspace(self, name):
        """Switch to a workspace tab (`Layout`, `Case`, `Parts`, ...) and wait
        for its `data-workspace` slug. A no-op when already active."""
        slug = name.lower()
        active = self.evaluate(
            "document.querySelector('#m1-workspace-panel')?.dataset.workspace")
        if active == slug:
            return
        self.button(f"Open {name} workspace")
        wait_for(lambda: self.evaluate(
            "document.querySelector('#m1-workspace-panel')?.dataset.workspace") == slug,
            f"{name} workspace active", 15)

    def set_text_value(self, selector, value):
        """Set a text/search input through the native setter so Dioxus change
        handlers observe the edit, then wait for the exact value."""
        self.evaluate("""(() => {
            const [selector, val] = arguments;
            const root = document.querySelector(selector);
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            if (!input) throw new Error('missing input ' + selector);
            input.scrollIntoView({block: 'nearest', inline: 'nearest'});
            input.focus();
            const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
            setter.call(input, val);
            input.dispatchEvent(new Event('input', {bubbles: true}));
            input.dispatchEvent(new Event('change', {bubbles: true}));
        })()""", selector, value)
        wait_for(lambda: self.evaluate("""(() => {
            const [selector, expected] = arguments;
            const root = document.querySelector(selector);
            const input = root && (root.matches('input') ? root : root.querySelector('input'));
            return input?.value === expected;
        })()""", selector, value), f"{selector} -> {value}", 10)

    def click_catalog_row(self, group_selector, substring):
        """Click the first catalog row in `group_selector` whose text contains
        `substring` (case-insensitive), then wait for its pressed state."""
        self.evaluate("""(() => {
            const [group_sel, needle] = arguments;
            const group = document.querySelector(group_sel);
            const row = [...(group?.querySelectorAll('button') ?? [])]
                .find(btn => (btn.textContent || '').toLowerCase().includes(needle.toLowerCase()));
            if (!row) throw new Error('missing catalog row ' + needle);
            row.scrollIntoView({block: 'nearest', inline: 'nearest'});
            row.click();
        })()""", group_selector, substring)
        wait_for(lambda: self.evaluate("""(() => {
            const [group_sel, needle] = arguments;
            const group = document.querySelector(group_sel);
            return [...(group?.querySelectorAll('button[aria-pressed="true"]') ?? [])]
                .some(btn => (btn.textContent || '').toLowerCase().includes(needle.toLowerCase()));
        })()""", group_selector, substring),
            f"catalog row {substring} selected", 10)

    def add_controller_via_catalog(self, search_text=MCU_SEARCH_TEXT):
        """Place a real controller on the 2x2 fixture through the supported
        Parts catalog UI: filter to Controllers, search, select the row, click
        `+ Place on board` (which auto-switches to Layout with a pending
        placement), then click the center of the 2D stage to commit.
        Returns the single added part id."""
        before = self.project()
        self.open_workspace("Parts")
        self.wait_for_selector(PARTS_CATALOG_SECTION, "Parts catalog")
        if self.choice_pressed(PARTS_FILTER_GROUP) != "Controllers":
            self.click_choice(PARTS_FILTER_GROUP, "Controllers")
        self.set_text_value(PARTS_SEARCH, search_text)
        wait_for(lambda: self.evaluate("""(() => {
            const [group_sel, needle] = arguments;
            const group = document.querySelector(group_sel);
            return [...(group?.querySelectorAll('button') ?? [])]
                .some(btn => (btn.textContent || '').toLowerCase().includes(needle.toLowerCase()));
        })()""", PARTS_CONTROLLERS_GROUP, search_text),
            f"controller row {search_text}", 15)
        self.click_catalog_row(PARTS_CONTROLLERS_GROUP, search_text)
        wait_for(lambda: self.evaluate("""(() => {
            const label = arguments[0];
            return [...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === label
                    && el.getClientRects().length && !el.disabled
                    && !el.closest('[inert]'));
        })()""", PARTS_PLACE_CONTROLLER),
            "Place controller ready", 15)
        revision = self.project()["revision"]
        self.button(PARTS_PLACE_CONTROLLER)
        wait_for(lambda: self.evaluate(
            "document.querySelector('#m1-workspace-panel')?.dataset.workspace") == "layout",
            "Layout workspace after Place controller", 15)
        wait_for(lambda: self.evaluate("""(() => {
            const hint = arguments[0];
            return [...document.querySelectorAll('[role="status"]')]
                .some(el => (el.textContent || '').includes(hint));
        })()""", LAYOUT_PLACEMENT_HINT),
            "controller placement pill", 15)
        self.click("#stage-2d")
        after = wait_for(lambda: self.persisted_after(revision),
                         "controller placement revision", 60)
        added = added_part_ids(before, after)
        require(len(added) == 1,
                f"expected one added controller part, got {added}")
        print(f"PASS Case MCU mounting controller placed via Parts catalog ({added[0]})",
              flush=True)
        return added[0]

    def restore_project(self, target, max_undos=8):
        """Undo until saved content matches `target` (ignoring revision), then
        settle exact geometry so the next tour starts clean."""
        for _ in range(max_undos):
            if without_revision(self.project()) == without_revision(target):
                break
            before = self.project()["revision"]
            self.undo()
            wait_for(lambda: self.persisted_after(before), "restore Undo", 60)
        require(without_revision(self.project()) == without_revision(target),
                "restore Undos did not revert every tour edit together")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry after restore", 120)

    def case_overlap_tour(self):
        """Exterior joint tour (Wave 4): Flush/Overlapping ChoiceRow switch with
        persisted shared defaults, Skirt drop parametric preview (arrows move the
        value without committing), Escape revert, Enter single-revision commit,
        seam-gasket toggle with its dimension sliders, and exact Undo restore.
        Runs on the Gasket fixture after the battery tour."""
        self.open_construction_settings()
        if mechanical_mounts(self.project()) != ["gasket"]:
            self.select_mounting_style("Gasket")
            wait_for(lambda: self.exact_geometry_ready(),
                     "exact geometry for overlap tour", 120)
        tour_before = self.project()
        require(overlap_of(tour_before) is None,
                "overlap tour fixture already carries an overlap")
        self.wait_for_selector(OVERLAP_JOINT_GROUP, "Exterior joint choice row")
        require(self.choice_pressed(OVERLAP_JOINT_GROUP) == "Flush",
                "Exterior joint did not start on Flush")
        require(not self.selector_present(OVERLAP_DROP_SLIDER),
                "Skirt drop slider visible on a Flush joint")

        # --- Overlapping adopts the shared defaults and reveals dimension sliders.
        before = self.project()
        self.click_choice(OVERLAP_JOINT_GROUP, "Overlapping")
        overlapped = wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                                        and overlap_of(project) is not None else None),
                              "Overlapping joint save", 60)
        overlap = overlap_of(overlapped)
        require((overlap.get("dropMm"), overlap.get("skirtThicknessMm"),
                 overlap.get("radialClearanceMm"), overlap.get("edgeClearanceMm"))
                == (4.0, 2.0, 0.3, 0.5) and overlap.get("seamGasket") is None,
                f"Overlapping did not adopt the shared defaults: {overlap}")
        for selector in (OVERLAP_DROP_SLIDER, OVERLAP_THICKNESS_SLIDER,
                         OVERLAP_RADIAL_SLIDER, OVERLAP_EDGE_SLIDER):
            self.wait_for_selector(selector, f"overlap slider {selector}")
        require(self.choice_pressed(OVERLAP_JOINT_GROUP) == "Overlapping",
                "Exterior joint did not stay on Overlapping after save")
        print("PASS Case overlap joint switch with shared defaults", flush=True)

        # --- Skirt drop preview (no commit), Escape revert, Enter commit.
        revision = self.project()["revision"]
        before_drop, previewed = self.slider_preview(OVERLAP_DROP_SLIDER, 1)
        require(abs(previewed - (before_drop + 0.5)) < 1e-6,
                f"Skirt drop preview step was not +0.5 mm: {before_drop} -> {previewed}")
        key(self.browser, ESCAPE, "keyDown", "keyUp")
        self.slider_wait_value(OVERLAP_DROP_SLIDER, before_drop,
                               "Skirt drop Escape revert")
        require(self.project()["revision"] == revision,
                "Skirt drop Escape revert committed a revision")
        _, previewed = self.slider_preview(OVERLAP_DROP_SLIDER, 2)
        committed = self.slider_commit_enter(OVERLAP_DROP_SLIDER, revision)
        require(abs((overlap_of(committed) or {}).get("dropMm", 0.0) - previewed) < 1e-9,
                f"Enter did not commit the previewed drop {previewed}: {overlap_of(committed)}")
        print("PASS Case overlap Skirt drop preview, Escape revert, and Enter commit", flush=True)

        # --- Seam gasket toggle persists its defaults and reveals its sliders.
        gasketed = self.set_toggle_field("Seam gasket", True)
        seam = (overlap_of(gasketed) or {}).get("seamGasket") or {}
        require((seam.get("thicknessMm"), seam.get("widthMm")) == (0.8, 1.0),
                f"seam gasket did not adopt 0.8 x 1.0 defaults: {seam}")
        for selector in (SEAM_GASKET_THICKNESS_SLIDER, SEAM_GASKET_WIDTH_SLIDER):
            self.wait_for_selector(selector, f"seam gasket slider {selector}")
        ungasketed = self.set_toggle_field("Seam gasket", False)
        require((overlap_of(ungasketed) or {}).get("seamGasket") is None,
                "disabling Seam gasket kept a persisted seamGasket")
        require(not self.selector_present(SEAM_GASKET_THICKNESS_SLIDER),
                "Gasket thickness slider visible with Seam gasket off")
        print("PASS Case overlap seam gasket toggle and defaults", flush=True)

        # --- Flush removes the overlap; Undo restores the exact fixture.
        before = self.project()
        self.click_choice(OVERLAP_JOINT_GROUP, "Flush")
        wait_for(lambda: (project if (project := self.persisted_after(before["revision"]))
                            and overlap_of(project) is None else None),
                 "Flush joint save", 60)
        require(self.choice_pressed(OVERLAP_JOINT_GROUP) == "Flush",
                "Exterior joint did not return to Flush")
        require(not self.selector_present(OVERLAP_DROP_SLIDER),
                "Skirt drop slider visible after returning to Flush")
        self.restore_project(tour_before)
        print("PASS Case overlap Flush and exact restore", flush=True)

    def case_sandwich_tour(self):
        """Sandwich top-case tour (Wave 4): Mounting style switch with staged
        Construction preview handling, Top case height parametric preview
        (arrows, no commit) and Enter commit against the persisted upper bezel,
        assistance readouts, Fit to components when the stack needs it, and
        exact Undo restore. Runs on the 2x2 fixture after the overlap tour."""
        self.open_construction_settings()
        tour_before = self.project()
        self.select_mounting_style("Sandwich")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry for Sandwich", 120)
        self.wait_for_selector(SANDWICH_HEIGHT_SLIDER, "Top case height slider")
        for label in ("Top case elevation", "Top case wall thickness",
                      "Minimum recommended height"):
            require(wait_for(lambda l=label: self.kv_value(l), f"{label} readout", 15),
                    f"missing Sandwich readout {label}")
        require(self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Fit to components'
                    && el.getClientRects().length)"""),
                "missing Fit to components action")
        print("PASS Case sandwich controls and assistance readouts", flush=True)

        # --- Top case height previews without committing, then Enter commits
        # the same delta onto the persisted upper bezel thickness.
        revision = self.project()["revision"]
        before_thickness = sandwich_upper_thickness(self.project())
        before_height, previewed = self.slider_preview(SANDWICH_HEIGHT_SLIDER, 3)
        require(abs(previewed - (before_height + 0.3)) < 1e-6,
                f"Top case height preview was not +0.3 mm: {before_height} -> {previewed}")
        committed = self.slider_commit_enter(SANDWICH_HEIGHT_SLIDER, revision)
        after_thickness = sandwich_upper_thickness(committed)
        require(before_thickness is not None and after_thickness is not None
                and abs((after_thickness - before_thickness) - (previewed - before_height)) < 1e-9,
                f"Enter did not commit the previewed height delta: {before_thickness} -> {after_thickness}")
        print("PASS Case sandwich Top case height preview and Enter commit", flush=True)

        # --- Fit to components raises a stack that needs it, else stays a
        # disabled already-fit guard (the 2x2 has no USB/components to clear).
        fit_disabled = self.evaluate("""(() => {
            const btn = [...document.querySelectorAll('button,[role="button"]')]
                .find(el => el.textContent.trim() === 'Fit to components');
            return !btn || btn.matches(':disabled,[aria-disabled="true"]');
        })()""")
        if not fit_disabled:
            before = self.project()
            self.button("Fit to components")
            fitted = wait_for(lambda: self.persisted_after(before["revision"]),
                              "Fit to components save", 60)
            require(sandwich_upper_thickness(fitted) is not None
                    and sandwich_upper_thickness(fitted) >= sandwich_upper_thickness(before) - 1e-9,
                    "Fit to components lowered the upper bezel")
            print("PASS Case sandwich Fit to components", flush=True)
        else:
            print("PASS Case sandwich Fit to components already-fit guard", flush=True)

        self.restore_project(tour_before)
        print("PASS Case sandwich exact restore", flush=True)

    def mounting_card_count(self):
        return self.evaluate("""(() => {
            const section = document.querySelector(arguments[0]);
            return section?.querySelectorAll('fieldset.od-item-card').length ?? null;
        })()""", MOUNTING_SECTION)

    def case_socket_tour(self):
        """MCU mounting tour (Wave 4): the Case inspector always carries the
        MCU mounting section. The controller-less 2x2 smoke fixture first shows
        its empty hint with zero cards; the tour then places a real controller
        through the supported Parts catalog UI and exercises one card per
        mountable part whose Socket/Mating-pins selectors commit through
        SetSocket with seating, group, corridor, and USB-C readouts. A board
        that already carries a controller skips the placement fixture. The final
        restore Undoes every tour edit together, including the placed
        controller. Runs last; prior 2x2 tours keep their fixture."""
        tour_before = self.project()
        self.open_openings_section()
        self.wait_for_selector(MOUNTING_SECTION, "MCU mounting section")
        title = self.evaluate("""(() => {
            const section = document.querySelector(arguments[0]);
            return section?.querySelector('h3')?.textContent.trim() ?? null;
        })()""", MOUNTING_SECTION)
        require(title == "MCU mounting", f"mounting section title changed: {title!r}")
        # Zero cards is a valid settled state, so wrap the count: `wait_for`
        # only accepts truthy probes and a bare 0 would poll forever.
        cards = wait_for(lambda: ((count,) if (count := self.mounting_card_count())
                                  is not None else None),
                         "MCU mounting cards", 15)[0]
        if cards == 0:
            hint = self.evaluate("""(() => {
                const section = document.querySelector(arguments[0]);
                return section?.querySelector('p.od-hint')?.textContent.trim() ?? null;
            })()""", MOUNTING_SECTION)
            require(hint is not None and "Place a controller" in hint,
                    f"controller-less mounting section lost its empty hint: {hint!r}")
            print("PASS Case MCU mounting empty wiring", flush=True)
            self.add_controller_via_catalog()
            self.open_workspace("Case")
            self.open_openings_section()
            self.wait_for_selector(MOUNTING_SECTION,
                                     "MCU mounting section after controller placement")
            cards = wait_for(lambda: ((count,) if (count := self.mounting_card_count())
                                      is not None and count >= 1 else None),
                             "MCU mounting cards after controller placement", 30)[0]
            print(f"PASS Case MCU mounting cards after controller placement ({cards})",
                  flush=True)

        # --- Controller branch: Socket selector commits exactly one part's
        # socket, readouts track the resolved mount, Mating pins retarget.
        current = self.select_text("Socket")
        first_target = (SOCKET_LABELS["direct"] if current != SOCKET_LABELS["direct"]
                        else SOCKET_LABELS["assembly-mill-max315"])
        before = self.project()
        self.select_option("Socket", first_target)
        after_first = wait_for(lambda: self.persisted_after(before["revision"]),
                               f"Socket switch to {first_target}", 60)
        moved = changed_sockets(before, after_first)
        require(len(moved) == 1,
                f"Socket switch did not move exactly one part socket: {moved}")
        second_target = (SOCKET_LABELS["assembly-mill-max315"]
                         if first_target != SOCKET_LABELS["assembly-mill-max315"]
                         else SOCKET_LABELS["assembly-low-profile45"])
        before = after_first
        self.select_option("Socket", second_target)
        after_second = wait_for(lambda: self.persisted_after(before["revision"]),
                                f"Socket switch to {second_target}", 60)
        require(changed_sockets(before, after_second) == moved,
                "second Socket switch moved a different part")
        socket = part_socket_of(after_second, moved[0]) or {}
        require(socket.get("kind") == "assembly"
                and (socket.get("pcb") or {}).get("kind")
                == ("mill-max315" if "315" in second_target else "low-profile45"),
                f"persisted socket is not the selected assembly: {socket}")
        seating = wait_for(lambda: self.kv_value("Seating height", MOUNTING_SECTION),
                           "Seating height readout", 15)
        require(seating is not None
                and ("2.41" in seating if "315" in second_target else "4.50" in seating),
                f"Seating height readout did not track the assembly: {seating!r}")
        for label in ("Socket groups", "Populated pins", "Under-MCU clearance", "USB-C center Z"):
            require(wait_for(lambda l=label: self.kv_value(l, MOUNTING_SECTION),
                             f"{label} readout", 15),
                    f"missing mounting readout {label}")
        print("PASS Case MCU mounting Socket switch and readouts", flush=True)

        current_pin = self.select_text("Mating pins")
        pin_target = (PIN_LABELS["spring-pin"] if current_pin != PIN_LABELS["spring-pin"]
                      else PIN_LABELS["machined-round-pin"])
        before = after_second
        self.select_option("Mating pins", pin_target)
        after_pin = wait_for(lambda: self.persisted_after(before["revision"]),
                             f"Mating pins switch to {pin_target}", 60)
        require(changed_sockets(before, after_pin) == moved,
                "Mating pins switch moved a different part")
        pinned = part_socket_of(after_pin, moved[0]) or {}
        require(pinned.get("mcuPin") == ("spring-pin" if "Spring" in pin_target
                                         else "machined-round-pin"),
                f"persisted mating pin is not the selected preset: {pinned}")
        print("PASS Case MCU mounting Mating pins switch", flush=True)
        self.raise_usb_roof()
        self.restore_project(tour_before)
        print("PASS Case MCU mounting exact restore", flush=True)

    def raise_usb_roof(self):
        """Use the mounted controller to exercise the enclosed-roof alternative."""
        self.open_construction_settings()
        before = self.select_mounting_style("Sandwich")
        self.button("Raise top case to fit")
        raised = wait_for(lambda: self.persisted_after(before["revision"]),
                          "USB roof height save", 60)
        require(sandwich_upper_thickness(raised) > sandwich_upper_thickness(before),
                "USB assistance did not raise the upper bezel")
        wait_for(lambda: self.evaluate("""![...document.querySelectorAll('button')]
                 .some(b => b.textContent.trim() === 'Raise top case to fit')"""),
                 "USB headroom warning cleared", 15)
        print("PASS Case sandwich raised roof over socketed USB", flush=True)

    def case_construction_tours(self):
        """Wave 4 construction coverage: overlap joint, Sandwich top case, and
        MCU mounting tours in fixture-restoring order (Gasket overlap first,
        Sandwich arch switch second, mounting wiring last)."""
        self.case_overlap_tour()
        self.case_sandwich_tour()
        self.case_socket_tour()

    def case_hardware_tours(self):
        """Ordered hardware tours shared by standalone and combined suites."""
        self.case_placement_tour()
        self.case_magnetic_tour()
        self.case_battery_tour()
        self.case_construction_tours()

    def case_placement(self):
        """Standalone entry point for `--suite case-placement`: boots the Gasket
        fixture directly (unblocked supports so single-Undo Apply executes end-to-end)
        and runs the hardware placement tour."""
        self.observe_case_live()
        self.prepare_case_live(mount="gasket")
        self.case_canvas_rect()
        wait_for(lambda: self.evaluate("!!window.caseLive.renderer"), "Case renderer instance", 30)
        self.case_hardware_tours()

    def require_layer_slice(self):
        wait_for(lambda: (
            isinstance((state := self.case_live_state().get("state")), dict)
            and state.get("view") == "section" and state.get("sectionPlane") == "XY"
            and isinstance(state.get("sectionZMm"), (int, float))
            and state.get("dimNonSelected") is True
            and state.get("translucentAssembly") is False
            and state.get("forceShowHardware") is True
        ), "exact XY placement layer slice", 15)

    def require_placement_slice(self):
        self.require_layer_slice()
        require(self.evaluate(f"""(() => {{
            const dock = document.querySelector('[aria-label="Case tools"]');
            return !!dock?.querySelector('[aria-label="Slice layer"][aria-pressed="true"]')
                && ['{PLACEMENT_APPLY}', '{PLACEMENT_CANCEL}', '{PLACEMENT_SUGGEST}'].every(
                    selector => document.querySelectorAll(selector).length === 1 && dock.querySelector(selector))
                && !!document.querySelector('{PLACEMENT_PANEL} {PLACEMENT_DIFF}');
        }})()"""), "placement actions must be unique in Case tools and diff must stay in inspector")

    def placement_open(self, target=None):
        """Enter hardware placement mode and wait for its panel.

        The Wave UI-4a mount fixture is untouched: opening the tool edits a
        session-only draft, so the persisted revision must not move.
        """
        before = self.project()
        if not self.evaluate(f"!!document.querySelector('{PLACEMENT_PANEL}')"):
            wait_for(lambda: self.evaluate("""(() => {
                const target = arguments[0];
                return [...document.querySelectorAll('button,[role="button"]')]
                    .some(button => {
                        const label = (button.getAttribute('aria-label') || button.textContent || '').trim();
                        const matched = target ? label === target : /placement|edit mounts|edit gaskets/i.test(label);
                        return matched && button.getClientRects().length
                            && !button.disabled && !button.closest('[inert]');
                    });
            })()""", target), f"placement entry control ready ({target or 'default'})", 120)
            self.evaluate("""(() => {
                const target = arguments[0];
                const el = [...document.querySelectorAll('button,[role="button"]')]
                    .find(button => {
                        const label = (button.getAttribute('aria-label') || button.textContent || '').trim();
                        const matched = target ? label === target : /placement|edit mounts|edit gaskets/i.test(label);
                        return matched && button.getClientRects().length
                            && !button.disabled && !button.closest('[inert]');
                    });
                if (!el) throw new Error('no placement entry control');
                const box = el.getBoundingClientRect();
                const cx = Math.round(box.left + box.width / 2);
                const cy = Math.round(box.top + box.height / 2);
                if (!el.contains(document.elementFromPoint(cx, cy))) {
                    el.scrollIntoView({block: 'nearest', inline: 'nearest'});
                }
                el.click();
            })()""", target)
            wait_for(lambda: self.evaluate(
                f"!!document.querySelector('{PLACEMENT_PANEL}')"), "placement panel", 30)
        require(self.project()["revision"] == before["revision"],
                "opening placement wrote an IndexedDB revision")

    def placement_close_panel(self):
        wait_for(lambda: self.evaluate(
            f"!document.querySelector('{PLACEMENT_PANEL}')"), "placement panel close", 30)

    def placement_diff(self):
        return self.evaluate(
            f"document.querySelector('{PLACEMENT_DIFF}')?.textContent.trim() ?? null")

    def case_placement_tour(self):
        """Full hardware placement tour (Wave UI-4b, Lane D3b).

        Covers, in order: layer-sliced placement and contextual controls,
        full-size 3D bore/gasket drag with no premature per-drag commit, real
        0.1 mm keyboard nudging (Arrow keys and nudge buttons), obstacle
        highlight with blocker-row selection, pinned regeneration, the
        stale-draft recovery banner after a construction Undo, single-Undo
        Apply, and camera/visibility restore on Cancel and Escape. The tour
        ends with the Wave UI-4a mount fixture restored exactly.
        """
        tour_before = self.project()
        self.placement_open()

        # --- The panel overlays the live canvas,
        # never a modal takeover; both stay visible and interactive.
        both = self.evaluate(f"""(() => {{
            const panel = document.querySelector('{PLACEMENT_PANEL}');
            const canvas = document.querySelector('canvas[data-scene-submissions]');
            if (!panel || !canvas) return null;
            const visible = el => {{
                const box = el.getBoundingClientRect();
                return box.width > 0 && box.height > 0
                    && getComputedStyle(el).visibility === 'visible';
            }};
            return visible(panel) && visible(canvas);
        }})()""")
        require(both, "placement panel did not overlay the live 3D canvas")
        self.require_placement_slice()
        print("PASS Case placement layer slice and toolbar", flush=True)

        # --- Full-size 3D drag with no premature per-drag commit.
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        wait_for(lambda: self.exact_geometry_ready(), "exact geometry before placement drag", 60)
        handle = self.case_handle_point(("gasket-handle:", "case-mount:"))
        require(handle is not None, "no placement handle available for the drag check")
        revision_before_drag = self.project()["revision"]
        self.arm_case_live()
        rect = self.case_canvas_rect()
        left = round(rect["left"] + 60)
        right = round(rect["left"] + rect["width"] - 60)
        hy = handle["y"]
        right_leg = (min(right, handle["x"] + 80), hy)
        left_leg = (max(left, handle["x"] - 60), hy)
        self.drag_legs(
            (handle["x"], hy),
            [right_leg, (handle["x"], hy), left_leg],
            steps=4,
            step_duration_ms=60,
        )
        state = self.case_live_state()
        frames = [frame for frame in state["frames"] if not frame["cleared"]]
        require(len(frames) >= 2, f"expected live frames during placement drag: {len(frames)}")
        require(state["scenes"] == 0,
                f"placement drag submitted a canonical scene before Apply: {state['scenes']}")
        require(all(frame["submissions"] == state["submissions"] for frame in frames),
                "scene submissions changed during the placement drag")
        input_actions(self.browser, "pointer", UP)
        self.saved()
        require(self.project()["revision"] == revision_before_drag,
                "releasing the placement drag committed before Apply")
        print("PASS Case placement full-size 3D drag without premature commit", flush=True)

        # --- Obstacle highlight + blocker-row selection.
        rows = self.evaluate(f"""(() => {{
            const rows = [...document.querySelectorAll('{PLACEMENT_BLOCKER_ROW}')];
            if (!rows.length) return null;
            return rows.map(row => ({{
                item: row.dataset.itemId ?? null,
                half: row.dataset.half ?? null,
            }}));
        }})()""")
        require(rows, "placement drag onto an obstacle showed no blocker rows")
        require(all(row["item"] and row["half"] for row in rows),
                f"blocker rows must carry data-item-id and data-half: {rows}")
        self.evaluate(f"document.querySelector('{PLACEMENT_BLOCKER_ROW}')?.click()")
        self.saved()
        require(self.project()["revision"] == revision_before_drag,
                "selecting a blocker row wrote an IndexedDB revision")
        print("PASS Case placement obstacle highlight and blocker-row selection", flush=True)

        # --- Real 0.1 mm keyboard nudging (Arrow keys, then nudge buttons).
        # Both only edit the session draft: the persisted revision never moves.
        def selected_x():
            raw = self.evaluate("document.getElementById('placement-position-x')?.value ?? null")
            return float(raw) if raw is not None and raw != "" else None

        x_before = wait_for(selected_x, "selected placement X coordinate", 10)
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        key(self.browser, ARROW_RIGHT, "keyDown", "keyUp")
        x_keyed = wait_for(lambda: (val if (val := selected_x()) is not None
                                    and abs(val - x_before) > 1e-4 else None),
                           "X coordinate after ArrowRight nudge", 10)
        require(abs((x_keyed - x_before) - 0.1) < 0.02,
                f"ArrowRight nudge was not a real 0.1 mm step: {x_before} -> {x_keyed}")
        require(self.project()["revision"] == revision_before_drag,
                "keyboard nudging committed before Apply")
        self.click(PLACEMENT_NUDGE_RIGHT)
        x_nudged = wait_for(lambda: (val if (val := selected_x()) is not None
                                     and abs(val - x_keyed) > 1e-4 else None),
                            "X coordinate after nudge-button step", 10)
        require(abs((x_nudged - x_keyed) - 0.1) < 0.02,
                f"nudge button was not a real 0.1 mm step: {x_keyed} -> {x_nudged}")
        require(self.project()["revision"] == revision_before_drag,
                "the nudge button committed before Apply")
        print("PASS Case placement 0.1 mm keyboard and button nudging", flush=True)

        # --- Pinned regeneration: the pin survives new suggestions, still session-only.
        def is_pinned():
            return self.evaluate(f"""(() => {{
                const btn = document.querySelector('{PLACEMENT_TOGGLE_PIN}');
                if (!btn) return null;
                return btn.getAttribute('aria-pressed') === 'true'
                    || (btn.textContent || '').trim().toLowerCase() === 'unpin';
            }})()""")

        if not is_pinned():
            self.evaluate(f"document.querySelector('{PLACEMENT_TOGGLE_PIN}')?.click()")
        pinned = wait_for(is_pinned, "pin toggle state", 10)
        require(pinned is True, f"placement pin did not engage: {pinned!r}")
        self.evaluate(f"document.querySelector('{PLACEMENT_SUGGEST}')?.click()")
        wait_for(lambda: self.evaluate(
            f"document.querySelector('{PLACEMENT_SUGGEST}')?.getAttribute('aria-disabled') !== 'true'"
            f" || !!document.querySelector('{PLACEMENT_PANEL}')"),
            "suggestion regeneration settling", 30)
        require(is_pinned() is True, "regenerating suggestions dropped the pin")
        require(self.evaluate(f"!!document.querySelector('{PLACEMENT_PANEL}')"),
                "regenerating suggestions closed the placement panel")
        require(self.project()["revision"] == revision_before_drag,
                "regenerating suggestions wrote an IndexedDB revision")
        print("PASS Case placement pinned regeneration", flush=True)

        # --- Stale-draft recovery banner after a construction Undo.
        # Leave placement, switch the mounting style (a construction change),
        # re-enter with a fresh draft, then Undo the construction change: the
        # draft base goes stale, Apply is blocked, and the banner shows.
        self.evaluate(f"document.querySelector('{PLACEMENT_CANCEL}')?.click()")
        self.placement_close_panel()
        if self.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                .some(el => el.textContent.trim() === 'Assembly settings'
                    && el.getClientRects().length && !el.disabled)"""):
            self.button("Assembly settings")
        before_construction = self.project()["revision"]
        if mechanical_mounts(tour_before) == ["gasket"]:
            self.select_option("Mounting style", "Rigid")
        else:
            self.evaluate("""(() => {
                const labels = [...document.querySelectorAll('label, button, [role="switch"]')];
                const toggle = labels.find(el =>
                    /integrate plate frame|add middle frame/i.test(el.textContent || '')
                    && el.getClientRects().length);
                if (!toggle) throw new Error('no construction toggle found');
                const input = toggle.querySelector('input, button, [role="switch"]') || toggle;
                input.scrollIntoView({block: 'center'});
                input.click();
            })()""")
        wait_for(lambda: self.persisted_after(before_construction),
                 "construction change save", 60)
        wait_for(lambda: self.evaluate(
            """[...document.querySelectorAll('[role="status"]')].some(el =>
                el.textContent.includes('Exact case geometry ready.'))"""),
            "exact geometry after construction change", 120)
        self.placement_open()
        self.undo()
        wait_for(lambda: self.evaluate("document.querySelector(arguments[0])",
                                       PLACEMENT_PANEL),
                 "placement panel surviving the construction Undo", 30)
        require(wait_for(lambda: self.evaluate(
            f"!!document.querySelector('{PLACEMENT_STALE}')"),
            "stale-draft recovery banner", 30),
            "no stale banner after the construction Undo")
        require(self.evaluate(f"""(() => {{
            const apply = document.querySelector('{PLACEMENT_APPLY}');
            return !!apply && apply.matches(':disabled,[aria-disabled="true"]');
        }})()"""), "stale draft left Apply enabled")
        # Recover by cancelling the stale draft: no silent Apply ever lands,
        # and the fixture content is exactly what the tour started from.
        self.evaluate(f"document.querySelector('{PLACEMENT_CANCEL}')?.click()")
        self.placement_close_panel()
        self.saved()
        require(without_revision(self.project()) == without_revision(tour_before),
                "stale-draft recovery changed saved project content")
        print("PASS Case placement stale-draft banner and recovery", flush=True)

        # --- Single-Undo Apply: one nudge, one Apply revision, one Undo back.
        # Wait for the Undo'd construction geometry to settle before reopening placement.
        wait_for(lambda: self.exact_geometry_ready(),
                 "exact geometry after stale-draft recovery", 120)
        self.placement_open()
        apply_base = self.project()
        apply_handle = self.case_handle_point(("gasket-handle:", "case-mount:"))
        if apply_handle is not None:
            input_actions(self.browser, "pointer",
                          move(apply_handle["x"], apply_handle["y"]), DOWN, UP)
        x_apply_before = wait_for(selected_x, "selected X before Apply nudge", 10)
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        key(self.browser, ARROW_RIGHT, "keyDown", "keyUp")
        wait_for(lambda: (val if (val := selected_x()) is not None
                          and abs(val - x_apply_before) > 1e-4 else None),
                 "X coordinate before Apply", 10)
        apply_disabled = self.evaluate(f"document.querySelector('{PLACEMENT_APPLY}')?.disabled ?? false")
        if mechanical_mounts(tour_before) == ["gasket"]:
            require(not apply_disabled, "expected unblocked placement Apply after 0.1 mm nudge on Gasket fixture")
        if apply_disabled:
            # On the compact 2x2 Rigid fixture, the added mount sits over the
            # PCB keepout so Apply stays safely disabled; clear Single-Undo
            # Apply is verified on the Gasket fixture.
            self.evaluate(f"document.querySelector('{PLACEMENT_CANCEL}')?.click()")
            self.placement_close_panel()
            require(self.project()["revision"] == apply_base["revision"],
                    "cancelling blocked placement Apply wrote a revision")
            print("PASS Case placement blocked Apply guard", flush=True)
        else:
            self.evaluate(f"document.querySelector('{PLACEMENT_APPLY}')?.click()")
            applied = wait_for(lambda: self.persisted_after(apply_base["revision"]),
                               "placement Apply durable revision", 60)
            require(applied["revision"] == apply_base["revision"] + 1,
                    "placement Apply did not land as a single revision")
            wait_for(lambda: self.evaluate(
                """[...document.querySelectorAll('[role="status"]')].some(el =>
                    el.textContent.includes('Exact case geometry ready.'))"""),
                "exact geometry after placement Apply", 120)
            print("PASS Case placement single-revision Apply", flush=True)
            self.undo()
            undone = wait_for(lambda: self.persisted_after(applied["revision"]),
                              "placement Apply durable Undo", 60)
            require(without_revision(undone) == without_revision(apply_base),
                    "single Undo did not revert every placement edit together")
            wait_for(lambda: self.exact_geometry_ready(),
                     "exact geometry after placement Apply Undo", 120)
            print("PASS Case placement single-Undo revert", flush=True)

        # --- Escape restores camera pose and transient visibility.
        canvas_before = self.case_canvas_rect()
        self.placement_open()
        esc_handle = self.case_handle_point(("gasket-handle:", "case-mount:"))
        if esc_handle is not None:
            input_actions(self.browser, "pointer",
                          move(esc_handle["x"], esc_handle["y"]), DOWN, UP)
        self.evaluate("document.querySelector('canvas[data-scene-submissions]')?.focus()")
        self.arm_case_live()
        x_esc_before = wait_for(selected_x, "selected X before Escape nudge", 10)
        key(self.browser, ARROW_RIGHT, "keyDown", "keyUp")
        wait_for(lambda: (val if (val := selected_x()) is not None
                          and abs(val - x_esc_before) > 1e-4 else None),
                 "X coordinate before Escape", 10)
        key(self.browser, ESCAPE, "keyDown", "keyUp")
        input_actions(self.browser, "pointer", UP)
        self.placement_close_panel()
        cleared = wait_for(lambda: (state if (state := self.case_live_state())
                                    and state["frames"]
                                    and state["frames"][-1]["cleared"]
                                    else None),
                           "placement live preview cleared on Escape", 20)
        require(cleared["scenes"] == 0, f"Escape submitted a scene: {cleared}")
        require(cleared["callout"] is None,
                f"callout leaked after Escape: {cleared['callout']}")
        require(self.case_canvas_rect() == canvas_before,
                "Escape moved the 3D viewport instead of restoring it")
        self.saved()
        require(without_revision(self.project()) == without_revision(tour_before),
                "Escape changed saved project content")
        print("PASS Case placement Escape camera and visibility restore", flush=True)


def without_revision(project):
    return {key: value for key, value in project.items() if key != "revision"}


def mechanical_mounts(project):
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    return [
        (configuration.get("architecture") or {}).get("kind")
        for configuration in configurations
        if configuration is not None
    ]


def suspension_mounts(project):
    """Suspension-mount entries across the board and hardware instances."""
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    mounts = []
    for configuration in configurations:
        mounts.extend((configuration or {}).get("mounts") or [])
    return mounts


def new_suspension_mount_id(before, after):
    """The single suspension-mount id added between two persisted revisions."""
    before_ids = {mount.get("id") for mount in suspension_mounts(before)}
    added = [mount.get("id") for mount in suspension_mounts(after)
             if mount.get("id") not in before_ids]
    require(len(added) == 1, f"expected one added suspension mount, found {added}")
    return added[0]


def mount_position(project, mount_id):
    """The persisted (x, y) of one suspension mount, or None when missing."""
    for mount in suspension_mounts(project):
        if mount.get("id") == mount_id:
            at = mount.get("at") or {}
            try:
                return (float(at["x"]), float(at["y"]))
            except (KeyError, TypeError, ValueError):
                return None
    return None


def mount_candidates_from_matrices(matrices):
    """Ordered suspension-mount candidates derived from the fixture matrices.

    Key centers come from each matrix's own origin/pitch grid, so the points
    track the resolved board instead of a hardcoded guess. Edge midpoints of
    the key span sit between adjacent switch cutouts (never on a key center
    or the inter-key center a cutout can cover); outward-pushed rims follow
    for degenerate single-key spans. Every candidate is still validated
    against the resolved plate by the exact-geometry gate before it is kept.
    """
    points = []
    for matrix in matrices or []:
        try:
            rows, columns = int(matrix["rows"]), int(matrix["columns"])
            pitch, origin = matrix["pitch"], matrix["origin"]
            step_x, step_y = float(pitch["x"]), float(pitch["y"])
            base_x, base_y = float(origin["x"]), float(origin["y"])
        except (KeyError, TypeError, ValueError):
            continue
        if rows < 1 or columns < 1 or step_x <= 0 or step_y <= 0:
            continue
        keys = [(base_x + column * step_x, base_y + row * step_y)
                for row in range(rows) for column in range(columns)]
        xs = sorted(x for x, _ in keys)
        ys = sorted(y for _, y in keys)
        x0, x1, y0, y1 = xs[0], xs[-1], ys[0], ys[-1]
        mid_x, mid_y = (x0 + x1) / 2, (y0 + y1) / 2
        rims = [(mid_x, y0), (mid_x, y1), (x0, mid_y), (x1, mid_y),
                (mid_x, y0 - step_y / 4), (mid_x, y1 + step_y / 4),
                (x0 - step_x / 4, mid_y), (x1 + step_x / 4, mid_y)]
        for point in rims:
            key = (round(point[0], 1), round(point[1], 1))
            if key not in points:
                points.append(key)
    return points


def gasket_anchors(project):
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    anchors = {}
    for configuration in configurations:
        for support in (configuration or {}).get("gasketSupports") or []:
            anchors[support["id"]] = support.get("anchor")
    return anchors


def gasket_lengths(project):
    """Saved per-support cut lengths (`id -> length mm`) across configurations."""
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    lengths = {}
    for configuration in configurations:
        for support in (configuration or {}).get("gasketSupports") or []:
            if support.get("length") is not None:
                lengths[support["id"]] = support["length"]
    return lengths


def closure_of(project):
    """The first gasket closure spec across the board and hardware instances."""
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    for configuration in configurations:
        closure = ((configuration or {}).get("architecture") or {}).get("closure")
        if closure is not None:
            return closure
    return None


def gasket_style_of(project):
    """Persisted gasket style (`poron-strip`, `o-ring`, ...), or None."""
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    for configuration in configurations:
        style = ((configuration or {}).get("architecture") or {}).get("style")
        if style is not None:
            return style
    return None


def closure_kind_of(project):
    """Persisted closure kind (`screws`, `magnets`, `magnetic-rails`), or None."""
    closure = closure_of(project)
    return closure.get("kind") if isinstance(closure, dict) else None


def rail_profile_of(project):
    """Persisted magnetic-rail profile kind (`bar` or `disc-array`), or None."""
    closure = closure_of(project)
    if not isinstance(closure, dict) or closure.get("kind") != "magnetic-rails":
        return None
    profile = closure.get("profile")
    return profile.get("kind") if isinstance(profile, dict) else "bar"


def magnetic_rail_anchors(project):
    """Authored magnetic-rail anchors across the board and hardware instances."""
    configurations = [project.get("mechanical")]
    configurations.extend(instance.get("mechanical") for instance in (project.get("hardware") or {}).get("instances", []))
    anchors = []
    for configuration in configurations:
        anchors.extend((configuration or {}).get("magneticRails") or [])
    return anchors


def architecture_of(project):
    """Persisted board enclosure architecture ({} when unconfigured)."""
    return (project.get("mechanical") or {}).get("architecture") or {}


def overlap_of(project):
    """Effective persisted `ShellOverlapSpec` (None on a Flush joint).

    Mirrors `shell_joint::architecture_overlap` across gasket (`twoPiece`)
    and rigid two-piece/top/bottom/integrated/two-piece shells.
    """
    arch = architecture_of(project)
    kind = arch.get("kind")
    if kind == "gasket":
        spec = arch.get("twoPiece") or {}
    elif kind == "two-piece":
        spec = arch.get("spec") or {}
    elif kind in ("top-mount", "bottom-mount", "integrated-plate"):
        spec = arch.get("twoPiece") or {}
    else:
        return None
    return spec.get("overlap")


def sandwich_layers(project):
    """Persisted Sandwich layers ([] unless the board is a Sandwich)."""
    arch = architecture_of(project)
    if arch.get("kind") != "sandwich":
        return []
    return arch.get("layers") or []


def sandwich_upper_thickness(project):
    """Persisted thickness of the adjustable Sandwich upper frame.

    Mirrors `sandwich_upper_layer_index`: the last OpenMidFrame/Diffuser at
    or above the SwitchPlate anchor (None when the stack has no upper frame).
    """
    layers = sandwich_layers(project)
    anchor = next((index for index, layer in enumerate(layers)
                   if (layer.get("kind") or "") == "switch-plate"), None)
    start = anchor + 1 if anchor is not None else 0
    for layer in reversed(layers[start:]):
        if (layer.get("kind") or "") in ("open-mid-frame", "diffuser"):
            return layer.get("thickness")
    return None


def part_socket_of(project, part_id):
    """Persisted `properties.socket` of one part (None when inheriting)."""
    for part in project.get("parts") or []:
        if part.get("id") == part_id:
            return (part.get("properties") or {}).get("socket")
    return None


def changed_sockets(before, after):
    """Part ids whose persisted `properties.socket` changed between revisions."""
    ids = {part.get("id") for part in (before.get("parts") or [])}
    ids.update(part.get("id") for part in (after.get("parts") or []))
    return sorted(part_id for part_id in ids
                  if part_socket_of(before, part_id) != part_socket_of(after, part_id))


def part_ids_of(project):
    """All persisted part ids in the document (empty set when none)."""
    return {part.get("id") for part in project.get("parts") or [] if part.get("id")}


def added_part_ids(before, after):
    """Part ids added between two persisted revisions, sorted."""
    before_ids = part_ids_of(before)
    return sorted(pid for pid in part_ids_of(after) if pid not in before_ids)


def p95(values):
    ordered = sorted(values)
    return ordered[min(len(ordered) - 1, int(0.95 * len(ordered)))] if ordered else 0.0


def verify_edit(name, field, before, after):
    excluded = "cells" if field == "columnCells" else field
    require({key: value for key, value in before.items() if key != excluded}
            == {key: value for key, value in after.items() if key != excluded},
            f"{name}: changed unrelated fields in the saved matrix")
    if field == "columnCells":
        def cell_offsets(matrix):
            return {(cell["row"], cell["column"]): cell.get("offset") for cell in matrix.get("cells", [])}
        left, right = cell_offsets(before), cell_offsets(after)
        changed = {cell for cell in left.keys() | right.keys() if left.get(cell) != right.get(cell)}
        expected = {(cell["row"], 1) for cell in before["cells"]
                    if cell["column"] == 1 and cell.get("enabled", True)}
        require(len(expected) > 1 and changed == expected,
                f"{name}: expected the whole column {expected}, got {changed}")
        offsets = {json.dumps(right[cell], sort_keys=True) for cell in changed}
        require(len(offsets) == 1 and all(right[cell] for cell in changed),
                f"{name}: column cell offsets are not one uniform offset: {[right[c] for c in changed]}")
        return
    if field == "cells":
        def cell_offsets(matrix):
            return {(cell["row"], cell["column"]): cell["offset"] for cell in matrix.get(field, [])
                    if cell.get("offset") and any(cell["offset"].values())}
        left, right = cell_offsets(before), cell_offsets(after)
        require({cell for cell in left.keys() | right.keys() if left.get(cell) != right.get(cell)} == {(1, 1)},
                f"{name}: expected only the selected cell offset to change")
    else:
        def column(matrix, index):
            cols = matrix.get(field, [])
            return cols[index] if index < len(cols) else {}
        left, right = column(before, 1), column(after, 1)
        require(left.get("offset") != right.get("offset") and "offset" in right
                and {key: value for key, value in left.items() if key != "offset"}
                == {key: value for key, value in right.items() if key != "offset"}
                and all(column(before, i) == column(after, i) for i in range(before["columns"]) if i != 1),
                f"{name}: expected only the latched column offset to change")


def run(suite, site):
    index = site / "site-subpath/boardstudio/index.html"
    if not index.is_file():
        raise RuntimeError(f"packaged site missing {index}; run python3 scripts/check.py build first")
    served = set()
    with browser_tools.serve(handler_for(site, served)) as url, browser_tools.WebDriverSession(timeout=600) as browser:
        smoke = Smoke(browser)
        try:
            smoke.onboarding(url + "/boardstudio/")
            if suite in ("all", "drag"):
                smoke.drag()
            if suite in ("all", "collision"):
                smoke.collision()
                for suffix in ("/m1_cad_worker_bg.wasm", ".bstep"):
                    require(any(path.endswith(suffix) for path in served.copy()), f"Case did not load {suffix}")
            if suite in ("all", "case-live"):
                smoke.case_live_drag()
            if suite in ("all", "case-gasket-lifecycle"):
                smoke.gasket_lifecycle()
            if suite == "all":
                # Switch back to Gasket so `case_placement_tour` also verifies unblocked
                # single-revision Apply + single-Undo revert in the combined `--suite all` run.
                if mechanical_mounts(smoke.project()) != ["gasket"]:
                    if smoke.evaluate("""[...document.querySelectorAll('button,[role="button"]')]
                            .some(el => el.textContent.trim() === 'Assembly settings'
                                && el.getClientRects().length && !el.disabled)"""):
                        smoke.button("Assembly settings")
                    before_gasket = smoke.project()
                    smoke.select_option("Mounting style", "Gasket")
                    wait_for(lambda: (project if (project := smoke.persisted_after(before_gasket["revision"]))
                                      and mechanical_mounts(project) == ["gasket"] else None),
                             "gasket mount restore before placement tour", 60)
                    wait_for(lambda: smoke.exact_geometry_ready(),
                             "exact geometry for gasket placement tour", 120)
                smoke.case_hardware_tours()
            elif suite == "case-placement":
                smoke.case_placement()
        except (OSError, RuntimeError, ValueError) as error:
            try:
                status = browser.execute_sync("""return ({
                    statuses: [...document.querySelectorAll('[role="status"]')].map(el => el.textContent.trim()),
                    alerts: [...document.querySelectorAll('[role="alert"]')].map(el => el.textContent.trim()),
                });""")
                error.add_note(f"rendered DOM status={status.get('statuses')} alerts={status.get('alerts')}")
            except (OSError, RuntimeError):
                pass
            try:
                browser.check_page_errors()
            except (OSError, RuntimeError) as page_error:
                error.add_note(str(page_error))
            raise
        browser.check_page_errors()


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suite", default="all",
                        choices=("all", "drag", "collision", "case-live", "case-placement",
                                 "case-gasket-lifecycle"))
    args = parser.parse_args(argv)
    try:
        run(args.suite, SITE)
    except (OSError, RuntimeError, ValueError) as error:
        print(f"FAIL {error}", *getattr(error, "__notes__", ()), sep="\n", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
