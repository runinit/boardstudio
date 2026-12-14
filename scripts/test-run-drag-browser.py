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
    def test_undo_and_view_menu_open_only_when_collapsed_and_wait_for_collapse(self):
        for expanded in ("false", "true"):
            with self.subTest(kind="undo", expanded=expanded):
                smoke = drag.Smoke(Mock())
                events = []
                smoke.evaluate = Mock(side_effect=[expanded, True])
                smoke.click = Mock(
                    side_effect=lambda selector, name=None: events.append((selector, name))
                )
                smoke.undo()
                expected = []
                if expanded != "true":
                    expected.append(('button[aria-label="Project"][aria-haspopup="menu"]', None))
                expected.append(('[role="menu"][aria-label="Project"] [role="menuitem"]', "Undo"))
                self.assertEqual(events, expected)
                self.assertEqual(
                    smoke.evaluate.call_args_list[0].args[1:],
                    ('button[aria-label="Project"][aria-haspopup="menu"]',),
                )

            with self.subTest(kind="view_menu", expanded=expanded):
                smoke = drag.Smoke(Mock())
                events = []
                smoke.evaluate = Mock(side_effect=[expanded, True])
                smoke.click = Mock(
                    side_effect=lambda selector, name=None: events.append((selector, name))
                )
                smoke.view_menu("Fit board")
                expected = []
                if expanded != "true":
                    expected.append(('[data-dock-menu="view"]', None))
                expected.append(('[data-dock-flyout="view"] [role^="menuitem"]', "Fit board"))
                self.assertEqual(events, expected)
                self.assertEqual(
                    smoke.evaluate.call_args_list[0].args[1:],
                    ('[data-dock-menu="view"]',),
                )

    def test_build_popover_toggles_only_when_requested_state_differs(self):
        smoke = drag.Smoke(Mock())
        # Each open also waits for the flyout to report expanded.
        smoke.evaluate = Mock(side_effect=["true", "true", "false", "true", "true", "false"])
        smoke.button = Mock()
        smoke.open_case_build_menu()
        smoke.open_case_build_menu()
        smoke.close_case_build_menu()
        smoke.close_case_build_menu()
        self.assertEqual(smoke.button.call_args_list, [call("Build"), call("Build")])
        for probe in smoke.evaluate.call_args_list:
            self.assertEqual(probe.args[1:], ('[data-dock-menu="build"]',))

    def test_collision_setup_waits_for_its_rigid_edit_before_generation(self):
        for settings in ("open", "guide", "closed"):
            with self.subTest(settings=settings):
                smoke = drag.Smoke(Mock())
                initial = {"revision": 3}
                rigid = {"revision": 4, "hardware": {"instances": [
                    {"mechanical": {"architecture": {"kind": "rigid"}}}, {"mechanical": None},
                ]}}
                events = []
                smoke.project = Mock(return_value=initial)
                smoke.button = Mock(side_effect=lambda name: events.append(name))
                # Entry probe (waited), re-probe after opening when closed,
                # then opening Build (probe + waited expansion), the
                # live-preview state polls, and re-opening Build after the
                # separate Rigid action.
                probes = [settings]
                if settings == "closed":
                    probes.append("guide")
                probes += ["false", "true", "true", "false", "false", "true"]
                smoke.exact_geometry_ready = Mock(side_effect=lambda: events.append("Exact geometry") or True)
                smoke.evaluate = Mock(side_effect=probes)
                smoke.click = Mock(side_effect=lambda selector, name=None: events.append(name or selector))
                smoke.select_option = Mock(side_effect=lambda name, value: events.append((name, value)))
                smoke.persisted_after = Mock(side_effect=[None, rigid])
                smoke.prepare_collision()
                expected = []
                if settings == "closed":
                    expected.append("Open Case workspace")
                if settings in ("closed", "guide"):
                    expected.append("Open full case settings")
                expected += ["Build", "Exact geometry", "Live preview", ("Mounting style", "Rigid"),
                             "Build", "Update preview"]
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
        for settings in ("closed", "guide", "open", "build_open"):
            with self.subTest(settings=settings):
                smoke = drag.Smoke(Mock())
                initial = {"revision": 3}
                gasket = {"revision": 4, "hardware": {"instances": [
                    {"mechanical": {"architecture": {"kind": "gasket"}}}, {"mechanical": None},
                ]}}
                events = []
                smoke.project = Mock(return_value=initial)
                smoke.button = Mock(side_effect=lambda name: events.append(name))
                smoke.click = Mock(side_effect=lambda selector, name=None: events.append(name or selector))
                smoke.select_option = Mock(side_effect=lambda name, value: events.append((name, value)))
                smoke.persisted_after = Mock(side_effect=[None, gasket])
                # Re-open Build after the inspector edit dismisses it. Each
                # open consumes a probe plus the waited expansion probe.
                probes = [settings]
                if settings == "closed":
                    probes.append("guide")
                if settings != "build_open":
                    probes += ["false", "true"]
                probes += ["false", "true", "false", "true", "true", True]
                smoke.evaluate = Mock(side_effect=probes)
                smoke.prepare_case_live()
                expected = []
                if settings == "closed":
                    expected.append("Open Case workspace")
                if settings in ("closed", "guide"):
                    expected.append("Open full case settings")
                if settings != "build_open":
                    expected.append("Build")
                expected += ["Live preview", ("Mounting style", "Gasket"),
                             "Build", "Update preview", "Build"]
                self.assertEqual(events, expected)
                self.assertEqual(smoke.persisted_after.call_args_list, [call(3), call(3)])

    def test_p95_and_gasket_anchors_helpers(self):
        self.assertEqual(drag.p95([]), 0.0)
        self.assertEqual(drag.p95([1.0]), 1.0)
        self.assertEqual(drag.p95([float(value) for value in range(100)]), 95.0)
        project = {"mechanical": None, "hardware": {"instances": [
            {"mechanical": {"gasketSupports": [{"id": "s1", "anchor": 0.4}]}},
            {"mechanical": {"gasketSupports": None}},
        ]}}
        self.assertEqual(drag.gasket_anchors(project), {"s1": 0.4})
        self.assertEqual(drag.gasket_anchors({}), {})

    def test_cli_defaults_to_all_and_propagates_a_failure(self):
        with patch.object(drag, "run") as run:
            for argv, suite in (([], "all"), (["--suite", "drag"], "drag"),
                                (["--suite", "collision"], "collision"),
                                (["--suite", "case-live"], "case-live"),
                                (["--suite", "case-placement"], "case-placement")):
                with self.subTest(suite=suite):
                    self.assertEqual(drag.main(argv), 0)
                    self.assertEqual(run.call_args, call(suite, drag.SITE))
            with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
                drag.main(["--suite", "unknown"])
            run.side_effect = RuntimeError("collision did not complete")
            with contextlib.redirect_stderr(io.StringIO()) as stderr:
                self.assertEqual(drag.main([]), 1)
            self.assertIn("FAIL collision did not complete", stderr.getvalue())

    def test_wait_for_logs_elapsed_duration_when_requested_or_slow(self):
        with patch.dict("os.environ", {"BOARDSTUDIO_WAIT_TIMINGS": "1"}):
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                self.assertEqual(drag.wait_for(lambda: "ok", "fast probe", timeout=1), "ok")
            self.assertRegex(stdout.getvalue(), r"^WAIT \d+\.\d{2}s fast probe\n$")
        with self.assertRaises(RuntimeError) as ctx:
            drag.wait_for(lambda: None, "never ready", timeout=0.02)
        self.assertRegex(str(ctx.exception), r"timed out waiting for never ready after \d+\.\d{2}s")

    def test_case_handle_point_accepts_multiple_prefixes_and_waits_for_stable_box_and_submissions(self):
        smoke = drag.Smoke(Mock())
        moving_box = {"id": "case-mount:suspension/m1", "x": 42, "y": 84, "box": [0, 0, 800, 600], "submissions": 2}
        resized = {"id": "case-mount:suspension/m1", "x": 42, "y": 84, "box": [0, 0, 640, 600], "submissions": 2}
        uploaded = {"id": "case-mount:suspension/m1", "x": 42, "y": 84, "box": [0, 0, 640, 600], "submissions": 3}
        smoke.evaluate = Mock(side_effect=[moving_box, resized, uploaded, uploaded])
        with patch.object(drag.time, "sleep"):
            result = smoke.case_handle_point(("gasket-handle:", "case-mount:"))
        self.assertEqual(result, uploaded)
        self.assertEqual(smoke.evaluate.call_count, 4)
        first_js, first_prefixes = smoke.evaluate.call_args_list[0].args
        self.assertIn("canvas.width !== expectedW || canvas.height !== expectedH", first_js)
        self.assertIn("probe.renderer.pick(x * scaleX, y * scaleY)", first_js)
        self.assertEqual(first_prefixes, ["gasket-handle:", "case-mount:"])

    def test_case_placement_suite_boots_gasket_directly_for_unblocked_apply(self):
        smoke = drag.Smoke(Mock())
        events = []
        smoke.observe_case_live = Mock(side_effect=lambda: events.append("observe"))
        smoke.prepare_case_live = Mock(side_effect=lambda *, mount="gasket": events.append(("prepare", mount)))
        smoke.case_canvas_rect = Mock(side_effect=lambda: events.append("rect"))
        smoke.evaluate = Mock(return_value=True)
        smoke.case_placement_tour = Mock(side_effect=lambda: events.append("tour"))
        smoke.case_magnetic_tour = Mock(side_effect=lambda: events.append("magnetic"))
        smoke.case_battery_tour = Mock(side_effect=lambda: events.append("battery"))
        smoke.case_placement()
        self.assertEqual(events, ["observe", ("prepare", "gasket"), "rect", "tour", "magnetic", "battery"])

    def test_magnetic_closure_helpers_read_persisted_architecture(self):
        rails = {"mechanical": {"architecture": {"style": "o-ring", "closure": {
            "kind": "magnetic-rails", "profile": {"kind": "disc-array", "spacingMm": 8.0}}},
            "magneticRails": [{"id": "r1"}]}, "hardware": {"instances": []}}
        self.assertEqual(drag.gasket_style_of(rails), "o-ring")
        self.assertEqual(drag.closure_kind_of(rails), "magnetic-rails")
        self.assertEqual(drag.rail_profile_of(rails), "disc-array")
        self.assertEqual(drag.magnetic_rail_anchors(rails), [{"id": "r1"}])
        bar = {"mechanical": {"architecture": {"closure": {"kind": "magnetic-rails"}}}}
        self.assertEqual(drag.rail_profile_of(bar), "bar")
        magnets = {"mechanical": None, "hardware": {"instances": [
            {"mechanical": {"architecture": {"closure": {"kind": "magnets"}}}}]}}
        self.assertEqual(drag.closure_kind_of(magnets), "magnets")
        self.assertIsNone(drag.rail_profile_of(magnets))
        self.assertIsNone(drag.closure_kind_of({}))
        self.assertEqual(drag.CLOSURE_LABELS["magnetic-rails"], "Magnetic rails")
        self.assertEqual(drag.RAIL_PROFILE_LABELS["disc-array"], "Circular disc array")
        self.assertEqual(drag.RAIL_LENGTH, '[data-testid="placement-rail-length"]')
        self.assertEqual(drag.RAIL_FILL_RUN, '[data-testid="placement-rail-fill-run"]')
        self.assertEqual(drag.RAIL_REMOVE, '[data-testid="placement-rail-remove"]')

    def test_select_closure_uses_dropdown_labels_and_waits_for_persistence(self):
        smoke = drag.Smoke(Mock())
        events = []
        before = {"revision": 3, "mechanical": {"architecture": {"closure": {"kind": "screws"}}}}
        after = {"revision": 4, "mechanical": {"architecture": {"closure": {"kind": "magnetic-rails"}}}}
        smoke.project = Mock(return_value=before)
        smoke.select_option = Mock(side_effect=lambda name, value: events.append((name, value)))
        smoke.persisted_after = Mock(return_value=after)
        self.assertEqual(smoke.select_closure("magnetic-rails"), after)
        self.assertEqual(events, [("Case closure", "Magnetic rails")])
        self.assertEqual(smoke.persisted_after.call_args_list, [call(3)])
        # Already on the requested closure: no selection, no wait.
        smoke.select_option.reset_mock()
        smoke.project = Mock(return_value=after)
        self.assertEqual(smoke.select_closure("magnetic-rails"), after)
        smoke.select_option.assert_not_called()

    def test_set_testid_value_unwraps_wrapper_container_and_checks_numeric_tolerance(self):
        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(side_effect=[None, True])
        smoke.set_testid_value(drag.RAIL_LENGTH, 32.0)
        self.assertEqual(smoke.evaluate.call_count, 2)
        first_js, selector_arg, value_arg = smoke.evaluate.call_args_list[0].args
        self.assertIn("root.matches('input') ? root : root.querySelector('input')", first_js)
        self.assertEqual(selector_arg, drag.RAIL_LENGTH)
        self.assertEqual(value_arg, "32.0")
        wait_js, wait_sel, wait_val = smoke.evaluate.call_args_list[1].args
        self.assertIn("Math.abs(parsed - Number(expected)) < 0.05", wait_js)
        self.assertEqual((wait_sel, wait_val), (drag.RAIL_LENGTH, "32.0"))

    def test_observe_case_live_tracks_state_and_camera_pose(self):
        smoke = drag.Smoke(Mock())
        smoke.browser.execute_async = Mock(return_value=None)
        smoke.observe_case_live()
        probe_js = smoke.browser.execute_async.call_args.args[0]
        self.assertIn("Renderer.prototype.setState", probe_js)
        self.assertIn("probe.lastState", probe_js)

        smoke.evaluate = Mock(return_value={"frames": [], "scenes": 0, "submissions": 1,
                                            "state": {"translucentAssembly": True,
                                                      "forceShowHardware": True},
                                            "cameraPose": [0.0, 0.0, 0.0, 1.0, 0.5, 200.0, 45.0]})
        live = smoke.case_live_state()
        self.assertTrue(live["state"]["translucentAssembly"])
        self.assertTrue(live["state"]["forceShowHardware"])
        self.assertEqual(len(live["cameraPose"]), 7)
        state_js = smoke.evaluate.call_args.args[0]
        self.assertIn("cameraPose", state_js)
        self.assertIn("probe.lastState", state_js)

    def test_magnetic_escape_checks_camera_displacement_before_escape(self):
        source = Path(drag.__file__).read_text(encoding="utf-8")
        self.assertIn("orbit did not move cameraPose before Escape test", source)

    def test_battery_tour_selectors_and_keep_mounted_assertions_exist(self):
        self.assertEqual(drag.BATTERY_FIND, '[data-testid="battery-find-placement"]')
        self.assertEqual(drag.BATTERY_PROPOSAL_CARD, '[data-testid="battery-proposal-card"]')
        self.assertEqual(drag.BATTERY_PROPOSAL_DISMISS, '[data-testid="battery-proposal-dismiss"]')
        self.assertEqual(drag.BATTERY_HEIGHT_MAP_TOGGLE, '[data-testid="battery-height-map-toggle"] button')
        self.assertEqual(drag.BATTERY_HEIGHT_MAP_LEGEND, '[data-testid="battery-height-map-legend"]')
        self.assertEqual(drag.BATTERY_SECTION_TOGGLE, '[data-testid="battery-section-toggle"]')
        self.assertEqual(drag.BATTERY_SECTION_SVG, '[data-testid="battery-section-svg"]')
        self.assertEqual(drag.BATTERY_SECTION_TEXT, '[data-testid="battery-section-text"]')
        source = Path(drag.__file__).read_text(encoding="utf-8")
        self.assertIn("Edit battery", source)
        self.assertIn("collapsed vertical section must not mount SVG before opening", source)


if __name__ == "__main__":
    unittest.main()
