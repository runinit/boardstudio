#!/usr/bin/env python3
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("check_adr_index", Path(__file__).with_name("check-adr-index.py"))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)


class AdrIndexTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.addCleanup(self.directory.cleanup)
        self.write("docs/adr/0001-first.md", "# First\n")
        self.write("docs/adr/0002-second.md", "# Second\n")
        self.write("docs/adr/README.md", "| [0001](0001-first.md) | a |\n| [0002](0002-second.md) | b |\n")

    def write(self, name: str, text: str):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def test_every_listed_adr_passes(self):
        self.assertEqual(check.unlisted(self.root), [])

    def test_an_adr_missing_from_the_index_is_reported_by_name(self):
        self.write("docs/adr/0003-third.md", "# Third\n")
        issues = check.unlisted(self.root)
        self.assertEqual(len(issues), 1)
        self.assertIn("0003-third.md", issues[0])

    def test_a_missing_index_reports_every_adr(self):
        (self.root / "docs/adr/README.md").unlink()
        self.assertEqual(len(check.unlisted(self.root)), 2)

    def test_main_exits_one_for_an_unlisted_adr_and_zero_when_clean(self):
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(check.main([str(self.root)]), 0)
        self.write("docs/adr/0003-third.md", "# Third\n")
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(check.main([str(self.root)]), 1)
        self.assertIn("0003-third.md", errors.getvalue())

    def test_accepted_adr_with_existing_touches_passes(self):
        self.write("src/live.rs", "// ok\n")
        self.write(
            "docs/adr/0001-first.md",
            "---\nstatus: accepted\ntouches:\n  - src/live.rs\n---\n# First\n",
        )
        self.assertEqual(check.missing_anchors(self.root), [])

    def test_accepted_adr_with_missing_touches_fails(self):
        self.write(
            "docs/adr/0001-first.md",
            "---\nstatus: accepted\ntouches:\n  - src/deleted.rs\n---\n# First\n",
        )
        issues = check.missing_anchors(self.root)
        self.assertEqual(len(issues), 1)
        self.assertIn("src/deleted.rs", issues[0])
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(check.main([str(self.root)]), 1)
        self.assertIn("missing-adr-anchor", errors.getvalue())

    def test_superseded_adr_with_missing_touches_is_ignored(self):
        self.write(
            "docs/adr/0001-first.md",
            "---\nstatus: superseded\ntouches:\n  - src/deleted.rs\n---\n# First\n",
        )
        self.assertEqual(check.missing_anchors(self.root), [])

    def test_touched_adrs_matches_directory_and_exact_file_and_ignores_unrelated_or_superseded(self):
        self.write(
            "docs/adr/0001-first.md",
            "---\nstatus: accepted\ntouches:\n  - src/live.rs\n  - src/area/\n---\n# First Decision\n",
        )
        self.write(
            "docs/adr/0002-second.md",
            "---\nstatus: superseded\ntouches:\n  - src/area/\n---\n# Superseded Decision\n",
        )
        hits = check.touched_adrs(
            self.root,
            ["src/area/mod.rs", "src/live.rs", "src/other.rs"],
        )
        self.assertEqual(
            hits,
            [
                {
                    "path": "docs/adr/0001-first.md",
                    "title": "First Decision",
                    "files": ["src/area/mod.rs", "src/live.rs"],
                }
            ],
        )
        self.assertEqual(check.touched_adrs(self.root, ["src/other.rs"]), [])

    def test_cli_touched_by_reads_git_diff_and_stays_quiet_for_negative_commits(self):
        subprocess.run(["git", "-C", str(self.root), "init", "-b", "dev"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(self.root), "config", "user.email", "t@e.com"], check=True)
        subprocess.run(["git", "-C", str(self.root), "config", "user.name", "Test"], check=True)
        self.write(
            "docs/adr/0001-first.md",
            "---\nstatus: accepted\ntouches:\n  - src/area/\n---\n# Area Rule\n",
        )
        self.write("src/area/a.rs", "fn a() {}\n")
        self.write("other.txt", "0\n")
        subprocess.run(["git", "-C", str(self.root), "add", "."], check=True)
        subprocess.run(["git", "-C", str(self.root), "commit", "-m", "base"], check=True, capture_output=True)

        self.write("other.txt", "1\n")
        subprocess.run(["git", "-C", str(self.root), "commit", "-am", "unrelated"], check=True, capture_output=True)
        out_clean = io.StringIO()
        with contextlib.redirect_stdout(out_clean):
            self.assertEqual(check.main([str(self.root), "--touched-by", "HEAD~1", "--json"]), 0)
        self.assertEqual(json.loads(out_clean.getvalue())["touched_adrs"], [])

        self.write("src/area/a.rs", "fn a() { 1; }\n")
        subprocess.run(["git", "-C", str(self.root), "commit", "-am", "touch area"], check=True, capture_output=True)
        out_hit = io.StringIO()
        with contextlib.redirect_stdout(out_hit):
            self.assertEqual(check.main([str(self.root), "--touched-by", "HEAD~1"]), 0)
        self.assertIn("docs/adr/0001-first.md: Area Rule", out_hit.getvalue())
        self.assertIn("src/area/a.rs", out_hit.getvalue())


if __name__ == "__main__":
    unittest.main()
