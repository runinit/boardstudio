#!/usr/bin/env python3
"""Exercise the page runner against a deterministic runner process."""

import importlib
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

RUNNER = importlib.import_module("run-wasm-tests")


class PageRunnerTests(unittest.TestCase):
    FAKE_NAMES = ["another::test_c", "presentation::a::test_a", "presentation::b::test_b"]
    MISSING = object()

    def run_fixture(self, mode, *selection):
        code, report, _ = self.run_fixture_with_baseline(
            mode, {"tests": list(self.FAKE_NAMES), "removed": []}, *selection)
        return code, report

    def run_fixture_with_baseline(self, mode, baseline, *selection):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            report = root / "results.json"
            baseline_path = root / "wasm-tests-baseline.json"
            if baseline is not self.MISSING:
                baseline_path.write_text(json.dumps(baseline))
            fake = root / "runner.py"
            fake.write_text("""
import os
import sys

names = ["another::test_c", "presentation::a::test_a", "presentation::b::test_b"]
mode = os.environ["MODE"]
if sys.argv[1:] == ["--list"]:
    for name in names + (names[:1] if mode == "duplicate-list" else []):
        print(name + ": test")
else:
    prefix, *skip = sys.argv[1:]
    for name in names:
        if prefix not in name or any(excluded in name for excluded in skip[1::2]):
            continue
        print("Invoking test:", name)
        if mode == "incomplete":
            continue
        print(f"test {name} ... ok")
        if mode == "duplicate":
            print(f"test {name} ... ok")
    if mode == "bad-exit":
        sys.exit(2)
""")
            env = {RUNNER.RUNNER_ENV: f"{sys.executable} {fake}", "MODE": mode}
            with patch.dict(os.environ, env), patch.object(RUNNER, "BASELINE", baseline_path):
                code = RUNNER.main(["--root", tmp, "--result-json", str(report), *selection])
            recorded = baseline_path.read_text() if baseline_path.is_file() else None
            return code, json.loads(report.read_text()), recorded

    def test_all_runs_each_listed_name_once_with_isolate(self):
        code, report = self.run_fixture("pass", "--all", "--depth", "1", "--isolate", "presentation::a::")
        self.assertEqual(code, 0)
        self.assertTrue(report["complete"])
        self.assertEqual(report["listed_tests"], report["expected_tests"])
        self.assertEqual(report["terminal_outcomes"], [
            {"test": name, "status": "passed"} for name in report["listed_tests"]
        ])

    def test_incomplete_duplicate_or_crashed_runs_fail(self):
        for mode in ("incomplete", "duplicate", "duplicate-list", "bad-exit"):
            with self.subTest(mode=mode):
                code, report = self.run_fixture(mode, "--all", "--depth", "1")
                self.assertNotEqual(code, 0)
                self.assertFalse(report["complete"])
                self.assertTrue(report["problems"])

    def test_focused_source_selects_its_module_and_fails_when_unmapped(self):
        code, report = self.run_fixture("pass", "--files", "web/src/presentation/a.rs")
        self.assertEqual(code, 0)
        self.assertEqual(report["expected_tests"], ["presentation::a::test_a"])
        code, report = self.run_fixture("pass", "--files", "web/src/presentation/absent.rs")
        self.assertNotEqual(code, 0)
        self.assertIn("no listed WASM tests", report["problems"][0])

    def test_removed_baselined_test_fails_naming_the_id(self):
        baseline = {"tests": [*self.FAKE_NAMES, "presentation::gone::test_old"], "removed": []}
        code, report, _ = self.run_fixture_with_baseline("pass", baseline, "--all", "--depth", "1")
        self.assertNotEqual(code, 0)
        self.assertFalse(report["complete"])
        self.assertTrue(any("presentation::gone::test_old" in problem for problem in report["problems"]),
                        report["problems"])
        self.assertTrue(any("--update-baseline" in problem for problem in report["problems"]),
                        report["problems"])

    def test_removal_allowlisted_with_a_reason_passes(self):
        baseline = {"tests": [*self.FAKE_NAMES, "presentation::gone::test_old"],
                    "removed": [{"test": "presentation::gone::test_old",
                                 "reason": "retired with the legacy shell"}]}
        code, report, _ = self.run_fixture_with_baseline("pass", baseline, "--all", "--depth", "1")
        self.assertEqual(code, 0, report["problems"])
        self.assertTrue(report["complete"])

    def test_allowlisted_test_listed_again_fails(self):
        baseline = {"tests": list(self.FAKE_NAMES),
                    "removed": [{"test": self.FAKE_NAMES[0], "reason": "stale entry"}]}
        code, report, _ = self.run_fixture_with_baseline("pass", baseline, "--all", "--depth", "1")
        self.assertNotEqual(code, 0)
        self.assertIn("listed again", report["problems"][0])

    def test_missing_baseline_fails_closed(self):
        code, report, _ = self.run_fixture_with_baseline("pass", self.MISSING, "--all", "--depth", "1")
        self.assertNotEqual(code, 0)
        self.assertFalse(report["complete"])
        self.assertTrue(any("--update-baseline" in problem for problem in report["problems"]),
                        report["problems"])

    def test_update_baseline_records_the_listing(self):
        code, report, recorded = self.run_fixture_with_baseline(
            "pass", {"tests": ["stale::old"], "removed": []}, "--all", "--depth", "1", "--update-baseline")
        self.assertEqual(code, 0, report["problems"])
        self.assertEqual(json.loads(recorded)["tests"], sorted(self.FAKE_NAMES))

    def test_list_cache_uses_wasm_digest_and_custom_runner_bypasses_it(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            artifact = root / "page.wasm"
            artifact.write_bytes(b"one")
            env = {RUNNER.PAGE_ARTIFACT: str(artifact)}
            with patch.object(RUNNER, "list_wasm_tests", side_effect=[["a"], ["b"], ["custom"]]) as listing:
                self.assertEqual(RUNNER.cached_wasm_tests(env, root, False), ["a"])
                self.assertEqual(RUNNER.cached_wasm_tests(env, root, False), ["a"])
                artifact.write_bytes(b"two")
                self.assertEqual(RUNNER.cached_wasm_tests(env, root, False), ["b"])
                self.assertEqual(RUNNER.cached_wasm_tests(env, root, True), ["custom"])
                self.assertEqual(listing.call_count, 3)

    def test_path_attr_modules_maps_existing_targets_only(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "web/src").mkdir(parents=True)
            (root / "web/crates/runtime/src").mkdir(parents=True)
            target = root / "web/crates/runtime/src/fixture.rs"
            target.write_text("// shared fixture\n")
            (root / "web/src/tests.rs").write_text(
                '#[path = "../crates/runtime/src/fixture.rs"]\n'
                "mod fixture;\n"
                '#[path = "../missing.rs"]\n'
                "mod missing;\n"
            )
            self.assertEqual(RUNNER.path_attr_modules(root), {
                "web/crates/runtime/src/fixture.rs": ("web/src/tests.rs", "fixture"),
            })
            self.assertEqual(
                RUNNER.module_filter("web/src/tests.rs", RUNNER.path_attr_modules(root)),
                "tests::")

    def test_build_only_generates_css_before_cargo(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "web").mkdir()
            (root / "web/tailwind.css").touch()
            artifact = root / "page.wasm"
            artifact.touch()
            cargo_output = json.dumps({
                "reason": "compiler-artifact", "manifest_path": str(root / "web/Cargo.toml"),
                "target": {"kind": ["bin"], "name": "boardstudio-web"},
                "profile": {"test": True}, "executable": str(artifact),
            })
            with patch.object(RUNNER, "test_css_command", return_value=["tailwind"]), \
                 patch.object(RUNNER.subprocess, "run") as run:
                run.return_value.stdout = cargo_output
                run.return_value.returncode = 0
                self.assertEqual(RUNNER.build_page_test(root, {}), artifact)
            self.assertEqual([call.args[0] for call in run.call_args_list], [["tailwind"], RUNNER.PAGE_BUILD])
            self.assertEqual(run.call_args.kwargs["env"]["CARGO_TARGET_DIR"], str(root / "target/wasm-tests"))

    def test_run_page_runner_isolates_and_cleans_tmpdir(self):
        captured = {}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "web").mkdir()
            tmp_root = root / "tmp"
            tmp_root.mkdir()

            def fake_run(cmd, **kwargs):
                captured["env"] = kwargs["env"]
                scoped = Path(kwargs["env"]["TMPDIR"]) / "org.chromium.Chromium.scoped_dir.abc123"
                scoped.mkdir()
                (scoped / "Cache").write_text("payload")
                result = unittest.mock.MagicMock()
                result.returncode = 0
                result.stdout = ""
                result.stderr = ""
                return result

            with patch.dict(os.environ, {}, clear=False), \
                    patch.object(RUNNER.browser_tools, "session_tmpdir_root", return_value=tmp_root), \
                    patch.object(RUNNER.browser_tools, "_inherited_build_lock", return_value=None), \
                    patch.object(RUNNER.subprocess, "run", side_effect=fake_run):
                os.environ.pop(RUNNER.RUNNER_ENV, None)
                RUNNER.run_page_runner(["--list"], {RUNNER.PAGE_ARTIFACT: "/app.wasm"}, root)

            runner_tmp = Path(captured["env"]["TMPDIR"])
            self.assertEqual(runner_tmp.parent, tmp_root)
            self.assertTrue(runner_tmp.name.startswith("bs-wt-"))
            self.assertEqual(captured["env"]["RAYON_NUM_THREADS"], "1")
            self.assertFalse(runner_tmp.exists())

    def test_missing_renderer_provider_fails_before_building_page_wasm(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            report = root / "results.json"
            with patch.dict(os.environ, {}, clear=False), \
                    patch.object(RUNNER, "build_page_test") as build_page:
                os.environ.pop(RUNNER.RUNNER_ENV, None)
                code = RUNNER.main(["--root", tmp, "--all", "--result-json", str(report)])
            build_page.assert_not_called()
            self.assertEqual(code, 2)
            payload = json.loads(report.read_text())
            self.assertFalse(payload["complete"])
            self.assertIn("build-web.py --providers-only --fast", payload["problems"][0])

    def test_present_renderer_provider_passes_preflight(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for rel in RUNNER.RENDERER_PROVIDER_FILES:
                target = root / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text("ok")
            RUNNER.require_renderer_provider(root)


if __name__ == "__main__":
    unittest.main()
