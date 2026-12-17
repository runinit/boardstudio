#!/usr/bin/env python3
from __future__ import annotations

import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import check  # noqa: E402
import check_quick as quick  # noqa: E402

PACKAGES = {
    "core": quick.Package("core", "core"),
    "app": quick.Package("app", "application", {"core"}),
    "layout": quick.Package("boardstudio-web-layout", "web/crates/layout", {"core", "app"}),
    "keymap": quick.Package("keymap", "web/crates/keymap", {"core"}),
    "footprints": quick.Package("boardstudio-footprints", "catalogue/footprints"),
    "web": quick.Package("web", "web", {"boardstudio-web-layout", "keymap", "boardstudio-web-host"}),
    "host": quick.Package("boardstudio-web-host", "web/crates/host", set()),
    "worker-host": quick.Package("boardstudio-web-worker-host", "web/crates/worker-host", set()),
}
PACKAGES = {package.name: package for package in PACKAGES.values()}


class QuickSelectionTests(unittest.TestCase):
    def test_ergogen_source_edits_point_to_browser_check(self):
        for path in ("scripts/ergogen-parity/cases.cjs", "scripts/ergogen-parity/generate.py",
                     "scripts/ergogen-parity/test_generate.py"):
            with self.subTest(path=path):
                selection = quick.select([path], PACKAGES)
                self.assertTrue(any("check.py browser" in note for note in selection.notes))

    def test_documentation_only_changes_need_no_rust_checks(self):
        selection = quick.select(["docs/plans/x/map.md", "README.md"], PACKAGES)
        self.assertFalse(selection.rust)
        self.assertEqual(check.quick_plan(selection, PACKAGES), [("repo", check.STEPS["repo"][1])])

    def test_a_crate_edit_selects_the_crate_and_its_dependents_only(self):
        selection = quick.select(["web/crates/keymap/src/lib.rs"], PACKAGES)
        self.assertEqual(selection.packages, {"keymap", "web"})
        self.assertFalse(selection.full_rust)

    def test_a_core_edit_selects_everything_that_depends_on_core(self):
        selection = quick.select(["core/src/lib.rs"], PACKAGES)
        self.assertEqual(selection.packages, {"core", "app", "boardstudio-web-layout", "keymap", "web"})
        self.assertNotIn("boardstudio-footprints", selection.packages)

    def test_the_longest_matching_directory_owns_a_path(self):
        self.assertEqual(quick.owner("web/crates/layout/src/a.rs", PACKAGES).name, "boardstudio-web-layout")
        self.assertEqual(quick.owner("web/src/main.rs", PACKAGES).name, "web")
        self.assertIsNone(quick.owner("unknown/file.rs", PACKAGES))

    def test_shared_inputs_and_unplaced_files_fall_back_to_every_rust_check(self):
        shared = quick.select(["Cargo.lock"], PACKAGES)
        self.assertTrue(shared.full_rust)
        self.assertEqual(shared.packages, set(PACKAGES))
        unplaced = quick.select(["mystery/file.rs"], PACKAGES)
        self.assertTrue(unplaced.full_rust)
        self.assertEqual(unplaced.unplaced, ["mystery/file.rs"])

    def test_tooling_scripts_select_the_tooling_step_without_rust(self):
        selection = quick.select(["scripts/check.py"], PACKAGES)
        self.assertTrue(selection.tooling)
        self.assertFalse(selection.rust)

    def test_tooling_changes_also_select_the_moved_kicad_parts_suite(self):
        for path in ("scripts/import-kicad-parts.py", "scripts/test-import-kicad-parts.py",
                     "scripts/artifact_driver.py", "scripts/browser_tools.py"):
            with self.subTest(path=path):
                selection = quick.select([path], PACKAGES)
                self.assertEqual(check.quick_plan(selection, PACKAGES),
                                 [("repo", check.STEPS["repo"][1]),
                                  ("tooling", check.STEPS["tooling"][1]),
                                  ("test", [check.KICAD_PARTS_TEST])])

    def test_measurement_protocol_edits_select_tooling_and_the_importer(self):
        for path in ("cad/scripts/provider_pages.py", "cad/scripts/measure-cad-worker.cjs"):
            with self.subTest(path=path):
                selection = quick.select([path], PACKAGES)
                self.assertEqual(check.quick_plan(selection, PACKAGES),
                                 [("repo", check.STEPS["repo"][1]),
                                  ("tooling", check.STEPS["tooling"][1]),
                                  ("test", [check.KICAD_PARTS_TEST])])
                self.assertFalse(selection.rust)
        # The worker protocol runs in the browser provider gate, which a quick run does not cover.
        selection = quick.select(["cad/scripts/measure-cad-worker.cjs"], PACKAGES)
        self.assertTrue(any("check.py browser" in note for note in selection.notes))

    def test_page_sources_select_the_page_tests_by_file(self):
        selection = quick.select(["web/src/shell/a.rs"], PACKAGES)
        self.assertEqual(selection.page_files, ["web/src/shell/a.rs"])
        for module in ("runtime", "actions"):
            selection = quick.select([f"web/src/shell/{module}.rs"], PACKAGES)
            self.assertEqual(selection.page_files, ["web/src/page_suite_tests/mod.rs"])


class QuickPlanTests(unittest.TestCase):
    def plan(self, files):
        return dict(check.quick_plan(quick.select(files, PACKAGES), PACKAGES))

    def test_tailwind_probe_and_compile_clean_up_native_modules(self):
        with tempfile.TemporaryDirectory() as directory, mock.patch.dict(os.environ, TMPDIR=directory):
            root = Path(directory)
            compiler = root / "custom-compiler"
            compiler.write_text("""#!/bin/sh
echo "$TMPDIR" >> "$(dirname "$0")/paths"
touch "$TMPDIR/.extracted.node"
echo 'tailwindcss v4.1.5'
exit "${EXIT_CODE:-0}"
""")
            compiler.chmod(0o755)
            with mock.patch("tailwind_tools.shutil.which", return_value=str(compiler)):
                os.environ.pop("BOARDSTUDIO_TAILWINDCSS", None)
                command = check.test_css_command()
            for code in (0, 7):
                env = dict(os.environ, EXIT_CODE=str(code))
                self.assertEqual(check.run_serial(command, env, root)[1], code)
                self.assertEqual(env["TMPDIR"], directory)
            paths = (root / "paths").read_text().splitlines()
            self.assertEqual(len(set(paths)), 3)
            for path in paths:
                self.assertEqual(Path(path).parent, root)
                self.assertFalse(Path(path).exists())

    def test_quick_prepares_css_before_wasm_lint_once(self):
        plan = check.quick_plan(quick.select(["web/crates/layout/src/lib.rs"], PACKAGES), PACKAGES)
        names = [name for name, _ in plan]
        self.assertEqual(names.count("test-css"), 1)
        self.assertLess(names.index("test-css"), names.index("lint"))

    def test_core_and_footprints_use_one_workspace_test_command(self):
        self.assertEqual(check.CARGO_TESTS, [["cargo", "test", "--workspace", "--locked", "--lib", "--bins", "--tests"]])
        plan = self.plan(["core/src/lib.rs", "catalogue/footprints/a.rs"])
        self.assertEqual(len(plan["test"]), 1)
        self.assertEqual(plan["test"][0][:3], ["cargo", "test", "--locked"])
        self.assertIn("boardstudio-footprints", plan["test"][0])
        self.assertIn("core", plan["test"][0])

    def test_a_retired_web_crate_edit_runs_native_checks_without_chrome(self):
        plan = self.plan(["web/crates/keymap/src/lib.rs"])
        self.assertNotIn("build", plan)
        self.assertNotIn("browser", plan)
        self.assertEqual(plan["test"][0][:3], ["cargo", "test", "--locked"])
        self.assertIn("keymap", plan["test"][0])
        self.assertIn("web", plan["test"][0])

    def test_quick_layout_generates_stylesheet_and_selects_layout_page_tests(self):
        with mock.patch("tailwind_tools.tailwind_cli", return_value=Path("/tools/tailwindcss")):
            plan = check.quick_plan(quick.select(["web/crates/layout/src/lib.rs"], PACKAGES), PACKAGES)
        names = [name for name, _ in plan]
        self.assertLess(names.index("test-css"), names.index("lint"))
        command = dict(plan)["test-css"][0]
        self.assertEqual(command, ["/tools/tailwindcss", "-i", "tailwind.css", "-o", "assets/tailwind.css"])
        runner = [c for c in dict(plan)["browser"] if "run-wasm-tests.py" in " ".join(c)]
        self.assertEqual(len(runner), 1)
        self.assertIn("web/src/page_suite_tests/layout/mod.rs", runner[0])

    def test_host_and_worker_host_edits_select_their_migrated_page_tests(self):
        plan = self.plan(["web/crates/host/src/host/storage.rs"])
        runner = [command for command in plan["browser"] if "run-wasm-tests.py" in " ".join(command)]
        self.assertEqual(len(runner), 1)
        for migrated in ("web/src/page_suite_tests/constraint_depth_tests.rs",
                         "web/src/page_suite_tests/storage_lifetime_tests.rs",
                         "web/src/page_suite_tests/renderer_host_tests.rs"):
            self.assertIn(migrated, runner[0])

        plan = self.plan(["web/crates/worker-host/src/cad_worker.rs"])
        runner = [command for command in plan["browser"] if "run-wasm-tests.py" in " ".join(command)]
        self.assertEqual(len(runner), 1)
        for migrated in ("web/src/page_suite_tests/cad_worker_generated_analysis_tests.rs",
                         "web/src/page_suite_tests/cad_worker_keycaps_tests.rs",
                         "web/src/page_suite_tests/cad_worker_qualification_tests.rs"):
            self.assertIn(migrated, runner[0])

    def test_a_page_edit_adds_the_page_runner_for_those_files(self):
        plan = self.plan(["web/src/shell/a.rs"])
        runner = [command for command in plan["browser"] if "run-wasm-tests.py" in " ".join(command)]
        self.assertEqual(len(runner), 1)
        self.assertIn("--files", runner[0])
        self.assertIn("web/src/shell/a.rs", runner[0])

    def test_page_runner_batches_filters_like_the_full_gate(self):
        plan = self.plan(["web/src/shell/a.rs"])
        runner = [command for command in plan["browser"] if "run-wasm-tests.py" in " ".join(command)]
        self.assertEqual(len(runner), 1)
        self.assertIn("--depth", runner[0])
        self.assertIn("1", runner[0])
        full = next(command for command in check.STEPS["browser"][1]
                    if "scripts/run-wasm-tests.py" in command)
        for command in (runner[0], full):
            self.assertFalse(any(arg.startswith("--isolate") for arg in command))

    def test_unfilterable_page_inputs_keep_full_consuming_test_coverage(self):
        for path in ("web/src/page_suite_tests/layout/fixtures/paired-rejoin-preview.json",):
            for files in ([path], ["web/src/shell/a.rs", path],
                          [path, "web/src/shell/a.rs"]):
                with self.subTest(files=files):
                    selection = quick.select(files, PACKAGES)
                    self.assertNotIn(path, selection.page_files)
                    self.assertTrue(selection.full_rust)
                    self.assertEqual(selection.packages, set(PACKAGES))
                    self.assertTrue(any(path in note and "not a web/src Rust file" in note
                                        and "every Rust check applies" in note for note in selection.notes))
                    plan = dict(check.quick_plan(selection, PACKAGES))
                    self.assertEqual(plan["test"], check.CARGO_TESTS)
                    self.assertEqual(plan["browser"], [command for command in check.browser()
                                                     if command[:2] != check.DRAG_SMOKE])
                    runner = [command for command in plan["browser"]
                              if "scripts/run-wasm-tests.py" in command]
                    self.assertEqual(len(runner), 1)
                    self.assertIn("--all", runner[0])
                    self.assertNotIn("--files", runner[0])
                    self.assertNotIn(path, runner[0])

    def test_a_shared_edit_runs_the_full_native_and_browser_commands(self):
        plan = self.plan(["Cargo.lock"])
        self.assertEqual(plan["lint"], check.LINT)
        self.assertEqual(plan["test"], check.CARGO_TESTS)
        self.assertEqual(plan["browser"], [command for command in check.browser()
                                             if command[:2] != check.DRAG_SMOKE])

    def test_quick_scopes_native_and_wasm_clippy_to_affected_packages(self):
        # Editing a crate outside WEB_WASM_LINT_PACKAGES whose dependents do not
        # reach any WASM lint package skips WASM Clippy entirely.
        plan = self.plan(["catalogue/footprints/a.rs"])
        self.assertEqual(len(plan["lint"]), 2)
        self.assertEqual(plan["lint"][0], check.FMT_CHECK)
        self.assertIn("--package", plan["lint"][1])
        self.assertIn("boardstudio-footprints", plan["lint"][1])
        self.assertNotIn("--workspace", plan["lint"][1])
        self.assertFalse(any("wasm32-unknown-unknown" in cmd for cmd in plan["lint"]))

        # Editing a crate that reaches a WEB_WASM_LINT_PACKAGES crate runs WASM Clippy
        # scoped strictly to the affected WASM lint packages.
        host_plan = self.plan(["web/crates/host/src/lib.rs"])
        self.assertEqual(len(host_plan["lint"]), 3)
        self.assertIn("boardstudio-web-host", host_plan["lint"][1])
        self.assertIn("wasm32-unknown-unknown", host_plan["lint"][2])
        self.assertIn("boardstudio-web-host", host_plan["lint"][2])
        self.assertNotIn("boardstudio-web-worker-host", host_plan["lint"][2])

        # Editing a WASM-capable presentation crate in WEB_WASM_LIB_LINT_PACKAGES
        # explicitly lints that crate under wasm32 (`--lib --bins --tests --no-deps`).
        layout_plan = self.plan(["web/crates/layout/src/lib.rs"])
        wasm_cmds = [cmd for cmd in layout_plan["lint"] if "wasm32-unknown-unknown" in cmd]
        self.assertEqual(len(wasm_cmds), 1)
        self.assertIn("boardstudio-web-layout", wasm_cmds[0])
        self.assertIn("--lib", wasm_cmds[0])
        self.assertIn("--bins", wasm_cmds[0])
        self.assertIn("--tests", wasm_cmds[0])

    def test_changed_files_come_from_git_and_include_untracked_files(self):
        def fake(args, **kwargs):
            outputs = {"rev-parse": "refactor/x\n", "merge-base": "abc\n", "diff": "a.rs\nb.rs\n", "ls-files": "c.rs\n"}
            return mock.Mock(returncode=0, stdout=outputs[args[1]])
        with mock.patch.object(quick.subprocess, "run", side_effect=fake):
            self.assertEqual(quick.changed_files(ROOT), ["a.rs", "b.rs", "c.rs"])

    def test_changed_files_resolves_dev_on_feature_branch_main_on_dev_and_explicit_base(self):
        def fake_git(branch, *, missing=()):
            seen_merge_refs = []

            def run(args, **kwargs):
                if args[1] == "rev-parse":
                    return mock.Mock(returncode=0, stdout=f"{branch}\n")
                if args[1] == "merge-base":
                    seen_merge_refs.append(args[3])
                    if args[3] in missing:
                        return mock.Mock(returncode=1, stdout="")
                    return mock.Mock(returncode=0, stdout=f"base-{args[3]}\n")
                if args[1] == "diff":
                    return mock.Mock(returncode=0, stdout=f"{args[3]}.rs\n")
                return mock.Mock(returncode=0, stdout="")

            return seen_merge_refs, run

        seen, run = fake_git("refactor/track-5b")
        with mock.patch.object(quick.subprocess, "run", side_effect=run):
            self.assertEqual(quick.changed_files(ROOT), ["base-dev.rs"])
        self.assertEqual(seen, ["dev"])

        seen, run = fake_git("dev")
        with mock.patch.object(quick.subprocess, "run", side_effect=run):
            self.assertEqual(quick.changed_files(ROOT), ["base-main.rs"])
        self.assertEqual(seen, ["main"])

        seen, run = fake_git("refactor/track-5b", missing=("dev", "origin/dev"))
        with mock.patch.object(quick.subprocess, "run", side_effect=run):
            self.assertEqual(quick.changed_files(ROOT), ["base-main.rs"])
        self.assertEqual(seen, ["dev", "origin/dev", "main"])

        seen, run = fake_git("refactor/track-5b")
        with mock.patch.object(quick.subprocess, "run", side_effect=run):
            self.assertEqual(quick.changed_files(ROOT, base="custom"), ["base-custom.rs"])
        self.assertEqual(seen, ["custom"])

    def test_check_cli_rejects_invalid_base_combinations(self):
        with self.assertRaises(SystemExit) as bad_step:
            check.main(["lint", "--base", "dev"])
        self.assertEqual(bad_step.exception.code, 2)
        with self.assertRaises(SystemExit) as conflict:
            check.main(["quick", "--base", "dev", "--files", "scripts/check.py"])
        self.assertEqual(conflict.exception.code, 2)

    def test_quick_drops_redundant_typecheck_while_keeping_explicit_step(self):
        plan = check.quick_plan(quick.select(["web/crates/layout/src/lib.rs"], PACKAGES), PACKAGES)
        names = [name for name, _ in plan]
        self.assertNotIn("typecheck", names)
        self.assertIn("lint", names)
        self.assertEqual(check.STEPS["typecheck"][1], check.typecheck())
        self.assertEqual(check.STEPS["precommit"][1], check.typecheck())

    def test_quick_overlaps_disjoint_lanes_with_shared_jobserver_after_css(self):
        selection = quick.select(["web/crates/layout/src/lib.rs", "cad/core/src/lib.rs", "scripts/check.py"], PACKAGES)
        plan = check.quick_plan(selection, PACKAGES)
        css_calls = []
        recorded_batches = []

        def fake_serial(command, env, cwd, **kwargs):
            css_calls.append((command, cwd))
            return 0.1, 0

        def fake_parallel(batch, env, *, captured=None):
            recorded_batches.append(batch)
            if captured is not None:
                for lane in batch:
                    for cmd, _, _ in lane:
                        if check.is_native_test_command(cmd):
                            captured.append((cmd, "native output"))
            return 1.0, True

        clean_env = {k: v for k, v in os.environ.items() if k != check.IN_OVERLAP_ENV}
        clean_env.update({"CI": "", "MAKEFLAGS": "", "APPDIR": "/app"})
        with mock.patch.dict("os.environ", clean_env, clear=True), \
             mock.patch.object(check.os, "cpu_count", return_value=16), \
             mock.patch.object(check, "check_jobs", return_value=6), \
             mock.patch.object(check, "has_nextest", return_value=True), \
             mock.patch.object(check, "run_serial", side_effect=fake_serial), \
             mock.patch.object(check, "run_parallel", side_effect=fake_parallel), \
             mock.patch.object(check.check_native_tests, "verify", return_value=(True, False)) as verify:
            self.assertTrue(check.can_overlap_quick(plan))
            self.assertFalse(check.can_overlap_quick([("repo", check.STEPS["repo"][1])]))
            self.assertEqual(check.run_quick_overlapped(plan), 0)
            verify.assert_called_once_with(["native output"], full=False, update=False,
                                           baseline_path=check.check_native_tests.BASELINE)

        self.assertEqual(len(css_calls), 1)
        self.assertEqual(css_calls[0][1], check.ROOT / "web")
        self.assertEqual(len(recorded_batches), 1)
        batch = recorded_batches[0]
        makeflags = {env["MAKEFLAGS"] for lane in batch for _, _, env in lane}
        self.assertEqual(len(makeflags), 1)
        self.assertIn("--jobserver-auth=fifo:", makeflags.pop())
        fmt_lane = next(lane for lane in batch if lane[0][0] == check.FMT_CHECK)
        self.assertEqual(len(fmt_lane), 1)
        lint_lane = next(lane for lane in batch if lane[0][0][:2] == ["cargo", "clippy"])
        self.assertEqual(lint_lane[0][2]["CARGO_TARGET_DIR"], str(check.ROOT / "target/lint"))
        self.assertNotIn(check.FMT_CHECK, [cmd for cmd, _, _ in lint_lane])
        self.assertIn("boardstudio-web-layout", lint_lane[0][0])
        self.assertNotIn("--workspace", lint_lane[0][0])
        native_lane = next(lane for lane in batch if check.is_native_test_command(lane[0][0]))
        self.assertEqual(native_lane[-1][0], check.KICAD_PARTS_TEST)
        self.assertNotIn("APPDIR", native_lane[-1][2])
        cad_lane = next(lane for lane in batch if lane[0][0] == check.CAD_TEST)
        self.assertEqual(len(cad_lane), 1)

    def test_missing_runtime_providers_reports_renderer_and_cad_gaps_unless_build_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            native_only_plan = [("test", [["cargo", "test", "--locked", "-p", "boardstudio-web"]])]
            self.assertEqual(check.missing_runtime_providers(native_only_plan, root), [])
            model_lookup_plan = [("browser", [check.PROVIDER_CHECKS[2]])]
            self.assertEqual(check.missing_runtime_providers(model_lookup_plan, root), [])
            renderer_plan = [("browser", [[check.PY, "scripts/run-wasm-tests.py", "--all"]])]
            self.assertEqual(
                check.missing_runtime_providers(renderer_plan, root),
                sorted(check.RENDERER_PROVIDER_FILES),
            )
            for cad_cmd in (check.CAD_BROWSER, check.CAD_PROVIDER):
                self.assertEqual(
                    check.missing_runtime_providers([("browser", [cad_cmd])], root),
                    sorted(check.CAD_PROVIDER_FILES),
                )
            cad_plan = [("browser", [check.CAD_BROWSER])]
            self.assertEqual(
                check.missing_runtime_providers([("build", [["dummy"]]), *renderer_plan, *cad_plan], root),
                [],
            )
            for rel in (*check.RENDERER_PROVIDER_FILES, *check.CAD_PROVIDER_FILES):
                target = root / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text("ok")
            self.assertEqual(check.missing_runtime_providers([*renderer_plan, *cad_plan], root), [])

    def test_quick_returns_1_without_running_plan_when_runtime_providers_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            plan = [("browser", [check.CAD_BROWSER])]
            with mock.patch.object(check, "ROOT", root), \
                 mock.patch.object(check, "quick_plan", return_value=plan), \
                 mock.patch.object(check, "run_plan") as run_plan, \
                 mock.patch.object(quick, "workspace_packages", return_value={}), \
                 mock.patch.object(quick, "select", return_value=quick.Selection()):
                code = check.quick(["cad/core/src/lib.rs"])
            self.assertEqual(code, 1)
            run_plan.assert_not_called()


if __name__ == "__main__":
    unittest.main()
