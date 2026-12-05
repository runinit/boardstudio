#!/usr/bin/env python3
from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("bench_workspaces", Path(__file__).with_name("bench-workspaces.py"))
bench = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(bench)


class BenchWorkspacesTests(unittest.TestCase):
    def test_matches_trace_target_and_slugify(self):
        self.assertTrue(bench.matches_trace_target("cold tabs:Layout → PCB", "cold tabs", "Layout → PCB"))
        self.assertTrue(bench.matches_trace_target("Layout → PCB", "cold tabs", "Layout → PCB"))
        self.assertTrue(bench.matches_trace_target("Case → Parts", "cold tabs", "Case → Parts"))
        self.assertFalse(bench.matches_trace_target("Case → Parts", "cold tabs", "Layout → PCB"))
        self.assertFalse(bench.matches_trace_target(None, "cold tabs", "Layout → PCB"))
        self.assertEqual(bench.slugify("Split 42 / cold tabs:Layout → PCB"), "split-42-cold-tabs-layout-pcb")

    def test_extract_and_summarize_trace_events(self):
        raw_logs = [
            {"message": json.dumps({"message": {"method": "Tracing.dataCollected", "params": {
                "cat": "gpu,toplevel", "name": "SwapBuffers", "ph": "X", "dur": 40_000,
            }}})},
            {"message": json.dumps({"message": {"method": "Tracing.dataCollected", "params": {
                "cat": "devtools.timeline", "name": "FunctionCall", "ph": "X", "dur": 15_000,
            }}})},
            {"message": json.dumps({"message": {"method": "Tracing.dataCollected", "params": {
                "cat": "gpu", "name": "SwapBuffers", "ph": "X", "dur": 10_000,
            }}})},
            {"message": json.dumps({"message": {"method": "Network.requestWillBeSent", "params": {}}})},
            {"message": "not-json"},
        ]
        events = bench.extract_trace_events(raw_logs)
        self.assertEqual(len(events), 3)
        top_events, top_cats = bench.summarize_trace_events(events)
        self.assertEqual(top_events[0], ("SwapBuffers", 50.0, 2))
        self.assertEqual(top_events[1], ("FunctionCall", 15.0, 1))
        self.assertEqual(top_cats, [("gpu", 50.0), ("devtools.timeline", 15.0)])

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "trace.json"
            bench.save_trace(events, out, "test")
            saved = json.loads(out.read_text())
            self.assertEqual(len(saved["traceEvents"]), 3)

    def test_trace_categories_and_slice_preserves_cpu_profile_events(self):
        self.assertIn("disabled-by-default-v8.cpu_profiler", bench.TRACE_CATEGORIES)
        events = [
            {"ph": "M", "name": "thread_name", "ts": 0},
            {"ph": "P", "name": "Profile", "ts": 50},
            {"ph": "P", "name": "ProfileChunk", "ts": 200},
            {"ph": "X", "name": "before", "ts": 100, "dur": 50},
            {"ph": "R", "name": bench.TRACE_START_MARK, "ts": 1000},
            {"ph": "X", "name": "inside", "ts": 1100, "dur": 200},
            {"ph": "X", "name": "spanning_start", "ts": 900, "dur": 200},
            {"ph": "P", "name": "ProfileChunk", "ts": 1500},
            {"ph": "R", "name": bench.TRACE_END_MARK, "ts": 2000},
            {"ph": "P", "name": "ProfileChunk", "ts": 2200},
            {"ph": "X", "name": "after", "ts": 2500, "dur": 100},
        ]
        sliced = bench.slice_trace_window(events)
        names = [(e["name"], e["ts"]) for e in sliced]
        self.assertEqual(
            names,
            [
                ("thread_name", 0),
                ("Profile", 50),
                ("ProfileChunk", 200),
                (bench.TRACE_START_MARK, 1000),
                ("inside", 1100),
                ("spanning_start", 900),
                ("ProfileChunk", 1500),
                (bench.TRACE_END_MARK, 2000),
            ],
        )

    def test_median_rows_preserves_post_paint_unattributed_and_phase_objects(self):
        def ph(s, c=1, end=10.0, after=False):
            return {"sum": s, "count": c, "maxEndRelMs": end, "afterEnd": after}

        runs = [
            [{
                "demo": "Split 42", "phase": "cold tabs", "action": "Keycaps → Case",
                "raf1Ms": 10.0, "ms": 20.0, "contentMs": 500.0, "stableMs": 550.0,
                "unattributedMs": 80.0, "maxLoafMs": 90.0, "totalBlockingMs": 40.0,
                "postPaintMaxLoafMs": 45.0, "postPaintTbtMs": 12.0, "postPaintUnattributedMs": 5.0,
                "sceneSubmissions": 1, "stableSceneSubmissions": 2,
                "phases": {"bs:preview_pcb": ph(60.0, 1, 55.0, False), "bs:mech_rtt": ph(120.0, 1, 510.0, True)},
                "postPaintPhases": {"bs:case_viewport_build": ph(40.0, 2, 42.0, False)},
                "settlePhases": {"bs:case_auto_gen": ph(10.0, 1, 15.0, False)},
            }],
            [{
                "demo": "Split 42", "phase": "cold tabs", "action": "Keycaps → Case",
                "raf1Ms": 14.0, "ms": 26.0, "contentMs": 520.0, "stableMs": 600.0,
                "unattributedMs": 100.0, "maxLoafMs": 110.0, "totalBlockingMs": 60.0,
                "postPaintMaxLoafMs": 52.0, "postPaintTbtMs": 20.0, "postPaintUnattributedMs": 9.0,
                "sceneSubmissions": 1, "stableSceneSubmissions": 3,
                "phases": {"bs:preview_pcb": ph(70.0, 1, 65.0, True)},
                "postPaintPhases": {"bs:case_viewport_build": ph(46.0, 1, 50.0, False)},
            }],
            [{
                "demo": "Split 42", "phase": "cold tabs", "action": "Keycaps → Case",
                "raf1Ms": 12.0, "ms": 22.0, "contentMs": 510.0, "stableMs": 580.0,
                "unattributedMs": 90.0, "maxLoafMs": 100.0, "totalBlockingMs": 50.0,
                "postPaintMaxLoafMs": 48.0, "postPaintTbtMs": 15.0, "postPaintUnattributedMs": 7.0,
                "sceneSubmissions": 2, "stableSceneSubmissions": 2,
                "phases": {"bs:preview_pcb": ph(65.0, 2, 60.0, False), "bs:mech_rtt": ph(150.0, 1, 530.0, True)},
                "postPaintPhases": {"bs:case_viewport_build": ph(42.0, 3, 45.0, True)},
                "settlePhases": {"bs:case_auto_gen": ph(12.0, 1, 18.0, False)},
            }],
        ]
        medians = bench.median_rows(runs)
        self.assertEqual(len(medians), 1)
        row = medians[0]
        self.assertEqual(row["stableMs"], 580.0)
        self.assertEqual(row["unattributedMs"], 90.0)
        self.assertEqual(row["postPaintMaxLoafMs"], 48.0)
        self.assertEqual(row["postPaintTbtMs"], 15.0)
        self.assertEqual(row["postPaintUnattributedMs"], 7.0)
        self.assertEqual(row["sceneSubmissions"], 1)
        self.assertEqual(row["stableSceneSubmissions"], 2)
        self.assertEqual(
            row["phases"],
            {
                "bs:mech_rtt": ph(120.0, 1, 510.0, True),
                "bs:preview_pcb": ph(65.0, 1, 60.0, False),
            },
        )
        self.assertEqual(
            row["postPaintPhases"],
            {"bs:case_viewport_build": ph(42.0, 2, 45.0, False)},
        )
        self.assertEqual(row["settlePhases"], {"bs:case_auto_gen": ph(10.0, 1, 15.0, False)})

    def test_measure_and_settle_scripts_include_post_paint_and_unattributed_fields(self):
        for token in (
            "postPaintMaxLoafMs",
            "postPaintTbtMs",
            "postPaintUnattributedMs",
            "postPaintLoafScripts",
            "postPaintPhases",
            "stableSceneSubmissions",
            "unattributedMs",
            "settleUnattributedMs",
            "maxEndRelMs",
            "afterEnd",
            "readSceneSubmissions",
        ):
            self.assertIn(token, bench.MEASURE + bench.SETTLE_SCRIPT)

    def test_edit_to_case_selects_with_pointer_events_and_verifies_nudge(self):
        script = bench.SELECT_PART_SCRIPT
        self.assertLess(script.index("'pointerdown'"), script.index("'pointerup'"))
        for token in ("pointerId: 1", "isPrimary: true", "button: 0", "getBoundingClientRect()", "clientX", "clientY"):
            self.assertIn(token, script)
        self.assertNotIn("'click'", script)
        self.assertIn("ArrowRight", bench.NUDGE_PART_SCRIPT)
        self.assertIn("after !== before", bench.NUDGE_PART_SCRIPT)

    def test_stress_url_and_demo_resolution(self):
        self.assertEqual(bench.target_url("http://127.0.0.1:4173", stress=False), "http://127.0.0.1:4173/boardstudio/")
        self.assertEqual(bench.target_url("http://127.0.0.1:4173/", stress=False), "http://127.0.0.1:4173/boardstudio/")
        self.assertEqual(
            bench.target_url("http://127.0.0.1:4173", stress=True),
            "http://127.0.0.1:4173/boardstudio/?fixtures=stress",
        )
        self.assertEqual(bench.resolve_demos(), ["Split 42"])
        self.assertEqual(bench.resolve_demos(stress=True), ["Stress 200", "Stress 625"])
        self.assertEqual(bench.resolve_demos(demo=["Stress 200"], stress=True), ["Stress 200"])
        self.assertEqual(
            bench.resolve_demos(all_demos=True, stress=False),
            ["Split 42", "Studio 60", "Macro 12"],
        )
        self.assertEqual(
            bench.resolve_demos(all_demos=True, stress=True),
            ["Split 42", "Studio 60", "Macro 12", "Stress 200", "Stress 625"],
        )
        self.assertFalse(bench.stress_enabled_for(stress=False, demos=["Split 42"]))
        self.assertTrue(bench.stress_enabled_for(stress=True, demos=["Split 42"]))
        self.assertTrue(bench.stress_enabled_for(stress=False, demos=["Stress 200"]))
        self.assertTrue(bench.stress_enabled_for(stress=False, demos=["Stress 625"]))

    def test_boot_and_gasket_drag_scenarios_and_probes(self):
        for scenario in ("default", "boot", "edit-to-case", "gasket-drag", "all"):
            self.assertIn(scenario, bench.SCENARIOS)

        for token in (
            "_bg.wasm",
            "transferSize",
            "encodedBodySize",
            "decodedBodySize",
            "durationMs",
            "fetchMs",
            "responseMs",
            "bs:boot_",
            "bootSpans",
            "maxLoafMs",
            "#library-demo-tray .library-demo-card button",
        ):
            self.assertIn(token, bench.MEASURE_BOOT)
        self.assertNotIn("clearMeasures()", bench.MEASURE_BOOT)

        for token in ("setHandles", "setLivePreview", "pointerdown", "pointermove", "moveStart", "moveEnd"):
            self.assertIn(token, bench.GASKET_DRAG_PROBE)

    def test_gasket_drag_keeps_down_and_moves_in_one_action_sequence(self):
        events = bench.gasket_drag_events(100, 200, 124, 208)
        # Position, press, then interpolated moves: one sequence keeps pointer
        # capture so the Case canvas starts the gasket gesture.
        self.assertEqual(
            [event["type"] for event in events],
            ["pointerMove", "pointerDown"] + ["pointerMove"] * 5,
        )
        self.assertEqual((events[0]["x"], events[0]["y"]), (100, 200))
        self.assertEqual(events[0]["duration"], 0)
        self.assertEqual(events[1], {"type": "pointerDown", "button": 0})
        last = events[-1]
        self.assertEqual((last["x"], last["y"]), (124, 208))
        for event in events[2:]:
            self.assertEqual(event["origin"], "viewport")
            self.assertGreater(event["duration"], 0)
        xs = [event["x"] for event in events[2:]]
        ys = [event["y"] for event in events[2:]]
        self.assertEqual(xs, sorted(xs))
        self.assertEqual(ys, sorted(ys))
        self.assertLess(xs[0] - 100, 124 - 100)
        self.assertGreater(xs[0], 100)

    def test_median_rows_preserves_boot_wasm_and_spans(self):
        def ph(s, c=1, end=10.0, after=False):
            return {"sum": s, "count": c, "maxEndRelMs": end, "afterEnd": after}

        runs = [
            [{
                "phase": "boot", "action": "Cold boot → Library",
                "raf1Ms": 400.0, "ms": 420.0, "maxLoafMs": 120.0,
                "bootSpans": {"bs:boot_main_start": ph(150.0, 1, 150.0), "bs:boot_launch": ph(30.0, 1, 180.0)},
                "wasm": {
                    "name": "boardstudio-web_bg.wasm",
                    "transferSize": 2_000_000, "encodedBodySize": 1_999_000, "decodedBodySize": 6_000_000,
                    "durationMs": 50.0, "fetchMs": 10.0, "responseMs": 40.0,
                },
            }],
            [{
                "phase": "boot", "action": "Cold boot → Library",
                "raf1Ms": 440.0, "ms": 460.0, "maxLoafMs": 140.0,
                "bootSpans": {"bs:boot_main_start": ph(170.0, 1, 170.0), "bs:boot_launch": ph(34.0, 1, 204.0)},
                "wasm": {
                    "name": "boardstudio-web_bg.wasm",
                    "transferSize": 2_000_000, "encodedBodySize": 1_999_000, "decodedBodySize": 6_000_000,
                    "durationMs": 70.0, "fetchMs": 14.0, "responseMs": 56.0,
                },
            }],
            [{
                "phase": "boot", "action": "Cold boot → Library",
                "raf1Ms": 420.0, "ms": 440.0, "maxLoafMs": 130.0,
                "bootSpans": {"bs:boot_main_start": ph(160.0, 1, 160.0), "bs:boot_launch": ph(32.0, 1, 192.0)},
                "wasm": {
                    "name": "boardstudio-web_bg.wasm",
                    "transferSize": 2_000_000, "encodedBodySize": 1_999_000, "decodedBodySize": 6_000_000,
                    "durationMs": 60.0, "fetchMs": 12.0, "responseMs": 48.0,
                },
            }],
        ]
        medians = bench.median_rows(runs)
        self.assertEqual(len(medians), 1)
        row = medians[0]
        self.assertEqual(row["ms"], 440.0)
        self.assertEqual(row["maxLoafMs"], 130.0)
        self.assertEqual(row["bootSpans"]["bs:boot_main_start"]["sum"], 160.0)
        self.assertEqual(row["wasm"]["transferSize"], 2_000_000)
        self.assertEqual(row["wasm"]["decodedBodySize"], 6_000_000)
        self.assertEqual(row["wasm"]["durationMs"], 60.0)
        self.assertEqual(row["wasm"]["fetchMs"], 12.0)
        self.assertEqual(row["wasm"]["responseMs"], 48.0)


if __name__ == "__main__":
    unittest.main()
