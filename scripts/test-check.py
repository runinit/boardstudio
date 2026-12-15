#!/usr/bin/env python3
"""Hermetic checks of the release gate's wiring and failure propagation."""

import importlib
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest
from unittest.mock import patch

import check


class CheckTests(unittest.TestCase):
    def test_browser_targets_and_wasm_lint_are_independent(self):
        self.assertEqual(check.browser(),
                         [check.DRAG_SUITE, check.COLLISION_SUITE, check.CAD_BROWSER, check.OFFLINE_SMOKE,
                          *check.PROVIDER_CHECKS, check.PAGE_SUITE, check.RENDERER_WASM])
        self.assertEqual(check.browser(include_case_live=True),
                         [check.DRAG_SUITE, check.COLLISION_SUITE, check.CASE_LIVE_SUITE, check.CASE_PLACEMENT_SUITE, check.CASE_GASKET_SUITE,
                          check.CAD_BROWSER, check.OFFLINE_SMOKE, *check.PROVIDER_CHECKS, check.PAGE_SUITE, check.RENDERER_WASM])
        self.assertEqual(check.STEPS["case-live"], (False, [check.CASE_LIVE_SUITE, check.CASE_PLACEMENT_SUITE, check.CASE_GASKET_SUITE]))
        self.assertEqual(check.STEPS["bench-build"], (False, [[check.PY, "scripts/build-web.py", "--bench"]]))
        self.assertEqual(check.BROWSER_PREBUILDS, [check.PAGE_TEST_BUILD])
        self.assertNotIn("browser-packaged", check.STEPS)
        self.assertNotIn("browser-wasm", check.STEPS)
        runner = importlib.import_module("run-wasm-tests")
        self.assertEqual(self.option_values(runner.PAGE_BUILD, "-p"), ["boardstudio-web"])
        packages = {"boardstudio-web"} | {
            f"boardstudio-web-{crate}" for crate in (
                "host", "worker-host", "runtime", "dom", "ui-primitives",
            )
        } | {
            "boardstudio-cad-worker",
            "boardstudio-mechanical-worker",
            "boardstudio-offline-worker",
        }
        self.assertEqual(set(self.option_values(check.LINT[-1], "--package")), packages)

    @staticmethod
    def option_values(command, option):
        return [value for flag, value in zip(command, command[1:]) if flag == option]

    def test_build_overlaps_web_and_browser_prebuilds_and_retains_artifacts(self):
        barrier = threading.Barrier(2, timeout=2)
        css_calls = []
        lane_envs = {}
        state = {}
        env = {}

        def serial(command, environment, cwd, outputs=None, **kwargs):
            if command == ["tailwind"]:
                self.assertEqual(cwd, check.ROOT / "web")
                css_calls.append(list(command))
                return 0, 0
            if command == check.STEPS["build"][1][0]:
                lane_envs["web"] = environment.copy()
                barrier.wait()
            elif command == check.PAGE_TEST_BUILD:
                lane_envs["page"] = environment.copy()
                barrier.wait()
                outputs.append((command, "/tmp/page.wasm\n"))
            return 0, 0

        with patch.object(check, "check_jobs", return_value=2), \
             patch.object(check, "test_css_command", return_value=["tailwind"]), \
             patch.object(check, "run_serial", side_effect=serial):
            _, passed = check.run_commands("build", check.STEPS["build"][1], env, state=state)
            self.assertTrue(passed)
            self.assertEqual(css_calls, [["tailwind"]])
            self.assertEqual(lane_envs["web"][check.TEST_CSS_READY], "1")
            self.assertEqual(lane_envs["web"][check.IN_OVERLAP_ENV], "1")
            self.assertEqual(lane_envs["page"][check.TEST_CSS_READY], "1")
            _, second = check.run_commands("build", check.STEPS["build"][1], {}, state=state)
            self.assertTrue(second)
            self.assertEqual(len(css_calls), 1)
        self.assertEqual(state["page"], "/tmp/page.wasm")
        self.assertEqual(env[check.TEST_CSS_READY], "1")

    def test_drag_smoke_and_case_live_plans_skip_page_prebuild_without_browser(self):
        for step in ("drag-smoke", "case-live"):
            with self.subTest(step=step):
                with patch.object(check.browser_tools, "locate_chrome"), \
                     patch.object(check.browser_tools, "locate_chromedriver"), \
                     patch.object(check, "run_plan") as execute:
                    check.run([step])
                plan = dict(execute.call_args.args[0])
                self.assertIn(step, plan)
                self.assertNotIn(check.PAGE_TEST_BUILD, plan["build"])

        with patch.object(check.browser_tools, "locate_chrome"), \
             patch.object(check.browser_tools, "locate_chromedriver"), \
             patch.object(check, "run_plan") as execute:
            check.run(["bench-build", "case-live"])
        plan = dict(execute.call_args.args[0])
        self.assertIn("bench-build", plan)
        self.assertNotIn("build", plan)
        self.assertEqual(plan["case-live"], check.CASE_LIVE_SUITES)

    def test_case_live_trigger_reason_covers_ci_overrides_paths_and_fail_closed(self):
        self.assertEqual(check.case_live_trigger_reason(force=True, env={}, changed=[]), (True, "--with-case-live"))
        self.assertEqual(check.case_live_trigger_reason(env={"CI": "true"}, changed=[]), (True, "CI"))
        self.assertEqual(check.case_live_trigger_reason(env={"CI": "true", check.CASE_LIVE_ENV: "0"}, changed=[]),
                         (True, "CI"))
        self.assertEqual(check.case_live_trigger_reason(env={check.CASE_LIVE_ENV: "1"}, changed=[]),
                         (True, f"{check.CASE_LIVE_ENV}=1"))
        self.assertEqual(check.case_live_trigger_reason(env={check.CASE_LIVE_ENV: "0"},
                                                        changed=["web/crates/case/src/lib.rs"]),
                         (False, f"{check.CASE_LIVE_ENV}=0"))
        for trigger_path in (
            "Cargo.toml",
            "Cargo.lock",
            ".cargo/config.toml",
            "rust-toolchain.toml",
            "web/Cargo.toml",
            "web/src/shell/router.rs",
            "web/crates/case/src/workspace.rs",
            "renderer/src/lib.rs",
            "web/crates/ui-shared/src/viewport_3d/mod.rs",
            "web/crates/ui-shared/src/viewport_3d.rs",
            "core/crates/mechanical-base/src/lib.rs",
            "core/crates/mechanical/src/lib.rs",
            "cad/core/src/lib.rs",
            "web/crates/worker-host/src/cad_worker.rs",
            "scripts/run-drag-browser.py",
        ):
            with self.subTest(path=trigger_path):
                include, reason = check.case_live_trigger_reason(env={}, changed=[trigger_path])
                self.assertTrue(include)
                self.assertIn(trigger_path, reason)
        include, reason = check.case_live_trigger_reason(
            env={}, changed=["web/crates/parts/src/lib.rs", "web/crates/ui-shared/src/inspector_primitives.rs", "README.md"])
        self.assertFalse(include)
        self.assertIn("no case/renderer/viewport_3d/mechanical/cad", reason)
        with patch.object(check, "_case_live_scope_files", return_value=None):
            include, reason = check.case_live_trigger_reason(env={})
            self.assertTrue(include)
            self.assertIn("fail-closed", reason)

    def test_case_live_git_scoping_handles_initial_commit_renames_branches_and_oserror(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            git_env = {**os.environ, "GIT_AUTHOR_NAME": "Test", "GIT_AUTHOR_EMAIL": "t@example.com",
                       "GIT_COMMITTER_NAME": "Test", "GIT_COMMITTER_EMAIL": "t@example.com"}

            def git(*args):
                subprocess.run(["git", *args], cwd=repo, env=git_env, check=True, capture_output=True, text=True)

            git("init", "-b", "dev")
            case_file = repo / "web/crates/case/src/a.rs"
            case_file.parent.mkdir(parents=True)
            case_file.write_text("pub fn a() {}\n")
            git("add", ".")
            git("commit", "-m", "initial case")
            # Initial commit on dev must be inspected with `--root` so trigger files are seen.
            include, reason = check.case_live_trigger_reason(repo, env={})
            self.assertTrue(include, reason)
            self.assertIn("web/crates/case/src/a.rs", reason)

            # A newer unrelated commit on dev skips when working tree is clean.
            parts = repo / "web/crates/parts/src/b.rs"
            parts.parent.mkdir(parents=True)
            parts.write_text("pub fn b() {}\n")
            git("add", ".")
            git("commit", "-m", "unrelated parts")
            include, _ = check.case_live_trigger_reason(repo, env={})
            self.assertFalse(include)

            # Moving a file OUT of a trigger dir must still report the original trigger path (`--no-renames`).
            moved = repo / "web/crates/parts/src/moved.rs"
            git("mv", "web/crates/case/src/a.rs", "web/crates/parts/src/moved.rs")
            include, reason = check.case_live_trigger_reason(repo, env={})
            self.assertTrue(include, reason)
            self.assertIn("web/crates/case/src/a.rs", reason)
            git("reset", "--hard", "HEAD")

            # Feature branch with an earlier Case commit followed by an unrelated commit still triggers.
            git("checkout", "-b", "feat/case-then-doc")
            case_file.write_text("pub fn a() { let _ = 1; }\n")
            git("add", ".")
            git("commit", "-m", "case edit")
            (repo / "README.md").write_text("notes\n")
            git("add", "README.md")
            git("commit", "-m", "doc follow-up")
            include, reason = check.case_live_trigger_reason(repo, env={})
            self.assertTrue(include, reason)
            self.assertIn("web/crates/case/src/a.rs", reason)

            # Feature branch without any dev/main ref fails closed (includes Case suites).
            git("branch", "-D", "dev")
            include, reason = check.case_live_trigger_reason(repo, env={})
            self.assertTrue(include)
            self.assertIn("fail-closed", reason)

        # OSError launching git must fail closed rather than escaping uncaught.
        with patch.object(check.subprocess, "run", side_effect=OSError("git missing")):
            include, reason = check.case_live_trigger_reason(check.ROOT, env={})
            self.assertTrue(include)
            self.assertIn("fail-closed", reason)

    def test_keep_going_continues_across_browser_and_case_live_steps(self):
        ran = []

        def fake_run_commands(name, commands, env, cwd=check.ROOT, *, state=None, keep_going=False):
            ran.append((name, list(commands), keep_going))
            return 0.1, name != "browser"

        with patch.object(check, "run_commands", side_effect=fake_run_commands):
            code = check._run_plan(
                [("browser", check.browser()), ("case-live", check.CASE_LIVE_SUITES)],
                keep_going=True,
            )
        self.assertEqual(code, 1)
        self.assertEqual([name for name, _, _ in ran], ["browser", "case-live"])
        self.assertEqual([kg for _, _, kg in ran], [True, True])

    def test_keep_going_runs_every_browser_launch_after_a_failure(self):
        calls = iter([(0, 1)] + [(0, 0)] * (len(check.browser()) - 1))

        def launch(command, env, directory):
            return next(calls)

        with patch.object(check, "check_jobs", return_value=1), \
             patch.object(check, "run_serial", side_effect=launch) as launched:
            _, passed = check.run_browser(check.browser(), {}, check.ROOT, {}, True)
        self.assertFalse(passed)
        self.assertEqual([call.args[0] for call in launched.call_args_list], check.browser())

    def test_run_browser_lane_schedules(self):
        def run_lanes(commands, jobs):
            recorded = []

            def fake_parallel(lanes, _env):
                recorded.append(lanes)
                return 0, True

            with patch.object(check, "check_jobs", return_value=jobs), \
                 patch.object(check, "run_parallel", side_effect=fake_parallel):
                _, passed = check.run_browser(commands, {}, check.ROOT, {"page": "/tmp/page.wasm"}, False)
                self.assertTrue(passed)
            self.assertEqual(len(recorded), 1)
            return recorded[0]

        base6 = run_lanes(check.browser(), 6)
        self.assertEqual(len(base6), 5)
        self.assertEqual(base6[0][0][0], check.DRAG_SUITE)
        self.assertEqual(base6[1][0][0], check.COLLISION_SUITE)
        self.assertEqual(len(base6[2]), 2 + len(check.PROVIDER_CHECKS))
        self.assertEqual(base6[2][0][0], check.CAD_BROWSER)
        self.assertEqual(base6[3][0][0], [*check.PAGE_SUITE, "--test-binary", "/tmp/page.wasm"])
        self.assertEqual(base6[3][0][2]["BOARDSTUDIO_CHECK_JOBS"], "2")
        self.assertEqual(base6[4][0][0], check.RENDERER_WASM)

        full6 = run_lanes(check.browser(include_case_live=True), 6)
        self.assertEqual(len(full6), 8)
        self.assertEqual(full6[0][0][0], check.DRAG_SUITE)
        self.assertEqual(full6[1][0][0], check.COLLISION_SUITE)
        self.assertEqual(full6[2][0][0], check.CASE_LIVE_SUITE)
        self.assertEqual(full6[3][0][0], check.CASE_PLACEMENT_SUITE)
        self.assertEqual(full6[4][0][0], check.CASE_GASKET_SUITE)
        self.assertEqual(full6[5][0][0], check.CAD_BROWSER)
        self.assertEqual(full6[6][0][0], [*check.PAGE_SUITE, "--test-binary", "/tmp/page.wasm"])
        self.assertEqual(full6[6][0][2]["BOARDSTUDIO_CHECK_JOBS"], "1")
        self.assertEqual(full6[7][0][0], check.RENDERER_WASM)

        # Narrow machines never drop case-live/case-placement when included.
        full2 = run_lanes(check.browser(include_case_live=True), 2)
        self.assertEqual(len(full2), 8)
        self.assertEqual([lane[0][0] for lane in full2[:5]],
                         [check.DRAG_SUITE, check.COLLISION_SUITE, check.CASE_LIVE_SUITE, check.CASE_PLACEMENT_SUITE, check.CASE_GASKET_SUITE])
        self.assertEqual(full2[6][0][2]["BOARDSTUDIO_CHECK_JOBS"], "1")

        # Explicit case-live step runs both suites in parallel.
        case_live_lanes = run_lanes(check.STEPS["case-live"][1], 6)
        self.assertEqual([lane[0][0] for lane in case_live_lanes],
                         [check.CASE_LIVE_SUITE, check.CASE_PLACEMENT_SUITE, check.CASE_GASKET_SUITE])

        # Explicit drag-smoke dispatches through run_commands -> run_browser -> 4 parallel lanes.
        recorded_drag = []
        with patch.object(check, "check_jobs", return_value=6), \
             patch.object(check, "run_parallel", side_effect=lambda lanes, _env: (recorded_drag.append(lanes), (0, True))[1]):
            self.assertEqual(check._run_plan([("drag-smoke", check.STEPS["drag-smoke"][1])]), 0)
        self.assertEqual(len(recorded_drag), 1)
        self.assertEqual([lane[0][0] for lane in recorded_drag[0]],
                         [check.DRAG_SUITE, check.COLLISION_SUITE, check.CASE_LIVE_SUITE, check.CASE_PLACEMENT_SUITE, check.CASE_GASKET_SUITE])

        page3 = run_lanes([check.PAGE_SUITE], 3)
        self.assertEqual(len(page3), 1)
        self.assertEqual(page3[0][0][0], [*check.PAGE_SUITE, "--test-binary", "/tmp/page.wasm"])
        self.assertEqual(page3[0][0][2]["BOARDSTUDIO_CHECK_JOBS"], "2")

    def test_native_baseline_sees_captured_workspace_output(self):
        plan = [("test", check.CARGO_TESTS)]

        def cargo(command, env, cwd, *, captured):
            captured.append((command, "workspace output"))
            return 0, 0

        with patch.object(check, "run_serial", side_effect=cargo), \
             patch.object(check.check_native_tests, "verify", return_value=(True, True)) as verify:
            self.assertEqual(check._run_plan(plan, True), 0)
            verify.assert_called_once_with(["workspace output"], full=True, update=True,
                                           baseline_path=check.check_native_tests.BASELINE)
            verify.return_value = False, False
            self.assertEqual(check._run_plan(plan), 1)
            self.assertEqual(check._run_plan([], True), 1)

    def test_overlap_passes_one_jobserver_and_separate_lint_target(self):
        names = ["repo", "tooling", "build", "lint", "test"]
        group = [(name, check.STEPS[name][1]) for name in names]
        with patch.dict(os.environ, {"MAKEFLAGS": ""}), \
             patch.object(check.os, "cpu_count", return_value=16), \
             patch.object(check, "run_parallel", return_value=(0, True)) as parallel:
            os.environ.pop("RUST_TEST_THREADS", None)
            os.environ.pop("NEXTEST_TEST_THREADS", None)
            self.assertEqual(check.run_overlapped_steps(group, True), (0, True))
        batch = [lane[0] for lane in parallel.call_args.args[0]]
        self.assertEqual([command[2] for command, _, _ in batch], names)
        self.assertIn("--update-native-baseline", batch[-1][0])
        flags = {env["MAKEFLAGS"] for _, _, env in batch}
        self.assertEqual(len(flags), 1)
        self.assertIn("--jobserver-auth=fifo:", flags.pop())
        self.assertEqual(batch[3][2]["CARGO_TARGET_DIR"], str(check.ROOT / "target/lint"))
        self.assertEqual(batch[4][2]["NEXTEST_TEST_THREADS"], "6")
        self.assertEqual(batch[4][2]["RUST_TEST_THREADS"], "6")

    def test_overlap_runs_css_first_for_a_contiguous_full_plan(self):
        names = ["repo", "tooling", "build", "lint", "test"]
        plan = [(name, check.STEPS[name][1]) for name in names]
        events = []

        def css(command, *_):
            events.append(command)
            return 0, 0

        def overlap(group, _, **_kwargs):
            events.append(group)
            return 0, True

        with patch.dict(os.environ, {"CI": ""}), patch.object(check.os, "cpu_count", return_value=8), \
             patch.object(check, "check_jobs", return_value=6), \
             patch.object(importlib.import_module("build-web"), "page_tools", return_value=True), \
             patch.object(check, "test_css_command", return_value=["tailwind"]), \
             patch.object(check, "run_serial", side_effect=css), \
             patch.object(check, "run_overlapped_steps", side_effect=overlap):
            self.assertEqual(check._run_plan(plan), 0)
            self.assertEqual(events, [["tailwind"], plan])
            self.assertEqual(check.overlap_span(plan[2:]), (0, 3))
            self.assertIsNone(check.overlap_span(plan[:2]))
            self.assertIsNone(check.overlap_span([*plan[:2], ("build", []), *plan[3:]]))
            with patch.dict(os.environ, {"CI": "1"}):
                self.assertIsNone(check.overlap_span(plan))

    def test_overlap_chains_browser_onto_build_lane_in_full_plan(self):
        names = ["repo", "tooling", "build", "lint", "test", "browser"]
        plan = [(name, check.STEPS[name][1]) for name in names]
        with patch.dict(os.environ, {"CI": "", "MAKEFLAGS": ""}), \
             patch.object(check.os, "cpu_count", return_value=8), \
             patch.object(check, "check_jobs", return_value=6), \
             patch.object(importlib.import_module("build-web"), "page_tools", return_value=True), \
             patch.object(check, "run_parallel", return_value=(0, True)) as parallel:
            self.assertEqual(check.overlap_span(plan), (0, 6))
            self.assertEqual(check.run_overlapped_steps(plan, False, keep_going=True), (0, True))
        batch = [lane[0] for lane in parallel.call_args.args[0]]
        self.assertEqual([cmd[2:] for cmd, _, _ in batch], [
            ["repo"], ["tooling"], ["build", "browser", "--keep-going"], ["lint"], ["test"],
        ])
        self.assertEqual(batch[2][2][check.CASE_LIVE_ENV], "0")

        plan_with_case = [*plan[:-1], ("browser", check.browser(include_case_live=True))]
        with patch.dict(os.environ, {"CI": "", "MAKEFLAGS": ""}), \
             patch.object(check.os, "cpu_count", return_value=8), \
             patch.object(check, "check_jobs", return_value=6), \
             patch.object(importlib.import_module("build-web"), "page_tools", return_value=True), \
             patch.object(check, "run_parallel", return_value=(0, True)) as parallel_case:
            self.assertEqual(check.overlap_span(plan_with_case), (0, 6))
            self.assertEqual(check.run_overlapped_steps(plan_with_case, False, keep_going=False), (0, True))
        batch_case = [lane[0] for lane in parallel_case.call_args.args[0]]
        self.assertEqual(batch_case[2][0][2:], ["build", "browser", "--with-case-live"])
        with patch.dict(os.environ, {"CI": "1"}):
            self.assertIsNone(check.overlap_span(plan))

    def test_parallel_native_gate_only_receives_workspace_cargo_output(self):
        commands = check.STEPS["test"][1]

        def capture(batch, env, *, captured):
            captured.extend((command, " ".join(command)) for lane in batch for command, _, _ in lane)
            return 0, True

        with patch.dict(os.environ, {"CI": "1", "APPDIR": "/app",
                                     "MAKEFLAGS": "--jobserver-auth=fifo:/parent/fifo"}), \
             patch.object(check, "check_jobs", return_value=2), \
             patch.object(check, "has_nextest", return_value=False), \
             patch.object(check, "run_parallel", side_effect=capture) as parallel, \
             patch.object(check.check_native_tests, "verify", return_value=(True, False)) as verify:
            self.assertEqual(check._run_plan([("test", commands)]), 0)
            verify.assert_called_once_with(["cargo test --workspace --locked --lib --bins --tests"],
                                           full=True, update=False,
                                           baseline_path=check.check_native_tests.BASELINE)
        lanes = parallel.call_args.args[0]
        # KICAD_PARTS_TEST follows CARGO_TESTS on root `target/` while CAD_TEST runs on `cad/target/`.
        self.assertEqual([[cmd for cmd, _, _ in lane] for lane in lanes],
                         [[*check.CARGO_TESTS, check.KICAD_PARTS_TEST], [check.CAD_TEST]])
        self.assertNotIn("APPDIR", lanes[0][1][2])
        self.assertEqual({env["MAKEFLAGS"] for lane in lanes for _, _, env in lane},
                         {"--jobserver-auth=fifo:/parent/fifo"})

    def test_native_test_command_uses_nextest_when_available_and_falls_back_to_cargo_test(self):
        cmd = check.CARGO_TESTS[0]
        scoped = ["cargo", "test", "--locked", "-p", "boardstudio-cad-worker"]
        with patch.object(check, "has_nextest", return_value=True):
            resolved = check.resolve_native_test_command(cmd)
            self.assertEqual(resolved[:3], ["cargo", "nextest", "run"])
            self.assertIn("--workspace", resolved)
            self.assertNotIn("--no-tests=pass", resolved)
            self.assertTrue(check.is_native_test_command(resolved))
            resolved_scoped = check.resolve_native_test_command(scoped)
            self.assertEqual(resolved_scoped[:3], ["cargo", "nextest", "run"])
            self.assertIn("--no-tests=pass", resolved_scoped)
        with patch.object(check, "has_nextest", return_value=False):
            self.assertEqual(check.resolve_native_test_command(cmd), cmd)
            self.assertEqual(check.resolve_native_test_command(scoped), scoped)
            self.assertTrue(check.is_native_test_command(cmd))

    def test_release_passes_wasm_budget_only_when_env_is_set(self):
        with patch.dict(os.environ, {}, clear=False):
            os.environ.pop("BOARDSTUDIO_MAX_PAGE_WASM_BYTES", None)
            self.assertEqual(check.release_commands(), [["python3", "scripts/build-web.py"]])
        with patch.dict(os.environ, {"BOARDSTUDIO_MAX_PAGE_WASM_BYTES": "12345"}):
            self.assertEqual(check.release_commands(), [
                ["python3", "scripts/build-web.py", "--max-page-wasm-bytes", "12345"],
            ])
    def test_no_raw_launch_flags_code_but_not_comments_or_examples(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "web/crates/a/src"
            src.mkdir(parents=True)
            (src / "clean.rs").write_text("fn main() {}\n")
            (src / "commented.rs").write_text(
                "// launch_virtual_dom stays out of browser tests\n"
                "//! vendored from `icons/*.svg` at some commit\n"
                "/* launch_virtual_dom(\"x\"); */\n"
                "/* open\nlaunch_virtual_dom(\"y\");\nclose */\n"
            )
            examples = root / "web/crates/a/examples"
            examples.mkdir(parents=True)
            (examples / "demo.rs").write_text("launch_virtual_dom();\n")
            with patch.object(check, "ROOT", root):
                self.assertEqual(check.no_raw_launch(), 0)
                (src / "dirty.rs").write_text(
                    "//! vendored from `icons/*.svg` at some commit\n"
                    "fn m() {\n    launch_virtual_dom();\n}\n"
                )
                self.assertEqual(check.no_raw_launch(), 1)

    def test_theme_contrast_gate_covers_all_six_matrices_and_cascade(self):
        ctc = importlib.import_module("check-theme-contrast")
        self.assertEqual(
            set(ctc.MATRICES),
            {
                "original x light",
                "original x dark",
                "shadcn x light",
                "shadcn x dark",
                "aubergine x light",
                "aubergine x dark",
            },
        )
        self.assertIn(("choice-ink", "choice-fill"), ctc.TEXT_PAIRS)
        self.assertIn(("muted-foreground", "field", "card"), ctc.TEXT_PAIRS)
        self.assertIn(("muted-foreground", "field", "background"), ctc.TEXT_PAIRS)
        self.assertEqual(ctc.main(), 0)
        broken = (
            "[data-theme=aubergine][data-appearance=dark]{}\n"
            ":root[data-appearance=dark]{}\n"
            "[data-theme=shadcn][data-appearance=dark]{}\n"
        )
        self.assertTrue(ctc._check_cascade_order(broken))

    def test_invalid_inherited_lock_is_refused_with_only_python(self):
        env = dict(os.environ, BOARDSTUDIO_BUILD_LOCK_FD="2")
        result = subprocess.run(["python3", "scripts/check.py", "repo"], cwd=check.ROOT,
                                env=env, text=True, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("invalid BOARDSTUDIO_BUILD_LOCK_FD", result.stderr)

if __name__ == "__main__":
    unittest.main()
