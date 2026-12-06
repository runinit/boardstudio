#!/usr/bin/env python3
"""Importer tests; they build Core's `artifact_request` example first."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
import browser_tools

SCRIPT = Path(__file__).with_name("import-kicad-parts.py")
SOURCE = '(footprint "test" (layer "F.Cu") (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")) (pad "1" smd rect (at 3 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")) (pad "2" np_thru_hole circle (at 6 0) (size 2 2) (drill 2) (layers "*.Cu" "*.Mask")))'


class ImportKicadPartsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        prebuilt = os.environ.get("BOARDSTUDIO_ARTIFACT_DRIVER")
        if prebuilt and Path(prebuilt).is_file():
            return
        root = SCRIPT.parents[1]
        fd = browser_tools._inherited_build_lock()
        # Use the same feature set as the workspace tests so Cargo can reuse Core.
        subprocess.run(["cargo", "build", "--manifest-path", str(root / "Cargo.toml"), "--workspace",
                        "--locked", "--example", "artifact_request"], check=True,
                       **({"pass_fds": (fd,)} if fd is not None else {}))

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        directory = Path(scratch.name)
        (directory / "part.kicad_mod").write_text(SOURCE, encoding="utf-8")
        (directory / "LICENSE").write_text("Test fixture authored for this test.", encoding="utf-8")
        self.manifest = directory / "manifest.json"
        self.output = directory / "imported-parts.json"
        self.entry = {
            "id": "test", "name": "Test", "kind": "custom", "file": "part.kicad_mod",
            "sha256": hashlib.sha256(SOURCE.encode()).hexdigest(), "repository": "https://example.com/test",
            "revision": "test", "sourcePath": "part.kicad_mod", "license": "test", "licenseFile": "LICENSE",
            "terminals": {"signal": ["1"]},
        }

    def run_import(self, entries):
        self.manifest.write_text(json.dumps({"formatVersion": 1, "entries": entries}), encoding="utf-8")
        return subprocess.run([sys.executable, str(SCRIPT), str(self.manifest)], capture_output=True, text=True)

    def test_explicit_roles_retain_duplicate_smd_pads_and_reject_holes_and_source_drift_atomically(self):
        entry = self.entry
        valid = self.run_import([entry])
        self.assertEqual(valid.returncode, 0, valid.stderr)
        accepted = self.output.read_bytes()
        definition = json.loads(accepted)["parts"][0]["definition"]
        self.assertEqual(len(definition["terminals"]["signal"]), 2)
        self.assertEqual(definition["kicadSource"]["source"], SOURCE)
        for entries, message in [
            ([{**entry, "terminals": {"signal": ["2"]}}], "Missing conductive pad"),
            ([{**entry, "sha256": "incorrect"}], "Source hash mismatch"),
            ([entry, entry], "Duplicate definition ID"),
            ([{**entry, "matrixTerminals": {"row": "signal", "column": "missing"}}], "Missing matrix terminal"),
        ]:
            rejected = self.run_import(entries)
            self.assertNotEqual(rejected.returncode, 0)
            self.assertRegex(rejected.stderr, re.escape(message))
            self.assertEqual(self.output.read_bytes(), accepted)

    def test_reviewed_courtyard_replaces_fallback_and_rejects_invalid_points_atomically(self):
        original = self.run_import([self.entry])
        self.assertEqual(original.returncode, 0, original.stderr)
        fallback = json.loads(self.output.read_bytes())["parts"][0]
        self.assertIn("envelopeNotice", fallback["definition"])

        courtyard = [{"x": -2, "y": -2}, {"x": 8, "y": -2}, {"x": 3, "y": 2.5}]
        valid = self.run_import([{**self.entry, "courtyard": courtyard}])
        self.assertEqual(valid.returncode, 0, valid.stderr)
        accepted = self.output.read_bytes()
        reviewed = json.loads(accepted)["parts"][0]
        self.assertEqual(reviewed["definition"]["courtyard"], courtyard)
        self.assertEqual(reviewed["definition"]["envelopeSource"]["courtyard"], "authored")
        self.assertNotIn("envelopeNotice", reviewed["definition"])
        self.assertEqual(reviewed["definition"]["kicadSource"]["source"], SOURCE)
        self.assertEqual(reviewed["diagnostics"], fallback["diagnostics"])

        invalid_points = [None, [0, 1], {"x": 0}, {"x": 0, "y": 0, "z": 0}]
        invalid_points += [
            {"x": 0, "y": value}
            for value in ("1", True, float("nan"), float("inf"), -float("inf"), 10**400)
        ]
        invalid_courtyards = [None, {}, courtyard[:2], *([*courtyard[:2], point] for point in invalid_points)]
        for invalid in invalid_courtyards:
            with self.subTest(courtyard=invalid):
                rejected = self.run_import([self.entry, {**self.entry, "id": "invalid", "courtyard": invalid}])
                self.assertNotEqual(rejected.returncode, 0)
                self.assertIn("Invalid courtyard for invalid", rejected.stderr)
                self.assertEqual(self.output.read_bytes(), accepted)

    def test_reviewed_courtyard_rejects_self_intersection_and_overflow_atomically(self):
        valid = self.run_import([self.entry])
        self.assertEqual(valid.returncode, 0, valid.stderr)
        accepted = self.output.read_bytes()
        crossing = [{"x": 0, "y": 0}, {"x": 2, "y": 1}, {"x": 0, "y": 2}, {"x": 2, "y": 2}, {"x": 2, "y": 0}]
        spike = [{"x": 0, "y": 0}, {"x": 4, "y": 0}, {"x": 2, "y": 0}, {"x": 2, "y": 2}]
        overflow = [{"x": 0, "y": 0}, {"x": 1e308, "y": 0}, {"x": 0, "y": 1e308}]
        for courtyard, message in [
            (crossing, "polygon must not self-intersect"),
            (spike, "polygon must not self-intersect"),
            (overflow, "polygon area is not finite"),
        ]:
            with self.subTest(courtyard=courtyard):
                rejected = self.run_import([self.entry, {**self.entry, "id": "invalid", "courtyard": courtyard}])
                self.assertNotEqual(rejected.returncode, 0)
                self.assertIn(f"Invalid courtyard for invalid: {message}", rejected.stderr)
                self.assertEqual(self.output.read_bytes(), accepted)


if __name__ == "__main__":
    unittest.main()
