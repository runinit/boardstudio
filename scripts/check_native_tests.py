"""Verify native test launches and optionally compare an explicit test-name baseline."""

from __future__ import annotations

from dataclasses import dataclass, field
import json
from pathlib import Path
import re
import sys

BASELINE = Path(__file__).with_name("check-native-tests-baseline.json")
RUNNING = re.compile(r"^\s*Running\s.*\(([^()]*)\)\s*$")
DOC_TESTS = re.compile(r"^\s*Doc-tests\s")
# Not anchored to the line start, and not to a word boundary: a test's own uncaptured stderr (a
# Drop impl printing, say) can land on the same line just before libtest's `test <name> ... ok`,
# and can stop mid-word (`kind: Othertest archive::...`). A name is only counted with its
# ` ... ` marker, so noise that merely mentions a name does not count.
# No `\b` after the verdict: stderr glued straight after `ignored` must still read as ignored,
# or STARTED below would count that ignored test as executed.
RESULT = re.compile(r"test (\S+)(?: - should panic)? \.\.\. (ok|FAILED|ignored)")
# A test's stderr can also land between `...` and the verdict (`... Customok {`, `... , okerror`),
# which hides it from RESULT. A test that wrote output ran, so a name followed by `...` still
# counts as executed.
STARTED = re.compile(r"test (\S+)(?: - should panic)? \.\.\. ")
HASH = re.compile(r"-[0-9a-f]{16}$")
SHOWN = 20  # names listed per binary before "... and N more"

# libtest's announcement before it runs, and the terminal summary it prints when the launch ends.
# A launch without its summary (or without an announced count) is incomplete even when every
# observed test passed; the announced and named counts are reconciled by the receipt. The summary
# line is only complete with libtest's own tail (`; finished in N.NNs`): a launch killed while it
# printed the summary leaves no terminal summary, so the output stays truncated, not complete.
RUNNING_COUNT = re.compile(r"^running (\d+) tests?$", re.M)
SUMMARY = re.compile(r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; "
                     r"(\d+) measured; (\d+) filtered out; finished in \d+\.\d+s", re.M)
OUTCOME = {"ok": "passed", "FAILED": "failed", "ignored": "ignored"}

ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
NEXTEST_STARTING = re.compile(
    r"^\s*Starting\s+(\d+)\s+tests?\s+across\s+(\d+)\s+binar(?:y|ies)"
    r"(?:\s+\((\d+)\s+tests?\s+skipped\))?\s*$"
)
NEXTEST_RESULT = re.compile(
    r"^\s*(PASS|LEAK|FAIL|ABORT|TIMEOUT|EXECFAIL|SKIP)\s+\[[^\]]*\]\s+(\S+)\s+(\S+)\s*$"
)
NEXTEST_SUMMARY = re.compile(
    r"^\s*Summary\s+\[\s*\d+\.\d+s\]\s+(\d+)\s+tests?\s+run:\s+(.+?)\s*$"
)
NEXTEST_COUNT = re.compile(r"(\d+)\s+(passed|failed|skipped|timed out|exec failed)")
NEXTEST_OUTCOME = {
    "PASS": "passed",
    "LEAK": "passed",
    "FAIL": "failed",
    "ABORT": "failed",
    "TIMEOUT": "failed",
    "EXECFAIL": "failed",
    "SKIP": "ignored",
}


def nextest_binary_name(label: str) -> str:
    """Normalize a cargo-nextest binary label to match cargo-test's binary_name()."""
    target = label.split("::", 1)[1] if "::" in label else label
    if target.startswith("bin/"):
        target = target[4:]
    return target.replace("-", "_")


def _strip_ansi(line: str) -> str:
    return ANSI_ESCAPE.sub("", line) if "\x1b" in line else line


def _is_nextest_output(output: str) -> bool:
    for raw_line in output.splitlines():
        line = _strip_ansi(raw_line)
        if RUNNING.match(line):
            return False
        if NEXTEST_STARTING.match(line) or NEXTEST_SUMMARY.match(line) or NEXTEST_RESULT.match(line):
            return True
    return False


def _parse_nextest_launch(output: str) -> Launch:
    launch = Launch("nextest")
    announced_run: int | None = None
    announced_skipped = 0
    observed_executed = 0
    observed_ignored = 0
    for raw_line in output.splitlines():
        line = _strip_ansi(raw_line)
        if starting := NEXTEST_STARTING.match(line):
            announced_run = int(starting.group(1))
            announced_skipped = int(starting.group(3) or 0)
            launch.announced = announced_run + announced_skipped
        elif result := NEXTEST_RESULT.match(line):
            status, label, test_name = result.groups()
            outcome = NEXTEST_OUTCOME[status]
            key = f"{nextest_binary_name(label)}::{test_name}"
            launch.outcomes[key] = outcome
            if outcome == "ignored":
                observed_ignored += 1
            else:
                observed_executed += 1
        elif summary := NEXTEST_SUMMARY.match(line):
            run_count = int(summary.group(1))
            counts: dict[str, int] = {}
            for count_str, kind in NEXTEST_COUNT.findall(summary.group(2)):
                counts[kind] = counts.get(kind, 0) + int(count_str)
            passed = counts.get("passed", 0)
            failed = (counts.get("failed", 0)
                      + counts.get("timed out", 0)
                      + counts.get("exec failed", 0))
            skipped = counts.get("skipped", 0)
            if (passed + failed == run_count
                    and (announced_run is None or run_count == announced_run)
                    and observed_executed == run_count
                    and observed_ignored == skipped):
                status = "ok" if failed == 0 else "FAILED"
                launch.summary = (status, passed, failed, skipped, 0, 0)
    return launch


@dataclass
class Launch:
    """One launched native test binary: announced count, named outcomes and terminal summary."""
    name: str
    announced: int | None = None
    # (status, passed, failed, ignored, measured, filtered out) from the `test result:` line.
    summary: tuple[str, int, int, int, int, int] | None = None
    outcomes: dict[str, str] = field(default_factory=dict)  # name -> passed/failed/ignored/started


def launches(outputs: list[str]) -> list[Launch]:
    """One record per launched native test binary, in announcement order, across cargo outputs.

    Doc-tests are excluded: their names carry line numbers and are not baselined.
    """
    found: list[Launch] = []
    for output in outputs:
        if _is_nextest_output(output):
            found.append(_parse_nextest_launch(output))
            continue
        current: Launch | None = None
        for line in output.splitlines():
            if running := RUNNING.match(line):
                current = Launch(binary_name(running.group(1)))
                found.append(current)
            elif DOC_TESTS.match(line):
                current = None
            elif current is not None:
                if count := RUNNING_COUNT.match(line):
                    current.announced = int(count.group(1))
                elif summary := SUMMARY.search(line):
                    current.summary = (summary.group(1),
                                       *(int(value) for value in summary.groups()[1:]))
                elif result := RESULT.search(line):
                    current.outcomes[result.group(1)] = OUTCOME[result.group(2)]
                elif started := STARTED.search(line):
                    current.outcomes.setdefault(started.group(1), "started")
    return found


@dataclass
class Run:
    executed: dict[str, set[str]] = field(default_factory=dict)
    ignored: dict[str, set[str]] = field(default_factory=dict)
    binaries: set[str] = field(default_factory=set)

    def count(self) -> int:
        return sum(len(names) for names in self.executed.values())


def binary_name(path: str) -> str:
    """`target/debug/deps/boardstudio_core-0123456789abcdef` -> `boardstudio_core`."""
    name = path.rstrip("/").rsplit("/", 1)[-1]
    if name.endswith(".exe"):
        name = name[:-4]
    return HASH.sub("", name)


def collect(outputs: list[str]) -> Run:
    """Executed (ok or failed) and ignored test names of each test binary, over cargo outputs."""
    run = Run()
    for output in outputs:
        if _is_nextest_output(output):
            saw_starting = False
            for raw_line in output.splitlines():
                line = _strip_ansi(raw_line)
                if NEXTEST_STARTING.match(line):
                    saw_starting = True
                elif result := NEXTEST_RESULT.match(line):
                    status, label, test_name = result.groups()
                    binary = nextest_binary_name(label)
                    run.binaries.add(binary)
                    bucket = run.ignored if status == "SKIP" else run.executed
                    bucket.setdefault(binary, set()).add(test_name)
            if saw_starting and not run.binaries:
                run.binaries.add("nextest")
            continue
        current: str | None = None
        for line in output.splitlines():
            running = RUNNING.match(line)
            if running:
                current = binary_name(running.group(1))
                run.binaries.add(current)
            elif DOC_TESTS.match(line):
                current = None
            elif current is not None:
                result = RESULT.search(line)
                if result:
                    bucket = run.ignored if result.group(2) == "ignored" else run.executed
                    bucket.setdefault(current, set()).add(result.group(1))
                elif started := STARTED.search(line):
                    run.executed.setdefault(current, set()).add(started.group(1))
    return run


def load_baseline(path: Path) -> dict[str, list[str]]:
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or not all(
            isinstance(names, list) and all(isinstance(name, str) for name in names)
            for names in data.values()):
        raise ValueError(f"{path}: expected an object of test-name lists")
    return data


def missing(baseline: dict[str, list[str]], run: Run, full: bool) -> dict[str, list[str]]:
    """Baselined tests the run did not execute. A partial run checks only the binaries it ran,
    so binary names must stay unique across the workspace (two packages sharing one test
    binary name would false-fail scoped runs against the merged entry)."""
    gone: dict[str, list[str]] = {}
    for binary, names in baseline.items():
        if not full and binary not in run.binaries:
            continue
        absent = sorted(set(names) - run.executed.get(binary, set()))
        if absent:
            gone[binary] = absent
    return gone


def updated(baseline: dict[str, list[str]], run: Run, full: bool) -> dict[str, list[str]]:
    """The baseline after recording this run: replaced by a full run, merged by a partial one."""
    merged = {} if full else {name: list(names) for name, names in baseline.items()
                              if name not in run.binaries}
    merged.update({binary: sorted(names) for binary, names in run.executed.items() if names})
    return dict(sorted(merged.items()))


def write_baseline(baseline: dict[str, list[str]], path: Path) -> None:
    path.write_text(json.dumps(baseline, indent=1) + "\n", encoding="utf-8")


def report(gone: dict[str, list[str]], run: Run) -> list[str]:
    lines = []
    for binary, names in gone.items():
        lines.append(f"check: native tests: {binary}: {len(names)} baselined test(s) not executed")
        for name in names[:SHOWN]:
            why = "ignored" if name in run.ignored.get(binary, set()) else "absent"
            lines.append(f"    {name} ({why})")
        if len(names) > SHOWN:
            lines.append(f"    ... and {len(names) - SHOWN} more")
    return lines


def verify(outputs: list[str], *, full: bool, update: bool = False,
           baseline_path: Path | None = None) -> tuple[bool, bool]:
    """Compares a passing run with the baseline. Returns (ok, baseline_written)."""
    run = collect(outputs)
    parsed_launches = launches(outputs)
    has_text = any(output.strip() for output in outputs)
    if not parsed_launches:
        if full or update or has_text:
            print("check: native tests: no recognized test runner receipt in output", file=sys.stderr)
            return False, False
        print("check: native tests: no test binary output to inspect; guard skipped", file=sys.stderr)
        return True, False
    for launch in parsed_launches:
        if (launch.summary is None or launch.announced is None
                or launch.summary[0] != "ok" or launch.summary[2] != 0
                or launch.announced != sum(launch.summary[1:4])):
            print(f"check: native tests: {launch.name}: incomplete or failed test summary", file=sys.stderr)
            return False, False
    if full and run.count() == 0:
        print("check: native tests: full run executed zero tests", file=sys.stderr)
        return False, False
    if baseline_path is None:
        print(f"check: native tests: {run.count()} test(s) executed across {len(run.binaries)} binaries")
        return True, False
    if not baseline_path.exists() and not update:
        print(f"check: native tests: {baseline_path} is missing; create it with "
              "`python3 scripts/check.py test --update-native-baseline`", file=sys.stderr)
        return False, False
    try:
        baseline = load_baseline(baseline_path)
    except FileNotFoundError:
        baseline = {}
    except ValueError as error:
        print(f"check: native tests: unreadable baseline: {error}", file=sys.stderr)
        return False, False
    if update:
        write_baseline(updated(baseline, run, full), baseline_path)
        gone = sum(len(names) for names in missing(baseline, run, full).values())
        print(f"check: native tests: baseline recorded, {run.count()} executed test(s)"
              + (f"; {gone} previously baselined test(s) dropped" if gone else "")
              + f" ({baseline_path.name})")
        return True, True
    gone = missing(baseline, run, full)
    if gone:
        for line in report(gone, run):
            print(line, file=sys.stderr)
        print(f"check: native tests: {sum(len(names) for names in gone.values())} baselined test(s) "
              "no longer execute. Restore them, or record a deliberate removal with "
              "`python3 scripts/check.py test --update-native-baseline`", file=sys.stderr)
        return False, False
    known = {name for names in baseline.values() for name in names}
    new = sum(1 for names in run.executed.values() for name in names if name not in known)
    suffix = f"; {new} new, record with --update-native-baseline" if new else ""
    if full:
        print(f"check: native tests: all {sum(len(names) for names in baseline.values())} baselined "
              f"test(s) executed{suffix}")
        return True, False
    ran = sorted(set(baseline) & run.binaries)
    checked = sum(len(baseline[binary]) for binary in ran)
    print(f"check: native tests: all {checked} baselined test(s) in ran binaries executed "
          f"({', '.join(ran)}){suffix}")
    return True, False
