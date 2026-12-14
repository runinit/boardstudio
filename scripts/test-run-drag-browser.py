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
        first_js, first_prefixes, first_exact = smoke.evaluate.call_args_list[0].args
        self.assertIn("canvas.width !== expectedW || canvas.height !== expectedH", first_js)
        self.assertIn("probe.renderer.pick(x * scaleX, y * scaleY)", first_js)
        self.assertEqual(first_prefixes, ["gasket-handle:", "case-mount:"])
        self.assertFalse(first_exact)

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
        smoke.case_construction_tours = Mock(side_effect=lambda: events.append("construction"))
        smoke.case_placement()
        self.assertEqual(events, ["observe", ("prepare", "gasket"), "rect", "tour", "magnetic",
                                  "battery", "construction"])

    def test_construction_tours_run_overlap_sandwich_and_socket_in_order(self):
        smoke = drag.Smoke(Mock())
        events = []
        smoke.case_overlap_tour = Mock(side_effect=lambda: events.append("overlap"))
        smoke.case_sandwich_tour = Mock(side_effect=lambda: events.append("sandwich"))
        smoke.case_socket_tour = Mock(side_effect=lambda: events.append("socket"))
        smoke.case_construction_tours()
        self.assertEqual(events, ["overlap", "sandwich", "socket"])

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

    def test_case_handle_point_exact_mode_forwards_exact_match_flag(self):
        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(return_value={"id": "case-battery", "x": 100, "y": 100})
        hit = smoke.case_handle_point(("case-battery",), exact=True)
        self.assertEqual(hit["id"], "case-battery")
        js, prefixes, exact_flag = smoke.evaluate.call_args.args
        self.assertEqual(prefixes, ["case-battery"])
        self.assertTrue(exact_flag)
        self.assertIn("prefixes.includes(id)", js)

    def test_case_battery_tour_verifies_section_height_map_accept_and_proxy_cleanup(self):
        class BatteryTourHarness:
            def __init__(self, accept_available=True, leak_battery_on_cancel=False, skip_cancel_frame=False):
                self.accept_available = accept_available
                self.leak_battery_on_cancel = leak_battery_on_cancel
                self.skip_cancel_frame = skip_cancel_frame
                self.battery_enabled = False
                self.revision = 10
                self.section_open = False
                self.height_map_open = False
                self.height_map_polls = 0
                self.battery_blocked = False
                self.proposal_open = False
                self.proposal_accepted = False
                self.frames = []
                self.events = []

            def current_proxies(self):
                proxies = ["live-proxy:battery"]
                if self.section_open:
                    proxies.append("live-proxy:battery-section-cut")
                if self.height_map_open:
                    proxies.append("live-proxy:battery-height-map")
                if self.proposal_open:
                    proxies.append("live-proxy:battery-proposal")
                return proxies

            def push_frame(self, cleared=False):
                proxies = (["live-proxy:battery"] if self.leak_battery_on_cancel else []) if cleared else self.current_proxies()
                self.frames.append({
                    "cleared": cleared,
                    "proxies": proxies,
                    "pointer": [120, 120],
                    "callout": None,
                    "guidance": None,
                })

            def drag_battery(self):
                self.battery_blocked = True
                self.push_frame()
                return [{"frame_count": 2}]

            def eval_js(self, script):
                if drag.BATTERY_SECTION_TOGGLE in script and ".click()" in script:
                    self.section_open = not self.section_open
                    self.events.append(("section_toggle", self.section_open))
                    self.push_frame()
                    return None
                if drag.BATTERY_HEIGHT_MAP_TOGGLE in script and ".click()" in script:
                    self.height_map_open = not self.height_map_open
                    if self.height_map_open:
                        self.height_map_polls = 0
                    self.events.append(("height_map_toggle", self.height_map_open))
                    self.push_frame()
                    return None
                if drag.BATTERY_FIND in script and ".click()" in script:
                    self.proposal_open = True
                    self.events.append(("find_click",))
                    self.push_frame()
                    return None
                if drag.BATTERY_PROPOSAL_ACCEPT in script and ".click()" in script:
                    self.proposal_open = False
                    self.battery_blocked = False
                    self.proposal_accepted = True
                    self.events.append(("proposal_accept",))
                    self.push_frame()
                    return None
                if drag.PLACEMENT_CANCEL in script and ".click()" in script:
                    self.section_open = False
                    self.height_map_open = False
                    self.proposal_open = False
                    self.battery_blocked = False
                    self.proposal_accepted = False
                    self.events.append(("placement_cancel",))
                    if not self.skip_cancel_frame:
                        self.push_frame(cleared=True)
                    return None
                if "cells sampled" in script:
                    self.height_map_polls += 1
                    done = self.height_map_open and self.height_map_polls >= 2
                    if done:
                        self.events.append(("height_map_completed",))
                    return done
                if drag.BATTERY_SECTION_SVG in script and drag.BATTERY_SECTION_TEXT in script:
                    return self.section_open
                if drag.BATTERY_SECTION_SVG in script:
                    return self.section_open
                if drag.BATTERY_HEIGHT_MAP_LEGEND in script and "aria-pressed" in script:
                    if "'true'" in script:
                        return self.height_map_open
                    return not self.height_map_open
                if "Find a fit" in script:
                    return self.battery_blocked
                if drag.BATTERY_PROPOSAL_CARD in script and drag.BATTERY_PROPOSAL_ACCEPT in script:
                    return self.proposal_open and self.accept_available
                if drag.BATTERY_PROPOSAL_CARD in script and "Find thinner placement" in script:
                    return (not self.proposal_open) and (not self.battery_blocked) and self.proposal_accepted
                if drag.BATTERY_FIND in script or drag.BATTERY_HEIGHT_MAP_TOGGLE in script or drag.BATTERY_SECTION_TOGGLE in script:
                    return True
                return True

        def make_smoke(harness, handle_id="case-battery"):
            smoke = drag.Smoke(Mock())
            smoke.project = Mock(side_effect=lambda: {
                "revision": harness.revision,
                "mechanical": {"battery": {"size": [30, 20, 6]} if harness.battery_enabled else None},
            })

            def toggle_battery(expected):
                harness.battery_enabled = expected
                harness.revision += 1

            smoke._toggle_battery_envelope = Mock(side_effect=toggle_battery)
            smoke.placement_open = Mock(side_effect=lambda target=None: harness.events.append(("open", target)))
            smoke.placement_close_panel = Mock(side_effect=lambda: harness.events.append(("close",)))
            smoke.arm_case_live = Mock(side_effect=lambda: harness.frames.clear())
            smoke.case_live_state = Mock(side_effect=lambda: {
                "frames": list(harness.frames),
                "state": {"sectionPlane": "XY", "sectionZMm": -2.0},
                "cameraPose": [0.0, 0.0, 0.0, 1.0, 0.0, 180.0, 35.0],
            })
            smoke.case_handle_point = Mock(return_value={"id": handle_id, "x": 320, "y": 240})
            smoke.case_canvas_rect = Mock(return_value={"left": 0, "top": 0, "width": 800, "height": 600})
            smoke.drag_legs = Mock(side_effect=lambda *a, **kw: harness.drag_battery())
            smoke.exact_geometry_ready = Mock(return_value=True)
            smoke.evaluate = Mock(side_effect=harness.eval_js)
            return smoke

        harness = BatteryTourHarness(accept_available=True)
        smoke = make_smoke(harness)
        with patch.object(drag, "input_actions") as mock_actions, patch("sys.stdout", new=io.StringIO()):
            smoke.case_battery_tour()

        smoke.case_handle_point.assert_called_once_with(("case-battery",), exact=True)
        self.assertGreaterEqual(mock_actions.call_count, 1)
        self.assertIn(("open", "Edit battery"), harness.events)
        self.assertIn(("section_toggle", True), harness.events)
        self.assertIn(("section_toggle", False), harness.events)
        self.assertIn(("height_map_toggle", True), harness.events)
        self.assertIn(("height_map_toggle", False), harness.events)
        self.assertIn(("height_map_completed",), harness.events)
        self.assertGreaterEqual(harness.height_map_polls, 2)
        self.assertIn(("find_click",), harness.events)
        self.assertIn(("proposal_accept",), harness.events)
        self.assertIn(("placement_cancel",), harness.events)
        self.assertTrue(harness.frames[-1]["cleared"])
        self.assertEqual(harness.frames[-1]["proxies"], [])
        self.assertFalse(harness.battery_enabled)

        orig_wait_for = drag.wait_for

        def fast_timeout_wait_for(fn, desc, timeout=10):
            return orig_wait_for(fn, desc, min(timeout, 0.05))

        # Negative control 1: missing Accept button after Find fails rather than silently bypassing.
        missing_accept = make_smoke(BatteryTourHarness(accept_available=False))
        # Negative control 2: selecting rotate handle instead of exact translation handle fails immediately.
        wrong_handle = make_smoke(BatteryTourHarness(accept_available=True), handle_id="case-battery-rotate")
        # Negative control 3: primary live-proxy:battery leak or missing cleared frame on Cancel fails.
        leaked_cancel = make_smoke(BatteryTourHarness(accept_available=True, leak_battery_on_cancel=True))
        stale_cancel = make_smoke(BatteryTourHarness(accept_available=True, skip_cancel_frame=True))

        with (
            patch.object(drag, "input_actions"),
            patch.object(drag, "wait_for", side_effect=fast_timeout_wait_for),
            patch("sys.stdout", new=io.StringIO()),
        ):
            with self.assertRaisesRegex(RuntimeError, "Accept button"):
                missing_accept.case_battery_tour()
            with self.assertRaisesRegex(RuntimeError, "exact case-battery"):
                wrong_handle.case_battery_tour()
            with self.assertRaisesRegex(RuntimeError, "cleared frame"):
                leaked_cancel.case_battery_tour()
            with self.assertRaisesRegex(RuntimeError, "cleared frame"):
                stale_cancel.case_battery_tour()

    def test_idle_handles_hidden_checks_mag_rail_handle_prefix_and_magnetic_tour_coverage(self):
        self.assertEqual(
            drag.CASE_EDIT_HANDLE_PREFIXES,
            ("gasket-handle:", "case-mount:", "mag-rail-handle:"),
        )
        self.assertNotIn("case-magnetic-rail:", drag.CASE_EDIT_HANDLE_PREFIXES)
        self.assertEqual(
            drag.CASE_EDIT_HANDLE_EXACT_IDS,
            ("case-battery", "case-battery-rotate"),
        )

        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(return_value=[])
        with patch("sys.stdout", new=io.StringIO()) as stdout:
            smoke.assert_idle_handles_hidden("with magnetic rails outside edit mode")
        self.assertIn("PASS Case idle handles stay hidden with magnetic rails outside edit mode", stdout.getvalue())
        js, prefixes, exact_ids = smoke.evaluate.call_args.args
        self.assertEqual(prefixes, ["gasket-handle:", "case-mount:", "mag-rail-handle:"])
        self.assertEqual(exact_ids, ["case-battery", "case-battery-rotate"])
        self.assertIn("prefixes.some(prefix => id.startsWith(prefix))", js)

        for bad_return in (["mag-rail-handle:rail-1"], None):
            with self.subTest(bad_return=bad_return):
                bad_smoke = drag.Smoke(Mock())
                bad_smoke.evaluate = Mock(return_value=bad_return)
                with self.assertRaisesRegex(RuntimeError, "hidden edit handles"):
                    bad_smoke.assert_idle_handles_hidden("with magnetic rails outside edit mode")

        source = Path(drag.__file__).read_text(encoding="utf-8")
        self.assertIn('self.assert_idle_handles_hidden("with magnetic rails outside edit mode")', source)

    def test_overlap_sandwich_and_socket_persisted_helpers(self):
        overlap = {"dropMm": 4.0, "skirtThicknessMm": 2.0, "radialClearanceMm": 0.3,
                   "edgeClearanceMm": 0.5}
        gasket = {"mechanical": {"architecture": {"kind": "gasket"}}}
        self.assertEqual(drag.architecture_of(gasket)["kind"], "gasket")
        self.assertIsNone(drag.overlap_of(gasket))
        self.assertIsNone(drag.overlap_of({}))
        gasket["mechanical"]["architecture"]["twoPiece"] = {"overlap": overlap}
        self.assertEqual(drag.overlap_of(gasket), overlap)
        self.assertEqual(drag.overlap_of({"mechanical": {"architecture": {
            "kind": "two-piece", "spec": {"overlap": overlap}}}}), overlap)
        for kind in ("top-mount", "bottom-mount", "integrated-plate"):
            with self.subTest(kind=kind):
                self.assertEqual(drag.overlap_of({"mechanical": {"architecture": {
                    "kind": kind, "twoPiece": {"overlap": overlap}}}}), overlap)
        for kind in ("rigid", "tray", "sandwich"):
            with self.subTest(kind=kind):
                self.assertIsNone(drag.overlap_of({"mechanical": {"architecture": {
                    "kind": kind, "twoPiece": {"overlap": overlap}}}}))

        layers = [{"id": "bottom", "kind": "closed-plate", "thickness": 3.0},
                  {"id": "mid", "kind": "open-mid-frame", "thickness": 8.1},
                  {"id": "plate", "kind": "switch-plate", "thickness": 1.5},
                  {"id": "bezel", "kind": "open-mid-frame", "thickness": 3.0}]
        sandwich = {"mechanical": {"architecture": {"kind": "sandwich", "layers": layers}}}
        self.assertEqual(drag.sandwich_layers(sandwich), layers)
        self.assertEqual(drag.sandwich_upper_thickness(sandwich), 3.0)
        # Frames below the SwitchPlate anchor never win, diffusers do.
        below = {"mechanical": {"architecture": {"kind": "sandwich", "layers": [
            {"id": "frame", "kind": "open-mid-frame", "thickness": 8.1},
            {"id": "plate", "kind": "switch-plate", "thickness": 1.5}]}}}
        self.assertIsNone(drag.sandwich_upper_thickness(below))
        diffuser = {"mechanical": {"architecture": {"kind": "sandwich", "layers": [
            {"id": "plate", "kind": "switch-plate", "thickness": 1.5},
            {"id": "glow", "kind": "diffuser", "thickness": 2.0}]}}}
        self.assertEqual(drag.sandwich_upper_thickness(diffuser), 2.0)
        self.assertEqual(drag.sandwich_layers(gasket), [])
        self.assertIsNone(drag.sandwich_upper_thickness(gasket))

        doc = {"parts": [{"id": "m1", "properties": {}},
                         {"id": "m2", "properties": {"socket": {"kind": "direct"}}}]}
        self.assertIsNone(drag.part_socket_of(doc, "m1"))
        self.assertEqual(drag.part_socket_of(doc, "m2"), {"kind": "direct"})
        self.assertIsNone(drag.part_socket_of(doc, "ghost"))
        moved = {"parts": [{"id": "m1", "properties": {"socket": {"kind": "assembly"}}},
                            {"id": "m2", "properties": {"socket": {"kind": "direct"}}}]}
        self.assertEqual(drag.changed_sockets(doc, moved), ["m1"])
        self.assertEqual(drag.changed_sockets(doc, doc), [])

        self.assertEqual(drag.MOUNT_STYLE_KINDS,
                         {"Tray": "tray", "Top mount": "top-mount", "Bottom mount": "bottom-mount",
                          "Gasket": "gasket", "Rigid": "rigid", "Sandwich": "sandwich",
                          "Clamped": "two-piece"})
        self.assertEqual(drag.SOCKET_LABELS["assembly-mill-max315"],
                         "Mill-Max 315 + pins (2.41 mm)")
        self.assertEqual(drag.SOCKET_LABELS["assembly-low-profile45"],
                         "4.5 mm machined + pins")
        self.assertEqual(drag.SOCKET_LABELS["direct"], "Direct solder (0 mm)")
        self.assertEqual(drag.PIN_LABELS["spring-pin"], "Spring pins")
        self.assertEqual(drag.PIN_LABELS["machined-round-pin"], "Machined round pins")
        self.assertEqual(drag.OVERLAP_DROP_SLIDER,
                         '[role="slider"][aria-label="Skirt drop slider"]')
        self.assertEqual(drag.SANDWICH_HEIGHT_SLIDER,
                         '[role="slider"][aria-label="Top case height slider"]')
        self.assertEqual(drag.MOUNTING_SECTION, '[data-case-finding="mounting"]')

    def test_select_mounting_style_skips_apply_and_handles_staged_preview(self):
        sandwich = {"revision": 7, "mechanical": {"architecture": {"kind": "sandwich"}}}
        smoke = drag.Smoke(Mock())
        smoke.project = Mock(return_value=sandwich)
        smoke.select_option = Mock()
        self.assertEqual(smoke.select_mounting_style("Sandwich"), sandwich)
        smoke.select_option.assert_not_called()

        # Direct commit: no Construction preview appears.
        gasket = {"revision": 10, "mechanical": {"architecture": {"kind": "gasket"}}}
        direct = drag.Smoke(Mock())
        direct.project = Mock(return_value=gasket)
        direct.select_option = Mock()
        direct.persisted_after = Mock(return_value=sandwich)
        direct.evaluate = Mock(return_value=False)
        direct.click = Mock()
        self.assertEqual(direct.select_mounting_style("Sandwich"), sandwich)
        direct.select_option.assert_called_once_with("Mounting style", "Sandwich")
        direct.click.assert_not_called()

        # Staged draft: the preview appears, Apply lands the single revision.
        staged = drag.Smoke(Mock())
        staged.project = Mock(return_value=gasket)
        staged.select_option = Mock()
        staged.persisted_after = Mock(side_effect=[None, sandwich, sandwich])
        staged.evaluate = Mock(return_value=True)
        staged.click = Mock()
        self.assertEqual(staged.select_mounting_style("Sandwich"), sandwich)
        staged.click.assert_called_once_with(f"{drag.CONSTRUCTION_PREVIEW} button", "Apply")

    def test_slider_preview_moves_value_without_revision_and_enter_commits_once(self):
        parse = drag.Smoke(Mock())
        parse.evaluate = Mock(side_effect=["4.5", None, "bogus"])
        self.assertEqual(parse.slider_value_now(drag.OVERLAP_DROP_SLIDER), 4.5)
        self.assertIsNone(parse.slider_value_now(drag.OVERLAP_DROP_SLIDER))
        self.assertIsNone(parse.slider_value_now(drag.OVERLAP_DROP_SLIDER))
        parse.evaluate = Mock(return_value="3.3")
        self.assertEqual(parse.slider_value(drag.SANDWICH_HEIGHT_SLIDER), 3.3)

        smoke = drag.Smoke(Mock())
        smoke.project = Mock(return_value={"revision": 10})
        smoke.slider_value_now = Mock(side_effect=[4.0, 4.5])
        smoke.focus_slider = Mock()
        with patch.object(drag, "key") as mock_key:
            self.assertEqual(smoke.slider_preview(drag.OVERLAP_DROP_SLIDER, 1), (4.0, 4.5))
            mock_key.assert_called_once_with(smoke.browser, drag.ARROW_RIGHT,
                                             "keyDown", "keyUp")
        self.assertEqual(smoke.slider_value_now.call_count, 2)

        committed = {"revision": 11}
        smoke.persisted_after = Mock(return_value=committed)
        with patch.object(drag, "key") as mock_key:
            self.assertEqual(smoke.slider_commit_enter(drag.OVERLAP_DROP_SLIDER, 10),
                             committed)
            mock_key.assert_called_once_with(smoke.browser, drag.ENTER, "keyDown", "keyUp")

        # A preview that moves the revision fails instead of silently committing.
        bad_preview = drag.Smoke(Mock())
        bad_preview.project = Mock(side_effect=[{"revision": 10}, {"revision": 11}])
        bad_preview.slider_value_now = Mock(side_effect=[4.0, 4.5])
        bad_preview.focus_slider = Mock()
        with patch.object(drag, "key"), \
                self.assertRaisesRegex(RuntimeError, "committed before Enter"):
            bad_preview.slider_preview(drag.OVERLAP_DROP_SLIDER, 1)

        # A commit landing anywhere but the next revision fails.
        bad_commit = drag.Smoke(Mock())
        bad_commit.persisted_after = Mock(return_value={"revision": 12})
        with patch.object(drag, "key"), \
                self.assertRaisesRegex(RuntimeError, "single revision"):
            bad_commit.slider_commit_enter(drag.OVERLAP_DROP_SLIDER, 10)

    def test_set_toggle_field_skips_click_when_already_set_and_waits_for_save(self):
        smoke = drag.Smoke(Mock())
        smoke.project = Mock(return_value={"revision": 10})
        smoke.evaluate = Mock(return_value="true")
        smoke.persisted_after = Mock()
        self.assertEqual(smoke.set_toggle_field("Seam gasket", True), {"revision": 10})
        smoke.persisted_after.assert_not_called()
        state_js = smoke.evaluate.call_args.args[0]
        self.assertIn('aria-checked', state_js)

        toggled = drag.Smoke(Mock())
        toggled.project = Mock(return_value={"revision": 10})
        toggled.persisted_after = Mock(return_value={"revision": 11})
        clicks = []

        def eval_js(script, *args):
            if "ctrl.click()" in script:
                clicks.append(args[0])
                return None
            return "true" if clicks else "false"

        toggled.evaluate = Mock(side_effect=eval_js)
        self.assertEqual(toggled.set_toggle_field("Seam gasket", True), {"revision": 11})
        self.assertEqual(clicks, ["Seam gasket"])

    def test_choice_kv_and_select_helpers_use_stable_contracts(self):
        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(return_value="Overlapping")
        self.assertEqual(smoke.choice_pressed(drag.OVERLAP_JOINT_GROUP), "Overlapping")
        js, group = smoke.evaluate.call_args.args
        self.assertIn('button[aria-pressed="true"]', js)
        self.assertEqual(group, drag.OVERLAP_JOINT_GROUP)

        smoke.click = Mock()
        smoke.click_choice(drag.OVERLAP_JOINT_GROUP, "Flush")
        smoke.click.assert_called_once_with(f"{drag.OVERLAP_JOINT_GROUP} button", "Flush")

        smoke.evaluate = Mock(return_value="1.50 – 4.50 mm")
        self.assertEqual(smoke.kv_value("Top case elevation"), "1.50 – 4.50 mm")
        js, label, root = smoke.evaluate.call_args.args
        self.assertIn(".od-kv", js)
        self.assertEqual((label, root), ("Top case elevation", None))

        smoke.evaluate = Mock(return_value="Mill-Max 315 + pins (2.41 mm)")
        self.assertEqual(smoke.select_text("Socket"), "Mill-Max 315 + pins (2.41 mm)")
        self.assertIn("aria-label", smoke.evaluate.call_args.args[0])

    def test_restore_project_undos_to_exact_content_within_its_bound(self):
        target = {"revision": 10, "mechanical": {"kind": "gasket"}}
        smoke = drag.Smoke(Mock())
        smoke.project = Mock(return_value=dict(target, revision=14))
        smoke.exact_geometry_ready = Mock(return_value=True)
        smoke.undo = Mock()
        smoke.restore_project(target)
        smoke.undo.assert_not_called()

        mid = {"revision": 13, "mechanical": {"kind": "sandwich"}}
        changed = {"revision": 12, "mechanical": {"kind": "sandwich", "layers": []}}
        looping = drag.Smoke(Mock())
        states = [changed, mid, dict(target, revision=15)]
        progress = {"index": 0}
        looping.project = Mock(side_effect=lambda: states[progress["index"]])
        looping.undo = Mock(side_effect=lambda: progress.update(
            index=min(progress["index"] + 1, len(states) - 1)))
        looping.persisted_after = Mock(return_value=mid)
        looping.exact_geometry_ready = Mock(return_value=True)
        looping.restore_project(target)
        self.assertEqual(looping.undo.call_count, 2)

        stuck = drag.Smoke(Mock())
        stuck.project = Mock(return_value=changed)
        stuck.undo = Mock()
        stuck.persisted_after = Mock(return_value=changed)
        with self.assertRaisesRegex(RuntimeError, "did not revert"):
            stuck.restore_project(target, max_undos=2)
        self.assertEqual(stuck.undo.call_count, 2)

    def test_case_overlap_tour_toggles_joint_previews_drop_and_restores(self):
        tour_before = {"revision": 10, "mechanical": {"architecture": {"kind": "gasket"}}}
        overlapped = {"revision": 11, "mechanical": {"architecture": {
            "kind": "gasket", "twoPiece": {"overlap": {
                "dropMm": 4.0, "skirtThicknessMm": 2.0, "radialClearanceMm": 0.3,
                "edgeClearanceMm": 0.5}}}}}
        committed = {"revision": 12, "mechanical": {"architecture": {
            "kind": "gasket", "twoPiece": {"overlap": {
                "dropMm": 5.0, "skirtThicknessMm": 2.0, "radialClearanceMm": 0.3,
                "edgeClearanceMm": 0.5}}}}}
        gasketed = {"revision": 13, "mechanical": {"architecture": {
            "kind": "gasket", "twoPiece": {"overlap": {
                "dropMm": 5.0, "skirtThicknessMm": 2.0, "radialClearanceMm": 0.3,
                "edgeClearanceMm": 0.5,
                "seamGasket": {"thicknessMm": 0.8, "widthMm": 1.0}}}}}}
        ungasketed = {"revision": 14, "mechanical": {"architecture": {
            "kind": "gasket", "twoPiece": {"overlap": {
                "dropMm": 5.0, "skirtThicknessMm": 2.0, "radialClearanceMm": 0.3,
                "edgeClearanceMm": 0.5}}}}}
        flushed = {"revision": 15, "mechanical": {"architecture": {
            "kind": "gasket", "twoPiece": {"overlap": None}}}}
        chain = [tour_before, overlapped, committed, gasketed, ungasketed, flushed]
        holder = {"current": tour_before, "phase": "flush"}

        def make_smoke():
            smoke = drag.Smoke(Mock())
            smoke.open_construction_settings = Mock()
            smoke.select_mounting_style = Mock()
            smoke.exact_geometry_ready = Mock(return_value=True)
            smoke.project = Mock(side_effect=lambda: holder["current"])
            smoke.persisted_after = Mock(
                side_effect=lambda rev: next((p for p in chain if p["revision"] > rev), None))

            def click_choice(group, option):
                holder["phase"] = "overlapping" if option == "Overlapping" else "flush"
                holder["current"] = overlapped if option == "Overlapping" else flushed

            smoke.click_choice = Mock(side_effect=click_choice)
            smoke.choice_pressed = Mock(side_effect=["Flush", "Overlapping", "Flush"])
            smoke.slider_preview = Mock(side_effect=[(4.0, 4.5), (4.0, 5.0)])
            smoke.slider_commit_enter = Mock(
                side_effect=lambda selector, rev: holder.update(current=committed) or committed)
            smoke.slider_value_now = Mock(return_value=4.0)

            def toggle(label, enabled):
                holder["current"] = gasketed if enabled else ungasketed
                return holder["current"]

            smoke.set_toggle_field = Mock(side_effect=toggle)
            smoke.restore_project = Mock()

            def eval_js(script, *args):
                target = args[0] if args else ""
                if target == drag.OVERLAP_JOINT_GROUP:
                    return True
                if target == drag.SEAM_GASKET_THICKNESS_SLIDER:
                    return holder["current"] is gasketed
                if target in (drag.OVERLAP_DROP_SLIDER, drag.OVERLAP_THICKNESS_SLIDER,
                              drag.OVERLAP_RADIAL_SLIDER, drag.OVERLAP_EDGE_SLIDER):
                    return holder["phase"] == "overlapping"
                return True

            smoke.evaluate = Mock(side_effect=eval_js)
            return smoke

        smoke = make_smoke()
        with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()) as stdout:
            smoke.case_overlap_tour()
        out = stdout.getvalue()
        self.assertIn("PASS Case overlap joint switch with shared defaults", out)
        self.assertIn("PASS Case overlap Skirt drop preview, Escape revert, and Enter commit", out)
        self.assertIn("PASS Case overlap seam gasket toggle and defaults", out)
        self.assertIn("PASS Case overlap Flush and exact restore", out)
        smoke.select_mounting_style.assert_not_called()
        smoke.restore_project.assert_called_once_with(tour_before)
        self.assertEqual(smoke.slider_preview.call_args_list,
                         [call(drag.OVERLAP_DROP_SLIDER, 1), call(drag.OVERLAP_DROP_SLIDER, 2)])

        # Negative control: an overlap that skips the shared defaults fails loudly.
        bad_chain = [dict(tour_before, revision=20)]
        bad_overlap = {"revision": 21, "mechanical": {"architecture": {
            "kind": "gasket", "twoPiece": {"overlap": {
                "dropMm": 9.0, "skirtThicknessMm": 2.0, "radialClearanceMm": 0.3,
                "edgeClearanceMm": 0.5}}}}}
        bad_chain.append(bad_overlap)
        bad = drag.Smoke(Mock())
        bad.open_construction_settings = Mock()
        bad.exact_geometry_ready = Mock(return_value=True)
        bad.project = Mock(side_effect=lambda: bad_chain[0])
        bad.persisted_after = Mock(return_value=bad_overlap)
        bad.click_choice = Mock()
        bad.choice_pressed = Mock(return_value="Flush")
        bad.evaluate = Mock(side_effect=lambda script, *args:
                                        not (args and args[0] == drag.OVERLAP_DROP_SLIDER))
        with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()), \
                self.assertRaisesRegex(RuntimeError, "shared defaults"):
            bad.case_overlap_tour()

    def test_case_sandwich_tour_covers_readouts_height_and_fit_branches(self):
        tour_before = {"revision": 10, "mechanical": {"architecture": {"kind": "gasket"}}}
        sandwich = {"revision": 11, "mechanical": {"architecture": {"kind": "sandwich", "layers": [
            {"id": "bottom", "kind": "closed-plate", "thickness": 3.0},
            {"id": "mid", "kind": "open-mid-frame", "thickness": 8.1},
            {"id": "plate", "kind": "switch-plate", "thickness": 1.5},
            {"id": "bezel", "kind": "open-mid-frame", "thickness": 3.0}]}}}
        committed = {"revision": 12, "mechanical": {"architecture": {"kind": "sandwich", "layers": [
            {"id": "bottom", "kind": "closed-plate", "thickness": 3.0},
            {"id": "mid", "kind": "open-mid-frame", "thickness": 8.1},
            {"id": "plate", "kind": "switch-plate", "thickness": 1.5},
            {"id": "bezel", "kind": "open-mid-frame", "thickness": 3.3}]}}}
        fitted = {"revision": 13, "mechanical": {"architecture": {"kind": "sandwich", "layers": [
            {"id": "bottom", "kind": "closed-plate", "thickness": 3.0},
            {"id": "mid", "kind": "open-mid-frame", "thickness": 8.1},
            {"id": "plate", "kind": "switch-plate", "thickness": 1.5},
            {"id": "bezel", "kind": "open-mid-frame", "thickness": 4.0}]}}}
        readouts = {"Top case elevation": "1.50 – 4.50 mm",
                    "Top case wall thickness": "2.0 mm",
                    "Minimum recommended height": "0.30 mm above plate"}

        def make_smoke(fit_disabled):
            holder = {"current": tour_before}
            smoke = drag.Smoke(Mock())
            smoke.open_construction_settings = Mock()
            smoke.select_mounting_style = Mock(
                side_effect=lambda style: holder.update(current=sandwich) or sandwich)
            smoke.exact_geometry_ready = Mock(return_value=True)
            smoke.project = Mock(side_effect=lambda: holder["current"])
            smoke.kv_value = Mock(side_effect=lambda label: readouts[label])
            smoke.slider_preview = Mock(return_value=(3.0, 3.3))
            smoke.slider_commit_enter = Mock(
                side_effect=lambda selector, rev: holder.update(current=committed) or committed)
            smoke.persisted_after = Mock(return_value=fitted)
            smoke.button = Mock(side_effect=lambda name: holder.update(current=fitted))
            smoke.restore_project = Mock()

            def eval_js(script, *args):
                if "Fit to components" in script and "find(" in script:
                    return fit_disabled
                return True

            smoke.evaluate = Mock(side_effect=eval_js)
            return smoke, holder

        smoke, _ = make_smoke(fit_disabled=True)
        with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()) as stdout:
            smoke.case_sandwich_tour()
        out = stdout.getvalue()
        self.assertIn("PASS Case sandwich controls and assistance readouts", out)
        self.assertIn("PASS Case sandwich Top case height preview and Enter commit", out)
        self.assertIn("PASS Case sandwich Fit to components already-fit guard", out)
        self.assertIn("PASS Case sandwich exact restore", out)
        smoke.select_mounting_style.assert_called_once_with("Sandwich")
        smoke.button.assert_not_called()
        smoke.restore_project.assert_called_once_with(tour_before)

        smoke, _ = make_smoke(fit_disabled=False)
        with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()) as stdout:
            smoke.case_sandwich_tour()
        self.assertIn("PASS Case sandwich Fit to components", stdout.getvalue())
        smoke.button.assert_called_once_with("Fit to components")

        # Negative control: a commit that drops the bezel delta fails loudly.
        thin = {"revision": 12, "mechanical": {"architecture": {"kind": "sandwich", "layers": [
            {"id": "bezel", "kind": "open-mid-frame", "thickness": 3.0}]}}}
        bad, _ = make_smoke(fit_disabled=True)
        bad.slider_commit_enter = Mock(return_value=thin)
        with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()), \
                self.assertRaisesRegex(RuntimeError, "previewed height delta"):
            bad.case_sandwich_tour()

    def test_case_socket_tour_covers_empty_and_rows_branches(self):
        # Empty 2x2 fixture: verifies the empty hint, places a real controller
        # via the Parts catalog, re-enters Case, then runs the full Socket/Pin
        # branch and restores the original controller-less fixture.
        tour_before = {"revision": 10, "mechanical": {"architecture": {"kind": "gasket"}},
                       "parts": []}
        after_placement = {"revision": 11, "mechanical": tour_before["mechanical"],
                           "parts": [{"id": "mcu-1", "properties": {}}]}
        empty_first = {"revision": 12, "mechanical": tour_before["mechanical"],
                       "parts": [{"id": "mcu-1", "properties": {"socket": {"kind": "direct"}}}]}
        empty_second = {"revision": 13, "mechanical": tour_before["mechanical"],
                        "parts": [{"id": "mcu-1", "properties": {"socket": {
                            "kind": "assembly", "pcb": {"kind": "mill-max315"},
                            "mcuPin": "machined-round-pin"}}}]}
        empty_pin = {"revision": 14, "mechanical": tour_before["mechanical"],
                     "parts": [{"id": "mcu-1", "properties": {"socket": {
                         "kind": "assembly", "pcb": {"kind": "mill-max315"},
                         "mcuPin": "spring-pin"}}}]}
        empty = drag.Smoke(Mock())
        empty.open_openings_section = Mock()
        empty.project = Mock(side_effect=[tour_before, after_placement])
        empty.mounting_card_count = Mock(side_effect=[0, 1])
        empty.add_controller_via_catalog = Mock(return_value="mcu-1")
        empty.open_workspace = Mock()
        empty.select_text = Mock(side_effect=["Library default · direct", "Machined round pins"])
        empty.select_option = Mock()
        empty.persisted_after = Mock(side_effect=[empty_first, empty_second, empty_pin])
        empty.kv_value = Mock(side_effect=lambda label, root=None: {
            "Seating height": "2.41 mm", "Socket groups": "left: 12 · right: 12",
            "Populated pins": "24", "Under-MCU clearance": "Bounds 12.7 × 27.9 mm, 2.4 mm tall",
        }[label])
        empty.restore_project = Mock()

        def empty_eval(script, *args):
            if "querySelector('h3')" in script:
                return "MCU mounting"
            if "p.od-hint" in script:
                return "Place a controller, display or socketed part to edit its mounting."
            return True

        empty.evaluate = Mock(side_effect=empty_eval)
        with patch("sys.stdout", new=io.StringIO()) as stdout:
            empty.case_socket_tour()
        out = stdout.getvalue()
        self.assertIn("PASS Case MCU mounting empty wiring", out)
        self.assertIn("PASS Case MCU mounting cards after controller placement (1)", out)
        self.assertIn("PASS Case MCU mounting Socket switch and readouts", out)
        self.assertIn("PASS Case MCU mounting Mating pins switch", out)
        self.assertIn("PASS Case MCU mounting exact restore", out)
        empty.add_controller_via_catalog.assert_called_once_with()
        empty.open_workspace.assert_called_once_with("Case")
        self.assertEqual(empty.open_openings_section.call_count, 2)
        self.assertEqual(empty.select_option.call_args_list,
                         [call("Socket", "Direct solder (0 mm)"),
                          call("Socket", "Mill-Max 315 + pins (2.41 mm)"),
                          call("Mating pins", "Spring pins")])
        # Restore targets the original controller-less fixture, so the placed
        # MCU is undone together with the socket edits.
        empty.restore_project.assert_called_once_with(tour_before)

        # Controller branch: two Socket switches move one part socket, readouts
        # track the assembly, and Mating pins retarget the same part.
        rows_before = {"revision": 20, "mechanical": {"architecture": {"kind": "gasket"}},
                       "parts": [{"id": "m1", "properties": {}}]}
        after_first = {"revision": 21, "mechanical": rows_before["mechanical"],
                       "parts": [{"id": "m1", "properties": {"socket": {"kind": "direct"}}}]}
        after_second = {"revision": 22, "mechanical": rows_before["mechanical"],
                        "parts": [{"id": "m1", "properties": {"socket": {
                            "kind": "assembly", "pcb": {"kind": "mill-max315"},
                            "mcuPin": "machined-round-pin"}}}]}
        after_pin = {"revision": 23, "mechanical": rows_before["mechanical"],
                     "parts": [{"id": "m1", "properties": {"socket": {
                         "kind": "assembly", "pcb": {"kind": "mill-max315"},
                         "mcuPin": "spring-pin"}}}]}
        chain = [after_first, after_second, after_pin]
        rows = drag.Smoke(Mock())
        rows.open_openings_section = Mock()
        rows.project = Mock(return_value=rows_before)
        rows.mounting_card_count = Mock(return_value=1)
        rows.add_controller_via_catalog = Mock()
        rows.open_workspace = Mock()
        rows.evaluate = Mock(return_value="MCU mounting")
        rows.select_text = Mock(side_effect=["Library default · direct", "Machined round pins"])
        rows.select_option = Mock()
        rows.persisted_after = Mock(side_effect=chain)
        rows.kv_value = Mock(side_effect=lambda label, root=None: {
            "Seating height": "2.41 mm", "Socket groups": "left: 12 · right: 12",
            "Populated pins": "24", "Under-MCU clearance": "12.7 × 27.9 mm, 2.4 mm tall",
        }[label])
        rows.restore_project = Mock()
        with patch("sys.stdout", new=io.StringIO()) as stdout:
            rows.case_socket_tour()
        out = stdout.getvalue()
        self.assertIn("PASS Case MCU mounting Socket switch and readouts", out)
        self.assertIn("PASS Case MCU mounting Mating pins switch", out)
        self.assertIn("PASS Case MCU mounting exact restore", out)
        self.assertNotIn("cards after controller placement", out)
        rows.add_controller_via_catalog.assert_not_called()
        rows.open_workspace.assert_not_called()
        rows.open_openings_section.assert_called_once_with()
        self.assertEqual(rows.select_option.call_args_list,
                         [call("Socket", "Direct solder (0 mm)"),
                          call("Socket", "Mill-Max 315 + pins (2.41 mm)"),
                          call("Mating pins", "Spring pins")])
        rows.restore_project.assert_called_once_with(rows_before)

        # Negative control: a Socket switch that moves zero parts fails loudly.
        stuck = drag.Smoke(Mock())
        stuck.open_openings_section = Mock()
        stuck.project = Mock(return_value=rows_before)
        stuck.mounting_card_count = Mock(return_value=1)
        stuck.evaluate = Mock(return_value="MCU mounting")
        stuck.select_text = Mock(return_value="Library default · direct")
        stuck.select_option = Mock()
        stuck.persisted_after = Mock(return_value=rows_before)
        with patch("sys.stdout", new=io.StringIO()), \
                self.assertRaisesRegex(RuntimeError, "exactly one part socket"):
            stuck.case_socket_tour()

        # Negative control: mounting cards that stay empty after the controller
        # placement fail loudly instead of running the Socket branch on zero cards.
        no_cards = drag.Smoke(Mock())
        no_cards.open_openings_section = Mock()
        no_cards.project = Mock(return_value=tour_before)
        no_cards.mounting_card_count = Mock(side_effect=[0, 0, 0, 0, 0])
        no_cards.add_controller_via_catalog = Mock(return_value="mcu-1")
        no_cards.open_workspace = Mock()

        def no_cards_eval(script, *args):
            if "querySelector('h3')" in script:
                return "MCU mounting"
            if "p.od-hint" in script:
                return "Place a controller, display or socketed part to edit its mounting."
            return True

        no_cards.evaluate = Mock(side_effect=no_cards_eval)
        orig_wait_for = drag.wait_for

        def fast_timeout_wait_for(fn, desc, timeout=10):
            return orig_wait_for(fn, desc, min(timeout, 0.05))

        with patch.object(drag, "wait_for", side_effect=fast_timeout_wait_for), \
                patch("sys.stdout", new=io.StringIO()), \
                self.assertRaisesRegex(RuntimeError, "cards after controller placement"):
            no_cards.case_socket_tour()
        no_cards.add_controller_via_catalog.assert_called_once_with()

    def test_controller_fixture_part_helpers(self):
        self.assertEqual(drag.part_ids_of({}), set())
        self.assertEqual(drag.part_ids_of({"parts": []}), set())
        self.assertEqual(drag.part_ids_of({"parts": [{"id": "a"}, {"id": None}, {}]}), {"a"})
        before = {"parts": [{"id": "m1"}, {"id": "m2"}]}
        after = {"parts": [{"id": "m2"}, {"id": "mcu-1"}, {"id": "m1"}]}
        self.assertEqual(drag.added_part_ids(before, after), ["mcu-1"])
        self.assertEqual(drag.added_part_ids(before, before), [])
        self.assertEqual(drag.added_part_ids({}, after), ["m1", "m2", "mcu-1"])
        self.assertEqual(drag.PARTS_CATALOG_SECTION, '[aria-label="Parts catalog"]')
        self.assertEqual(drag.PARTS_SEARCH, '[aria-label="Search footprints"]')
        self.assertEqual(drag.PARTS_FILTER_GROUP, '[role="group"][aria-label="Filter parts"]')
        self.assertEqual(drag.PARTS_CONTROLLERS_GROUP, '[role="group"][aria-label="Controllers"]')
        self.assertEqual(drag.PARTS_PLACE_CONTROLLER, "+ Place controller")
        self.assertEqual(drag.MCU_SEARCH_TEXT, "nice nano")
        self.assertEqual(drag.LAYOUT_PLACEMENT_HINT, "Click or Enter to place")

    def test_open_workspace_skips_click_when_already_active(self):
        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(return_value="parts")
        smoke.button = Mock()
        smoke.open_workspace("Parts")
        smoke.button.assert_not_called()
        self.assertIn("dataset.workspace", smoke.evaluate.call_args.args[0])

        switching = drag.Smoke(Mock())
        switching.evaluate = Mock(side_effect=["layout", "parts"])
        switching.button = Mock()
        switching.open_workspace("Parts")
        switching.button.assert_called_once_with("Open Parts workspace")

    def test_set_text_value_uses_native_setter_and_waits_for_exact_text(self):
        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(side_effect=[None, True])
        smoke.set_text_value(drag.PARTS_SEARCH, "nice nano")
        self.assertEqual(smoke.evaluate.call_count, 2)
        first_js, selector_arg, value_arg = smoke.evaluate.call_args_list[0].args
        self.assertIn("root.matches('input') ? root : root.querySelector('input')", first_js)
        self.assertIn("dispatchEvent(new Event('input'", first_js)
        self.assertEqual(selector_arg, drag.PARTS_SEARCH)
        self.assertEqual(value_arg, "nice nano")
        wait_js, wait_sel, wait_val = smoke.evaluate.call_args_list[1].args
        self.assertIn("input?.value === expected", wait_js)
        self.assertEqual((wait_sel, wait_val), (drag.PARTS_SEARCH, "nice nano"))

    def test_click_catalog_row_matches_case_insensitively_and_waits_for_pressed(self):
        smoke = drag.Smoke(Mock())
        smoke.evaluate = Mock(side_effect=[None, True])
        smoke.click_catalog_row(drag.PARTS_CONTROLLERS_GROUP, "nice nano")
        self.assertEqual(smoke.evaluate.call_count, 2)
        first_js, group_arg, needle_arg = smoke.evaluate.call_args_list[0].args
        self.assertIn("toLowerCase().includes(needle.toLowerCase())", first_js)
        self.assertIn("row.click()", first_js)
        self.assertEqual((group_arg, needle_arg),
                         (drag.PARTS_CONTROLLERS_GROUP, "nice nano"))
        wait_js, wait_group, wait_needle = smoke.evaluate.call_args_list[1].args
        self.assertIn('button[aria-pressed="true"]', wait_js)
        self.assertEqual((wait_group, wait_needle),
                         (drag.PARTS_CONTROLLERS_GROUP, "nice nano"))

    def test_add_controller_via_catalog_places_exactly_one_part_with_enter(self):
        before = {"revision": 10, "parts": []}
        after = {"revision": 11, "parts": [{"id": "mcu-1", "properties": {}}]}

        def layout_eval(script, *args):
            if "dataset.workspace" in script:
                return "layout"
            return True

        smoke = drag.Smoke(Mock())
        smoke.project = Mock(side_effect=[before, before])
        smoke.open_workspace = Mock()
        smoke.choice_pressed = Mock(return_value="All")
        smoke.click_choice = Mock()
        smoke.set_text_value = Mock()
        smoke.click_catalog_row = Mock()
        smoke.button = Mock()
        smoke.persisted_after = Mock(return_value=after)
        smoke.evaluate = Mock(side_effect=layout_eval)
        with patch.object(drag, "key") as mock_key, \
                patch("sys.stdout", new=io.StringIO()) as stdout:
            self.assertEqual(smoke.add_controller_via_catalog(), "mcu-1")
            mock_key.assert_called_once_with(smoke.browser, drag.ENTER, "keyDown", "keyUp")
        self.assertIn("PASS Case MCU mounting controller placed via Parts catalog (mcu-1)",
                      stdout.getvalue())
        smoke.open_workspace.assert_called_once_with("Parts")
        smoke.click_choice.assert_called_once_with(drag.PARTS_FILTER_GROUP, "Controllers")
        smoke.set_text_value.assert_called_once_with(drag.PARTS_SEARCH, "nice nano")
        smoke.click_catalog_row.assert_called_once_with(
            drag.PARTS_CONTROLLERS_GROUP, "nice nano")
        smoke.button.assert_called_once_with("+ Place controller")
        smoke.persisted_after.assert_called_once_with(10)

        # Already filtered to Controllers: no redundant filter click.
        filtered = drag.Smoke(Mock())
        filtered.project = Mock(side_effect=[before, before])
        filtered.open_workspace = Mock()
        filtered.choice_pressed = Mock(return_value="Controllers")
        filtered.click_choice = Mock()
        filtered.set_text_value = Mock()
        filtered.click_catalog_row = Mock()
        filtered.button = Mock()
        filtered.persisted_after = Mock(return_value=after)
        filtered.evaluate = Mock(side_effect=layout_eval)
        with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()):
            self.assertEqual(filtered.add_controller_via_catalog(), "mcu-1")
        filtered.click_choice.assert_not_called()

        # A placement that adds zero or two parts fails loudly.
        for bad_after, message in ((before, "one added controller"),
                                   ({"revision": 11, "parts": [
                                       {"id": "a"}, {"id": "b"}]}, "one added controller")):
            with self.subTest(bad_after=bad_after):
                bad = drag.Smoke(Mock())
                bad.project = Mock(side_effect=[before, before])
                bad.open_workspace = Mock()
                bad.choice_pressed = Mock(return_value="Controllers")
                bad.set_text_value = Mock()
                bad.click_catalog_row = Mock()
                bad.button = Mock()
                bad.persisted_after = Mock(return_value=bad_after)
                bad.evaluate = Mock(side_effect=layout_eval)
                with patch.object(drag, "key"), patch("sys.stdout", new=io.StringIO()), \
                        self.assertRaisesRegex(RuntimeError, message):
                    bad.add_controller_via_catalog()


if __name__ == "__main__":
    unittest.main()
