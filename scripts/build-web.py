#!/usr/bin/env python3
"""Build BoardStudio's web providers and static Dioxus sites."""

from __future__ import annotations

import argparse
from concurrent.futures import FIRST_EXCEPTION, ThreadPoolExecutor, wait
import base64
import hashlib
import time
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import browser_tools
import incremental_cache
import cargo_json
from tailwind_tools import CSS_ARGS, tailwind_env, DX_TOOLS, IN_OVERLAP_ENV, check_jobs, overlap_jobserver, tailwind_cli
import wasm_bindgen_tools

ROOT = Path(__file__).resolve().parents[1]
WEB = ROOT / "web"
OFFLINE_WORKER = WEB / "target/providers/offline-worker"
ROUTES = {"subpath": "/boardstudio/", "root": "/"}
DEFAULT_ROUTES = ("subpath",)
MODULE_CATALOGUE = "catalogue/modules/imported-modules.json"
PARTS_CATALOGUE = "catalogue/parts/imported-parts.json"
ON_DEMAND_PREFIXES = ("assets/ergogen-models/", "assets/cad/", "assets/cad-worker/bundled-step/",
                      "assets/modules/", "assets/mechanical-worker/")
# Cargo config already passes the getrandom WASM cfg to every build.
DX_FLAGS = ("--wasm-js-cfg", "false")
PAGE_TARGET = WEB / "target/page"
PLAIN_PAGE_DX_VERSION = "0.7.10"
PAGE_CARGO = ["cargo", "build", "--locked", "--target", "wasm32-unknown-unknown", "--profile", "wasm-check",
              "-p", "boardstudio-web", "--bin", "boardstudio-web", "--no-default-features",
              "--features", "page", "--message-format=json"]
# Synchronous pre-paint theme bootstrap (P2.3). Mirrors the runtime contract in
# web/crates/ui-shared/src/panels.rs (`boardstudio:v2:appearance`;
# theme defaults to `original`) and
# web/src/presentation/workbench.rs (`data-appearance`/`data-theme` on
# <html>; Original is the value before either attribute is set). The <style>
# rules match `--canvas` across all six Theme x Appearance matrices so first
# paint never flashes the wrong desk while keeping runtime switching via CSS
# custom properties and `data-*` attributes uninhibited (no inline background).
FIRST_PAINT_THEME_HEAD = (
    "<!--boardstudio:first-paint-theme-->"
    "<script>"
    "try{var d=document.documentElement,a=null,t=null;"
    'try{a=localStorage.getItem("boardstudio:v2:appearance");'
    't=localStorage.getItem("boardstudio:v2:workbench-theme")}catch(e){}'
    'if(a!=="light"&&a!=="dark"){a=(window.matchMedia'
    '&&window.matchMedia("(prefers-color-scheme: dark)").matches)?"dark":"light"}'
    'if(t!=="original"&&t!=="shadcn"&&t!=="aubergine"){t="original"}'
    'd.setAttribute("data-appearance",a);d.setAttribute("data-theme",t);'
    'd.style.colorScheme=a;'
    "}catch(e){}"
    "</script>"
    "<style>"
    "html{background:#E9EEF2}"
    'html[data-appearance="dark"]{background:#181B21}'
    'html[data-theme="shadcn"]{background:oklch(0.965 0 0)}'
    'html[data-theme="shadcn"][data-appearance="dark"]{background:oklch(0.15 0 0)}'
    'html[data-theme="aubergine"]{background:#eeeae8}'
    'html[data-theme="aubergine"][data-appearance="dark"]{background:#201b21}'
    "</style>"
)


def inject_first_paint_head(html: str) -> str:
    """Insert FIRST_PAINT_THEME_HEAD before the first stylesheet link (idempotent)."""
    if "boardstudio:first-paint-theme" in html:
        return html
    head = re.search(r"<head[^>]*>", html)
    if not head:
        return html
    link = re.search(r'<link[^>]*rel="stylesheet"[^>]*>', html[head.end():])
    at = head.end() + link.start() if link else head.end()
    return html[:at] + FIRST_PAINT_THEME_HEAD + html[at:]
# Dioxus web auto-init, as `dx build` appends it to the wasm-bindgen `--target web` module.
DX_FOOTER = """export {{ wasm as __wasm }}
globalThis.__wasm_split_main_initSync = initSync;
__wbg_init({{module_or_path: "{base_path}wasm/boardstudio-web_bg.wasm"}}).then((wasm) => {{
    globalThis.__dx_mainWasm = wasm;
    globalThis.__dx_mainInit = __wbg_init;
    globalThis.__dx_mainInitSync = initSync;
    globalThis.__dx___wbg_get_imports = __wbg_get_imports;
    if (wasm.__wbindgen_start == undefined) {{
        wasm.main();
    }}
}});
"""
# The footer refers to these module-scope wasm-bindgen 0.2.129 `--target web` bindings.
BINDGEN_BINDINGS = (r"^let [^;\n]*\bwasm\b[^;\n]*;", r"^function __wbg_get_imports\(",
                    r"^function initSync\(", r"^async function __wbg_init\(")


_ACTIVE_LOCK = threading.Lock()
_ACTIVE_PROCS: set[tuple[subprocess.Popen, bool]] = set()


def _signal_active(signum: int) -> None:
    with _ACTIVE_LOCK:
        procs = list(_ACTIVE_PROCS)
    for process, own_group in procs:
        try:
            if own_group:
                os.killpg(process.pid, signum)
            else:
                process.send_signal(signum)
        except ProcessLookupError:
            pass


def _run_popen(command, *, cwd=ROOT, env=None, capture_output: bool = False) -> subprocess.CompletedProcess:
    fd = browser_tools._inherited_build_lock()
    effective_env = env if env is not None else os.environ
    own_group = IN_OVERLAP_ENV not in effective_env
    pipe = subprocess.PIPE if capture_output else None
    process = subprocess.Popen(
        command,
        cwd=cwd,
        env=env,
        stdout=pipe,
        stderr=pipe,
        text=capture_output,
        pass_fds=() if fd is None else (fd,),
        start_new_session=own_group,
    )
    entry = (process, own_group)
    with _ACTIVE_LOCK:
        _ACTIVE_PROCS.add(entry)
    try:
        stdout, stderr = process.communicate()
    except BaseException:
        try:
            if own_group:
                os.killpg(process.pid, signal.SIGTERM)
            else:
                process.terminate()
            process.wait(timeout=2)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            try:
                if own_group:
                    os.killpg(process.pid, signal.SIGKILL)
                else:
                    process.kill()
            except ProcessLookupError:
                pass
            process.wait()
        raise
    finally:
        with _ACTIVE_LOCK:
            _ACTIVE_PROCS.discard(entry)
    return subprocess.CompletedProcess(command, process.returncode, stdout, stderr)


def run(command, *, cwd=ROOT, env=None):
    print("$ " + " ".join(command), flush=True)
    result = _run_popen(command, cwd=cwd, env=env)
    if result.returncode:
        raise subprocess.CalledProcessError(result.returncode, command)


def worker_providers():
    return (
        ("m1_cad_worker", WEB / "target/providers/cad-worker", "boardstudio-cad-worker", "web/crates/cad-worker"),
        ("boardstudio_mechanical_worker", WEB / "target/providers/mechanical-worker", "boardstudio-mechanical-worker", "web/crates/mechanical-worker"),
        ("boardstudio_offline_worker", OFFLINE_WORKER, "boardstudio-offline-worker", "web/crates/offline-worker"),
    )


def root_wasm_providers():
    return (
        *worker_providers(),
        ("boardstudio_renderer_wasm", ROOT / "renderer/pkg", "boardstudio-renderer", "renderer"),
    )


def provider_commands(fast: bool = False) -> list[list[str]]:
    profile = ["--profile", "wasm-check", "--no-opt"] if fast else ["--release"]
    return [
        *[["wasm-pack", "build", str(ROOT / crate_dir), "--target", "web", "--out-name", name,
           "--out-dir", str(output), *profile, "--locked"]
          for name, output, _package, crate_dir in worker_providers()],
        ["wasm-pack", "build", "renderer", "--target", "web", "--out-dir", "pkg",
         "--out-name", "boardstudio_renderer_wasm", *profile, "--locked"],
        [sys.executable, "cad/scripts/build-cad-wasm.py", *(["--no-opt"] if fast else [])],
        [sys.executable, "scripts/stage-ergogen-models.py", "--source-root",
          "ergogen/library/vendor", "--destination", "web/assets/ergogen-models",
          "--manifest", "web/target/providers/ergogen-models.json"],
    ]


def _stage_baked_step(worker: Path, provider_root: Path) -> str:
    source = provider_root / "web/target/providers/bundled-step"
    manifest = source / "manifest.json"
    destination = worker / "bundled-step"
    if destination.exists():
        shutil.rmtree(destination)
    if not manifest.is_file():
        return ""
    assets = json.loads(manifest.read_text())["assets"]
    destination.mkdir()
    for digest in set(assets.values()):
        shutil.copy2(source / f"{digest}.bstep", destination)
    # The generated inventory authorizes sidecars for known source bytes only.
    return (
        f'const bakedSteps = new Map(Object.entries({json.dumps(assets)}));\n'
        'async function loadBakedStep(sourceSha256) {\n'
        '    const digest = bakedSteps.get(sourceSha256);\n'
        '    if (!digest) return;\n'
        '    const response = await fetch(new URL(`./bundled-step/${digest}.bstep`, import.meta.url));\n'
        '    if (!response.ok) return;\n'
        '    const bytes = await response.arrayBuffer();\n'
        '    const actual = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)),\n'
        '        byte => byte.toString(16).padStart(2, "0")).join("");\n'
        '    if (actual !== digest) return;\n'
        '    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream("gzip"));\n'
        '    return new Uint8Array(await new Response(stream).arrayBuffer());\n'
        '}\n'
    )


def stage_module_catalogue(source: Path, assets: Path) -> None:
    package = json.loads(source.read_text())
    if package["formatVersion"] != 1:
        raise ValueError(f"unsupported module source format: {package['formatVersion']}")
    records = package["modules"]
    host = next((part for record in records for part in record["definition"].get("circuit", {}).get("definitions", [])
                 if part.get("hardwareProfile", {}).get("vikRole") == "host" and "horizontal" in part["name"].lower()), None)
    if host is None:
        raise ValueError("module catalogue has no horizontal VIK host connector")
    modules = assets / "modules"
    (assets / "imported-modules.json").unlink(missing_ok=True)
    if modules.exists():
        shutil.rmtree(modules)
    modules.mkdir(parents=True)
    host_asset = "assets/modules/vik-host-connector.json"
    compact = json.JSONEncoder(separators=(",", ":")).encode
    (modules / Path(host_asset).name).write_text(compact(host))
    entries = []
    for record in records:
        definition = record["definition"]
        if not re.fullmatch(r"[A-Za-z0-9:-]+", definition["id"]):
            raise ValueError(f"module id cannot be staged: {definition['id']}")
        output = modules / (definition["id"].replace(":", "_") + ".json")
        with output.open("x") as file:
            file.write(compact(record))
        points = [point for contour in definition["board"]["contours"] for point in contour["points"]]
        bounds = [[extent(point[axis] for point in points) for axis in "xy"] for extent in (min, max)] if points else None
        entries.append({**{key: definition[key] for key in ("id", "name", "family", "variant")},
                        "row": record["row"], "asset": f"assets/modules/{output.name}", "bounds": bounds,
                        "protocol": definition["electrical"]["protocol"], "gateCount": len(definition.get("gates", [])),
                        "pinoutSummary": sorted({signal for port in definition.get("interfaces", []) for signal in port["signals"]})})
    index = compact({"formatVersion": 1, "hostConnectorAsset": host_asset, "modules": entries})
    if len(index) >= 200 * 1024:
        raise ValueError("module catalogue index must be smaller than 200 KiB")
    (assets / "modules-index.json").write_text(index)


def minify_json_text(data: str) -> str:
    """Strip whitespace outside strings, mirroring the retired catalogue build.rs."""
    chunks = []
    in_string, escaped = False, False
    for character in data:
        if in_string or character == '"' or not character.isspace():
            chunks.append(character)
        if escaped:
            escaped = False
        elif character == "\\":
            escaped = in_string
        elif character == '"':
            in_string = not in_string
    return "".join(chunks)


def stage_imported_parts(source: Path, assets: Path) -> None:
    text = source.read_text()
    if not isinstance(json.loads(text).get("parts"), list):
        raise ValueError("imported parts catalogue has no parts list")
    assets.mkdir(parents=True, exist_ok=True)
    (assets / "imported-parts.min.json").write_text(minify_json_text(text))


def _stage_provider_entries(assets: Path, provider_root: Path, *, include_site_assets: bool = False) -> None:
    """Copy the generated providers into `assets` and write the worker entry modules."""
    if include_site_assets:
        site_assets = provider_root / "web/assets"
        shutil.copytree(site_assets, assets, dirs_exist_ok=True, ignore=lambda d, _: {
            "layout-generators.js", "layout-generators", "preview-generator", "bundled-step",
            "modules", "modules-index.json", "imported-modules.json"} if Path(d) == site_assets else ())
    stage_module_catalogue(provider_root / MODULE_CATALOGUE, assets)
    stage_imported_parts(provider_root / PARTS_CATALOGUE, assets)
    for source_dir, sub in (
        (provider_root / "cad/wasm/pkg", "cad"),
        (provider_root / "web/target/providers/cad-worker", "cad-worker"),
        (provider_root / "web/target/providers/mechanical-worker", "mechanical-worker"),
        (provider_root / "renderer/pkg", "renderer"),
    ):
        destination = assets / sub
        if destination.exists():
            shutil.rmtree(destination)
        shutil.copytree(source_dir, destination)
    baked_loader = _stage_baked_step(assets / "cad-worker", provider_root)
    loader_argument = ", loadBakedStep" if baked_loader else ""
    (assets / "cad-worker/entry.js").write_text(
        'import init, { start_cad_worker } from "./m1_cad_worker.js";\n'
        + baked_loader
        + 'await init();\n'
        + f'start_cad_worker(new URL("../cad/boardstudio_cad_wasm.js", import.meta.url).href{loader_argument});\n'
    )
    (assets / "cad-worker/mechanical.js").unlink(missing_ok=True)

    (assets / "mechanical-worker/entry.js").write_text(
        'import init, { resolve_accepted_mechanical_frame } from "./boardstudio_mechanical_worker.js";\n'
        'const ready = init().then(() => ({ ok: true }), error => ({ error }));\n'
        'self.onmessage = async ({ data }) => {\n'
        '    try {\n'
        '        const startup = await ready;\n'
        '        if (!startup.ok) throw startup.error;\n'
        '        const send = buf => self.postMessage(buf, [buf]);\n'
        '        const reply = resolve_accepted_mechanical_frame(new Uint8Array(data), send);\n'
        '        send(reply.buffer);\n'
        '    } catch (error) {\n'
        '        self.postMessage(String(error));\n'
        '    }\n'
        '};\n'
    )


def validate_offline_manifest(manifest: dict) -> None:
    version, shell, prefixes = (manifest[key] for key in ("version", "shellAssets", "runtimeCachePrefixes"))
    if not re.fullmatch(r"[A-Za-z0-9_.-]+", version) or "index.html" not in shell:
        raise ValueError("offline manifest requires a valid version and index.html")
    if (len(set(shell)) != len(shell) or len(set(prefixes)) != len(prefixes)
            or any(not prefix.endswith("/") for prefix in prefixes)
            or any(path.startswith(tuple(prefixes)) for path in shell)):
        raise ValueError("offline manifest has duplicate, malformed or overlapping asset lists")
    for path in [*shell, *(prefix.rstrip("/") for prefix in prefixes)]:
        if re.search(r"[\\?#:%]", path) or any(segment in ("", ".", "..") for segment in path.split("/")):
            raise ValueError(f"offline asset path is not normalized and scope-relative: {path}")


def embed_offline_worker(site: Path, worker_dir: Path = OFFLINE_WORKER) -> None:
    js_name = "boardstudio_offline_worker.js"
    wasm = (worker_dir / "boardstudio_offline_worker_bg.wasm").read_bytes()
    shutil.copy2(worker_dir / js_name, site / js_name)
    assets = sorted(path.relative_to(site).as_posix() for path in site.rglob("*") if path.is_file())
    digest = hashlib.sha256(wasm)
    for relative in assets:
        digest.update(relative.encode())
        digest.update((site / relative).read_bytes())
    shell = sorted({relative for relative in assets if not relative.startswith(ON_DEMAND_PREFIXES)} | {"service-worker.js"})
    manifest = {"version": f"boardstudio-{digest.hexdigest()[:16]}-{time.time_ns()}",
                "shellAssets": shell, "runtimeCachePrefixes": list(ON_DEMAND_PREFIXES)}
    validate_offline_manifest(manifest)
    arguments = ", ".join(map(json.dumps, (manifest["version"], shell, manifest["runtimeCachePrefixes"])))
    encoded = base64.b64encode(wasm).decode("ascii")
    (site / "service-worker.js").write_text(
        "/* Offline cache policy is implemented in Rust. */\n"
        f'import {{ initSync, start_offline_worker }} from "./{js_name}";\n'
        f'initSync({{ module: Uint8Array.from(atob("{encoded}"), c => c.charCodeAt(0)) }});\n'
        f"start_offline_worker({arguments});\n"
    )


def dx_command(route: str, *, release: bool, fast: bool, bench: bool = False) -> list[str]:
    command = ["dx", "build", "--web", "--base-path", ROUTES[route], *DX_FLAGS,
               "--no-default-features", "--features", "page", "--cargo-args=--locked"]
    if release:
        # `wasm-bench` inherits `release`, so dx still writes the page under `.../release/web/public`.
        command[3:3] = ["--release", *(["--profile", "wasm-bench"] if bench else []), "--debug-symbols", "false"]
    elif fast:
        # The checked build shares the `wasm-check` profile with every wasm test build.
        command[3:3] = ["--profile", "wasm-check", "--debug-symbols", "false"]
    return command


def locked_wasm_bindgen() -> Path | None:
    """The `wasm-bindgen` CLI at Cargo.lock's version, as `dx build` would select it."""
    version = wasm_bindgen_tools.locked_version(ROOT)
    return wasm_bindgen_tools.find_bindgen(ROOT, [DX_TOOLS / f"wasm-bindgen-{version}/wasm-bindgen"])


def matching_dx() -> str | None:
    """The `dx` CLI matching the plain-page template version, or None to fall back to `dx build`."""
    dx = shutil.which("dx")
    if not dx:
        return None
    try:
        result = subprocess.run([dx, "--version"], capture_output=True, text=True)
    except OSError:
        return None
    if result.returncode == 0 and result.stdout.strip().split()[:2] == ["dioxus", PLAIN_PAGE_DX_VERSION]:
        return dx
    return None


def page_tools(quiet: bool = False) -> tuple[Path, Path, str] | None:
    tailwind, bindgen, dx = tailwind_cli(), locked_wasm_bindgen(), matching_dx()
    if tailwind and bindgen and dx:
        return tailwind, bindgen, dx
    if not quiet:
        print(f"build-web: plain page needs Tailwind, locked wasm-bindgen and dx {PLAIN_PAGE_DX_VERSION}; "
              "using dx build", file=sys.stderr)
    return None


def cargo_messages(command: list[str], *, cwd=ROOT, env=None) -> list[dict]:
    """Run a `--message-format=json` Cargo build and return its JSON messages."""
    out = sys.stdout
    print("$ " + " ".join(command), file=out, flush=True)
    result = _run_popen(command, cwd=cwd, env=env, capture_output=True)
    messages = list(cargo_json.messages(result.stdout, out))
    out.write(result.stderr)
    out.flush()
    if result.returncode:
        raise subprocess.CalledProcessError(result.returncode, command)
    return messages


def find_wasm_opt() -> Path | None:
    return wasm_bindgen_tools.find_wasm_opt()


def release_page_tools(quiet: bool = False) -> tuple[Path, Path, str, Path] | None:
    tools = page_tools(quiet=quiet)
    wasm_opt = find_wasm_opt()
    if tools and wasm_opt:
        return (*tools, wasm_opt)
    if tools and not quiet:
        print("build-web: release plain page needs wasm-opt; using dx build", file=sys.stderr)
    return None


def route_cargo_env(route: str | None, base_env=None) -> dict[str, str]:
    env = dict(os.environ if base_env is None else base_env)
    if route is not None:
        asset_root = ROUTES[route].strip("/")
        if asset_root:
            env["DIOXUS_ASSET_ROOT"] = asset_root
        else:
            env.pop("DIOXUS_ASSET_ROOT", None)
    return env


def cargo_wasm_batch(packages: list[str], *, profile: str, env=None) -> dict[str, Path]:
    """Build multiple root-workspace WASM cdylib/bin targets in one Cargo invocation."""
    command = ["cargo", "build", "--locked", "--target", "wasm32-unknown-unknown",
               "--profile", profile, *[arg for pkg in packages for arg in ("-p", pkg)],
               "--message-format=json"]
    wanted = set(packages)
    artifacts: dict[str, Path] = {}
    for message in cargo_messages(command, env=env):
        if message.get("reason") != "compiler-artifact":
            continue
        target = message.get("target") or {}
        kinds = target.get("kind") or []
        package_id = message.get("package_id", "")
        fragment = package_id.rsplit("#", 1)[-1]
        pkg_name = (fragment.split("@", 1)[0] if "@" in fragment
                    else package_id.split("#", 1)[0].rstrip("/").rsplit("/", 1)[-1])
        if pkg_name not in wanted:
            continue
        if pkg_name == "boardstudio-web":
            executable = cargo_json.wasm_executable(message, kind="bin", name="boardstudio-web")
            if executable and Path(message["manifest_path"]) == WEB / "Cargo.toml":
                artifacts[pkg_name] = Path(executable)
        elif "cdylib" in kinds:
            for filename in message.get("filenames") or ():
                if filename.endswith(".wasm"):
                    artifacts[pkg_name] = Path(filename)
    missing = [pkg for pkg in packages if pkg not in artifacts or not artifacts[pkg].is_file()]
    if missing:
        raise FileNotFoundError(f"expected WASM artifacts from Cargo for {missing}, got {artifacts}")
    return artifacts


def cargo_page_artifact(*, profile: str = "wasm-check", route: str | None = None, env=None) -> Path:
    if profile == "wasm-check" and route is None and env is None:
        artifacts = [Path(executable) for message in cargo_messages(PAGE_CARGO)
                     if (executable := cargo_json.wasm_executable(message, kind="bin", name="boardstudio-web"))
                     and Path(message["manifest_path"]) == WEB / "Cargo.toml"]
        if len(artifacts) != 1 or not artifacts[0].is_file():
            raise FileNotFoundError(f"expected one existing boardstudio-web wasm artifact from Cargo, got {artifacts}")
        return artifacts[0]
    return cargo_wasm_batch(["boardstudio-web"], profile=profile, env=route_cargo_env(route, env))["boardstudio-web"]


def index_html(base_path: str) -> str:
    asset_root = base_path.strip("/")
    # Dioxus resolves assets under `/<root>/assets/`; an empty root would give `//assets/`.
    meta = f'\n        <meta name="DIOXUS_ASSET_ROOT" content="{asset_root}">' if asset_root else ""
    return (
        "<!DOCTYPE html>\n<html>\n    <head>" + FIRST_PAINT_THEME_HEAD + "\n        <title>BoardStudio</title>\n"
        '        <meta content="text/html;charset=utf-8" http-equiv="Content-Type">\n'
        '        <meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f'        <meta charset="UTF-8">{meta}\n    </head>\n    <body>\n        <div id="main"></div>\n'
        f'        <script type="module" async src="{base_path}wasm/boardstudio-web.js"></script>\n'
        "    </body>\n</html>\n"
    )


def plain_page(route: str, tools: tuple[Path, Path, str], public: Path, *,
               artifact: Path | None = None, wasm_opt: Path | None = None,
               opt_flags: tuple[str, ...] = ("-Oz", "--low-memory-unused")) -> None:
    _tailwind, bindgen, dx = tools
    if artifact is None:
        artifact = cargo_page_artifact()
    dx, bindgen = Path(dx).resolve(), bindgen.resolve()
    opt_path = wasm_opt.resolve() if wasm_opt is not None else None
    with artifact.open("rb") as wasm:
        digest = hashlib.file_digest(wasm, "sha256")
    # Versions were validated by page_tools. Include timestamps for same-version tool replacements
    # and the packaging script for changes to the generated loader, HTML, or tool flags.
    stamp_parts: list = [
        route, str(dx), PLAIN_PAGE_DX_VERSION, dx.stat().st_mtime_ns,
        str(bindgen), wasm_bindgen_tools.locked_version(ROOT), bindgen.stat().st_mtime_ns,
    ]
    if opt_path is not None:
        stamp_parts.extend([str(opt_path), opt_path.stat().st_mtime_ns, list(opt_flags)])
    digest.update(json.dumps(stamp_parts).encode())
    digest.update(Path(__file__).read_bytes())
    key = digest.hexdigest().encode("ascii")
    stamp = public.parent / "plain-page.sha256"
    assets = public / "assets"
    script = public / "wasm/boardstudio-web.js"
    bound_wasm = public / "wasm/boardstudio-web_bg.wasm"
    index = public / "index.html"
    if (stamp.is_file() and stamp.read_bytes() == key and assets.is_dir() and any(assets.iterdir())
            and all(path.is_file() for path in (script, bound_wasm, index))):
        print(f"build-web: reusing plain page for {ROUTES[route]}", flush=True)
        return

    # A failed extraction or bindgen run must leave no reusable stamp.
    stamp.unlink(missing_ok=True)
    if public.exists():
        shutil.rmtree(public)
    module = public.parent / "boardstudio-web.wasm"
    public.mkdir(parents=True, exist_ok=True)
    # Dioxus extracts assets by rewriting the module, so pass it a copy.
    shutil.copy2(artifact, module)
    run([str(dx), "tools", "assets", str(module), str(assets)], cwd=WEB)
    if not assets.is_dir() or not any(assets.iterdir()):
        raise FileNotFoundError(f"dx tools assets extracted no files into {assets}")
    # dx's checked page has no name section either; it would triple the module the browser loads.
    # The checked page keeps wasm-bindgen single-threaded beside the parallel check batch. The release
    # page's bindgen sits on the critical path between Cargo and wasm-opt, and its parallel passes
    # emit byte-identical output in about half the time (5.0 s -> 2.6 s measured on the page).
    bindgen_env = dict(os.environ) if opt_path is not None else {**os.environ, "RAYON_NUM_THREADS": "1"}
    run([str(bindgen), "--target", "web", "--no-typescript", "--remove-name-section",
         "--out-dir", str(public / "wasm"), "--out-name", "boardstudio-web", str(module)],
        env=bindgen_env)
    if not bound_wasm.is_file():
        raise FileNotFoundError(f"wasm-bindgen did not generate {bound_wasm}")
    if opt_path is not None:
        run([str(opt_path), *opt_flags, str(bound_wasm), "-o", str(bound_wasm)])
    module_js = script.read_text()
    if missing := [binding for binding in BINDGEN_BINDINGS if not re.search(binding, module_js, re.MULTILINE)]:
        raise ValueError(f"{script} lacks the wasm-bindgen bindings the Dioxus loader uses: {missing}")
    script.write_text(module_js.rstrip("\n") + "\n" + DX_FOOTER.format(base_path=ROUTES[route]))
    index.write_text(index_html(ROUTES[route]))
    stamp.write_bytes(key)


def snapshot(paths):
    result = []
    for root in paths:
        if not root.exists():
            result.append([str(root), None])
            continue
        files = sorted(root.rglob("*")) if root.is_dir() else [root]
        for file in files:
            if file.is_file():
                stat = file.stat()
                # Generated entry files are rewritten even when their bytes are unchanged.
                identity = hashlib.sha256(file.read_bytes()).hexdigest() if file.name == "entry.js" else stat.st_mtime_ns
                result.append([str(file), stat.st_size, identity])
    return result


def stamp_matches(stamp, expected):
    try:
        return json.loads(stamp.read_text()) == expected()
    except (OSError, ValueError):
        return False


def check_page_wasm_budget(site: Path, budget: int) -> None:
    wasm = site / "wasm/boardstudio-web_bg.wasm"
    if not wasm.is_file():
        hashed = sorted((site / "assets").glob("boardstudio-web_bg*.wasm"))
        if hashed:
            wasm = hashed[0]
    size = wasm.stat().st_size
    print(f"build-web: page wasm is {size} bytes (budget {budget})", flush=True)
    if size > budget:
        raise ValueError(f"{wasm} is {size} bytes, over the {budget}-byte budget")


def package_route(output: Path, public: Path, route: str, *, fast=False) -> Path:
    site = output / ("site-root" if route == "root" else "site-subpath/boardstudio")
    stamp = output / f".package-{route}.json"
    inputs = [public, WEB / "assets", OFFLINE_WORKER, *provider_inputs()]
    current = snapshot(inputs) if fast else None
    if fast and stamp.is_file() and site.is_dir() and stamp_matches(
            stamp, lambda: {"inputs": current, "site": snapshot([site])}):
        return
    stamp.unlink(missing_ok=True)
    if site.exists():
        shutil.rmtree(site)
    shutil.copytree(public, site)
    _stage_provider_entries(site / "assets", ROOT, include_site_assets=True)
    embed_offline_worker(site)
    # The release `dx build` page is dx-generated HTML: resolve the theme before
    # first paint just like the plain page (idempotent; plain pages already
    # carry the bootstrap from index_html).
    index = site / "index.html"
    if index.is_file():
        index.write_text(inject_first_paint_head(index.read_text()))
    if fast:
        stamp.write_text(json.dumps({"inputs": current, "site": snapshot([site])}))
    return site


def fast_provider_stamp(name):
    return WEB / "target/providers" / ("." + name + ".bindgen.sha256")


def release_provider_stamp(name):
    return WEB / "target/providers" / ("." + name + ".release.json")


def _record_last_page(route: str, tag: str, public: Path) -> None:
    pointer = PAGE_TARGET / f".last-page-{route}-{tag}.json"
    pointer.parent.mkdir(parents=True, exist_ok=True)
    pointer.write_text(json.dumps({"public": str(public.resolve()), "route": route, "tag": tag}))


def _read_last_page(route: str, tag: str) -> Path | None:
    pointer = PAGE_TARGET / f".last-page-{route}-{tag}.json"
    try:
        data = json.loads(pointer.read_text())
        if data.get("route") == route and data.get("tag") == tag and isinstance(data.get("public"), str):
            return Path(data["public"])
    except (OSError, ValueError, TypeError):
        pass
    return None


def bind_and_opt_provider(name: str, output: Path, artifact: Path, bindgen: Path, *,
                          wasm_opt: Path | None = None,
                          opt_flags: tuple[str, ...] = ("-Oz", "--low-memory-unused")) -> None:
    """Bind (and in release, wasm-opt) an already-built provider WASM only when inputs/outputs change."""
    args = ["--target", "web", "--out-dir", str(output), "--out-name", name]
    digest = hashlib.sha256(artifact.read_bytes())
    digest.update(bindgen.read_bytes())
    digest.update(json.dumps(args).encode())
    if wasm_opt is not None:
        digest.update(str(wasm_opt.resolve()).encode())
        digest.update(str(wasm_opt.stat().st_mtime_ns).encode())
        digest.update(json.dumps(list(opt_flags)).encode())
    stamp = release_provider_stamp(name) if wasm_opt is not None else fast_provider_stamp(name)
    other_stamp = fast_provider_stamp(name) if wasm_opt is not None else release_provider_stamp(name)
    key = digest.hexdigest()
    products = (output / (name + ".js"), output / (name + "_bg.wasm"))

    def output_tree_hashes():
        if not output.is_dir():
            return {}
        return {
            path.relative_to(output).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
            for path in sorted(output.rglob("*"))
            if path.is_file()
        }

    if stamp.is_file() and all(path.is_file() for path in products) and stamp_matches(
            stamp, lambda: {"key": key, "outputs": output_tree_hashes()}):
        if wasm_opt is not None:
            print(f"build-web: reusing release {name} (unchanged WASM, tools and outputs)", flush=True)
        return
    stamp.unlink(missing_ok=True)
    other_stamp.unlink(missing_ok=True)
    if output.exists():
        shutil.rmtree(output)
    output.mkdir(parents=True, exist_ok=True)
    run([str(bindgen), *args, str(artifact)], env={**os.environ, "RAYON_NUM_THREADS": "1"})
    if not all(path.is_file() for path in products):
        raise FileNotFoundError(f"wasm-bindgen did not generate {products}")
    if wasm_opt is not None:
        bound_wasm = output / (name + "_bg.wasm")
        run([str(wasm_opt), *opt_flags, str(bound_wasm), "-o", str(bound_wasm)])
    stamp.parent.mkdir(parents=True, exist_ok=True)
    stamp.write_text(json.dumps({"key": key, "outputs": output_tree_hashes()}))


def wasm_pack_tools() -> list[str]:
    """Versions of the tools a release `wasm-pack build` runs: itself, the locked wasm-bindgen and wasm-opt."""
    def version(tool):
        try:
            return subprocess.run([str(tool), "--version"], capture_output=True, text=True).stdout.strip()
        except OSError:
            return None
    cache = Path(os.environ.get("WASM_PACK_CACHE")
                 or Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / ".wasm-pack")
    # wasm-pack downloads its pinned binaryen on first use; until then no wasm-opt is listed.
    return [version("wasm-pack"), wasm_bindgen_tools.locked_version(ROOT),
            *(version(tool) for tool in sorted(cache.glob("wasm-opt-*/bin/wasm-opt")))]


def release_provider(command: list[str], env=None) -> None:
    """Fallback release `wasm-pack build` stamped by raw WASM, tools, arguments and outputs."""
    crate = ROOT / command[2]
    name = command[command.index("--out-name") + 1]
    output = crate / command[command.index("--out-dir") + 1]
    # wasm-pack forwards the arguments after its profile flag to `cargo build --lib`.
    cargo = ["cargo", "build", "--lib", "--release", "--target", "wasm32-unknown-unknown",
             *command[command.index("--release") + 1:], "--message-format=json"]
    artifacts = {Path(filename) for message in cargo_messages(cargo, cwd=crate, env=env)
                 if message.get("reason") == "compiler-artifact" and "cdylib" in message["target"]["kind"]
                 and Path(message["manifest_path"]) == crate / "Cargo.toml"
                 for filename in message["filenames"] if filename.endswith(".wasm")}
    if len(artifacts) != 1:
        raise FileNotFoundError(f"expected one {name} wasm artifact from Cargo, got {sorted(artifacts)}")
    wasm = artifacts.pop()
    wasm_hash = hashlib.sha256(wasm.read_bytes()).hexdigest()
    stamp = release_provider_stamp(name)

    def state():
        outputs = {path.relative_to(output).as_posix(): hashlib.sha256(path.read_bytes()).hexdigest()
                   for path in sorted(output.rglob("*")) if path.is_file()} if output.is_dir() else {}
        return {"wasm": wasm_hash, "command": command, "tools": wasm_pack_tools(), "outputs": outputs}

    if stamp.is_file() and stamp_matches(stamp, state):
        print(f"build-web: reusing release {name} (unchanged WASM, tools and outputs)", flush=True)
        return
    stamp.unlink(missing_ok=True)
    run(command, env=env)
    if hashlib.sha256(wasm.read_bytes()).hexdigest() != wasm_hash:
        print(f"build-web: wasm-pack rebuilt {wasm} with other bytes; not stamping {name}", file=sys.stderr)
        return
    stamp.parent.mkdir(parents=True, exist_ok=True)
    stamp.write_text(json.dumps(state()))


def bake_bundled_step():
    """Skip Node only when all bake inputs and generated sidecars match the last run."""
    providers = WEB / "target/providers"
    manifest = providers / "bundled-step/manifest.json"
    stamp = providers / ".bundled-step.sha256"

    def fingerprint():
        inventory = json.loads((providers / "ergogen-models.json").read_text())
        assets = json.loads(manifest.read_text())["assets"]
        files = [ROOT / "cad/scripts/bake-bundled-step.cjs", ROOT / "cad/wasm/tests/load-provider.cjs",
                 ROOT / "cad/wasm/pkg/boardstudio_cad_wasm.js",
                 ROOT / "cad/wasm/pkg/boardstudio_cad_wasm_bg.wasm", providers / "ergogen-models.json", manifest]
        files += [Path(inventory["destination"]) / Path(entry["emittedPath"]).name
                  for entry in inventory["entries"] if entry.get("mediaType") == "model/step"]
        files += [manifest.parent / (value + ".bstep") for value in assets.values()]
        digest = hashlib.sha256()
        for file in sorted(set(files)):
            digest.update(str(file).encode())
            digest.update(hashlib.sha256(file.read_bytes()).digest())
        return digest.hexdigest()

    try:
        if stamp.is_file() and stamp.read_text() == fingerprint():
            return
    except (OSError, ValueError, KeyError, TypeError):
        pass
    stamp.unlink(missing_ok=True)
    run(["node", "cad/scripts/bake-bundled-step.cjs"])
    stamp.write_text(fingerprint())


def provider_inputs():
    return [ROOT / "cad/wasm/pkg", ROOT / "renderer/pkg", WEB / "target/providers/cad-worker",
            WEB / "target/providers/mechanical-worker", WEB / "target/providers/bundled-step",
            ROOT / MODULE_CATALOGUE, ROOT / PARTS_CATALOGUE, Path(__file__)]


def _run_concurrent_lanes(lanes: list) -> None:
    """Execute independent callables concurrently, aborting sibling subprocesses on error."""
    if len(lanes) <= 1:
        for lane in lanes:
            lane()
        return
    with ThreadPoolExecutor(max_workers=min(check_jobs(), len(lanes))) as pool:
        futures = [pool.submit(lane) for lane in lanes]
        try:
            done, pending = wait(futures, return_when=FIRST_EXCEPTION)
            first_error = next((f.exception() for f in futures if f in done and f.exception() is not None), None)
            if first_error is not None:
                for future in pending:
                    future.cancel()
                _signal_active(signal.SIGTERM)
                if wait(pending, timeout=2).not_done:
                    _signal_active(signal.SIGKILL)
                    wait(pending, timeout=2)
                raise first_error
            for future in futures:
                future.result()
        except BaseException:
            for future in futures:
                future.cancel()
            _signal_active(signal.SIGTERM)
            if wait(futures, timeout=2).not_done:
                _signal_active(signal.SIGKILL)
            raise


def prepare_runtime_providers(fast=False, *, page_route: str | None = None,
                              page_tools_tuple: tuple[Path, Path, str] | None = None,
                              page_public: Path | None = None,
                              cargo_profile: str | None = None,
                              wasm_opt: Path | None = None,
                              after_providers=None):
    commands = provider_commands(fast)
    bindgen = locked_wasm_bindgen()
    opt_tool = None if fast else (wasm_opt if wasm_opt is not None else find_wasm_opt())
    use_batched = bindgen is not None and (fast or opt_tool is not None)

    pack_cmds, cad_cmds, ergogen_cmds, other_cmds = [], [], [], []
    for command in commands:
        if command[:2] == ["wasm-pack", "build"]:
            pack_cmds.append(command)
        elif any("build-cad-wasm.py" in part for part in command):
            cad_cmds.append(command)
        elif any("stage-ergogen-models.py" in part for part in command):
            ergogen_cmds.append(command)
        else:
            other_cmds.append(command)

    # Stage Ergogen models before launching parallel lanes so `bake_bundled_step` (Lane A)
    # and page builds (Lane B, reading `web/assets/`) never race on `web/assets/`.
    for command in (*ergogen_cmds, *other_cmds):
        run(command)

    def run_cad_lane(lane_env):
        for command in cad_cmds:
            if lane_env is not None:
                run(command, env=lane_env)
            else:
                run(command)
        bake_bundled_step()

    provider_profile = "wasm-check" if fast else "release"
    page_profile = cargo_profile or provider_profile
    include_page = (use_batched and page_route is not None
                    and page_tools_tuple is not None and page_public is not None
                    and page_profile == provider_profile)

    def run_root_lane(lane_env):
        if use_batched:
            providers = root_wasm_providers()
            packages = [pkg for _, _, pkg, _ in providers]
            if include_page:
                packages.append("boardstudio-web")
            cargo_env = route_cargo_env(page_route if include_page else None, lane_env)
            artifacts = cargo_wasm_batch(packages, profile=provider_profile, env=cargo_env)
            post_jobs = [
                (lambda n=name, out=output, art=artifacts[pkg]:
                 bind_and_opt_provider(n, out, art, bindgen, wasm_opt=opt_tool))
                for name, output, pkg, _ in providers
            ]
            if include_page:
                post_jobs.append(
                    lambda: plain_page(page_route, page_tools_tuple, page_public,
                                       artifact=artifacts["boardstudio-web"], wasm_opt=opt_tool)
                )
            _run_concurrent_lanes(post_jobs)
        else:
            for command in pack_cmds:
                name = command[command.index("--out-name") + 1]
                fast_provider_stamp(name).unlink(missing_ok=True)
                if fast:
                    run(command, env=lane_env)
                else:
                    release_provider(command, env=lane_env)
        if after_providers is not None:
            after_providers(lane_env)

    if check_jobs() <= 1:
        run_root_lane(None)
        run_cad_lane(None)
    else:
        with tempfile.TemporaryDirectory(prefix="build-web-lanes-") as temporary:
            with overlap_jobserver(Path(temporary), os.cpu_count() or 1) as flags:
                lane_env = dict(os.environ, MAKEFLAGS=flags)
                _run_concurrent_lanes([
                    lambda: run_cad_lane(lane_env),
                    lambda: run_root_lane(lane_env),
                ])

    outputs = [WEB / "assets" / name for name in ("cad", "renderer", "cad-worker", "mechanical-worker",
                                                     "modules-index.json", "modules", "imported-parts.min.json")]
    stamp = WEB / "target/providers/.staged-assets.json"
    current = snapshot(provider_inputs()) if fast else None
    if fast and stamp.is_file() and stamp_matches(stamp, lambda: {"inputs": current, "outputs": snapshot(outputs)}):
        return include_page
    stamp.unlink(missing_ok=True)
    _stage_provider_entries(WEB / "assets", ROOT)
    if fast:
        stamp.parent.mkdir(parents=True, exist_ok=True)
        stamp.write_text(json.dumps({"inputs": current, "outputs": snapshot(outputs)}))
    return include_page


def build(output, *, release=True, prepare_providers=True, routes=DEFAULT_ROUTES, fast=False,
          max_page_wasm_bytes=None, bench=False, reuse_page=False):
    output = output.resolve()
    rel_tools = release_page_tools() if release else None
    fast_tools = page_tools() if fast and not release else None
    plain_tools = rel_tools[:3] if rel_tools else fast_tools
    plain_wasm_opt = rel_tools[3] if rel_tools else None
    profile = "release" if release else "debug"
    cargo_profile = ("wasm-bench" if bench else "release") if release else "wasm-check"
    built_routes: set[str] = set()

    def plain_public(route: str) -> Path:
        if release:
            return PAGE_TARGET / ("bench" if bench else "release") / route / "public"
        return PAGE_TARGET / route / "public"

    def build_dx_route(route: str, *, env=None) -> Path:
        public = ROOT / f"target/dx/boardstudio-web/{profile}/web/public"
        dx_route = public.parent / ".boardstudio-route"
        tag = "bench" if bench else profile
        route_tag = f"{route}:{tag}"
        dx_route.unlink(missing_ok=True)
        if public.exists():
            shutil.rmtree(public)
        command = dx_command(route, release=release, fast=fast, bench=bench)
        if env is not None:
            run(command, cwd=WEB, env=env)
        else:
            run(command, cwd=WEB)
        dx_route.write_text(route_tag)
        _record_last_page(route, tag, public)
        return public

    if plain_tools and IN_OVERLAP_ENV not in os.environ:
        with tailwind_env(os.environ) as env:
            run([str(plain_tools[0]), *CSS_ARGS], cwd=WEB, env=env)

    if prepare_providers:
        if plain_tools and not reuse_page and routes:
            if prepare_runtime_providers(
                fast,
                page_route=routes[0],
                page_tools_tuple=plain_tools,
                page_public=plain_public(routes[0]),
                cargo_profile=cargo_profile,
                wasm_opt=plain_wasm_opt,
            ):
                built_routes.add(routes[0])
                _record_last_page(routes[0], "bench" if bench else profile, plain_public(routes[0]))
        elif release and not plain_tools and not reuse_page and routes:
            def build_first_release_route(lane_env):
                build_dx_route(routes[0], env=lane_env)
                built_routes.add(routes[0])

            prepare_runtime_providers(fast, after_providers=build_first_release_route)
        else:
            prepare_runtime_providers(fast)

    for route in routes:
        dx_public = ROOT / f"target/dx/boardstudio-web/{profile}/web/public"
        tag = "bench" if bench else profile
        route_tag = f"{route}:{tag}"
        if reuse_page:
            recorded = _read_last_page(route, tag)
            dx_route = dx_public.parent / ".boardstudio-route"
            dx_valid = (dx_public / "index.html").is_file() and dx_route.is_file() and dx_route.read_text() == route_tag
            candidate_plain = plain_public(route)
            plain_valid = (candidate_plain / "index.html").is_file()
            if recorded is not None and recorded == dx_public.resolve() and dx_valid:
                public = dx_public
            elif recorded is not None and recorded == candidate_plain.resolve() and plain_valid:
                public = candidate_plain
            elif plain_tools and plain_valid:
                public = candidate_plain
            elif dx_valid:
                public = dx_public
            else:
                raise FileNotFoundError(f"--reuse-page needs a prior {route_tag} page build at {dx_public}")
            print(f"build-web: reusing page {public}", flush=True)
        elif plain_tools:
            public = plain_public(route)
            if route not in built_routes:
                artifact = cargo_page_artifact(profile=cargo_profile, route=route if release else None)
                plain_page(route, plain_tools, public, artifact=artifact, wasm_opt=plain_wasm_opt)
                _record_last_page(route, tag, public)
        else:
            public = dx_public
            if route not in built_routes:
                build_dx_route(route)
        site = package_route(output, public, route, fast=fast)
        if max_page_wasm_bytes is not None:
            check_page_wasm_budget(site, max_page_wasm_bytes)
    print(output, flush=True)
    return output


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "web/target/site",
                        help="directory for site-root and site-subpath builds")
    parser.add_argument("--debug", action="store_true", help="build Dioxus without release optimization")
    parser.add_argument("--fast", action="store_true", help="checked build without wasm-opt")
    parser.add_argument("--bench", action="store_true",
                        help="release page with the faster-linking `wasm-bench` profile (thin LTO); "
                             "local benchmarks and non-size-gate verification builds only (never ship)")
    parser.add_argument("--reuse-page", action="store_true",
                        help="skip the page build and re-stage providers and assets around the last built page")
    parser.add_argument("--skip-providers", action="store_true",
                        help="reuse already generated provider files in the working tree")
    parser.add_argument("--routes", default=",".join(DEFAULT_ROUTES),
                        help="comma-separated routes: subpath (/boardstudio/) and/or root (/)")
    parser.add_argument("--providers-only", action="store_true",
                        help="build runtime providers for `python3 scripts/dev-web.py` without packaging routes")
    parser.add_argument("--max-page-wasm-bytes", type=int, default=None,
                        help="fail if the packaged page wasm exceeds this size "
                             "(default: BOARDSTUDIO_MAX_PAGE_WASM_BYTES or off)")
    args = parser.parse_args(argv)
    routes = tuple(dict.fromkeys(name.strip() for name in args.routes.split(",") if name.strip()))
    unknown = [name for name in routes if name not in ROUTES]
    if unknown or not routes:
        parser.error(f"--routes must name one or more of: {', '.join(ROUTES)}")
    if args.bench and (args.debug or args.fast):
        parser.error("--bench builds the release page; it cannot be combined with --debug or --fast")
    with incremental_cache.build_budget():
        return execute_build(args, routes)


def execute_build(args, routes):
    try:
        budget = args.max_page_wasm_bytes
        if budget is None and os.environ.get("BOARDSTUDIO_MAX_PAGE_WASM_BYTES"):
            budget = int(os.environ["BOARDSTUDIO_MAX_PAGE_WASM_BYTES"])
        if args.providers_only:
            prepare_runtime_providers(args.fast)
        else:
            build(args.output, release=not (args.debug or args.fast),
                  prepare_providers=not args.skip_providers, routes=routes, fast=args.fast,
                  max_page_wasm_bytes=budget, bench=args.bench, reuse_page=args.reuse_page)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"build-web: {error}", file=sys.stderr)
        return error.returncode if isinstance(error, subprocess.CalledProcessError) else 1
    except BaseException:
        _signal_active(signal.SIGTERM)
        raise
    return 0


def _stop_on_sigterm(signum, _frame):
    # Never acquire locks inside a signal handler: unwind via SystemExit so
    # `_run_popen`, `_run_concurrent_lanes`, and `main` clean up children safely.
    raise SystemExit(128 + signum)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, _stop_on_sigterm)
    raise SystemExit(main())
