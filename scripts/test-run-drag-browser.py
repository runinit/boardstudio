#!/usr/bin/env python3
"""Hermetic checks for the packaged smoke's HTTP, W3C input and CLI contracts."""
import contextlib
import importlib
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, call, patch
from urllib.request import urlopen

drag = importlib.import_module("run-drag-browser")


class DragBrowserTests(unittest.TestCase):
    def test_collision_setup_waits_for_its_rigid_edit_before_generation(self):
        for settings in ("open", "guide", "closed"):
            with self.subTest(settings=settings):
                smoke = drag.Smoke(Mock())
                initial = {"revision": 3}
                rigid = {"revision": 4, "hardware": {"instances": [
                    {"mechanical": {"mount": "rigid"}}, {"mechanical": None},
                ]}}
                events = []
                smoke.project = Mock(return_value=initial)
                smoke.button = Mock(side_effect=lambda name: events.append(name))
                # Entry probe (waited), re-probe after opening when closed,
                # then the live-preview state polls.
                probes = [settings]
                if settings == "closed":
                    probes.append("guide")
                probes += ["true", "false"]
                smoke.evaluate = Mock(side_effect=probes)
                smoke.click = Mock(side_effect=lambda selector: events.append(selector))
                smoke.select_option = Mock(side_effect=lambda name, value: events.append((name, value)))
                smoke.persisted_after = Mock(side_effect=[None, rigid])
                smoke.prepare_collision()
                expected = []
                if settings == "closed":
                    expected.append("Open Case workspace")
                if settings in ("closed", "guide"):
                    expected.append("Open full case settings")
                expected += ["Build", '[aria-label="Live preview"]',
                             ("Mount style", "Rigid mount"), "Update preview"]
                self.assertEqual(events, expected)
                self.assertEqual(smoke.persisted_after.call_args_list, [call(3), call(3)])

    def test_service_worker_is_stubbed_without_changing_other_assets(self):
        with tempfile.TemporaryDirectory() as directory:
            site = Path(directory)
            page = site / "site-subpath/boardstudio"
            page.mkdir(parents=True)
            (page / "service-worker.js").write_text("precache()")
            (page / "index.html").write_text("<h1>BoardStudio</h1>")
            served = set()
            with drag.browser_tools.serve(drag.handler_for(site, served)) as url:
                for route in ("service-worker.js", "service-worker.js?rev=1"):
                    with urlopen(f"{url}/boardstudio/{route}") as response:
                        self.assertEqual(response.status, 200)
                        self.assertEqual(response.headers.get_content_type(), "text/javascript")
                        self.assertEqual(response.headers["Cross-Origin-Embedder-Policy"], "require-corp")
                        self.assertEqual(response.read(), b"")
                with urlopen(url + "/boardstudio/") as response:
                    self.assertEqual(response.read(), b"<h1>BoardStudio</h1>")
            self.assertEqual(served, {"/boardstudio/"})

    def test_ctrl_is_released_during_a_held_pointer_drag(self):
        browser = Mock()
        smoke = drag.Smoke(browser)
        smoke.point = Mock(return_value=(100, 100))
        selector = '[aria-label="Drag to offset column"]'
        events = [
            dict(type="pointerdown", trusted=True, pointer="mouse", ctrl=True, handle="Drag to offset column"),
            dict(type="pointermove", trusted=True, ctrl=False, buttons=1),
            dict(type="pointermove", trusted=True, ctrl=False, buttons=1),
            dict(type="pointerup", trusted=True),
        ]
        smoke.evaluate = Mock(side_effect=[["scene moved"], True, events])
        smoke.gesture("Ctrl Offset handle", selector, [], ctrl=True)

        actions = browser.actions.call_args_list
        self.assertEqual(len(actions), 3)
        self.assertEqual(actions[0], call({"actions": [{"type": "key", "id": "key",
                                                        "actions": [{"type": "keyDown", "value": "\ue009"}]}]}))
        pointer, keyboard = actions[1].args[0]["actions"]
        release, = actions[2].args[0]["actions"]
        for source in (pointer, release):
            self.assertEqual(source["type"], "pointer")
            self.assertEqual(source["id"], "pointer")
            self.assertEqual(source["parameters"], {"pointerType": "mouse"})
        self.assertEqual([event["type"] for event in pointer["actions"]],
                         ["pointerMove", "pointerDown", "pause", *["pointerMove"] * 4])
        self.assertEqual([(event["x"], event["y"]) for event in pointer["actions"][3:]],
                         [(112, 108), (124, 116), (136, 126), (148, 136)])
        self.assertEqual(keyboard["id"], "key")
        self.assertEqual([event["type"] for event in keyboard["actions"]], ["pause", "pause", "keyUp"])
        self.assertEqual(keyboard["actions"][2]["value"], "\ue009")
        self.assertEqual(release["actions"], [{"type": "pointerUp", "button": 0}])

    def test_case_live_setup_enables_live_preview_and_gasket_before_generation(self):
        for settings in ("closed", "guide", "open"):
            with self.subTest(settings=settings):
                smoke = drag.Smoke(Mock())
                initial = {"revision": 3}
                gasket = {"revision": 4, "hardware": {"instances": [
                    {"mechanical": {"mount": "gasket"}}, {"mechanical": None},
                ]}}
                events = []
                smoke.project = Mock(return_value=initial)
                smoke.button = Mock(side_effect=lambda name: events.append(name))
                smoke.click = Mock(side_effect=lambda selector: events.append(selector))
                smoke.select_option = Mock(side_effect=lambda name, value: events.append((name, value)))
                smoke.persisted_after = Mock(side_effect=[None, gasket])
                # settings probe, [re-probe after opening], live-preview state,
                # then exact-ready polls.
                probes = [settings]
                if settings == "closed":
                    probes.append("guide")
                probes += ["false", "true", True]
                smoke.evaluate = Mock(side_effect=probes)
                smoke.prepare_case_live()
                expected = []
                if settings == "closed":
                    expected.append("Open Case workspace")
                if settings in ("closed", "guide"):
                    expected.append("Open full case settings")
                expected += ["Build", '[aria-label="Live preview"]',
                             ("Mount style", "Gasket mount"), "Update preview", "Build"]
                self.assertEqual(events, expected)
                self.assertEqual(smoke.persisted_after.call_args_list, [call(3), call(3)])

    def test_p95_and_gasket_anchors_helpers(self):
        self.assertEqual(drag.p95([]), 0.0)
        self.assertEqual(drag.p95([1.0]), 1.0)
        self.assertEqual(drag.p95([float(value) for value in range(100)]), 95.0)
        project = {"mechanical": None, "hardware": {"instances": [
            {"mechanical": {"gasketLayout": {"supports": [{"id": "s1", "anchor": 0.4}]}}},
            {"mechanical": {"gasketLayout": None}},
        ]}}
        self.assertEqual(drag.gasket_anchors(project), {"s1": 0.4})
        self.assertEqual(drag.gasket_anchors({}), {})

    def test_cli_defaults_to_all_and_propagates_a_failure(self):
        with patch.object(drag, "run") as run:
            for argv, suite in (([], "all"), (["--suite", "drag"], "drag"),
                                (["--suite", "collision"], "collision"),
                                (["--suite", "case-live"], "case-live")):
                with self.subTest(suite=suite):
                    self.assertEqual(drag.main(argv), 0)
                    self.assertEqual(run.call_args, call(suite, drag.SITE))
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                drag.main(["--suite", "unknown"])
            run.side_effect = RuntimeError("collision did not complete")
            with contextlib.redirect_stderr(io.StringIO()) as stderr:
                self.assertEqual(drag.main([]), 1)
            self.assertIn("FAIL collision did not complete", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
