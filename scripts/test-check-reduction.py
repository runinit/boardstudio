#!/usr/bin/env python3
"""Hermetic tests for `docs/plans/clean-slate-reduction/check_reduction.py`."""

from __future__ import annotations

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
CHECK_REDUCTION = ROOT / "docs/plans/clean-slate-reduction/check_reduction.py"


def _git(repo: Path, *args: str) -> str:
    return subprocess.check_output(["git", *args], cwd=repo, text=True).strip()


def _init_sample_repo(repo: Path) -> tuple[str, str]:
    _git(repo, "init", "-q")
    _git(repo, "config", "user.name", "Test User")
    _git(repo, "config", "user.email", "test@example.com")
    src = repo / "src"
    src.mkdir()
    (src / "foo.rs").write_text("pub fn keep() {}\npub fn old_bad() {}\n", encoding="utf-8")
    (src / "dead_dir").mkdir()
    (src / "dead_dir/old.rs").write_text("pub fn gone() {}\n", encoding="utf-8")
    _git(repo, "add", ".")
    _git(repo, "commit", "-q", "-m", "base")
    base = _git(repo, "rev-parse", "HEAD")

    (src / "foo.rs").write_text("pub fn keep() {}\n", encoding="utf-8")
    _git(repo, "rm", "-q", "src/dead_dir/old.rs")
    _git(repo, "add", "src/foo.rs")
    _git(repo, "commit", "-q", "-m", "head")
    head = _git(repo, "rev-parse", "HEAD")
    return base, head


def _run_gate(repo: Path, base: str, head: str, *extra: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(CHECK_REDUCTION), "--base", base, "--head", head, *extra],
        cwd=repo,
        capture_output=True,
        text=True,
    )


class CheckReductionTests(unittest.TestCase):
    def test_zero_matched_max_pattern_prefix_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            base, head = _init_sample_repo(repo)

            res = _run_gate(repo, base, head, "--max-pattern", r"src/foo\.rs:old_bad=0")
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("matched 0 tracked .rs files", res.stdout)
            self.assertIn("literal path prefix, not a regex", res.stdout)

    def test_missing_max_file_lines_target_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            base, head = _init_sample_repo(repo)

            res = _run_gate(repo, base, head, "--max-file-lines", "src/missing.rs=10")
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("target not found", res.stdout)

    def test_literal_prefixes_pass_quietly_when_under_limit_and_fail_on_hit(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            base, head = _init_sample_repo(repo)

            ok_file = _run_gate(
                repo,
                base,
                head,
                "--max-pattern",
                "src/foo.rs:old_bad=0",
                "--max-file-lines",
                "src/foo.rs=10",
            )
            self.assertEqual(ok_file.returncode, 0, ok_file.stdout + ok_file.stderr)

            ok_dir = _run_gate(repo, base, head, "--max-pattern", "src:old_bad=0")
            self.assertEqual(ok_dir.returncode, 0, ok_dir.stdout + ok_dir.stderr)

            bad = _run_gate(repo, base, head, "--max-pattern", "src/foo.rs:keep=0")
            self.assertNotEqual(bad.returncode, 0)
            self.assertIn("matched 1 time(s)", bad.stdout)

    def test_must_delete_targets_do_not_false_fail_when_absent(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            base, head = _init_sample_repo(repo)

            res = _run_gate(
                repo,
                base,
                head,
                "--must-delete",
                "src/dead_dir",
                "--max-pattern",
                "src/dead_dir:gone=0",
                "--max-file-lines",
                "src/dead_dir/old.rs=1",
            )
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)


if __name__ == "__main__":
    unittest.main()
