#!/usr/bin/env python3
"""Run BoardStudio checks. Use --list to see the default and optional steps."""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, wait
from contextlib import contextmanager
import importlib
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import browser_tools
import incremental_cache
import check_native_tests
from tailwind_tools import css_environment, IN_OVERLAP_ENV, TEST_CSS_READY, check_jobs, overlap_jobserver, test_css_command
import wasm_bindgen_tools


PY = "python3"
OVERLAP_MIN_CPUS = 8
OVERLAP_STEPS = frozenset({"build", "lint", "test"})
OVERLAP_OPTIONAL_STEPS = frozenset({"repo", "tooling"})
# One workspace invocation compiles Core once for every crate's tests, including footprints.
CARGO_TESTS: list[list[str]] = [
    ["cargo", "test", "--workspace", "--locked", "--lib", "--bins", "--tests"],
]
# Longest first, so the parallel batch ends with short scripts; the serial scripts run after it.
TOOLING_TESTS = (
    "cad/scripts/test-cad-build.py", "scripts/test-ci-workflow.py",
    "scripts/test-check-quick.py", "scripts/test-check.py", "scripts/test-browser-tools.py",
    "scripts/test-bench-workspaces.py",
    "scripts/test-mutation-check.py", "scripts/test-run-wasm-tests.py",
    "scripts/test-check-reduction.py",
    "scripts/test-stage-ergogen-models.py", "scripts/test-dev-web.py",
    "scripts/test-build-web.py", "scripts/test-build-patched-wasm-bindgen.py",
    "scripts/test-chrome-for-testing.py",
    "scripts/test-check-native-tests.py", "scripts/test-verify-no-node.py",
    "scripts/test-with-build-lock.py",
    "scripts/test-worktree-status.py", "scripts/test-incremental-cache.py",
    "scripts/test-run-drag-browser.py", "scripts/test-run-offline-browser.py",
    "scripts/test-serve-web.py",
    "scripts/ergogen-parity/test_sandbox_entry.py",
    "scripts/ergogen-parity/test_sandbox_output.py",
)
KICAD_PARTS_TEST = [PY, "scripts/test-import-kicad-parts.py"]
CAD_TEST = [PY, "cad/scripts/test-cad.py"]
WASM_PAGE = ["--no-default-features", "--features", "page"]
DRAG_SMOKE = [PY, "scripts/run-drag-browser.py"]
DRAG_SUITE = [*DRAG_SMOKE, "--suite", "drag"]
COLLISION_SUITE = [*DRAG_SMOKE, "--suite", "collision"]
CASE_LIVE_SUITE = [*DRAG_SMOKE, "--suite", "case-live"]
CASE_PLACEMENT_SUITE = [*DRAG_SMOKE, "--suite", "case-placement"]
CASE_GASKET_SUITE = [*DRAG_SMOKE, "--suite", "case-gasket-lifecycle"]
CASE_LIVE_SUITES = [CASE_LIVE_SUITE, CASE_PLACEMENT_SUITE, CASE_GASKET_SUITE]
CASE_LIVE_ENV = "BOARDSTUDIO_CASE_LIVE"
# Paths whose changes automatically trigger `case-live` + `case-placement` in `browser`.
CASE_LIVE_TRIGGER_PREFIXES = (
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/",
    "rust-toolchain.toml",
    "web/Cargo.toml",
    "web/src/",
    "web/crates/case/",
    "renderer/",
    "web/crates/ui-shared/src/viewport_3d",
    "core/crates/mechanical",
    "cad/",
    "web/crates/cad-worker/",
    "web/crates/mechanical-worker/",
    "web/crates/worker-host/",
    "scripts/run-drag-browser.py",
)
CAD_BROWSER = [PY, "cad/scripts/test-cad-browser.py"]
CAD_PROVIDER = [PY, "cad/scripts/test-cad-provider.py"]
OFFLINE_SMOKE = [PY, "scripts/run-offline-browser.py"]
PROVIDER_CHECKS = [
    CAD_PROVIDER,
    [PY, "-B", "scripts/ergogen-parity/test_generate.py", "--source"],
    [PY, "scripts/model-lookup-pilot.py", "--gate"],
]
RENDERER_PROVIDER_FILES = (
    "web/assets/renderer/boardstudio_renderer_wasm.js",
    "web/assets/renderer/boardstudio_renderer_wasm_bg.wasm",
)
CAD_PROVIDER_FILES = (
    "cad/wasm/pkg/boardstudio_cad_wasm.js",
    "cad/wasm/pkg/boardstudio_cad_wasm_bg.wasm",
)
# Two depth-one pages. Each further page costs ~15s of loading, more than
# splitting the larger group with `--max-group-tests` saves (measured 2026-11-19).
PAGE_SUITE = [PY, "scripts/run-wasm-tests.py", "--all", "--depth", "1",
              "--result-json", "web/target/test-results/browser.json"]
PAGE_TEST_BUILD = [PY, "scripts/run-wasm-tests.py", "--build-only"]
PAGE_PACKAGE = "boardstudio-web"
# The renderer crate's own headless-Chrome suite (wasm_bindgen_test targets that
# the page runner never compiles). Kept as an explicit step so job-count lane
# expansion in _browser_lanes can never silently drop it.
RENDERER_WASM = ["wasm-pack", "test", "--headless", "--chrome", "renderer"]
BUILD_LOCK_SCRIPTS = (
    "scripts/build-web.py", "scripts/run-wasm-tests.py", CAD_TEST[1], KICAD_PARTS_TEST[1],
    "scripts/check.py",
    # wasm-pack test compiles Rust under the shared build lock (FD 9), exactly
    # like the other build-like invocations above.
    "wasm-pack",
)


Command = list[str]


def typecheck() -> list[Command]:
    return [["cargo", "check", "-p", "boardstudio-web", "--locked", "--target", "wasm32-unknown-unknown",
             *WASM_PAGE, "--bin", "boardstudio-web"]]


def browser(*, include_case_live: bool = False) -> list[Command]:
    drag = [DRAG_SUITE, COLLISION_SUITE, *(CASE_LIVE_SUITES if include_case_live else ())]
    return [*drag, CAD_BROWSER, OFFLINE_SMOKE, *PROVIDER_CHECKS, PAGE_SUITE, RENDERER_WASM]


def _case_live_scope_files(root: Path) -> list[str] | None:
    """Return changed paths in the current work scope, or None if git state cannot be read.

    Uses NUL-delimited output (`-z`) with rename detection disabled (`--no-renames`) so
    moving a file out of a trigger directory reports its original path, and includes
    `--root` when inspecting `HEAD` so initial commits are covered. Any Git launch error
    or unresolved feature-branch merge-base returns None (fail-closed).
    """
    def git(*args: str, nul: bool = False) -> list[str] | None:
        try:
            done = subprocess.run(["git", *args], cwd=root, capture_output=True, text=True)
        except OSError:
            return None
        if done.returncode != 0:
            return None
        parts = done.stdout.split("\0") if nul else done.stdout.splitlines()
        return [item for item in parts if item]

    branch_lines = git("rev-parse", "--abbrev-ref", "HEAD")
    working = git("diff", "-z", "--no-renames", "--name-only", "HEAD", nul=True)
    untracked = git("ls-files", "-z", "--others", "--exclude-standard", nul=True)
    if branch_lines is None or working is None or untracked is None:
        return None
    files = set(working) | set(untracked)
    branch = branch_lines[0] if branch_lines else "HEAD"
    if branch not in ("dev", "main", "HEAD"):
        merge_base = None
        for ref in ("dev", "origin/dev", "main", "origin/main"):
            base_lines = git("merge-base", "HEAD", ref)
            if base_lines:
                merge_base = base_lines[0]
                break
        if merge_base is None:
            return None
        branch_diff = git("diff", "-z", "--no-renames", "--name-only", merge_base, "HEAD", nul=True)
        if branch_diff is None:
            return None
        files.update(branch_diff)
    else:
        tip = git("diff-tree", "-z", "--no-renames", "--root", "--no-commit-id",
                  "--name-only", "-r", "-m", "--first-parent", "HEAD", nul=True)
        if tip is None:
            return None
        files.update(tip)
    return sorted(files)


def case_live_trigger_reason(
    root: Path = ROOT,
    *,
    force: bool = False,
    env: dict[str, str] | None = None,
    changed: list[str] | None = None,
) -> tuple[bool, str]:
    """Decide explicitly whether `browser` runs `case-live` + `case-placement`, with reason.

    Never silently skips: CI always runs both suites, `--with-case-live` / `BOARDSTUDIO_CASE_LIVE=1`
    forces them, git errors fail closed (include), and local skips are logged with how to run them.
    """
    if force:
        return True, "--with-case-live"
    active_env = os.environ if env is None else env
    if active_env.get("CI"):
        return True, "CI"
    override = active_env.get(CASE_LIVE_ENV)
    if override == "1":
        return True, f"{CASE_LIVE_ENV}=1"
    if override == "0":
        return False, f"{CASE_LIVE_ENV}=0"
    files = _case_live_scope_files(root) if changed is None else changed
    if files is None:
        return True, "git diff unavailable (fail-closed)"
    hits = [path for path in files if path.startswith(CASE_LIVE_TRIGGER_PREFIXES)]
    if hits:
        sample = ", ".join(hits[:3]) + (f" (+{len(hits) - 3} more)" if len(hits) > 3 else "")
        return True, f"changed {sample}"
    return False, "no case/renderer/viewport_3d/mechanical/cad changes in scope"


def release_commands() -> list[Command]:
    # The page-wasm budget is opt-in: only pass it when the env var is set.
    command = [PY, "scripts/build-web.py"]
    budget = os.environ.get("BOARDSTUDIO_MAX_PAGE_WASM_BYTES")
    if budget:
        command += ["--max-page-wasm-bytes", budget]
    return [command]


WEB_WASM_LINT_PACKAGES = (
    "boardstudio-web", "boardstudio-web-host", "boardstudio-web-worker-host",
    "boardstudio-cad-worker", "boardstudio-mechanical-worker", "boardstudio-offline-worker",
    "boardstudio-web-runtime", "boardstudio-web-dom", "boardstudio-web-ui-primitives",
)

# Presentation and renderer crates whose lib/test targets compile cleanly on wasm32
# (their `examples/` use host-only `dioxus_web` fixtures, so they lint with `--lib --tests`).
WEB_WASM_LIB_LINT_PACKAGES = (
    "boardstudio-web-ui-model", "boardstudio-web-ui-shared", "boardstudio-web-catalogue",
    "boardstudio-web-layout-core", "boardstudio-web-layout", "boardstudio-web-parts",
    "boardstudio-web-case", "boardstudio-web-pcb", "boardstudio-web-workspaces",
    "boardstudio-renderer",
)

BROWSER_PREBUILDS = [PAGE_TEST_BUILD]


FMT_CHECK: Command = ["cargo", "fmt", "--all", "--check"]

# `--no-deps` keeps Clippy off the vendored cgmath fork; its lints are audited separately.
LINT: list[list[str]] = [
    FMT_CHECK,
    ["cargo", "clippy", "--profile", "lint", "--workspace", "--locked", "--all-targets", "--no-deps", "--", "-D", "warnings"],
    # Native Clippy compiles non-WASM stubs for browser-gated modules and tests, so all
    # web workspace crates are also linted under an explicit WASM target.
    ["cargo", "clippy", "--profile", "lint", *[arg for pkg in WEB_WASM_LINT_PACKAGES for arg in ("--package", pkg)],
     "--target", "wasm32-unknown-unknown", "--all-targets", "--locked", "--no-deps", "--", "-D", "warnings"],
]

STEPS: dict[str, tuple[bool, list[Command]]] = {
    "repo": (True, [
        [PY, "-B", "scripts/test-check-doc-links.py"],
        [PY, "scripts/check-doc-links.py"],
        [PY, "-B", "scripts/test-check-core-tests.py"],
        [PY, "scripts/check-core-tests.py"],
        [PY, "-B", "scripts/test-check-adr-index.py"],
        [PY, "scripts/check-adr-index.py"],
        [PY, "scripts/check-theme-contrast.py"],
        # Raw launches leak VDOMs across browser tests sharing one document.
        # Examples and web/src/ are exempt; it needs no browser or built site.
        [PY, "scripts/check.py", "no-raw-launch"],
    ]),
    "tooling": (True, [[PY, "-B", "scripts/ergogen-parity/test_generate.py", "--hermetic"],
                       [PY, "-B", "cad/scripts/test-provider-pages.py", "--hermetic"],
                       *[
        [PY, "-B", script]
        for script in TOOLING_TESTS]]),
    # The routine build skips wasm-opt and the optimized Dioxus build; `release` keeps both.
    "build": (True, [[PY, "scripts/build-web.py", "--fast"], *BROWSER_PREBUILDS]),
    "lint": (True, LINT),
    "release": (False, release_commands()),
    "bench-build": (False, [[PY, "scripts/build-web.py", "--bench"]]),
    "test": (True, [*CARGO_TESTS, CAD_TEST, KICAD_PARTS_TEST]),
    "typecheck": (False, typecheck()),
    "browser": (True, browser()),
    "case-live": (False, list(CASE_LIVE_SUITES)),
    "drag-smoke": (False, [DRAG_SMOKE]),
    "security": (False, [[PY, "-B", "scripts/security-audit.test.py"], [PY, "scripts/security-audit.py"]]),
    "deny": (False, [
        ["cargo", "deny", "--locked", "check", "licenses", "bans", "sources"],
        ["cargo", "deny", "--manifest-path", "cad/Cargo.toml", "--config", "cad/deny.toml",
         "--locked", "check", "licenses", "bans", "sources"],
    ]),
    "precommit": (False, typecheck()),
}
DEFAULT = tuple(name for name, (included, _) in STEPS.items() if included)


def is_browser_step(name: str) -> bool:
    return name in ("browser", "case-live", "drag-smoke")


def no_raw_launch() -> int:
    """Fail on raw launch_virtual_dom calls under web/crates/*/src (outside comments)."""
    hits = []
    for path in sorted((ROOT / "web/crates").glob("*/src/**/*.rs")):
        in_block = False
        for lineno, line in enumerate(path.read_text(errors="replace").split("\n"), 1):
            while True:
                if in_block:
                    end = line.find("*/")
                    if end < 0:
                        line = ""
                        break
                    line, in_block = line[end + 2:], False
                    continue
                block, comment = line.find("/*"), line.find("//")
                if block >= 0 and (comment < 0 or block < comment):
                    end = line.find("*/", block + 2)
                    if end < 0:
                        line, in_block = line[:block], True
                        break
                    line = line[:block] + line[end + 2:]
                else:
                    line = line if comment < 0 else line[:comment]
                    break
            if re.search(r"\blaunch_virtual_dom\b", line):
                hits.append(f"{path.relative_to(ROOT)}:{lineno}")
    for hit in hits:
        print(f"{hit}: raw launch_virtual_dom in a workspace crate")
    if hits:
        print(f"check: {len(hits)} raw launch_virtual_dom call(s) "
              "leak VDOMs across browser tests", file=sys.stderr)
        return 1
    print("check: no raw launch_virtual_dom calls under web/crates/*/src")
    return 0


def has_nextest() -> bool:
    return not os.environ.get("BOARDSTUDIO_NO_NEXTEST") and shutil.which("cargo-nextest") is not None


def resolve_native_test_command(command: Command) -> Command:
    if command[:2] == ["cargo", "test"] and has_nextest():
        # Full `--workspace` runs must fail closed if zero tests are discovered;
        # scoped `-p` quick runs allow zero-test crates (e.g., cdylib workers).
        no_tests = ["--no-tests=pass"] if "--workspace" not in command else []
        return [
            "cargo", "nextest", "run", *command[2:],
            *no_tests, "--status-level", "skip", "--show-progress", "none", "--color", "never",
        ]
    return command


def is_native_test_command(command: Command) -> bool:
    return command[:2] == ["cargo", "test"] or command[:3] == ["cargo", "nextest", "run"]



def child_options(command, environment):
    fd = browser_tools._inherited_build_lock()
    env = environment.copy()
    if not any(script in command for script in BUILD_LOCK_SCRIPTS):
        env.pop("BOARDSTUDIO_BUILD_LOCK_FD", None)
    return {"env": env, "pass_fds": () if fd is None else (fd,), "text": True}


def run_serial(command, environment, cwd=ROOT, captured=None, outputs=None):
    print("$ " + shlex.join(command), flush=True)
    started = time.monotonic()
    capture = outputs is not None or captured is not None
    try:
        with css_environment(command, environment) as env:
            result = subprocess.run(command, cwd=cwd, **child_options(command, env),
                                    stdout=subprocess.PIPE if capture else None,
                                    stderr=subprocess.STDOUT if captured is not None else None)
    except OSError as error:
        print(f"check: {error}", file=sys.stderr)
        return time.monotonic() - started, 127
    if captured is not None:
        captured.append((command, result.stdout))
        print(result.stdout, end="", flush=True)
    if outputs is not None:
        outputs.append((command, result.stdout))
    return time.monotonic() - started, result.returncode


def run_parallel(batch, environment, *, captured=None):
    """Run independent command lanes, each in order, and clean up on interruption."""
    started = time.monotonic()
    active = set()
    lock = threading.Lock()
    cancelled = threading.Event()
    own_groups = IN_OVERLAP_ENV not in environment

    def run_lane(lane):
        for command, cwd, env in lane:
            print("$ " + shlex.join(command), flush=True)
            command_started = time.monotonic()
            with lock:
                if cancelled.is_set():
                    return False
                try:
                    process = subprocess.Popen(command, cwd=cwd, **child_options(command, env),
                                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                               start_new_session=own_groups)
                except OSError as error:
                    print(f"check: {error}", file=sys.stderr)
                    return False
                active.add(process)
            with process.stdout:
                output = process.stdout.read()
            # Keep the process group ID reserved until both the process and output are done.
            os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOWAIT)
            with lock:
                process.wait()
                active.discard(process)
                if captured is not None:
                    captured.append((command, output))
            elapsed = time.monotonic() - command_started
            if output:
                print(output, end="" if output.endswith("\n") else "\n", flush=True)
            print(f"check: {elapsed:.2f}s {shlex.join(command)}", flush=True)
            if process.returncode:
                print("check: command failed: " + shlex.join(command), file=sys.stderr)
                return False
        return True

    def signal_children(signum):
        with lock:
            for process in active:
                try:
                    if own_groups:
                        os.killpg(process.pid, signum)
                    else:
                        process.send_signal(signum)
                except ProcessLookupError:
                    pass

    with ThreadPoolExecutor(max_workers=check_jobs()) as pool:
        futures = [pool.submit(run_lane, lane) for lane in batch]
        try:
            results = [future.result() for future in futures]
        except BaseException:
            cancelled.set()
            signal_children(signal.SIGTERM)
            if wait(futures, timeout=2).not_done:
                signal_children(signal.SIGKILL)
            raise
    return time.monotonic() - started, all(results)


def run_native_tests(environment, cwd, state):
    captured = []
    native_cmds = [resolve_native_test_command(command) for command in CARGO_TESTS]
    with tempfile.TemporaryDirectory(prefix="check-native-") as temporary:
        with overlap_jobserver(Path(temporary), os.cpu_count() or 1) as flags:
            env = dict(environment, MAKEFLAGS=flags)
            half_threads = str(max(2, (os.cpu_count() or 8) // 2))
            env.setdefault("NEXTEST_TEST_THREADS", half_threads)
            env.setdefault("RUST_TEST_THREADS", half_threads)
            kicad_env = env.copy()
            kicad_env.pop("APPDIR", None)  # KiCad must use its system libraries.
            # Run KICAD_PARTS_TEST after CARGO_TESTS in Lane 1 so its `cargo build --example
            # artifact_request` reuses freshly compiled Core without contending on `target/`.
            batch = [
                [*((command, cwd, env) for command in native_cmds), (KICAD_PARTS_TEST, cwd, kicad_env)],
                [(CAD_TEST, cwd, env)],
            ]
            elapsed, passed = run_parallel(batch, env, captured=captured)
    if passed:
        state["native"] = [output for command, output in captured if command in native_cmds]
    return elapsed, passed


def run_commands(name, commands, environment, cwd=ROOT, *, state=None, keep_going=False):
    started = time.monotonic()
    if state is None:
        state = {}
    if name == "tooling" and check_jobs() > 1:
        serial = [cmd for cmd in commands if "scripts/test-serve-web.py" in cmd]
        batch = [[(cmd, cwd, environment)] for cmd in commands if cmd not in serial]
        _, passed = run_parallel(batch, environment)
        serial_passed = [run_serial(cmd, environment, cwd)[1] == 0 for cmd in serial]
        return time.monotonic() - started, passed and all(serial_passed)
    if (name == "build" and check_jobs() > 1 and commands == STEPS["build"][1]):
        if not state.get("css") and environment.get(TEST_CSS_READY) != "1":
            css = test_css_command()
            _, code = run_serial(css, environment, cwd / "web")
            if code:
                print("check: command failed: " + shlex.join(css), file=sys.stderr)
                return time.monotonic() - started, False
            state["css"] = True
            environment[TEST_CSS_READY] = "1"
        web_env = dict(environment, **{TEST_CSS_READY: "1", IN_OVERLAP_ENV: "1"})
        browser_env = dict(environment, **{TEST_CSS_READY: "1"})
        # The provider/page build and browser prebuilds use disjoint Cargo targets.
        with ThreadPoolExecutor(max_workers=2) as pool:
            web = pool.submit(run_commands, name, commands[:1], web_env, cwd, state=state)
            browser = pool.submit(run_commands, name, commands[1:], browser_env, cwd, state=state)
            web_passed, browser_passed = web.result()[1], browser.result()[1]
            passed = web_passed and browser_passed
        if passed:
            environment[TEST_CSS_READY] = "1"
        return time.monotonic() - started, passed
    if is_browser_step(name):
        return run_browser(commands, environment, cwd, state, keep_going)
    if name == "lint" and check_jobs() > 1 and FMT_CHECK in commands and len(commands) > 1:
        clippy_cmds = [cmd for cmd in commands if cmd != FMT_CHECK]
        batch = [[(FMT_CHECK, cwd, environment)], [(cmd, cwd, environment) for cmd in clippy_cmds]]
        return run_parallel(batch, environment)
    if name == "test" and commands == STEPS["test"][1] and check_jobs() > 1:
        return run_native_tests(environment, cwd, state)

    passed = True
    for command in commands:
        output = []
        capture = None
        if command == PAGE_TEST_BUILD:
            _, code = run_serial(command, environment, cwd, outputs=output)
            if not code:
                state["page"] = output[0][1].strip()
        else:
            effective = resolve_native_test_command(command) if name == "test" else command
            if is_native_test_command(effective) and name == "test":
                capture = []
            _, code = run_serial(effective, environment, cwd, captured=capture)
            if capture and not code:
                state.setdefault("native", []).extend(text for _, text in capture)
            if not code and ("scripts/build-web.py" in command or name == "test-css"):
                state["css"] = True
                environment[TEST_CSS_READY] = "1"
        if code:
            passed = False
            print("check: command failed: " + shlex.join(command), file=sys.stderr)
            if not keep_going:
                break
    return time.monotonic() - started, passed


def _browser_lanes(commands, environment, cwd, state, keep_going):
    lanes, support_checks = [], []
    for command in commands:
        env = environment
        directory = cwd
        if "scripts/run-wasm-tests.py" in command:
            if command == PAGE_SUITE and state.get("page"):
                command = [*command, "--test-binary", state["page"]]
            spare = check_jobs() - len(lanes)
            env = dict(env, BOARDSTUDIO_CHECK_JOBS=str(max(1, min(2, spare))))
        if command == DRAG_SMOKE and not keep_going and check_jobs() > 2:
            # Every drag suite gets an explicit lane: dropping case-live here
            # silently skipped the case-live tour on wide machines.
            lanes += [[([*command, "--suite", suite], directory, env)]
                      for suite in ("drag", "collision", "case-live", "case-placement",
                                    "case-gasket-lifecycle")]
        elif not keep_going and command in (CAD_BROWSER, OFFLINE_SMOKE, *PROVIDER_CHECKS):
            if not support_checks:
                lanes.append(support_checks)
            support_checks.append((command, directory, env))
        else:
            lanes.append([(command, directory, env)])
    return lanes


def run_browser(commands, environment, cwd, state, keep_going):
    started = time.monotonic()
    failed = False
    lanes = _browser_lanes(commands, environment, cwd, state, keep_going)
    if check_jobs() > 1:
        _, passed = run_parallel(lanes, environment)
        failed |= not passed
    else:
        for command, directory, env in (invocation for lane in lanes for invocation in lane):
            _, code = run_serial(command, env, directory)
            if code and not keep_going:
                return time.monotonic() - started, False
            failed |= bool(code)
    return time.monotonic() - started, not failed


def overlap_span(plan):
    if os.environ.get("CI") or check_jobs() <= 1 or (os.cpu_count() or 1) < OVERLAP_MIN_CPUS:
        return None
    allowed = OVERLAP_STEPS | OVERLAP_OPTIONAL_STEPS
    for start in range(len(plan) - len(OVERLAP_STEPS) + 1):
        names = set()
        end = start
        for name, commands in plan[start:start + len(allowed)]:
            if name in names or name not in allowed or commands != STEPS[name][1]:
                break
            names.add(name)
            end += 1
        if OVERLAP_STEPS <= names:
            # Only the plain Cargo page can reuse CSS while WASM Clippy reads it.
            if importlib.import_module("build-web").page_tools(quiet=True):
                if end < len(plan) and plan[end][0] == "browser" and plan[end][1] in (
                    browser(include_case_live=False),
                    browser(include_case_live=True),
                ):
                    end += 1
                return start, end
            return None
    return None


def run_overlapped_steps(group, update_native_baseline, *, keep_going=False):
    env = os.environ.copy()
    browser_group = next((commands for name, commands in group if name == "browser"), None)
    include_browser = browser_group is not None
    browser_has_case_live = browser_group is not None and CASE_LIVE_SUITE in browser_group
    with tempfile.TemporaryDirectory(prefix="check-compile-") as temporary:
        with overlap_jobserver(Path(temporary), os.cpu_count() or OVERLAP_MIN_CPUS) as flags:
            batch = []
            for name, _ in group:
                if name == "browser":
                    continue
                if name == "build" and include_browser:
                    command = [sys.executable, "scripts/check.py", "build", "browser",
                               *(["--keep-going"] if keep_going else []),
                               *(["--with-case-live"] if browser_has_case_live else [])]
                else:
                    command = [sys.executable, "scripts/check.py", name]
                if name == "test" and update_native_baseline:
                    command.append("--update-native-baseline")
                child_env = dict(env, MAKEFLAGS=flags, **{IN_OVERLAP_ENV: "1"})
                if name == "build" and include_browser and not browser_has_case_live:
                    child_env[CASE_LIVE_ENV] = "0"
                if name == "lint":
                    child_env["CARGO_TARGET_DIR"] = str(ROOT / "target/lint")
                elif name == "test":
                    # `test` runs workspace + CAD test suites concurrently alongside `lint` and
                    # `browser`; giving each runner ~3/8 of cores (6 on 16 cores) prevents 32-process
                    # oversubscription from starving Chrome and tooling while keeping both test
                    # runners near their single-test lower bounds.
                    overlap_threads = str(max(4, (os.cpu_count() or 8) * 3 // 8))
                    child_env.setdefault("NEXTEST_TEST_THREADS", overlap_threads)
                    child_env.setdefault("RUST_TEST_THREADS", overlap_threads)
                batch.append([(command, ROOT, child_env)])
            return run_parallel(batch, env)


def can_overlap_quick(plan) -> bool:
    if os.environ.get("CI") or check_jobs() <= 1 or (os.cpu_count() or 1) < OVERLAP_MIN_CPUS:
        return False
    lane_kinds = set()
    for name, commands in plan:
        if not commands or name == "test-css":
            continue
        if name == "test":
            for cmd in commands:
                lane_kinds.add("cad" if cmd == CAD_TEST else "native")
        else:
            lane_kinds.add(name)
    return len(lane_kinds) > 1


def run_quick_overlapped(plan, update_native_baseline=False, *, keep_going=False, totals=None):
    if totals is None:
        totals = {}
    browser_tools._inherited_build_lock()
    env = os.environ.copy()
    css_ready = IN_OVERLAP_ENV in env
    for name, commands in plan:
        if name == "test-css" and not css_ready:
            print("== test-css", flush=True)
            for cmd in commands:
                elapsed, code = run_serial(cmd, env, ROOT / "web")
                totals["test-css"] = totals.get("test-css", 0) + elapsed
                if code:
                    print("check: command failed: " + shlex.join(cmd), file=sys.stderr)
                    return 1
            css_ready = True
    if css_ready:
        env[TEST_CSS_READY] = "1"

    captured = []
    native_lane: list[tuple[Command, Path, dict]] = []
    cad_lane: list[tuple[Command, Path, dict]] = []
    resolved_native: list[Command] = []
    raw_native: list[Command] = []
    step_labels: list[str] = []

    with tempfile.TemporaryDirectory(prefix="check-quick-") as temporary:
        with overlap_jobserver(Path(temporary), os.cpu_count() or OVERLAP_MIN_CPUS) as flags:
            base_env = dict(env, MAKEFLAGS=flags, **{IN_OVERLAP_ENV: "1"})
            batch: list[list[tuple[Command, Path, dict]]] = []
            for name, commands in plan:
                if name == "test-css" or not commands:
                    continue
                if name == "repo":
                    step_labels.append("repo")
                    batch.append([(cmd, ROOT, base_env) for cmd in commands])
                elif name == "tooling":
                    step_labels.append("tooling")
                    batch.append([([sys.executable, "scripts/check.py", "tooling"], ROOT, base_env)])
                elif name == "lint":
                    step_labels.append("lint")
                    lint_env = dict(base_env, CARGO_TARGET_DIR=str(ROOT / "target/lint"))
                    fmt_cmds = [cmd for cmd in commands if cmd == FMT_CHECK]
                    clippy_cmds = [cmd for cmd in commands if cmd != FMT_CHECK]
                    if fmt_cmds:
                        batch.append([(cmd, ROOT, base_env) for cmd in fmt_cmds])
                    if clippy_cmds:
                        batch.append([(cmd, ROOT, lint_env) for cmd in clippy_cmds])
                elif name == "test":
                    for cmd in commands:
                        if cmd == CAD_TEST:
                            cad_lane.append((cmd, ROOT, base_env))
                        elif cmd == KICAD_PARTS_TEST:
                            kicad_env = base_env.copy()
                            kicad_env.pop("APPDIR", None)  # KiCad must use its system libraries.
                            native_lane.append((cmd, ROOT, kicad_env))
                        else:
                            effective = resolve_native_test_command(cmd)
                            raw_native.append(cmd)
                            if is_native_test_command(effective):
                                resolved_native.append(effective)
                            test_env = base_env.copy()
                            test_env.pop("APPDIR", None)
                            overlap_threads = str(max(4, (os.cpu_count() or 8) * 3 // 8))
                            test_env.setdefault("NEXTEST_TEST_THREADS", overlap_threads)
                            test_env.setdefault("RUST_TEST_THREADS", overlap_threads)
                            native_lane.append((effective, ROOT, test_env))
                elif is_browser_step(name):
                    step_labels.append("browser")
                    browser_env = base_env
                    if wasm_bindgen_tools.DIRECTORY_ENV in browser_env:
                        browser_env = wasm_bindgen_tools.configure(browser_env, ROOT)
                    batch.extend(_browser_lanes(commands, browser_env, ROOT, {}, keep_going))
                else:
                    step_labels.append(name)
                    batch.append([(cmd, ROOT, base_env) for cmd in commands])

            if native_lane:
                # Keep cargo tests ahead of KICAD_PARTS_TEST on root `target/` so there is zero lock stall.
                ordered_native = [item for item in native_lane if item[0] != KICAD_PARTS_TEST] + [
                    item for item in native_lane if item[0] == KICAD_PARTS_TEST
                ]
                step_labels.append("test")
                batch.append(ordered_native)
            if cad_lane:
                step_labels.append("cad-test")
                batch.append(cad_lane)

            group_name = "/".join(dict.fromkeys(step_labels))
            elapsed, passed = run_parallel(batch, env, captured=captured)
            totals[group_name] = elapsed

    if not passed:
        return 1
    baseline_checked = False
    if resolved_native:
        native_outputs = [output for command, output in captured if command in resolved_native]
        if native_outputs:
            passed, written = check_native_tests.verify(
                native_outputs,
                full=all(cmd in raw_native for cmd in CARGO_TESTS),
                update=update_native_baseline,
                baseline_path=check_native_tests.BASELINE,
            )
            baseline_checked |= written
            if not passed:
                print("check: step 'test' failed", file=sys.stderr)
                return 1
    if update_native_baseline and not baseline_checked:
        print("check: no native cargo test ran; the baseline is unchanged", file=sys.stderr)
        return 1
    return 0


def run_plan(plan, update_native_baseline=False, *, keep_going=False, partial=False, overlap_quick=False):
    started = time.monotonic()
    totals = {}
    result = 1
    try:
        if overlap_quick and can_overlap_quick(plan):
            result = run_quick_overlapped(plan, update_native_baseline, keep_going=keep_going, totals=totals)
        else:
            result = _run_plan(plan, update_native_baseline, keep_going=keep_going, totals=totals)
        return result
    except KeyboardInterrupt:
        result = 130
        return result
    except SystemExit as error:
        if isinstance(error.code, int):
            result = error.code
        raise
    except (OSError, RuntimeError, ValueError) as error:
        print(f"check: {error}", file=sys.stderr)
        return result
    finally:
        if IN_OVERLAP_ENV not in os.environ:
            print(json.dumps({
                "steps": [name for name, _ in plan],
                "scope": "full" if not partial and tuple(name for name, _ in plan
                                                          if name != "test-css") == DEFAULT else "selected",
                "exit_code": result,
                "seconds": round(time.monotonic() - started, 3),
                "step_seconds": {name: round(elapsed, 3) for name, elapsed in totals.items()},
            }), flush=True)


def _run_plan(plan, update_native_baseline=False, *, keep_going=False, totals=None):
    if totals is None:
        totals = {}
    browser_tools._inherited_build_lock()
    span = overlap_span(plan)
    state = {"css": IN_OVERLAP_ENV in os.environ}
    baseline_checked = False
    browser_failed = False
    index = 0
    while index < len(plan):
        name, commands = plan[index]
        env = os.environ.copy()
        if state["css"]:
            env[TEST_CSS_READY] = "1"
        if span and index == span[0]:
            print("== test-css", flush=True)
            totals["test-css"], code = run_serial(test_css_command(), env, ROOT / "web")
            if code:
                return 1
            group = plan[index:span[1]]
            group_name = "/".join(name for name, _ in group)
            totals[group_name], passed = run_overlapped_steps(
                group, update_native_baseline, keep_going=keep_going
            )
            if not passed:
                return 1
            state["css"] = True
            baseline_checked |= update_native_baseline
            index = span[1]
            continue
        print(f"== {name}", flush=True)
        if name == "test":
            env.pop("APPDIR", None)  # KiCad must use its system libraries.
            state.pop("native", None)
        if is_browser_step(name):
            if wasm_bindgen_tools.DIRECTORY_ENV in env:
                env = wasm_bindgen_tools.configure(env, ROOT)
        elapsed, passed = run_commands(name, commands, env, ROOT / "web" if name == "test-css" else ROOT,
                                       state=state, keep_going=keep_going and is_browser_step(name))
        totals[name] = totals.get(name, 0) + elapsed
        if passed and (native := state.pop("native", None)):
            passed, written = check_native_tests.verify(
                native, full=all(cmd in commands for cmd in CARGO_TESTS), update=update_native_baseline,
                baseline_path=check_native_tests.BASELINE)
            baseline_checked |= written
        if not passed:
            print(f"check: step '{name}' failed", file=sys.stderr)
            if keep_going and is_browser_step(name):
                browser_failed = True
                index += 1
                continue
            return 1
        index += 1
    if browser_failed:
        return 1
    if update_native_baseline and not baseline_checked:
        print("check: no native cargo test ran; the baseline is unchanged", file=sys.stderr)
        return 1
    return 0


def run(names, update_native_baseline=False, *, keep_going=False, with_case_live=False):
    names = list(names)
    smoke = next((index for index, name in enumerate(names)
                  if name in ("browser", "drag-smoke", "case-live")), None)
    if smoke is not None:
        try:
            browser_tools.locate_chrome()
            browser_tools.locate_chromedriver()
        except browser_tools.MissingBrowserTool as error:
            print(f"check: {error}", file=sys.stderr)
            return 1
        if not set(names[:smoke]).intersection(("build", "release", "bench-build")):
            build = next((name for name in names[smoke:] if name in ("build", "release", "bench-build")), None)
            if build:
                names.remove(build)
            names.insert(smoke, build or "build")
    include_case_live = False
    if "browser" in names and "case-live" not in names:
        include_case_live, reason = case_live_trigger_reason(ROOT, force=with_case_live)
        if IN_OVERLAP_ENV not in os.environ:
            if include_case_live:
                print(f"check: including case-live/case-placement in browser ({reason})", flush=True)
            else:
                print(f"check: skipping case-live/case-placement in browser ({reason}; "
                      "run `python3 scripts/check.py case-live` or pass --with-case-live)", flush=True)
    plan = []
    css_ready = IN_OVERLAP_ENV in os.environ
    for name in names:
        commands = browser(include_case_live=include_case_live) if name == "browser" else STEPS[name][1]
        if name == "build" and "browser" not in names and set(names).intersection(("drag-smoke", "case-live")):
            commands = [command for command in commands if command != PAGE_TEST_BUILD]
        if name == "lint" and not css_ready:
            plan.append(("test-css", [test_css_command()]))
            css_ready = True
        if name in ("build", "release", "bench-build"):
            css_ready = True
        plan.append((name, commands))
    return run_plan(plan, update_native_baseline, keep_going=keep_going)
def quick_lint(selection: "check_quick.Selection") -> list[Command]:
    """Scope Clippy in `check.py quick` to the affected reverse-dependent closure."""
    if selection.full_rust:
        return list(LINT)
    commands: list[Command] = [FMT_CHECK]
    names = sorted(selection.packages)
    if names:
        commands.append([
            "cargo", "clippy", "--profile", "lint",
            *[arg for pkg in names for arg in ("--package", pkg)],
            "--locked", "--all-targets", "--no-deps", "--", "-D", "warnings",
        ])
    wasm_names = [pkg for pkg in WEB_WASM_LINT_PACKAGES if pkg in selection.packages]
    wasm_lib_names = [pkg for pkg in WEB_WASM_LIB_LINT_PACKAGES if pkg in selection.packages]
    if wasm_lib_names:
        # Combine affected `WEB_WASM_LINT_PACKAGES` and presentation/renderer crates into
        # one invocation so `boardstudio-web`'s wasm32 feature pins unify across the batch
        # (avoiding a separate dependency graph rebuild) while skipping host-only examples.
        combined = list(dict.fromkeys([*wasm_names, *wasm_lib_names]))
        commands.append([
            "cargo", "clippy", "--profile", "lint",
            *[arg for pkg in combined for arg in ("--package", pkg)],
            "--target", "wasm32-unknown-unknown", "--lib", "--bins", "--tests", "--locked", "--no-deps",
            "--", "-D", "warnings",
        ])
    elif wasm_names:
        commands.append([
            "cargo", "clippy", "--profile", "lint",
            *[arg for pkg in wasm_names for arg in ("--package", pkg)],
            "--target", "wasm32-unknown-unknown", "--all-targets", "--locked", "--no-deps",
            "--", "-D", "warnings",
        ])
    return commands


def quick_plan(selection: "check_quick.Selection", packages: "dict[str, check_quick.Package]") -> list[tuple[str, list[Command]]]:
    """Run affected checks and required test assets, without the packaged frontend build."""
    plan: list[tuple[str, list[Command]]] = [("repo", STEPS["repo"][1])]
    if selection.tooling:
        plan.append(("tooling", STEPS["tooling"][1]))
    if selection.rust:
        # Scoped WASM Clippy checks affected `WEB_WASM_LINT_PACKAGES` crates under
        # `--target wasm32-unknown-unknown --all-targets`, subsuming `typecheck()` whenever
        # `boardstudio-web` is affected.
        plan += [("test-css", [test_css_command()]), ("lint", quick_lint(selection))]
        if selection.full_rust:
            native = list(CARGO_TESTS)
        else:
            names = sorted(selection.packages)
            native = [["cargo", "test", "--locked", *[part for name in names for part in ("-p", name)]]] if names else []
        plan.append(("test", native))
        if selection.full_rust:
            # Quick deliberately skips checks requiring a packaged site.
            commands = [command for command in browser() if command[:2] != DRAG_SMOKE]
        else:
            migrated = []
            if "boardstudio-web-host" in selection.packages:
                migrated += [
                    "web/src/page_suite_tests/constraint_depth_tests.rs",
                    "web/src/page_suite_tests/storage_lifetime_tests.rs",
                    "web/src/page_suite_tests/renderer_host_tests.rs",
                ]
            if "boardstudio-web-worker-host" in selection.packages:
                migrated += [
                    "web/src/page_suite_tests/cad_worker_generated_analysis_tests.rs",
                    "web/src/page_suite_tests/cad_worker_keycaps_tests.rs",
                    "web/src/page_suite_tests/cad_worker_qualification_tests.rs",
                ]
            if "boardstudio-renderer" in selection.packages:
                # Renderer edits touch no web/src file, so without this the
                # scoped quick run would schedule zero browser tests.
                migrated += [
                    "web/src/page_suite_tests/renderer_host_tests.rs",
                ]
            if "boardstudio-web-layout" in selection.packages:
                migrated += [
                    "web/src/page_suite_tests/layout/mod.rs",
                ]
            files = sorted(set(selection.page_files) | set(migrated))
            commands = []
            if files:
                commands.append([PY, "scripts/run-wasm-tests.py", "--files", *files,
                                 "--depth", "1",
                                 "--result-json", "web/target/test-results/browser-quick.json"])
            if "boardstudio-renderer" in selection.packages:
                commands.append(RENDERER_WASM)
        if commands:
            plan.append(("browser", commands))
    if selection.cad:
        plan.append(("test", [CAD_TEST]))
    if selection.kicad_parts:
        plan.append(("test", [KICAD_PARTS_TEST]))
    return plan


def missing_runtime_providers(plan, root: Path = ROOT) -> list[str]:
    """Return missing staged runtime providers required by commands in `plan`."""
    if any(name == "build" for name, _ in plan):
        return []
    required: list[str] = []
    need_renderer = False
    need_cad = False
    for _name, commands in plan:
        for cmd in commands:
            if "scripts/run-wasm-tests.py" in cmd:
                need_renderer = True
            if cmd in (CAD_BROWSER, CAD_PROVIDER):
                need_cad = True
    if need_renderer:
        required.extend(RENDERER_PROVIDER_FILES)
    if need_cad:
        required.extend(CAD_PROVIDER_FILES)
    return sorted(rel for rel in set(required) if not (root / rel).is_file())


def quick(files: list[str] | None, update_native_baseline: bool = False,
          *, keep_going: bool = False, base: str | None = None) -> int:
    import check_quick

    chosen = files if files else check_quick.changed_files(ROOT, base=base)
    packages = check_quick.workspace_packages(ROOT)
    selection = check_quick.select(chosen, packages)
    print(f"quick: {len(chosen)} changed file(s)")
    for note in selection.notes:
        print(f"quick: {note}")
    for path in selection.unplaced:
        print(f"quick: {path}: not mapped to a crate, so every Rust check applies")
    plan = quick_plan(selection, packages)
    missing = missing_runtime_providers(plan, ROOT)
    if missing:
        print(
            "check: missing runtime provider(s): "
            + ", ".join(missing)
            + "; run python3 scripts/build-web.py --providers-only --fast first",
            file=sys.stderr,
        )
        return 1
    print("quick: running " + ", ".join(dict.fromkeys(name for name, _ in plan)))
    return run_plan(plan, update_native_baseline, keep_going=keep_going, overlap_quick=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("steps", nargs="*", metavar="STEP", help="steps to run (default: the full check)")
    parser.add_argument("--list", action="store_true", help="print every step and its commands")
    parser.add_argument("--files", nargs="+", metavar="FILE",
                        help="with `quick`: the changed files, instead of the git diff against --base/dev/main")
    parser.add_argument("--base", metavar="REF",
                        help="with `quick`: base ref for git diff (defaults to dev on feature branches, else main)")
    parser.add_argument("--keep-going", action="store_true",
                        help="in `browser`/`case-live`: continue independent browser launches after a failure "
                        "and exit nonzero if any launch failed")
    parser.add_argument("--with-case-live", action="store_true",
                        help="always include `case-live` and `case-placement` in the `browser` step "
                        "(overrides diff scoping)")
    parser.add_argument("--update-native-baseline", action="store_true",
                        help="after the native tests pass, record the executed test names in "
                        "scripts/check-native-tests-baseline.json (for tests removed or renamed on purpose)")
    args = parser.parse_args(argv)
    if args.keep_going:
        if args.list:
            parser.error("--keep-going cannot be combined with --list")
        effective_steps = args.steps or list(DEFAULT)
        if effective_steps != ["quick"] and not any(is_browser_step(step) for step in effective_steps):
            parser.error("--keep-going applies to the `browser`/`case-live` step (or `quick`, or a full check)")
    if args.with_case_live:
        if args.list:
            parser.error("--with-case-live cannot be combined with --list")
        effective_steps = args.steps or list(DEFAULT)
        if "browser" not in effective_steps:
            parser.error("--with-case-live applies to the `browser` step (or a full check)")
    if args.update_native_baseline and args.steps and args.steps != ["quick"] and "test" not in args.steps:
        parser.error("--update-native-baseline applies to the `test` step (or `quick`, or a full check)")
    if args.files and args.steps != ["quick"]:
        parser.error("--files applies to `quick` only")
    if args.base and args.steps != ["quick"]:
        parser.error("--base applies to `quick` only")
    if args.base and args.files:
        parser.error("--base cannot be combined with --files")
    unknown = [name for name in args.steps if name not in STEPS]
    if args.steps not in (["quick"], ["no-raw-launch"]) and unknown:
        parser.error(f"unknown step(s): {', '.join(unknown)}; choose from {', '.join(STEPS)}")
    if not args.list:
        browser_tools._inherited_build_lock()
    heavy = {"quick", "build", "lint", "test", "release", "bench-build", "browser", "case-live", "drag-smoke"}
    if not args.list and (not args.steps or heavy.intersection(args.steps)):
        with incremental_cache.build_budget():
            return execute(args)
    return execute(args)


def execute(args):
    if args.steps == ["quick"]:
        return quick(args.files, args.update_native_baseline, keep_going=args.keep_going, base=args.base)
    if args.steps == ["no-raw-launch"]:
        return no_raw_launch()
    if args.list:
        for name, (included, commands) in STEPS.items():
            print(f"{name}{'*' if included else ''}")
            for command in commands:
                print("  " + shlex.join(command))
        print("quick  (changed files only; see `check.py quick`)")
        print("no-raw-launch  (single static check; see the `repo` step)")
        return 0
    return run(args.steps or list(DEFAULT), args.update_native_baseline,
               keep_going=args.keep_going, with_case_live=args.with_case_live)

def stop_on_sigterm(signum, _frame):
    raise SystemExit(128 + signum)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, stop_on_sigterm)
    raise SystemExit(main())
