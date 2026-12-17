#!/usr/bin/env python3
"""Run the headless-Chrome `#[wasm_bindgen_test]` suite (the tests native `cargo test` never compiles).

  run-wasm-tests.py --files web/src/shell/foo.rs ...          run only the modules those files define
  run-wasm-tests.py --all                                     run everything

Known failures (scripts/wasm-known-failures.json) are executed but do not fail the
run; a known failure that now passes is reported so the entry can be removed.

wasm-bindgen-test-runner accepts a single FILTER, so each module filter is one runner invocation.
Override the runner with BOARDSTUDIO_WASM_TEST_COMMAND (shell-split; the filter, if any, is appended).
Set BOARDSTUDIO_WASM_BINDGEN_DIR to select the locked wasm-bindgen tool pair.
"""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, nullcontext
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import browser_tools
import wasm_bindgen_tools
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
import cargo_json  # noqa: E402
from tailwind_tools import css_environment, TEST_CSS_READY, check_jobs, test_css_command  # noqa: E402
KNOWN_FAILURES = Path(__file__).with_name("wasm-known-failures.json")
# Every `--list` ID the runner reports is compared with this baseline (recorded with
# `--update-baseline`): a baselined test that stops being listed fails the run unless its
# removal is allowlisted with a reason, so deleted WASM tests cannot vanish silently.
BASELINE = Path(__file__).with_name("wasm-tests-baseline.json")
RUNNER_ENV = "BOARDSTUDIO_WASM_TEST_COMMAND"
# Share the profile and target directory with the browser crate tests. Test-support and
# dev-dependency features give this build a different graph from the packaged page.
PAGE_BUILD = ["cargo", "test", "--no-run", "--target", "wasm32-unknown-unknown", "--locked",
              "--profile", "wasm-check", "--no-default-features", "--features", "page,boardstudio-web-host/test-support",
              "-p", "boardstudio-web", "--bin", "boardstudio-web", "--message-format=json"]
PAGE_ARTIFACT = "BOARDSTUDIO_PAGE_TEST_ARTIFACT"
CHROME_BIN_ENV = "CHROME_BIN"
WEBDRIVER_CONFIG_ENV = "WASM_BINDGEN_TEST_WEBDRIVER_JSON"
TEST_LINE = re.compile(r"^test (\S+) \.\.\. (ok|FAILED|FAIL)\b", re.M)
INVOKED_LINE = re.compile(r"^\s*Invoking test: (\S+)", re.M)
RENDERER_PROVIDER_FILES = (
    "web/assets/renderer/boardstudio_renderer_wasm.js",
    "web/assets/renderer/boardstudio_renderer_wasm_bg.wasm",
)
class RunnerError(RuntimeError):
    pass


def require_renderer_provider(root=ROOT):
    root = Path(root)
    for rel in RENDERER_PROVIDER_FILES:
        if not (root / rel).is_file():
            raise RunnerError(
                f"{rel} is missing; run python3 scripts/build-web.py --providers-only --fast first"
            )



PATH_ATTR = re.compile(r'#\[\s*path\s*=\s*"([^"]+)"\s*\]\s*mod\s+(\w+)\s*;')


def path_attr_modules(root):
    """Map `#[path]` modules under web/src to their declaring file and module name.

    `--files` selects tests by module path, so a file included through
    `#[path]` must resolve to its declaring module's filter prefix. The
    page suite's `#[path]` modules are unconditional, so a direct scan
    replaces the former module-tree walk.
    """
    found = {}
    root = Path(root).resolve()
    for source in sorted((root / "web/src").rglob("*.rs")):
        for attribute, name in PATH_ATTR.findall(source.read_text(errors="replace")):
            target = (source.parent / attribute).resolve()
            if target.is_file():
                found[target.relative_to(root).as_posix()] = (
                    source.relative_to(root).as_posix(), name)
    return found


def module_filter(path, path_modules=None):
    """Map a repo-relative web/src/**.rs path to a test-name prefix filter ('' means every test)."""
    path = path.replace("\\", "/")
    if not path.startswith("web/src/") or not path.endswith(".rs"):
        raise RunnerError(f"not a web/src Rust file: {path}")
    if path_modules and path in path_modules:
        declarer, name = path_modules[path]
        return module_filter(declarer, path_modules) + f"{name}::"
    parts = path[len("web/src/"):-len(".rs")].split("/")
    if parts[-1] in ("mod", "main", "lib"):
        parts.pop()
    return "".join(f"{part}::" for part in parts)


def wasm_bindgen_dir(root=ROOT):
    try:
        return wasm_bindgen_tools.find_pair(root)
    except (OSError, ValueError) as error:
        raise RunnerError(str(error)) from error


def runner_environment(root=ROOT):
    browser_tools.prune_stale_browser_tmp()
    env = os.environ.copy()
    env.setdefault("WASM_BINDGEN_TEST_TIMEOUT", "120")
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "false")
    try:
        env = browser_tools.browser_env(env, CHROMEDRIVER=browser_tools.locate_chromedriver(env))
    except browser_tools.MissingBrowserTool as error:
        raise RunnerError(str(error)) from error
    directory = str(wasm_bindgen_dir(root))
    env[wasm_bindgen_tools.DIRECTORY_ENV] = directory
    env["PATH"] = directory + os.pathsep + env.get("PATH", "")
    print(f"run-wasm-tests: Chrome {env['CHROME_BIN']}; driver {env['CHROMEDRIVER']}; "
          f"wasm-bindgen {directory}", file=sys.stderr)
    return env


def build_page_test(root, env):
    fd = browser_tools._inherited_build_lock()
    if env.get(TEST_CSS_READY) != "1" and (root / "web/tailwind.css").is_file():
        command = test_css_command()
        with css_environment(command, env) as css_env:
            subprocess.run(command, cwd=root / "web", env=css_env, check=True, stdout=sys.stderr,
                           pass_fds=() if fd is None else (fd,))
    build_env = wasm_bindgen_tools.test_build_env(env, root)
    try:
        result = subprocess.run(PAGE_BUILD, cwd=root, env=build_env, text=True,
                                stdout=subprocess.PIPE, pass_fds=() if fd is None else (fd,))
    except OSError as error:
        raise RunnerError(f"could not build the page test: {error}") from error
    artifacts = [root / executable for message in cargo_json.messages(result.stdout, sys.stderr)
                 if (executable := cargo_json.wasm_executable(message, kind="bin", name="boardstudio-web", test=True))
                 and Path(message["manifest_path"]) == root / "web/Cargo.toml"]
    if result.returncode:
        raise RunnerError(f"page test build exited {result.returncode}")
    if len(artifacts) != 1 or not artifacts[0].is_file():
        raise RunnerError("expected one existing page test wasm artifact from Cargo")
    return artifacts[0]


def run_page_runner(args, env, root):
    override = os.environ.get(RUNNER_ENV)
    fd = browser_tools._inherited_build_lock()
    if override:
        command = shlex.split(override)
        return subprocess.run([*command, *args], cwd=root, env=env, text=True, capture_output=True,
                              pass_fds=() if fd is None else (fd,))
    command = [wasm_bindgen_tools.TEST_RUNNER, env[PAGE_ARTIFACT]]
    # wasm-pack launched from the page package. The runner serves its relative assets here.
    cwd = Path(root) / "web"
    with TemporaryDirectory(prefix="bs-wt-", dir=browser_tools.session_tmpdir_root("bs-wt-")) as tmpdir:
        run_env = dict(env, RAYON_NUM_THREADS="1", TMPDIR=tmpdir)
        return subprocess.run([*command, *args], cwd=cwd, env=run_env, text=True, capture_output=True,
                              pass_fds=() if fd is None else (fd,))


@contextmanager
def desktop_webdriver_config(env, root=ROOT):
    env = env.copy()
    supplied = env.get(WEBDRIVER_CONFIG_ENV)
    root = Path(root)
    path = Path(supplied) if supplied else next(
        (path for path in (root / "web/webdriver.json", root / "webdriver.json") if path.is_file()), None)
    try:
        config = json.loads(path.read_text()) if path else {}
        options = config.setdefault("goog:chromeOptions", {})
        chrome = env[CHROME_BIN_ENV]
        if supplied and options.get("binary") and Path(options["binary"]).resolve() != Path(chrome).resolve():
            raise RunnerError("caller WebDriver browser conflicts with selected Chrome")
        options["binary"] = chrome
        args = options.setdefault("args", [])
        if not supplied and not any(arg.startswith("--window-size=") for arg in args):
            args.append("--window-size=1280,900")
        config.setdefault("pageLoadStrategy", "eager")
    except (OSError, ValueError, AttributeError, TypeError) as error:
        raise RunnerError(f"invalid WebDriver config: {error}") from error
    with TemporaryDirectory(prefix="bs-wasm-", dir=browser_tools.shallow_browser_tmpdir()) as temporary:
        config_path = Path(temporary) / "webdriver.json"
        config_path.write_text(json.dumps(config))
        env[WEBDRIVER_CONFIG_ENV] = str(config_path)
        yield env


def list_wasm_tests(env, root):
    result = run_page_runner(["--list"], env, root)
    output = result.stdout + result.stderr
    names = re.findall(r"^(\S+): test$", output, re.M)
    if result.returncode or not names:
        raise RunnerError(f"could not list WASM tests (exit {result.returncode}):\n{output}")
    if len(set(names)) != len(names):
        raise RunnerError("duplicate test names in WASM listing")
    return sorted(names)


def cached_wasm_tests(env, root, custom):
    if custom:
        return list_wasm_tests(env, root)
    cache = root / "target/wasm-tests/page-test-list.json"
    with Path(env[PAGE_ARTIFACT]).open("rb") as artifact:
        digest = hashlib.file_digest(artifact, "sha256").hexdigest()
    if cache.is_file():
        try:
            saved = json.loads(cache.read_text())
            if (saved.get("sha256") == digest and isinstance(saved.get("names"), list)
                    and saved["names"] and all(isinstance(name, str) and name for name in saved["names"])
                    and saved["names"] == sorted(set(saved["names"]))):
                return saved["names"]
        except (ValueError, OSError, AttributeError):
            pass
    names = list_wasm_tests(env, root)
    cache.parent.mkdir(parents=True, exist_ok=True)
    cache.write_text(json.dumps({"sha256": digest, "names": names}))
    return names


def load_wasm_baseline(path: Path) -> tuple[list[str], dict[str, str]]:
    """Committed WASM test IDs plus removals allowlisted with a reason.

    `removed` mirrors scripts/wasm-known-failures.json: [{"test": <id>, "reason": <why>}].
    """
    try:
        data = json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise RunnerError(f"unreadable WASM test baseline {path}: {error}") from error
    tests = data.get("tests") if isinstance(data, dict) else None
    removed = data.get("removed", []) if isinstance(data, dict) else None
    valid = (
        isinstance(tests, list) and all(isinstance(name, str) and name for name in tests)
        and isinstance(removed, list) and all(
            isinstance(entry, dict) and isinstance(entry.get("test"), str) and entry.get("test")
            and isinstance(entry.get("reason"), str) and entry.get("reason")
            for entry in removed)
    )
    if not valid:
        raise RunnerError(f"{path}: expected {{\"tests\": [<id>], \"removed\": [{{\"test\", \"reason\"}}]}}")
    return sorted(set(tests)), {entry["test"]: entry["reason"] for entry in removed}


def write_wasm_baseline(names: list[str], removed: dict[str, str], path: Path) -> None:
    kept = [{"test": test, "reason": removed[test]} for test in sorted(removed)]
    path.write_text(json.dumps({"tests": sorted(names), "removed": kept}, indent=2) + "\n")


def verify_listing(names: list[str], *, update: bool, baseline_path: Path) -> list[str]:
    """Compare the runner's `--list` output with the committed baseline.

    The listing is always complete (`--files` only scopes which groups run), so every
    invocation enforces the full ID set. With update=True the listing is recorded instead.
    """
    listed = set(names)
    if update:
        try:
            _, removed = load_wasm_baseline(baseline_path)
        except RunnerError:
            removed = {}
        write_wasm_baseline(names, {test: removed[test] for test in removed if test not in listed},
                            baseline_path)
        print(f"run-wasm-tests: baseline recorded, {len(listed)} listed test(s) ({baseline_path.name})")
        return []
    if not baseline_path.is_file():
        return [f"run-wasm-tests: {baseline_path.name} is missing; record it with "
                "`python3 scripts/run-wasm-tests.py --all --depth 1 --update-baseline`"]
    try:
        baselined, removed = load_wasm_baseline(baseline_path)
    except RunnerError as error:
        return [f"run-wasm-tests: {error}"]
    gone = sorted(set(baselined) - listed - set(removed))
    if gone:
        lines = [f"run-wasm-tests: baselined test no longer listed: {name}" for name in gone]
        lines.append("run-wasm-tests: restore them, allowlist each removal with a reason in "
                     f"{baseline_path.name}, or re-record with "
                     "`python3 scripts/run-wasm-tests.py --all --depth 1 --update-baseline`")
        return lines
    back = sorted(set(removed) & listed)
    if back:
        return [f"run-wasm-tests: allowlisted removal listed again: {name} — drop its `removed` "
                f"entry in {baseline_path.name}" for name in back]
    new = sorted(listed - set(baselined))
    print(f"run-wasm-tests: all {len(baselined)} baselined test(s) listed"
          + (f"; {len(new)} new, record with --update-baseline" if new else ""))
    return []


def select_tests(names, files, depth, isolated, root):
    direct = set(names)
    if files:
        direct.clear()
        paths = path_attr_modules(root)
        for file in (path.replace("\\", "/") for path in files):
            prefix = module_filter(file, paths)
            selected = {name for name in names if name.startswith(prefix)}
            if not selected:
                raise RunnerError(f"no listed WASM tests for {file}")
            direct.update(selected)
    if any(not prefix.endswith("::") for prefix in isolated):
        raise RunnerError("isolated module filters must end in '::'")
    for prefix in isolated:
        if any(other != prefix and other.startswith(prefix) for other in isolated):
            raise RunnerError(f"overlapping isolated module filter {prefix}")
        if not files and not any(name.startswith(prefix) for name in names):
            raise RunnerError(f"no listed WASM tests for {prefix}")
    groups = {}
    for name in sorted(direct):
        parts = name.split("::")[:-1]
        prefix = "".join(f"{part}::" for part in parts[:depth]) or name
        prefix = next((isolate for isolate in isolated if name.startswith(isolate)), prefix)
        groups.setdefault(prefix, []).append(name)
    if files and depth:
        # Match the full gate's group boundaries.
        for prefix in groups:
            groups[prefix] = [name for name in names if name.startswith(prefix)
                              and not any(other != prefix and name.startswith(other)
                                          for other in groups if other in isolated)]
    return groups


def run_group(prefix, expected, names, known, env, root):
    skipped = [name for name in names if prefix in name and name not in expected]
    if any(skip in name for skip in skipped for name in expected):
        return {}, [f"{prefix}: ambiguous substring exclusions"]
    result = run_page_runner([prefix, *(arg for skip in skipped for arg in ("--skip", skip))], env, root)
    output = result.stdout + "\n" + result.stderr
    terminal = TEST_LINE.findall(output)
    outcomes = {name: ("passed" if status == "ok" else "failed") for name, status in terminal}
    outcomes.update({name: "incomplete" for name in INVOKED_LINE.findall(output) if name not in outcomes})
    counts = Counter(name for name, _ in terminal)
    problems = []
    if missing := set(expected) - counts.keys():
        problems.append(f"{prefix}: missing terminal results for {', '.join(sorted(missing))}")
    if unexpected := outcomes.keys() - set(expected):
        problems.append(f"{prefix}: unexpected tests {', '.join(sorted(unexpected))}")
    if duplicates := sorted(name for name, count in counts.items() if count > 1):
        problems.append(f"{prefix}: duplicate results for {', '.join(duplicates)}")
    failed = {name for name, status in outcomes.items() if status == "failed"}
    if unexpected_failures := {name for name in failed if name.rsplit("::", 1)[-1] not in known}:
        problems.append(f"{prefix}: failed {', '.join(sorted(unexpected_failures))}")
    if result.returncode and not failed:
        problems.append(f"{prefix}: runner exited {result.returncode}")
    if problems:
        print(output, file=sys.stderr)
    return outcomes, problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--all", action="store_true")
    group.add_argument("--files", nargs="+")
    group.add_argument("--build-only", action="store_true")
    parser.add_argument("--depth", type=int)
    parser.add_argument("--update-baseline", action="store_true",
                        help="record the listed WASM test names in scripts/wasm-tests-baseline.json "
                        "(for tests removed or renamed on purpose)")
    parser.add_argument("--isolate", action="append", default=[])
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--test-binary", type=Path)
    parser.add_argument("--result-json", type=Path)
    args = parser.parse_args(argv)
    if args.depth is not None and args.depth <= 0:
        parser.error("--depth must be positive")
    if args.test_binary and (args.build_only or not args.test_binary.is_file()):
        parser.error("--test-binary requires an existing file and --all or --files")
    if args.update_baseline and args.build_only:
        parser.error("--update-baseline requires --all or --files (it records the test listing)")

    root = args.root.resolve()
    names, groups, outcomes, problems = [], {}, {}, []
    exit_code = 0
    try:
        browser_tools._inherited_build_lock()
        if args.build_only:
            print(build_page_test(root, os.environ))
            return 0
        custom = bool(os.environ.get(RUNNER_ENV))
        if not custom:
            require_renderer_provider(root)
        env = wasm_bindgen_tools.configure(os.environ.copy(), root) if custom else runner_environment(root)
        if not custom:
            env[PAGE_ARTIFACT] = str(args.test_binary.resolve() if args.test_binary else build_page_test(root, env))
            env["WASM_BINDGEN_TEST_ONLY_WEB"] = "1"
        known = {entry["test"] for entry in json.loads(KNOWN_FAILURES.read_text())}
        with (nullcontext(env) if custom else desktop_webdriver_config(env, root)) as env:
            names = cached_wasm_tests(env, root, custom)
            groups = select_tests(names, args.files, args.depth, sorted(set(args.isolate)), root)
            workers = 1 if os.environ.get("GITHUB_ACTIONS") == "true" else check_jobs()
            with ThreadPoolExecutor(max_workers=min(workers, len(groups))) as pool:
                futures = [pool.submit(run_group, prefix, expected, names, known, env, root)
                           for prefix, expected in sorted(groups.items(), key=lambda item: -len(item[1]))]
                for future in futures:
                    observed, errors = future.result()
                    problems.extend(errors)
                    if duplicate := outcomes.keys() & observed.keys():
                        problems.append(f"tests ran in multiple groups: {', '.join(sorted(duplicate))}")
                    outcomes.update(observed)
        if names:
            problems.extend(verify_listing(names, update=args.update_baseline, baseline_path=BASELINE))
        exit_code = int(bool(problems))
    except (OSError, ValueError, RuntimeError, subprocess.CalledProcessError) as error:
        problems.append(str(error))
        exit_code = 2
    for problem in problems:
        print(f"run-wasm-tests: {problem}", file=sys.stderr)
    for name in sorted(name for name, status in outcomes.items()
                       if status == "passed" and name.rsplit("::", 1)[-1] in known):
        print(f"run-wasm-tests: known failure now passes: {name}")
    print(f"run-wasm-tests: {len(outcomes)} observed across {len(groups)} groups")
    if args.result_json:
        args.result_json.parent.mkdir(parents=True, exist_ok=True)
        args.result_json.write_text(json.dumps({
            "listed_tests": names, "expected_tests": sorted({name for group in groups.values() for name in group}),
            "terminal_outcomes": [{"test": name, "status": status} for name, status in sorted(outcomes.items())],
            "problems": problems, "complete": exit_code == 0,
        }, indent=2) + "\n")
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
