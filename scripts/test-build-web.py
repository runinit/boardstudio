#!/usr/bin/env python3
"""Focused tests for ordinary Dioxus release assembly."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import threading
import time
import tomllib
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("build_web", Path(__file__).with_name("build-web.py"))
BUILD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUILD)


class BuildWebTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def write(self, relative, content):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        return path

    def test_provider_commands_use_retained_build_steps(self):
        joined = "\n".join(" ".join(command) for command in BUILD.provider_commands())
        self.assertNotIn("wasm-pack build core", joined)
        self.assertNotIn("web/crates/workers", joined)
        for retained in ("web/crates/cad-worker", "web/crates/mechanical-worker",
                         "web/crates/offline-worker", "cad/scripts/build-cad-wasm.py",
                         "stage-ergogen-models.py"):
            self.assertIn(retained, joined)

    def test_fast_provider_commands_skip_wasm_opt_and_the_shipped_ones_keep_it(self):
        def builds(fast):
            return [command for command in BUILD.provider_commands(fast)
                    if command[:2] == ["wasm-pack", "build"]]

        fast, release = builds(True), builds(False)
        self.assertEqual(len(fast), 4)
        for command in fast:
            self.assertIn("--no-opt", command)
            self.assertNotIn("--release", command)
            profile = command.index("--profile")
            self.assertEqual(command[profile + 1], "wasm-check")
        for command in release:
            self.assertNotIn("--no-opt", command)
            self.assertIn("--release", command)
            self.assertNotIn("--profile", command)
        cad = [command for command in BUILD.provider_commands(True) if "cad/scripts/build-cad-wasm.py" in command]
        self.assertEqual(cad, [[BUILD.sys.executable, "cad/scripts/build-cad-wasm.py", "--no-opt"]])

    def test_bindgen_lookup_prefers_local_patched_pair(self):
        tools = BUILD.wasm_bindgen_tools
        root = self.root
        binary = self.write("patched/wasm-bindgen", b"")
        fallback = self.write("fallback-bindgen", b"")
        with patch.dict(os.environ, {"XDG_CACHE_HOME": str(root)}, clear=True), \
             patch.object(tools, "locked_version", return_value="1"), \
             patch.object(tools, "validate_binary") as validate, \
             patch.object(tools, "local_patched_pair", return_value=binary.parent) as local, \
             patch.object(tools.shutil, "which", return_value=None) as which:
            self.assertEqual(tools.find_bindgen(root), binary)
            local.assert_called_once_with(root, root, "1")
            validate.assert_called_once_with(binary, "1")
            validate.reset_mock()
            local.side_effect = ValueError("bad cache key")
            which.return_value = str(fallback)
            self.assertEqual(tools.find_bindgen(root), fallback)
            validate.assert_called_once_with(fallback, "1")

    def test_plain_page_matches_the_dx_runtime_contract(self):
        bindgen_js = ("let wasmModule, wasmInstance, wasm;\nfunction __wbg_get_imports() {}\n"
                      "function initSync(module) {}\nasync function __wbg_init(module_or_path) {}\n"
                      "export { initSync, __wbg_init as default };\n")
        for route, base, meta in (("subpath", "/boardstudio/", '<meta name="DIOXUS_ASSET_ROOT" content="boardstudio">'),
                                  ("root", "/", None)):
            with self.subTest(route=route):
                root = self.root / route
                cargo_wasm = self.write(f"{route}/target/boardstudio-web.wasm", b"cargo")
                tools = (root / "tailwindcss", root / "wasm-bindgen", str(root / "dx"))
                for tool in tools[1:]:
                    Path(tool).touch()
                public = root / "page/public"
                calls = []
                def fake_run(command, *, cwd=BUILD.ROOT, env=None, output=None):
                    calls.append(command)
                    if command[1:3] == ["tools", "assets"]:
                        self.assertEqual(cwd, BUILD.WEB)
                        module = Path(command[3])
                        self.assertNotEqual(module, cargo_wasm)
                        module.write_bytes(b"patched")
                        Path(command[4]).mkdir(parents=True)
                        (Path(command[4]) / "focus-trap-dxh0.js").write_text("export {}")
                    else:
                        self.assertEqual(env["RAYON_NUM_THREADS"], "1")
                        self.assertEqual(Path(command[-1]).read_bytes(), b"patched")
                        out = Path(command[command.index("--out-dir") + 1])
                        out.mkdir(parents=True)
                        (out / "boardstudio-web.js").write_text(bindgen_js)
                        (out / "boardstudio-web_bg.wasm").write_bytes(b"bound")

                with patch.object(BUILD, "cargo_page_artifact", return_value=cargo_wasm), \
                     patch.object(BUILD, "run", fake_run):
                    BUILD.plain_page(route, tools, public)
                    BUILD.plain_page(route, tools, public)
                self.assertEqual(cargo_wasm.read_bytes(), b"cargo")
                self.assertEqual([command[0] for command in calls], [tools[2], str(tools[1])])
                bindgen = calls[1]
                for flag in ("--target", "web", "--no-typescript", "--remove-name-section"):
                    self.assertIn(flag, bindgen)
                self.assertEqual(bindgen[bindgen.index("--out-name") + 1], "boardstudio-web")
                self.assertTrue((public / "assets/focus-trap-dxh0.js").is_file())
                script = (public / "wasm/boardstudio-web.js").read_text()
                self.assertTrue(script.startswith(bindgen_js + "export { wasm as __wasm }\n"))
                self.assertIn(f'__wbg_init({{module_or_path: "{base}wasm/boardstudio-web_bg.wasm"}})', script)
                for line in ("globalThis.__wasm_split_main_initSync = initSync;",
                             "globalThis.__dx_mainWasm = wasm;", "globalThis.__dx_mainInit = __wbg_init;",
                             "globalThis.__dx_mainInitSync = initSync;",
                             "globalThis.__dx___wbg_get_imports = __wbg_get_imports;", "wasm.main();"):
                    self.assertIn(line, script)
                index = (public / "index.html").read_text()
                for element in ("<title>BoardStudio</title>",
                                '<meta content="text/html;charset=utf-8" http-equiv="Content-Type">',
                                '<meta name="viewport" content="width=device-width, initial-scale=1">',
                                '<meta charset="UTF-8">', '<div id="main"></div>',
                                f'<script type="module" async src="{base}wasm/boardstudio-web.js"></script>'):
                    self.assertIn(element, index)
                self.assertEqual("DIOXUS_ASSET_ROOT" in index, meta is not None)
                self.assertIn(meta or '<div id="main"></div>', index)

                with patch.object(BUILD, "cargo_page_artifact", return_value=cargo_wasm), \
                     patch.object(BUILD, "run", fake_run):
                    def assert_miss(current_tools):
                        calls.clear()
                        BUILD.plain_page(route, current_tools, public)
                        self.assertEqual(len(calls), 2)
                    for product in ("assets/focus-trap-dxh0.js", "wasm/boardstudio-web.js",
                                    "wasm/boardstudio-web_bg.wasm", "index.html"):
                        with self.subTest(missing=product):
                            (public / product).unlink()
                            assert_miss(tools)
                    cargo_wasm.write_bytes(b"changed")
                    assert_miss(tools)
                    alternate = root / "alternate-bindgen"
                    alternate.touch()
                    assert_miss((tools[0], alternate, tools[2]))

    def test_release_page_bindgen_runs_multithreaded_before_wasm_opt(self):
        bindgen_js = ("let wasm;\nfunction __wbg_get_imports() {}\nfunction initSync(module) {}\n"
                      "async function __wbg_init(module_or_path) {}\n")
        cargo_wasm = self.write("target/boardstudio-web.wasm", b"cargo")
        tools = (self.root / "tailwindcss", self.root / "wasm-bindgen", str(self.root / "dx"))
        wasm_opt = self.write("wasm-opt", b"opt")
        for tool in tools[1:]:
            Path(tool).touch()
        public = self.root / "page/public"
        calls = []

        def fake_run(command, *, cwd=BUILD.ROOT, env=None, output=None):
            calls.append((command, env))
            if command[1:3] == ["tools", "assets"]:
                Path(command[4]).mkdir(parents=True)
                (Path(command[4]) / "focus-trap-dxh0.js").write_text("export {}")
            elif command[0] == str(tools[1].resolve()):
                out = Path(command[command.index("--out-dir") + 1])
                out.mkdir(parents=True)
                (out / "boardstudio-web.js").write_text(bindgen_js)
                (out / "boardstudio-web_bg.wasm").write_bytes(b"bound")

        with patch.dict(os.environ, {}, clear=False), patch.object(BUILD, "run", fake_run):
            os.environ.pop("RAYON_NUM_THREADS", None)
            BUILD.plain_page("subpath", tools, public, artifact=cargo_wasm, wasm_opt=wasm_opt)
        self.assertEqual([Path(command[0]).name for command, _ in calls], ["dx", "wasm-bindgen", "wasm-opt"])
        # Only the checked page pins wasm-bindgen to one thread; the release page is on the critical path.
        self.assertNotIn("RAYON_NUM_THREADS", calls[1][1])
        self.assertEqual(calls[2][0][1:3], ["-Oz", "--low-memory-unused"])

    def test_worker_builds_share_root_cargo_target(self):
        root = self.root
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "OFFLINE_WORKER", root / "web/target/providers/offline-worker"), \
             patch.object(BUILD, "check_jobs", return_value=1), \
             patch.object(BUILD, "run") as run, \
             patch.object(BUILD, "locked_wasm_bindgen", return_value=None), \
             patch.object(BUILD, "bake_bundled_step"), \
             patch.object(BUILD, "_stage_provider_entries"):
            BUILD.prepare_runtime_providers(fast=True)
        self.assertEqual(run.call_count, 6)
        for call in run.call_args_list:
            env = call.kwargs.get("env") or {}
            self.assertNotIn("CARGO_TARGET_DIR", env)

    def test_batched_providers_compile_once_and_postprocess_in_parallel(self):
        root = self.root
        bindgen = self.write("bindgen", b"tool")
        wasm_opt = self.write("wasm-opt", b"opt")
        artifacts = {
            pkg: self.write(f"target/{pkg}.wasm", pkg.encode())
            for _, _, pkg, _ in BUILD.root_wasm_providers()
        }
        artifacts["boardstudio-web"] = self.write("target/boardstudio-web.wasm", b"page")
        barrier = threading.Barrier(2, timeout=3)
        post_calls = []
        lock = threading.Lock()
        cargo_calls = []

        def fake_batch(packages, *, profile, env=None):
            cargo_calls.append((list(packages), profile, dict(env or {})))
            barrier.wait()
            return {pkg: artifacts[pkg] for pkg in packages}

        def fake_bind(name, output, artifact, bg, *, wasm_opt=None, opt_flags=("-Oz",)):
            with lock:
                post_calls.append((name, artifact, wasm_opt))

        def fake_page(route, tools, public, *, artifact=None, wasm_opt=None, opt_flags=("-Oz",)):
            with lock:
                post_calls.append(("page:" + route, artifact, wasm_opt))

        def fake_run(command, *, cwd=BUILD.ROOT, env=None):
            if any("build-cad-wasm.py" in part for part in command):
                barrier.wait()

        with patch.dict(os.environ, {"MAKEFLAGS": ""}), \
             patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "OFFLINE_WORKER", root / "web/target/providers/offline-worker"), \
             patch.object(BUILD, "check_jobs", return_value=4), \
             patch.object(BUILD, "locked_wasm_bindgen", return_value=bindgen), \
             patch.object(BUILD, "find_wasm_opt", return_value=wasm_opt), \
             patch.object(BUILD, "cargo_wasm_batch", side_effect=fake_batch), \
             patch.object(BUILD, "bind_and_opt_provider", side_effect=fake_bind), \
             patch.object(BUILD, "plain_page", side_effect=fake_page), \
             patch.object(BUILD, "run", side_effect=fake_run), \
             patch.object(BUILD, "bake_bundled_step"), \
             patch.object(BUILD, "_stage_provider_entries"):
            BUILD.prepare_runtime_providers(
                fast=False,
                page_route="subpath",
                page_tools_tuple=(Path("tw"), bindgen, "dx"),
                page_public=root / "public",
                cargo_profile="release",
                wasm_opt=wasm_opt,
            )
        self.assertEqual(len(cargo_calls), 1)
        self.assertEqual(cargo_calls[0][0], [
            "boardstudio-cad-worker", "boardstudio-mechanical-worker",
            "boardstudio-offline-worker", "boardstudio-renderer", "boardstudio-web",
        ])
        self.assertEqual(cargo_calls[0][1], "release")
        self.assertEqual(cargo_calls[0][2].get("DIOXUS_ASSET_ROOT"), "boardstudio")
        self.assertIn("--jobserver-auth=fifo:", cargo_calls[0][2].get("MAKEFLAGS", ""))
        self.assertEqual(
            {name for name, _, _ in post_calls},
            {"m1_cad_worker", "boardstudio_mechanical_worker", "boardstudio_offline_worker",
             "boardstudio_renderer_wasm", "page:subpath"},
        )
        self.assertTrue(all(opt == wasm_opt for _, _, opt in post_calls))

    def test_two_fast_builds_skip_staging_and_packaging_when_unchanged(self):
        root, web = self.root, self.root / "web"
        self.write(BUILD.MODULE_CATALOGUE, b"{}")
        public = root / "page"
        tools = (Path("tailwind"), Path("bindgen"), "dx")
        def stage(assets, provider_root, **kwargs):
            (assets / "cad").mkdir(parents=True, exist_ok=True)
            (assets / "cad/provider.js").write_text("provider")
        def page(route, tools, destination):
            destination.mkdir(parents=True, exist_ok=True)
            index = destination / "index.html"
            if not index.exists():
                index.write_text("page")
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", web), \
             patch.object(BUILD, "OFFLINE_WORKER", web / "target/providers/offline-worker"), \
             patch.object(BUILD, "PAGE_TARGET", public), patch.object(BUILD, "page_tools", return_value=tools), \
             patch.object(BUILD, "locked_wasm_bindgen", return_value=None), \
             patch.object(BUILD, "bake_bundled_step"), patch.object(BUILD, "run"), \
             patch.object(BUILD, "cargo_page_artifact", return_value=root / "page.wasm"), \
             patch.object(BUILD, "plain_page", side_effect=lambda r, t, d, **kw: page(r, t, d)), \
             patch.object(BUILD, "_stage_provider_entries", side_effect=stage) as staged, \
             patch.object(BUILD, "embed_offline_worker") as packaged:
            for _ in range(2):
                BUILD.build(root / "output", release=False, fast=True)
            self.assertEqual(staged.call_count, 2)  # one dev stage and one package stage
            self.assertEqual(packaged.call_count, 1)

    def test_fast_provider_rebinds_only_when_wasm_tool_or_output_changes(self):
        root = self.root
        artifact = self.write("target/wasm32-unknown-unknown/wasm-check/boardstudio_cad_worker.wasm", b"one")
        bindgen = self.write("bindgen", b"tool")
        output = root / "out"
        calls = []
        def run(command, **kwargs):
            calls.append(command)
            if command[0] == str(bindgen):
                output.mkdir(exist_ok=True)
                (output / "worker.js").write_text("js")
                (output / "worker_bg.wasm").write_bytes(b"bound")
        with patch.object(BUILD, "WEB", root / "web"), patch.object(BUILD, "run", side_effect=run):
            def build():
                BUILD.bind_and_opt_provider("worker", output, artifact, bindgen)
            build()
            build()
            self.assertEqual(sum(call[0] == str(bindgen) for call in calls), 1)
            self.assertFalse((output.parent / ".worker.bindgen.sha256").exists())
            self.assertTrue((root / "web/target/providers/.worker.bindgen.sha256").is_file())
            artifact.write_bytes(b"two")
            build()
            bindgen.write_bytes(b"new tool")
            build()
            (output / "worker.js").write_text("stale")
            build()
            (output / "worker.js").unlink()
            build()
            self.assertEqual(sum(call[0] == str(bindgen) for call in calls), 5)

    def test_release_provider_runs_wasm_pack_only_when_wasm_tools_or_outputs_change(self):
        root, web = self.root, self.root / "web"
        workers = web / "crates/workers"
        wasm = self.write("target/wasm32-unknown-unknown/release/boardstudio_web_workers.wasm", b"one")
        output = web / "target/providers/cad-worker"
        command = ["wasm-pack", "build", str(workers), "--target", "web", "--out-name", "m1_cad_worker",
                   "--out-dir", str(output), "--release", "--locked", "--no-default-features",
                   "--features", "cad-worker"]
        tools = ["wasm-pack 0.15.0", "0.2.129", "wasm-opt version 117"]
        cargo_calls, packs = [], []

        def cargo(command, *, cwd, env):
            cargo_calls.append((command, cwd, env))
            return [{"reason": "compiler-artifact", "manifest_path": str(workers / "Cargo.toml"),
                     "target": {"kind": ["cdylib"]}, "filenames": [str(wasm)]},
                    {"reason": "compiler-artifact", "manifest_path": str(root / "other/Cargo.toml"),
                     "target": {"kind": ["cdylib"]}, "filenames": [str(root / "other.wasm")]}]

        def pack(command, *, env):
            packs.append(env)
            output.mkdir(parents=True, exist_ok=True)
            (output / "m1_cad_worker.js").write_text("js")
            (output / "m1_cad_worker_bg.wasm").write_bytes(b"opt:" + wasm.read_bytes())

        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", web), \
             patch.object(BUILD, "cargo_messages", side_effect=cargo), \
             patch.object(BUILD, "run", side_effect=pack), \
             patch.object(BUILD, "wasm_pack_tools", side_effect=lambda: list(tools)):
            def build():
                BUILD.release_provider(command, env={"CARGO_TARGET_DIR": "workers"})
            build()
            build()
            self.assertEqual(len(packs), 1)
            self.assertEqual(len(cargo_calls), 2)
            cargo_command, cwd, env = cargo_calls[0]
            # Cargo runs as wasm-pack would, so wasm-pack's own `cargo build` is then a no-op.
            self.assertEqual(cargo_command, ["cargo", "build", "--lib", "--release", "--target", "wasm32-unknown-unknown",
                                             "--locked", "--no-default-features", "--features", "cad-worker",
                                             "--message-format=json"])
            self.assertEqual((cwd, env, packs[0]), (workers, {"CARGO_TARGET_DIR": "workers"}, {"CARGO_TARGET_DIR": "workers"}))
            self.assertTrue(BUILD.release_provider_stamp("m1_cad_worker").is_file())
            self.assertFalse(any(output.glob(".*")), "the stamp must live outside the staged output")
            wasm.write_bytes(b"two")
            build()
            tools[2] = "wasm-opt version 118"
            build()
            (output / "m1_cad_worker.js").write_text("fast build overwrote it")
            build()
            (output / "m1_cad_worker_bg.wasm").unlink()
            build()
            self.assertEqual(len(packs), 5)
            BUILD.release_provider([*command[:-1], "service-worker"], env={"CARGO_TARGET_DIR": "workers"})
            self.assertEqual(len(packs), 6, "different wasm-pack arguments must not reuse the stamp")
            self.assertEqual((output / "m1_cad_worker_bg.wasm").read_bytes(), b"opt:two")

    def test_release_provider_does_not_stamp_when_wasm_pack_changes_the_raw_wasm(self):
        root, web = self.root, self.root / "web"
        wasm = self.write("target/boardstudio_renderer.wasm", b"ours")
        command = ["wasm-pack", "build", "renderer", "--target", "web", "--out-dir", "pkg",
                   "--out-name", "boardstudio_renderer_wasm", "--release", "--locked"]
        def cargo(command, *, cwd, env):
            self.assertEqual(cwd, root / "renderer")
            return [{"reason": "compiler-artifact", "manifest_path": str(root / "renderer/Cargo.toml"),
                     "target": {"kind": ["cdylib"]}, "filenames": [str(wasm)]}]
        def pack(command, *, env):
            (root / "renderer/pkg").mkdir(parents=True, exist_ok=True)
            wasm.write_bytes(b"wasm-pack rebuilt it")
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", web), \
             patch.object(BUILD, "cargo_messages", side_effect=cargo), \
             patch.object(BUILD, "run", side_effect=pack) as run, \
             patch.object(BUILD, "wasm_pack_tools", return_value=[]):
            BUILD.release_provider(command)
            self.assertEqual(run.call_count, 1)
            self.assertFalse(BUILD.release_provider_stamp("boardstudio_renderer_wasm").exists())

    def test_release_providers_go_through_the_stamp_and_fast_fallback_does_not(self):
        root = self.root
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "OFFLINE_WORKER", root / "web/target/providers/offline-worker"), \
             patch.object(BUILD, "check_jobs", return_value=1), \
             patch.object(BUILD, "run") as run, patch.object(BUILD, "release_provider") as release, \
             patch.object(BUILD, "locked_wasm_bindgen", return_value=None), \
             patch.object(BUILD, "find_wasm_opt", return_value=None), \
             patch.object(BUILD, "bake_bundled_step"), patch.object(BUILD, "_stage_provider_entries"):
            BUILD.prepare_runtime_providers(fast=False)
            self.assertEqual([call.args[0][command_index] for call in release.call_args_list
                              for command_index in [call.args[0].index("--out-name") + 1]],
                             ["m1_cad_worker", "boardstudio_mechanical_worker", "boardstudio_offline_worker",
                              "boardstudio_renderer_wasm"])
            for call in release.call_args_list:
                self.assertIsNone(call.kwargs["env"])
            self.assertFalse(any(call.args[0][0] == "wasm-pack" for call in run.call_args_list))
            release.reset_mock()
            BUILD.prepare_runtime_providers(fast=True)
            release.assert_not_called()

    def test_release_build_overlaps_disjoint_lanes_with_shared_jobserver(self):
        root = self.root
        barrier = threading.Barrier(2, timeout=3)
        lock = threading.Lock()
        events = []
        makeflags = set()
        worker_order = []

        def fake_release(command, env=None):
            name = command[command.index("--out-name") + 1]
            with lock:
                makeflags.add((env or {}).get("MAKEFLAGS"))
                events.append(("release", name))
                worker_order.append(name)
            if name == "m1_cad_worker":
                self.assertNotIn("CARGO_TARGET_DIR", env or {})
                barrier.wait()

        def fake_run(command, *, cwd=BUILD.ROOT, env=None):
            with lock:
                events.append(("run", command[0], command[1] if len(command) > 1 else ""))
            if any("build-cad-wasm.py" in part for part in command):
                with lock:
                    makeflags.add((env or {}).get("MAKEFLAGS"))
                barrier.wait()
            elif command[0] == "dx":
                base = command[command.index("--base-path") + 1]
                if base == "/boardstudio/":
                    with lock:
                        makeflags.add((env or {}).get("MAKEFLAGS"))
                public = root / "target/dx/boardstudio-web/release/web/public"
                public.mkdir(parents=True, exist_ok=True)
                (public / "index.html").write_text("route:" + base)

        def fake_bake():
            with lock:
                events.append(("bake",))

        staged_routes = []
        def fake_package(output, public, route, *, fast=False):
            staged_routes.append((route, (public / "index.html").read_text()))
            return output / route

        with patch.dict(os.environ, {"MAKEFLAGS": ""}), \
             patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "OFFLINE_WORKER", root / "web/target/providers/offline-worker"), \
             patch.object(BUILD, "check_jobs", return_value=4), \
             patch.object(BUILD, "release_page_tools", return_value=None), \
             patch.object(BUILD, "locked_wasm_bindgen", return_value=None), \
             patch.object(BUILD, "find_wasm_opt", return_value=None), \
             patch.object(BUILD, "release_provider", side_effect=fake_release), \
             patch.object(BUILD, "run", side_effect=fake_run), \
             patch.object(BUILD, "bake_bundled_step", side_effect=fake_bake), \
             patch.object(BUILD, "_stage_provider_entries"), \
             patch.object(BUILD, "package_route", side_effect=fake_package):
            BUILD.build(root / "output", release=True, routes=("subpath", "root"))

        self.assertEqual(worker_order, ["m1_cad_worker", "boardstudio_mechanical_worker",
                                        "boardstudio_offline_worker", "boardstudio_renderer_wasm"])
        self.assertEqual(len(makeflags), 1)
        self.assertIn("--jobserver-auth=fifo:", makeflags.pop() or "")
        # Ergogen model staging must finish before parallel lanes start, and multi-route packaging
        # must preserve subpath's public dir before root overwrites it.
        self.assertEqual(events[0][0:3], ("run", BUILD.sys.executable, "scripts/stage-ergogen-models.py"))
        self.assertIn(("bake",), events)
        self.assertEqual(staged_routes, [("subpath", "route:/boardstudio/"), ("root", "route:/")])

    def test_reuse_page_restages_without_rebuilding_and_needs_a_matching_page(self):
        root = self.root
        public = root / "target/dx/boardstudio-web/release/web/public"
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "release_page_tools", return_value=None), \
             patch.object(BUILD, "prepare_runtime_providers") as providers, \
             patch.object(BUILD, "run") as run, \
             patch.object(BUILD, "package_route", return_value=root / "site") as package:
            def build(routes=("subpath",)):
                BUILD.build(root / "output", routes=routes, reuse_page=True)
            with self.assertRaisesRegex(FileNotFoundError, "--reuse-page needs a prior subpath:release page build"):
                build()
            self.write("target/dx/boardstudio-web/release/web/public/index.html", b"page")
            with self.assertRaises(FileNotFoundError):
                build()  # a dx page without its route record could carry another base path
            (public.parent / ".boardstudio-route").write_text("root:release")
            with self.assertRaises(FileNotFoundError):
                build()
            (public.parent / ".boardstudio-route").write_text("subpath:bench")
            with self.assertRaises(FileNotFoundError):
                build()
            (public.parent / ".boardstudio-route").write_text("subpath:release")
            build()
            run.assert_not_called()
            package.assert_called_with(root / "output", public, "subpath", fast=False)
            self.assertEqual((public / "index.html").read_bytes(), b"page")
            self.assertEqual(providers.call_count, 5)

            def dx(command, *, cwd, env=None):
                public.mkdir(parents=True, exist_ok=True)
                (public / "index.html").write_text("root page")
            run.side_effect = dx
            BUILD.build(root / "output", routes=("root",), prepare_providers=False)
            self.assertEqual((public.parent / ".boardstudio-route").read_text(), "root:release")
            build(("root",))
            self.assertEqual(run.call_count, 1)

    def test_bench_builds_the_release_page_with_the_wasm_bench_profile(self):
        bench = BUILD.dx_command("subpath", release=True, fast=False, bench=True)
        self.assertEqual(bench[3:8], ["--release", "--profile", "wasm-bench", "--debug-symbols", "false"])
        profiles = tomllib.loads((BUILD.ROOT / "Cargo.toml").read_text())["profile"]
        self.assertEqual(profiles["wasm-bench"], {"inherits": "release", "lto": "thin", "codegen-units": 16})
        with patch.object(BUILD, "build") as build:
            self.assertEqual(BUILD.main(["--bench", "--reuse-page"]), 0)
        self.assertTrue(build.call_args.kwargs["bench"])
        self.assertTrue(build.call_args.kwargs["reuse_page"])
        self.assertTrue(build.call_args.kwargs["release"])
        for flag in ("--fast", "--debug"):
            with self.assertRaises(SystemExit):
                BUILD.main(["--bench", flag])

    def test_fast_packaging_reuses_unchanged_site_and_repairs_changes(self):
        root = self.root
        index = self.write("public/index.html", b"first")
        public = index.parent
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "OFFLINE_WORKER", root / "worker"), \
             patch.object(BUILD, "_stage_provider_entries"), \
             patch.object(BUILD, "embed_offline_worker") as embed:
            for _ in range(2):
                BUILD.package_route(root / "output", public, "subpath", fast=True)
            self.assertEqual(embed.call_count, 1)
            index.write_text("second")
            BUILD.package_route(root / "output", public, "subpath", fast=True)
            self.assertEqual(embed.call_count, 2)
            (root / "output/site-subpath/boardstudio/index.html").unlink()
            BUILD.package_route(root / "output", public, "subpath", fast=True)
            self.assertEqual(embed.call_count, 3)

    def test_page_wasm_budget_fails_only_when_exceeded(self):
        site = self.root / "site"
        wasm = site / "wasm/boardstudio-web_bg.wasm"
        wasm.parent.mkdir(parents=True)
        wasm.write_bytes(b"x" * 1024)
        BUILD.check_page_wasm_budget(site, 1024)
        BUILD.check_page_wasm_budget(site, 2048)
        with self.assertRaises(ValueError):
            BUILD.check_page_wasm_budget(site, 1023)

    def test_bake_stamp_checks_inputs_and_output_sidecars(self):
        root = self.root
        providers = root / "web/target/providers"
        baked = self.write("web/target/providers/bundled-step/sidecar.bstep", b"sidecar").parent
        model = self.write("models/one.step", b"step")
        (providers / "ergogen-models.json").write_text(json.dumps({"destination": str(model.parent),
            "entries": [{"mediaType": "model/step", "emittedPath": "one.step"}]}))
        for file in ("cad/scripts/bake-bundled-step.cjs", "cad/wasm/tests/load-provider.cjs",
                     "cad/wasm/pkg/boardstudio_cad_wasm.js", "cad/wasm/pkg/boardstudio_cad_wasm_bg.wasm"):
            self.write(file, b"input")
        (baked / "manifest.json").write_text(json.dumps({"assets": {"source": "sidecar"}}))
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "run") as run:
            BUILD.bake_bundled_step()
            BUILD.bake_bundled_step()
            self.assertEqual(run.call_count, 1)
            model.write_bytes(b"changed")
            BUILD.bake_bundled_step()
            (baked / "sidecar.bstep").write_bytes(b"changed")
            BUILD.bake_bundled_step()
            self.assertEqual(run.call_count, 3)

    def test_site_and_dev_assets_stage_the_same_providers_and_worker_entries(self):
        root = self.root
        for path in ("web/assets/workbench-base.css", "web/assets/nested/modules/keep.txt",
                     "cad/wasm/pkg/cad.js", "renderer/pkg/renderer.js",
                     "web/target/providers/cad-worker/m1_cad_worker.js",
                     "web/target/providers/mechanical-worker/boardstudio_mechanical_worker.js"):
            self.write(path, path.encode())
        (catalogue := root / BUILD.MODULE_CATALOGUE).parent.mkdir(parents=True)
        catalogue.symlink_to(BUILD.ROOT / BUILD.MODULE_CATALOGUE)
        (parts := root / BUILD.PARTS_CATALOGUE).parent.mkdir(parents=True)
        parts.symlink_to(BUILD.ROOT / BUILD.PARTS_CATALOGUE)
        site, dev = root / "site", root / "web/assets"
        for stale in ("imported-modules.json", "modules/stale.json"):
            self.write("web/assets/" + stale, b"stale")
        BUILD._stage_provider_entries(site / "assets", root, include_site_assets=True)
        BUILD._stage_provider_entries(dev, root)
        for assets in (dev, site / "assets"):
            self.assertFalse(any((assets / stale).exists() for stale in ("imported-modules.json", "modules/stale.json")))
        self.assertTrue(all((site / "assets" / p).is_file() for p in ("nested/modules/keep.txt", "workbench-base.css")))
        index = (dev / "modules-index.json").read_bytes()
        self.assertEqual(index, (site / "assets/modules-index.json").read_bytes())
        self.assertLess(len(index), 200 * 1024)
        index, source = json.loads(index), json.loads(catalogue.read_text())
        self.assertEqual(index["formatVersion"], source["formatVersion"])
        for entry, record in zip(index["modules"], source["modules"], strict=True):
            self.assertEqual(set(entry), {"id", "row", "name", "family", "variant", "asset", "bounds",
                                          "protocol", "pinoutSummary", "gateCount"})
            self.assertEqual(entry["id"], record["definition"]["id"])
            self.assertEqual(json.loads((root / "web" / entry["asset"]).read_text()), record)
        host = json.loads((root / "web" / index["hostConnectorAsset"]).read_text())
        self.assertEqual(host["hardwareProfile"]["vikRole"], "host")
        self.assertIn("horizontal", host["name"].lower())
        staged = (dev / "imported-parts.min.json").read_bytes()
        self.assertEqual(staged, (site / "assets/imported-parts.min.json").read_bytes())
        self.assertEqual(json.loads(staged), json.loads(parts.read_text()))
        self.assertLess(len(staged), 272 * 1024)
        self.assertEqual(staged, BUILD.minify_json_text(parts.read_text()).encode())
        for relative in ("cad/cad.js", "renderer/renderer.js", "cad-worker/m1_cad_worker.js",
                         "cad-worker/entry.js", "mechanical-worker/boardstudio_mechanical_worker.js",
                         "mechanical-worker/entry.js"):
            self.assertEqual((site / "assets" / relative).read_text(), (dev / relative).read_text(), relative)
        self.assertFalse((dev / "cad-worker/mechanical.js").exists())
        self.assertEqual((dev / "cad-worker/entry.js").read_text(),
                         'import init, { start_cad_worker } from "./m1_cad_worker.js";\nawait init();\n'
                         'start_cad_worker(new URL("../cad/boardstudio_cad_wasm.js", import.meta.url).href);\n')
        self.assertIn('import init, { resolve_accepted_mechanical_frame } from "./boardstudio_mechanical_worker.js";',
                      (dev / "mechanical-worker/entry.js").read_text())
        defn = {"id": "m0", "name": "n", "family": "f", "variant": "v", "board": {"contours": []}, "electrical": {"protocol": "i2c"}}
        host = {"definitions": [{"name": "Horizontal", "hardwareProfile": {"vikRole": "host"}}]}
        for mods, exc in (([{"row": "r", "definition": defn}], ValueError),
                          ([{"row": "r", "definition": {**defn, "circuit": host}}] * 2, FileExistsError),
                          ([{"row": "r", "definition": {**defn, "id": f"m{i}", "name": "x" * 600, "circuit": host}} for i in range(400)], ValueError)):
            (src := root / "bad.json").write_text(json.dumps({"formatVersion": 1, "modules": mods}))
            self.assertRaises(exc, BUILD.stage_module_catalogue, src, root / "bad-out")

    def test_imported_parts_stage_minifies_and_validates_the_parts_list(self):
        root = self.root
        source = json.loads((BUILD.ROOT / BUILD.PARTS_CATALOGUE).read_text())
        text = (BUILD.ROOT / BUILD.PARTS_CATALOGUE).read_text()
        self.assertEqual(
            BUILD.minify_json_text('{ "a" : [1, 2], "b" : "x \\" y" }'),
            '{"a":[1,2],"b":"x \\" y"}',
        )
        self.assertEqual(BUILD.minify_json_text(text), BUILD.minify_json_text(text + "\n"))
        out = root / "assets"
        BUILD.stage_imported_parts(BUILD.ROOT / BUILD.PARTS_CATALOGUE, out)
        staged = json.loads((out / "imported-parts.min.json").read_text())
        self.assertEqual(staged, source)
        self.assertEqual(len(staged["parts"]), len(source["parts"]))
        for bad in ({"formatVersion": 1}, {"parts": {}}):
            (src := root / "bad-parts.json").write_text(json.dumps(bad))
            self.assertRaises(ValueError, BUILD.stage_imported_parts, src, root / "bad-out")

    def test_baked_step_staging_uses_only_current_manifest_files(self):
        root = self.root
        source = self.write("web/target/providers/bundled-step/old.bstep", b"old").parent
        worker = self.write("site/assets/cad-worker/bundled-step/old.bstep", b"old").parent.parent
        original, digest = (hashlib.sha256(data).hexdigest() for data in (b"original STEP", b"preview payload"))
        (source / f"{digest}.bstep").write_bytes(b"preview payload")
        (source / "manifest.json").write_text(json.dumps({"assets": {original: digest}}))
        loader = BUILD._stage_baked_step(worker, root)
        self.assertIn(json.dumps({original: digest}), loader)
        self.assertEqual([p.name for p in (worker / "bundled-step").iterdir()], [f"{digest}.bstep"])
        self.assertEqual((worker / f"bundled-step/{digest}.bstep").read_bytes(), b"preview payload")
        (source / "manifest.json").unlink()
        self.assertEqual(BUILD._stage_baked_step(worker, root), "")
        self.assertFalse((worker / "bundled-step").exists())

    def test_offline_worker_bootstrap_passes_route_manifest(self):
        site = self.write("site/index.html", b"shell").parent
        self.write("site/assets/app.wasm", b"app")
        self.write("site/assets/modules-index.json", b"{}")
        optional = ["assets/ergogen-models/m.step", "assets/cad/kernel.wasm",
                    "assets/cad-worker/bundled-step/m.bstep", "assets/modules/m.json",
                    "assets/mechanical-worker/boardstudio_mechanical_worker_bg.wasm"]
        for relative in optional:
            self.write("site/" + relative, b"on demand")
        worker = self.write("offline-worker/boardstudio_offline_worker.js", b"export function initSync(){}").parent
        self.write("offline-worker/boardstudio_offline_worker_bg.wasm", b"wasm")
        BUILD.embed_offline_worker(site, worker)
        bootstrap = (site / "service-worker.js").read_text()
        self.assertIn('import { initSync, start_offline_worker } from "./boardstudio_offline_worker.js"',
                      bootstrap)
        call = bootstrap.splitlines()[-1]
        self.assertTrue(call.startswith("start_offline_worker(") and call.endswith(");"), call)
        version, assets, prefixes = json.loads("[" + call[len("start_offline_worker("):-2] + "]")
        self.assertEqual(prefixes, [relative.rsplit("/", 1)[0] + "/" for relative in optional])
        self.assertRegex(version, r"^boardstudio-[0-9a-f]{16}-[0-9]+$")
        self.assertEqual(assets, sorted({"index.html", "assets/app.wasm", "assets/modules-index.json",
                                         "service-worker.js", "boardstudio_offline_worker.js"}))
        digest = hashlib.sha256(b"wasm")
        for relative in sorted([*optional, *(path for path in assets if path != "service-worker.js")]):
            digest.update(relative.encode())
            digest.update((site / relative).read_bytes())
        self.assertEqual(version.split("-")[1], digest.hexdigest()[:16])
        self.assertTrue((site / "boardstudio_offline_worker.js").is_file())

    def test_offline_manifest_validation_matches_the_worker(self):
        valid = {"version": "boardstudio-1", "shellAssets": ["index.html", "assets/a.wasm"],
                 "runtimeCachePrefixes": ["assets/modules/"]}
        BUILD.validate_offline_manifest(valid)
        for patch_fields in ({"version": "a b"}, {"shellAssets": ["app.js"]},
                             *({"shellAssets": ["index.html", path]} for path in
                               ("index.html", "../x", "a?b", "assets/modules/m.json")),
                             *({"runtimeCachePrefixes": prefixes} for prefixes in
                               (["assets"], ["../"], ["assets/", "assets/"]))):
            with self.assertRaises(ValueError, msg=patch_fields):
                BUILD.validate_offline_manifest(valid | patch_fields)

    def test_first_paint_theme_head_supports_all_six_matrices(self):
        head = BUILD.FIRST_PAINT_THEME_HEAD
        for theme in ("original", "shadcn", "aubergine"):
            self.assertIn(f'"{theme}"', head)
        for rule in (
            "html{background:#E9EEF2}",
            'html[data-appearance="dark"]{background:#181B21}',
            'html[data-theme="shadcn"]{background:oklch(0.965 0 0)}',
            'html[data-theme="shadcn"][data-appearance="dark"]{background:oklch(0.15 0 0)}',
            'html[data-theme="aubergine"]{background:#eeeae8}',
            'html[data-theme="aubergine"][data-appearance="dark"]{background:#201b21}',
        ):
            self.assertIn(rule, head)

    def test_inject_first_paint_head_targets_stylesheets_and_stays_idempotent(self):
        dx_html = ("<!DOCTYPE html><html><head>"
                   '<meta charset="UTF-8"><link rel="stylesheet" href="assets/tailwind.css">'
                   "</head><body><div id=\"main\"></div></body></html>")
        once = BUILD.inject_first_paint_head(dx_html)
        self.assertEqual(once.count("boardstudio:first-paint-theme"), 1)
        self.assertLess(once.index("boardstudio:first-paint-theme"), once.index('rel="stylesheet"'))
        self.assertEqual(BUILD.inject_first_paint_head(once), once)
        self.assertEqual(BUILD.inject_first_paint_head(BUILD.index_html("/")), BUILD.index_html("/"))
        self.assertEqual(BUILD.inject_first_paint_head("<p>no head</p>"), "<p>no head</p>")

    def test_package_route_injects_first_paint_head_into_release_html(self):
        root = self.root
        public = self.write("public/index.html",
                            ("<!DOCTYPE html><html><head><title>BoardStudio</title>"
                             '<link rel="stylesheet" href="assets/app.css">'
                             "</head><body></body></html>").encode()).parent
        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "OFFLINE_WORKER", root / "worker"), \
             patch.object(BUILD, "_stage_provider_entries"), \
             patch.object(BUILD, "embed_offline_worker"):
            for _ in range(2):
                BUILD.package_route(root / "output", public, "subpath")
        for site in ("site-subpath/boardstudio",):
            packaged = (root / "output" / site / "index.html").read_text()
            self.assertEqual(packaged.count("boardstudio:first-paint-theme"), 1)
            self.assertLess(packaged.index("boardstudio:first-paint-theme"),
                            packaged.index('rel="stylesheet"'))

    def test_routes_option_rejects_unknown_routes(self):
        with self.assertRaises(SystemExit):
            BUILD.main(["--routes", "elsewhere"])

    def test_dx_command_strips_release_and_fast_debug_symbols(self):
        release = BUILD.dx_command("subpath", release=True, fast=False)
        self.assertEqual(release[3:6], ["--release", "--debug-symbols", "false"])
        fast = BUILD.dx_command("subpath", release=False, fast=True)
        self.assertEqual(fast[3:7], ["--profile", "wasm-check", "--debug-symbols", "false"])

    def test_checked_build_stages_providers_and_css_before_both_routes(self):
        root = self.root
        public = root / "public"
        events = []
        tools = (Path("tailwindcss"), Path("wasm-bindgen"), "dx")
        def page(route, tools, public, **kwargs):
            events.append(route)
            public.mkdir(parents=True, exist_ok=True)
            (public / "index.html").write_text(route)
        def fake_providers(fast, **kwargs):
            events.append(fast)
            return False
        with patch.object(BUILD, "PAGE_TARGET", public), \
             patch.object(BUILD, "page_tools", return_value=tools), \
             patch.dict(os.environ), \
             patch.object(BUILD, "prepare_runtime_providers", side_effect=fake_providers), \
             patch.object(BUILD, "run", side_effect=lambda command, **kw: events.append(command)), \
             patch.object(BUILD, "cargo_page_artifact", return_value=root / "page.wasm"), \
             patch.object(BUILD, "plain_page", page), \
             patch.object(BUILD, "_stage_provider_entries"), patch.object(BUILD, "embed_offline_worker"):
            os.environ.pop(BUILD.IN_OVERLAP_ENV, None)
            BUILD.build(root / "output", release=False, fast=True, routes=("subpath", "root"))
        self.assertEqual(events, [["tailwindcss", "-i", "tailwind.css", "-o", "assets/tailwind.css"],
                                  True, "subpath", "root"])
        for route, site in (("subpath", "site-subpath/boardstudio"), ("root", "site-root")):
            self.assertEqual((root / "output" / site / "index.html").read_text(), route)

    def test_bind_and_opt_provider_hashes_full_output_tree_including_snippets(self):
        root = self.root
        artifact = self.write("target/wasm32-unknown-unknown/wasm-check/boardstudio_renderer.wasm", b"one")
        bindgen = self.write("bindgen", b"tool")
        output = root / "renderer-pkg"
        calls = []

        def fake_run(command, **kwargs):
            calls.append(command)
            if command[0] == str(bindgen):
                (output / "snippets/mod-1").mkdir(parents=True, exist_ok=True)
                (output / "boardstudio_renderer_wasm.js").write_text("import './snippets/mod-1/inline0.js';")
                (output / "boardstudio_renderer_wasm_bg.wasm").write_bytes(b"bound")
                (output / "snippets/mod-1/inline0.js").write_text("export function f() {}")

        with patch.object(BUILD, "WEB", root / "web"), patch.object(BUILD, "run", side_effect=fake_run):
            BUILD.bind_and_opt_provider("boardstudio_renderer_wasm", output, artifact, bindgen)
            BUILD.bind_and_opt_provider("boardstudio_renderer_wasm", output, artifact, bindgen)
            self.assertEqual(len(calls), 1)
            # Deleting a nested snippet must invalidate the stamp and regenerate cleanly.
            (output / "snippets/mod-1/inline0.js").unlink()
            (output / "stale-extra.js").write_text("stale")
            BUILD.bind_and_opt_provider("boardstudio_renderer_wasm", output, artifact, bindgen)
            self.assertEqual(len(calls), 2)
            self.assertTrue((output / "snippets/mod-1/inline0.js").is_file())
            self.assertFalse((output / "stale-extra.js").exists())

    def test_reuse_page_prefers_most_recent_dx_build_over_older_plain_page(self):
        root = self.root
        page_target = root / "web/target/page"
        dx_public = root / "target/dx/boardstudio-web/release/web/public"
        tools = (Path("tw"), Path("bindgen"), "dx", Path("wasm-opt"))

        def fake_plain(route, _tools, public, **_kw):
            public.mkdir(parents=True, exist_ok=True)
            (public / "index.html").write_text("plain-older")

        def fake_dx(command, *, cwd=BUILD.ROOT, env=None):
            if command[0] == "dx":
                dx_public.mkdir(parents=True, exist_ok=True)
                (dx_public / "index.html").write_text("dx-newer")

        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "PAGE_TARGET", page_target), \
             patch.object(BUILD, "prepare_runtime_providers", return_value=False), \
             patch.object(BUILD, "cargo_page_artifact", return_value=root / "page.wasm"), \
             patch.object(BUILD, "plain_page", side_effect=fake_plain), \
             patch.object(BUILD, "run", side_effect=fake_dx), \
             patch.object(BUILD, "_stage_provider_entries"), \
             patch.object(BUILD, "embed_offline_worker"):
            # 1) Plain release build first
            with patch.object(BUILD, "release_page_tools", return_value=tools):
                BUILD.build(root / "out1", release=True, prepare_providers=False)
            # 2) Later dx fallback build (tool temporarily absent)
            with patch.object(BUILD, "release_page_tools", return_value=None):
                BUILD.build(root / "out2", release=True, prepare_providers=False)
            # 3) Tool returns and --reuse-page is requested: must reuse newer dx build!
            with patch.object(BUILD, "release_page_tools", return_value=tools):
                BUILD.build(root / "out3", release=True, prepare_providers=False, reuse_page=True)
        self.assertIn("dx-newer", (root / "out3/site-subpath/boardstudio/index.html").read_text())

    def test_bench_keeps_providers_on_release_profile_separate_from_wasm_bench_page(self):
        root = self.root
        bindgen = self.write("bindgen", b"tool")
        wasm_opt = self.write("wasm-opt", b"opt")
        artifacts = {
            pkg: self.write(f"target/{pkg}.wasm", pkg.encode())
            for _, _, pkg, _ in BUILD.root_wasm_providers()
        }
        batch_calls = []

        def fake_batch(packages, *, profile, env=None):
            batch_calls.append((list(packages), profile))
            return {pkg: artifacts[pkg] for pkg in packages}

        with patch.object(BUILD, "ROOT", root), patch.object(BUILD, "WEB", root / "web"), \
             patch.object(BUILD, "check_jobs", return_value=1), \
             patch.object(BUILD, "locked_wasm_bindgen", return_value=bindgen), \
             patch.object(BUILD, "find_wasm_opt", return_value=wasm_opt), \
             patch.object(BUILD, "cargo_wasm_batch", side_effect=fake_batch), \
             patch.object(BUILD, "bind_and_opt_provider"), \
             patch.object(BUILD, "run"), patch.object(BUILD, "bake_bundled_step"), \
             patch.object(BUILD, "_stage_provider_entries"):
            included = BUILD.prepare_runtime_providers(
                fast=False,
                page_route="subpath",
                page_tools_tuple=(Path("tw"), bindgen, "dx"),
                page_public=root / "public",
                cargo_profile="wasm-bench",
                wasm_opt=wasm_opt,
            )
        self.assertFalse(included)
        self.assertEqual(len(batch_calls), 1)
        self.assertEqual(batch_calls[0][1], "release")
        self.assertNotIn("boardstudio-web", batch_calls[0][0])

    def test_sigterm_handler_unwinds_without_acquiring_active_lock(self):
        with BUILD._ACTIVE_LOCK:
            with self.assertRaises(SystemExit) as ctx:
                BUILD._stop_on_sigterm(15, None)
        self.assertEqual(ctx.exception.code, 143)


if __name__ == "__main__":
    unittest.main()
