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

    def test_slice_trace_window_keeps_metadata_and_overlapping_events(self):
        events = [
            {"ph": "M", "name": "thread_name", "ts": 0},
            {"ph": "X", "name": "before", "ts": 100, "dur": 50},
            {"ph": "R", "name": bench.TRACE_START_MARK, "ts": 1000},
            {"ph": "X", "name": "inside", "ts": 1100, "dur": 200},
            {"ph": "X", "name": "spanning_start", "ts": 900, "dur": 200},
            {"ph": "R", "name": bench.TRACE_END_MARK, "ts": 2000},
            {"ph": "X", "name": "after", "ts": 2500, "dur": 100},
        ]
        sliced = bench.slice_trace_window(events)
        names = [e["name"] for e in sliced]
        self.assertEqual(names, ["thread_name", bench.TRACE_START_MARK, "inside", "spanning_start", bench.TRACE_END_MARK])

    def test_median_rows_preserves_new_metrics_and_phases(self):
        runs = [
            [{
                "demo": "Split 42", "phase": "cold tabs", "action": "Keycaps → Case",
                "raf1Ms": 10.0, "ms": 20.0, "contentMs": 500.0, "stableMs": 550.0,
                "gpuWaitMs": 80.0, "maxLoafMs": 90.0, "totalBlockingMs": 40.0,
                "phases": {"bs:preview_pcb": 60.0, "bs:mech_rtt": 120.0},
                "settlePhases": {"bs:case_auto_gen": 10.0},
            }],
            [{
                "demo": "Split 42", "phase": "cold tabs", "action": "Keycaps → Case",
                "raf1Ms": 14.0, "ms": 26.0, "contentMs": 520.0, "stableMs": 600.0,
                "gpuWaitMs": 100.0, "maxLoafMs": 110.0, "totalBlockingMs": 60.0,
                "phases": {"bs:preview_pcb": 70.0},
            }],
            [{
                "demo": "Split 42", "phase": "cold tabs", "action": "Keycaps → Case",
                "raf1Ms": 12.0, "ms": 22.0, "contentMs": 510.0, "stableMs": 580.0,
                "gpuWaitMs": 90.0, "maxLoafMs": 100.0, "totalBlockingMs": 50.0,
                "phases": {"bs:preview_pcb": 65.0, "bs:mech_rtt": 150.0},
                "settlePhases": {"bs:case_auto_gen": 12.0},
            }],
        ]
        medians = bench.median_rows(runs)
        self.assertEqual(len(medians), 1)
        row = medians[0]
        self.assertEqual(row["stableMs"], 580.0)
        self.assertEqual(row["gpuWaitMs"], 90.0)
        self.assertEqual(row["phases"], {"bs:mech_rtt": 120.0, "bs:preview_pcb": 65.0})
        self.assertEqual(row["settlePhases"], {"bs:case_auto_gen": 10.0})


if __name__ == "__main__":
    unittest.main()
