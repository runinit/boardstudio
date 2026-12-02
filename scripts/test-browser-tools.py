#!/usr/bin/env python3
from __future__ import annotations

import importlib.util
import tempfile
from pathlib import Path
import unittest
from unittest import mock
from urllib.error import HTTPError
from urllib.request import urlopen

SPEC = importlib.util.spec_from_file_location("browser_tools", Path(__file__).with_name("browser_tools.py"))
browser_tools = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(browser_tools)


spec = importlib.util.spec_from_file_location('pilot', Path(__file__).with_name('model-lookup-pilot.py'))
pilot = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pilot)


class BrowserToolsTests(unittest.TestCase):
    def test_shallow_browser_tmpdir_uses_short_home_and_falls_back_for_deep_home(self):
        with mock.patch.object(browser_tools.Path, "home", return_value=Path("/tmp/bs-home")), \
                mock.patch.object(browser_tools.Path, "mkdir") as mkdir:
            self.assertEqual(browser_tools.shallow_browser_tmpdir(), Path("/tmp/bs-home/.cache/tmp"))
            mkdir.assert_called_once_with(parents=True, exist_ok=True)
        with mock.patch.object(browser_tools.Path, "home", return_value=Path("/tmp") / ("x" * 80)), \
                mock.patch.object(browser_tools.Path, "mkdir") as mkdir:
            self.assertEqual(browser_tools.shallow_browser_tmpdir(), Path("/tmp"))
            mkdir.assert_called_once_with(parents=True, exist_ok=True)

    def test_shallow_tmpdir_checks_encoded_byte_boundary(self):
        # '/tmp/' + 29 ASCII bytes + '/.cache/tmp' = 45 bytes.
        for home, expected in ((Path('/tmp') / ('x' * 29), True),
                               (Path('/tmp') / ('x' * 30), False),
                               (Path('/tmp') / ('é' * 15), False)):
            with self.subTest(home=home), mock.patch.object(browser_tools.Path, 'home', return_value=home), \
                    mock.patch.object(browser_tools.Path, 'mkdir'):
                self.assertEqual(browser_tools.shallow_browser_tmpdir(), home / '.cache/tmp' if expected else Path('/tmp'))

    def test_browser_env_overrides_tmpdir_and_preserves_base(self):
        base = {"TMPDIR": "/deep", "KEEP": "yes", "CHROME_BIN": "old"}
        with mock.patch.object(browser_tools, "shallow_browser_tmpdir", return_value=Path("/tmp")), \
                mock.patch.object(browser_tools, "locate_chrome", return_value="/chrome"):
            env = browser_tools.browser_env(base, EXTRA=42)
        self.assertEqual(env, {"TMPDIR": "/tmp", "KEEP": "yes", "CHROME_BIN": "/chrome", "EXTRA": "42"})
        self.assertEqual(base["TMPDIR"], "/deep")
        with mock.patch.object(browser_tools, "shallow_browser_tmpdir", return_value=Path("/tmp")):
            env = browser_tools.browser_env(base, chrome="/chosen", TMPDIR="/tmp/nested")
            self.assertEqual(env["TMPDIR"], "/tmp/nested")
            self.assertEqual(env["CHROME_BIN"], "/chosen")

    def test_cancelled_launcher_keeps_build_lock_until_child_exits(self):
        import os
        import select
        import subprocess
        import sys
        import tempfile

        root = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as temp:
            home = Path(temp)
            lock = home / ".cache/tmp/boardstudio-build.lock"
            lock.parent.mkdir(parents=True)
            ready, release = home / "ready", home / "release"
            os.mkfifo(ready)
            os.mkfifo(release)
            cargo = home / "cargo"
            cargo.write_text("#!/usr/bin/python3\nimport os\n"
                             "if os.environ.pop('GRANDCHILD', ''):\n"
                             "    pid = os.fork()\n"
                             "    if pid: os.waitpid(pid, 0); os._exit(0)\n"
                             "    os.execv(__file__, [__file__])\n"
                             "with open(os.environ['READY'], 'w') as f: f.write(str(os.getppid()) + '\\n')\n"
                             "with open(os.environ['RELEASE']) as f: f.read(1)\n")
            cargo.chmod(0o755)
            (home / "wasm-pack").symlink_to(cargo)
            env = dict(os.environ, HOME=temp, READY=str(ready), RELEASE=str(release),
                       PATH=f"{temp}:{os.environ['PATH']}", PYTHONPATH=str(root / "scripts"))
            env.pop("BOARDSTUDIO_BUILD_LOCK_FD", None)
            env.pop("BOARDSTUDIO_WASM_TEST_COMMAND", None)
            env["CHROMEDRIVER"] = "/bin/true"
            ready_fd = os.open(ready, os.O_RDWR | os.O_NONBLOCK)
            release_fd = os.open(release, os.O_RDWR | os.O_NONBLOCK)
            try:
                for mode in ("serial", "shared-wasm-build", "parallel", "web", "cad", "wasm", "grandchild"):
                    with self.subTest(mode=mode):
                        setup = ("import fcntl, os, sys\n"
                                 "f = open(os.path.expanduser('~/.cache/tmp/boardstudio-build.lock'), 'w')\n"
                                 "fcntl.flock(f, fcntl.LOCK_EX)\n"
                                 "os.environ['BOARDSTUDIO_BUILD_LOCK_FD'] = str(f.fileno())\n")
                        calls = {
                            "serial": "import check; check.run_serial(['cargo'], dict(os.environ), captured=[])",
                            "shared-wasm-build": "import check; check.run_serial(['cargo', 'test', '--no-run'], dict(os.environ), outputs=[])",
                            "parallel": "import check; env=dict(os.environ); check.run_parallel([[(['cargo'], check.ROOT, env)]], env)",
                            "grandchild": "import check; check.run_serial(['cargo'], dict(os.environ))",
                            "web": "import importlib; m=importlib.import_module('build-web'); m.run(['cargo'])",
                            "cad": "sys.path.insert(0, os.environ['CAD']); import cad_build; cad_build.run(['cargo'])",
                            "wasm": "import importlib; m=importlib.import_module('run-wasm-tests'); m.build_page_test(m.ROOT, dict(os.environ, BOARDSTUDIO_TEST_CSS_READY='1'))",
                        }
                        source = setup + calls[mode]
                        error_log = tempfile.TemporaryFile(mode="w+")
                        process = subprocess.Popen([sys.executable, "-c", source],
                                                   env=dict(env, CAD=str(root / "cad/scripts"),
                                                            GRANDCHILD="1" if mode == "grandchild" else ""),
                                                   stdout=subprocess.DEVNULL, stderr=error_log)
                        child_ready = False
                        try:
                            child_ready = bool(select.select([ready_fd], [], [], 5)[0])
                            error_log.seek(0)
                            self.assertTrue(child_ready, f"build child did not start: {error_log.read()}")
                            build_parent = int(os.read(ready_fd, 32).strip())
                            process.kill()
                            process.wait(timeout=5)
                            if mode == "grandchild":
                                os.kill(build_parent, 9)
                            contender = ["flock", "-n", str(lock), "true"]
                            self.assertNotEqual(subprocess.run(contender).returncode, 0,
                                                "lock released while child is running")
                        finally:
                            if child_ready:
                                os.write(release_fd, b"X")
                            if process.poll() is None:
                                process.kill()
                                process.wait(timeout=5)
                            subprocess.run(["flock", str(lock), "true"], check=True, timeout=5)
                            error_log.close()
                        self.assertEqual(subprocess.run(contender).returncode, 0)
            finally:
                os.close(ready_fd)
                os.close(release_fd)

    def test_lookup_prefers_matching_pin_and_explicit_override(self):
        import tempfile

        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            for kind in ("chrome", "chromedriver"):
                pinned = base / f"{kind}-linux64" / kind
                pinned.parent.mkdir()
                pinned.touch()
                pinned.chmod(0o700)
                locate = getattr(browser_tools, f"locate_{kind}")
                variable = "CHROME_BIN" if kind == "chrome" else "CHROMEDRIVER"
                env = {"BOARDSTUDIO_CFT_DIR": str(base), "PATH": ""}
                self.assertEqual(locate(env), str(pinned))
                self.assertEqual(locate(dict(env, **{variable: "/bin/true"})), str(Path("/bin/true").resolve()))
                with self.assertRaisesRegex(browser_tools.MissingBrowserTool, variable):
                    locate(dict(env, **{variable: "/missing"}))

    def test_async_and_action_commands_use_the_session_endpoints(self):
        session = browser_tools.WebDriverSession(chrome="/chrome", driver="/chromedriver")
        session.session_id = "control"
        with mock.patch.object(session, "_request") as request:
            session.execute_async("return", "arg", timeout=2)
            session.actions({"actions": [{"id": "mouse"}]})
        self.assertEqual(request.call_args_list, [
            mock.call("POST", "/session/control/timeouts", {"script": 2000}),
            mock.call("POST", "/session/control/execute/async", {"script": "return", "args": ["arg"]}),
            mock.call("POST", "/session/control/actions", {"actions": [{"id": "mouse"}]}),
        ])

    def test_session_tmpdir_root_respects_socket_budget(self):
        with mock.patch.object(browser_tools, "shallow_browser_tmpdir", return_value=Path("/tmp/bs-short")):
            self.assertEqual(browser_tools.session_tmpdir_root("bs-wd-"), Path("/tmp/bs-short"))
        with mock.patch.object(browser_tools, "shallow_browser_tmpdir", return_value=Path("/tmp/" + "x" * 35)):
            self.assertEqual(browser_tools.session_tmpdir_root("bs-wd-"), Path("/tmp"))

    def test_prune_stale_browser_tmp_only_removes_aged_browser_entries(self):
        import os
        import time

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stale_dir = root / "org.chromium.Chromium.scoped_dir.old123"
            stale_file = root / ".org.chromium.Chromium.old456"
            stale_wd = root / "bs-wd-old789"
            fresh_dir = root / "org.chromium.Chromium.scoped_dir.new123"
            unrelated = root / "boardstudio-build.lock"
            stale_dir.mkdir()
            (stale_dir / "Cache").write_text("x")
            stale_file.write_text("y")
            stale_wd.mkdir()
            fresh_dir.mkdir()
            unrelated.write_text("lock")
            old_ts = time.time() - 7200
            for path in (stale_dir, stale_file, stale_wd, unrelated):
                os.utime(path, (old_ts, old_ts))

            removed = browser_tools.prune_stale_browser_tmp(root, max_age_seconds=3600)
            self.assertEqual(removed, 3)
            self.assertFalse(stale_dir.exists())
            self.assertFalse(stale_file.exists())
            self.assertFalse(stale_wd.exists())
            self.assertTrue(fresh_dir.exists())
            self.assertTrue(unrelated.exists())

    def test_webdriver_session_isolates_and_cleans_tmpdir(self):
        captured = {}

        class FakeDriver:
            pid = 999999

            def poll(self):
                return None

            def wait(self, timeout=None):
                return 0

        def fake_popen(cmd, **kwargs):
            captured["env"] = kwargs["env"]
            scoped = Path(kwargs["env"]["TMPDIR"]) / "org.chromium.Chromium.scoped_dir.test12"
            scoped.mkdir()
            (scoped / "data").write_text("junk")
            return FakeDriver()

        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(browser_tools, "session_tmpdir_root", return_value=Path(tmp)), \
                mock.patch.object(browser_tools, "prune_stale_browser_tmp"), \
                mock.patch.object(browser_tools.subprocess, "Popen", side_effect=fake_popen), \
                mock.patch.object(browser_tools.os, "killpg"), \
                mock.patch.object(browser_tools.WebDriverSession, "_request", side_effect=[
                    {"ready": True},
                    {"sessionId": "sid-1"},
                    None,
                    None,
                ]):
            with browser_tools.WebDriverSession(chrome="/chrome", driver="/chromedriver"):
                session_dir = Path(captured["env"]["TMPDIR"])
                self.assertEqual(session_dir.parent, Path(tmp))
                self.assertTrue(session_dir.name.startswith("bs-wd-"))
                self.assertTrue((session_dir / "org.chromium.Chromium.scoped_dir.test12").exists())
            self.assertFalse(session_dir.exists())

    def test_webdriver_session_supports_profile_dir_gpu_and_extra_capabilities(self):
        requests = []

        class FakeDriver:
            pid = 999999

            def poll(self):
                return None

            def wait(self, timeout=None):
                return 0

        def fake_request(self_session, method, path, payload=None, *, until=None):
            requests.append((method, path, payload))
            if path == "/status":
                return {"ready": True}
            if path == "/session":
                return {"sessionId": "sid-2"}
            if path == "/session/sid-2/log":
                return [{"message": "ok"}]
            return None

        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(browser_tools, "session_tmpdir_root", return_value=Path(tmp)), \
                mock.patch.object(browser_tools, "prune_stale_browser_tmp"), \
                mock.patch.object(browser_tools.subprocess, "Popen", return_value=FakeDriver()), \
                mock.patch.object(browser_tools.os, "killpg"), \
                mock.patch.object(browser_tools.WebDriverSession, "_request", autospec=True, side_effect=fake_request):
            custom_profile = Path(tmp) / "warm-profile"
            custom_profile.mkdir()
            extra = {
                "goog:loggingPrefs": {"performance": "ALL"},
                "goog:chromeOptions": {"perfLoggingPrefs": {"traceCategories": "gpu"}},
            }
            with browser_tools.WebDriverSession(
                chrome="/chrome",
                driver="/chromedriver",
                profile_dir=custom_profile,
                use_swiftshader=False,
                extra_capabilities=extra,
            ) as session:
                self.assertEqual(session.get_log("performance"), [{"message": "ok"}])
            # Caller-owned profile_dir is preserved after session exit.
            self.assertTrue(custom_profile.exists())

        create_payload = next(payload for method, path, payload in requests if method == "POST" and path == "/session")
        match = create_payload["capabilities"]["alwaysMatch"]
        args = match["goog:chromeOptions"]["args"]
        self.assertNotIn("--use-angle=swiftshader", args)
        self.assertNotIn("--enable-unsafe-swiftshader", args)
        self.assertIn(f"--user-data-dir={custom_profile}", args)
        self.assertEqual(match["goog:loggingPrefs"], {"browser": "ALL", "performance": "ALL"})
        self.assertEqual(match["goog:chromeOptions"]["perfLoggingPrefs"], {"traceCategories": "gpu"})


class PilotTests(unittest.TestCase):
    def test_exact_inventory(self):
        good = {pilot.SUITE: [{'suite': pilot.SUITE, 'case': name, 'ok': True} for name in pilot.CASES]}
        pilot.validate_results(good)
        flipped = [dict(entry) for entry in good[pilot.SUITE]]
        flipped[3].update(ok=False, error='failed')
        bad = [None, {}, {pilot.SUITE: []}, {pilot.SUITE: good[pilot.SUITE][::-1]},
               {pilot.SUITE: good[pilot.SUITE][:-1]}, {pilot.SUITE: flipped}, {pilot.SUITE: good[pilot.SUITE] + good[pilot.SUITE]},
               {pilot.SUITE: [{**entry, 'ok': 1} for entry in good[pilot.SUITE]]},
               {pilot.SUITE: [{**entry, 'error': 'hidden'} for entry in good[pilot.SUITE]]},
               {**good, 'extra': []}]
        for result in bad:
            with self.subTest(result=result), self.assertRaises(RuntimeError):
                pilot.validate_results(result)

    def test_allowlisted_routes_and_driver_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / 'source.js'
            source.write_text('controlled source')
            def run_page(url, suite, *, timeout):
                self.assertEqual(suite, pilot.SUITE)
                self.assertEqual(timeout, pilot.TIMEOUT)
                with urlopen(url + 'model-lookup.js') as response:
                    self.assertEqual(response.read(), b'controlled source')
                    self.assertEqual(response.headers['Cache-Control'], 'no-store')
                with urlopen(url + 'model-lookup.md') as response:
                    self.assertEqual(response.read(), (pilot.ROOT / 'docs/agents/model-lookup.md').read_bytes())
                with urlopen(url + 'model-lookup-pilot-worker.js') as response:
                    self.assertEqual(response.headers['Content-Security-Policy'], "default-src 'none'; script-src 'self'")
                    self.assertTrue(response.read())
                for path in ('missing', 'fixture/../model-lookup.js', 'model-lookup-pilot.py'):
                    with self.subTest(path=path), self.assertRaises(HTTPError) as error:
                        urlopen(url + path)
                    self.assertEqual(error.exception.code, 404)
                    error.exception.close()
                raise RuntimeError('driver error')

            with mock.patch.object(pilot.browser_tools, 'run_provider_page', side_effect=run_page), \
                 self.assertRaisesRegex(RuntimeError, 'driver error'):
                pilot.run(source)


if __name__ == "__main__":
    unittest.main()
