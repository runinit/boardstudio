#!/usr/bin/env python3
"""Hermetic tests for `scripts/with-build-lock.sh`."""

from __future__ import annotations

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
WRAPPER = ROOT / "scripts/with-build-lock.sh"


class WithBuildLockTests(unittest.TestCase):
    def _env(self, root: Path) -> dict[str, str]:
        env = os.environ.copy()
        env["BOARDSTUDIO_BUILD_LOCK_FILE"] = str(root / "lock/boardstudio-build.lock")
        env["BOARDSTUDIO_BUILD_TMPDIR"] = str(root / "tmp")
        return env

    def test_zero_args_exits_2_with_usage(self):
        with tempfile.TemporaryDirectory() as tmp:
            res = subprocess.run(
                [str(WRAPPER)],
                env=self._env(Path(tmp)),
                capture_output=True,
                text=True,
            )
            self.assertEqual(res.returncode, 2)
            self.assertIn("with-build-lock.sh", res.stderr)

    def test_sets_env_holds_flock_on_fd9_and_propagates_exit_code(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = self._env(root)
            probe = (
                "import fcntl, os, sys\n"
                "assert os.environ['BOARDSTUDIO_BUILD_LOCK_FD'] == '9'\n"
                "assert os.environ['BOARDSTUDIO_BUILD_LOCK_PATH'] == sys.argv[2]\n"
                "assert os.environ['TMPDIR'] == sys.argv[1]\n"
                "cargo_bin = os.path.join(os.path.expanduser('~'), '.cargo', 'bin')\n"
                "assert cargo_bin in os.environ['PATH'].split(os.pathsep)\n"
                "with open(sys.argv[2], 'a') as fh:\n"
                "    try:\n"
                "        fcntl.flock(fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)\n"
                "    except BlockingIOError:\n"
                "        pass\n"
                "    else:\n"
                "        raise AssertionError('expected lock file to be locked on FD 9')\n"
                "sys.exit(7)\n"
            )
            res = subprocess.run(
                [str(WRAPPER), sys.executable, "-c", probe, env["BOARDSTUDIO_BUILD_TMPDIR"], env["BOARDSTUDIO_BUILD_LOCK_FILE"]],
                env=env,
                capture_output=True,
                text=True,
            )
            self.assertEqual(res.returncode, 7, res.stdout + res.stderr)

    def test_nested_invocation_on_same_lock_does_not_deadlock(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = self._env(root)
            probe = (
                "import fcntl, os, sys\n"
                "assert os.environ['BOARDSTUDIO_BUILD_LOCK_FD'] == '9'\n"
                "with open(sys.argv[1], 'a') as fh:\n"
                "    try:\n"
                "        fcntl.flock(fh.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)\n"
                "    except BlockingIOError:\n"
                "        pass\n"
                "    else:\n"
                "        raise AssertionError('expected outer lock on FD 9 to remain held')\n"
            )
            res = subprocess.run(
                [str(WRAPPER), str(WRAPPER), sys.executable, "-c", probe, env["BOARDSTUDIO_BUILD_LOCK_FILE"]],
                env=env,
                capture_output=True,
                text=True,
                timeout=5,
            )
            self.assertEqual(res.returncode, 0, res.stdout + res.stderr)

    def test_overlapping_invocations_serialize(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            env = self._env(root)
            log = root / "order.log"
            started = root / "first.started"
            worker = (
                "from pathlib import Path\n"
                "import sys, time\n"
                "tag, log_p, flag_p, delay = sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]), float(sys.argv[4])\n"
                "with log_p.open('a') as fh:\n"
                "    fh.write(f'enter-{tag}\\n')\n"
                "flag_p.write_text('started')\n"
                "if delay:\n"
                "    time.sleep(delay)\n"
                "with log_p.open('a') as fh:\n"
                "    fh.write(f'exit-{tag}\\n')\n"
            )
            p1 = subprocess.Popen(
                [str(WRAPPER), sys.executable, "-c", worker, "1", str(log), str(started), "0.2"],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            deadline = time.monotonic() + 5.0
            while not started.exists():
                if time.monotonic() > deadline:
                    p1.kill()
                    self.fail("first locked process did not start in time")
                time.sleep(0.01)
            p2 = subprocess.Popen(
                [str(WRAPPER), sys.executable, "-c", worker, "2", str(log), str(root / "second.started"), "0"],
                env=env,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            )
            out1, err1 = p1.communicate(timeout=10)
            out2, err2 = p2.communicate(timeout=10)
            self.assertEqual(p1.returncode, 0, out1 + err1)
            self.assertEqual(p2.returncode, 0, out2 + err2)
            self.assertEqual(log.read_text().splitlines(), ["enter-1", "exit-1", "enter-2", "exit-2"])


if __name__ == "__main__":
    unittest.main()
