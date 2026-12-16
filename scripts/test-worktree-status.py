#!/usr/bin/env python3
"""Unit tests for scripts/worktree-status.py."""

from __future__ import annotations

import importlib.util
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("worktree_status", ROOT / "scripts/worktree-status.py")
assert SPEC is not None and SPEC.loader is not None
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


def run_git(cwd: Path, *args: str) -> None:
    subprocess.run(
        ["git", "-C", str(cwd), *args],
        check=True,
        capture_output=True,
        text=True,
    )


class WorktreeStatusTests(unittest.TestCase):
    def test_parse_worktrees_handles_attached_and_detached(self) -> None:
        porcelain = "\n".join(
            [
                "worktree /tmp/repo",
                "HEAD 111111111222222222",
                "branch refs/heads/dev",
                "",
                "worktree /tmp/wt",
                "HEAD aaaaaaaaabbbbbbbbb",
                "detached",
                "",
            ]
        )
        parsed = MOD.parse_worktrees(porcelain)
        self.assertEqual(len(parsed), 2)
        self.assertEqual(parsed[0]["branch"], "dev")
        self.assertEqual(parsed[1]["branch"], "(detached)")

    def test_inspect_worktrees_reports_merged_clean_and_conflict(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            base_dir = Path(tmp) / "repo"
            base_dir.mkdir()
            run_git(base_dir, "init", "-b", "dev")
            run_git(base_dir, "config", "user.email", "test@example.com")
            run_git(base_dir, "config", "user.name", "Test")
            (base_dir / "shared.txt").write_text("base\n", encoding="utf-8")
            run_git(base_dir, "add", "shared.txt")
            run_git(base_dir, "commit", "-m", "init")

            clean_wt = Path(tmp) / "wt-clean"
            conflict_wt = Path(tmp) / "wt-conflict"
            run_git(base_dir, "worktree", "add", "-b", "feat/clean", str(clean_wt), "dev")
            run_git(base_dir, "worktree", "add", "-b", "feat/conflict", str(conflict_wt), "dev")

            (base_dir / "shared.txt").write_text("dev-change\n", encoding="utf-8")
            run_git(base_dir, "commit", "-am", "dev update")

            (clean_wt / "other.txt").write_text("clean\n", encoding="utf-8")
            run_git(clean_wt, "add", "other.txt")
            run_git(clean_wt, "commit", "-m", "clean add")

            (conflict_wt / "shared.txt").write_text("conflict-change\n", encoding="utf-8")
            run_git(conflict_wt, "commit", "-am", "conflict edit")
            (conflict_wt / "untracked.txt").write_text("dirty\n", encoding="utf-8")

            data = MOD.inspect_worktrees(base_dir, "dev")
            by_branch = {row["branch"]: row for row in data["worktrees"]}
            self.assertEqual(by_branch["dev"]["merge"], "base")
            self.assertEqual(by_branch["feat/clean"]["merge"], "clean")
            self.assertEqual(by_branch["feat/clean"]["dirty"], 0)
            self.assertEqual(by_branch["feat/conflict"]["merge"], "conflict")
            self.assertEqual(by_branch["feat/conflict"]["dirty"], 1)
            self.assertGreater(data["free_gib"], 0.0)
            if Path("/tmp").is_dir():
                self.assertGreater(data["tmp_free_gib"], 0.0)
                self.assertIn("tmp=", MOD.format_report(data))
            self.assertIn("feat/clean", MOD.format_report(data))


if __name__ == "__main__":
    unittest.main()
