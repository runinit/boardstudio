"""Exercise the disk policy only in disposable profiles."""

import fcntl
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import call, patch

import incremental_cache as cache
import check


class CacheTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name).resolve()
        self.profile = self.root / "target/debug"
        self.profile.mkdir(parents=True)
        self.lock = self.profile / ".cargo-build-lock"
        self.lock.touch()
        self.enterContext(patch.multiple(cache, ROOT=self.root, MIN_FREE=0, TRIGGER=0, RETAIN=0))

    def crate(self, name):
        path = self.profile / "incremental" / (name + "-123456789abcd")
        session = path / ("s-123-abc-" + "a" * 25)
        session.mkdir(parents=True)
        graph = session / "dep-graph.bin"
        graph.write_bytes(b"x" * 8192)
        os.link(graph, session / ("a" * 25 + ".pre-lto.bc"))
        return path

    def test_report_trigger_and_oldest_first_with_hard_links(self):
        old = self.crate("old")
        for path in [old, *old.iterdir()]:
            os.utime(path, (1, 1))
        new = self.crate("new")
        size = next(new.glob("*/dep-graph.bin")).stat().st_blocks * 512
        self.assertEqual(cache.entry(new)[1], size)
        cache.maintain(self.root)
        self.assertTrue(old.exists())
        with patch.multiple(cache, TRIGGER=2 * size, RETAIN=size):
            cache.maintain(self.root, apply=True)
            self.assertTrue(old.exists())
        with patch.object(cache, "RETAIN", size):
            cache.maintain(self.root, apply=True)
        self.assertFalse(old.exists())
        self.assertTrue(new.exists())

    def test_busy_unknown_and_redirected_entries_survive(self):
        valid = self.crate("valid")
        unknown = self.crate("unknown")
        (next(unknown.iterdir()) / "notes.bin").touch()
        link = self.crate("linked")
        (next(link.iterdir()) / "metadata.rmeta").symlink_to(self.lock)
        working = self.crate("working")
        (working / "s-123-abc-working").mkdir()
        external = self.root / "elsewhere"
        self.crate("redirected").rename(external)
        (valid.parent / "redirected-123456789abcd").symlink_to(external)
        with self.lock.open() as handle:
            fcntl.flock(handle, fcntl.LOCK_EX)
            cache.maintain(self.root, apply=True)
            self.assertTrue(valid.exists())
        cache.maintain(self.root, apply=True)
        self.assertFalse(valid.exists())
        for path in (unknown, link, working, external):
            self.assertTrue(path.exists(), path)

    def test_pressure_prunes_below_trigger_and_blocks_if_still_low(self):
        path = self.crate("old")
        with patch.multiple(cache, MIN_FREE=10**20, TRIGGER=10**20):
            with self.assertRaisesRegex(SystemExit, "GiB free"):
                cache.maintain(self.root, apply=True, preflight=True)
        self.assertFalse(path.exists())

    def test_outer_gate_alone_maintains_even_on_failure(self):
        with patch.dict(os.environ, {}, clear=True), patch.object(cache, "local_cache") as clean, \
                patch.object(cache.browser_tools, "_inherited_build_lock", return_value=9), \
                patch.object(check, "execute", return_value=0) as execute:
            check.main(["repo", "tooling"])
            with patch.dict(os.environ, {"CI": "true"}):
                check.main([])
            clean.assert_not_called()

            def fail(args):
                with cache.build_budget():
                    raise RuntimeError("failed gate")
            execute.side_effect = fail
            with self.assertRaisesRegex(RuntimeError, "failed gate"):
                check.main(["quick"])
            self.assertEqual(clean.call_args_list, [call(apply=True, preflight=True), call(apply=True)])

    def test_lock_required_and_custom_target_preserved(self):
        with patch.dict(os.environ, {}, clear=True), patch.object(cache, "maintain") as maintain:
            with self.assertRaisesRegex(SystemExit, "with-build-lock"):
                cache.local_cache(apply=True)
            with patch.object(cache.browser_tools, "_inherited_build_lock", return_value=9):
                os.environ["CARGO_TARGET_DIR"] = str(self.root / "custom")
                cache.local_cache(apply=True)
            maintain.assert_not_called()


if __name__ == "__main__":
    unittest.main()
