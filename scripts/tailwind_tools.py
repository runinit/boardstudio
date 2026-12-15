"""The check scheduler's job budget, its overlap marker and the standalone Tailwind CLI lookup.

A leaf module, so `check.py`, `build-web.py` and `run-wasm-tests.py` can share these without
importing one another.
"""

from __future__ import annotations

from contextlib import contextmanager, nullcontext
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

TAILWIND_ENV = "BOARDSTUDIO_TAILWINDCSS"
DX_TOOLS = Path.home() / ".local/share/.dx/tools"
# Set to "1" for steps `check.py` runs in the overlap group. It generated the shared stylesheet
# first and owns the process groups.
IN_OVERLAP_ENV = "BOARDSTUDIO_IN_OVERLAP"
TEST_CSS_READY = "BOARDSTUDIO_TEST_CSS_READY"


def check_jobs() -> int:
    default = min(6, os.cpu_count() or 4)
    try:
        return max(1, int(os.environ.get("BOARDSTUDIO_CHECK_JOBS", str(default))))
    except ValueError:
        return default


@contextmanager
def overlap_jobserver(directory: Path, cpus: int):
    """Create a GNU Make FIFO jobserver unless one is already inherited via MAKEFLAGS."""
    parent_flags = os.environ.get("MAKEFLAGS", "")
    if "--jobserver" in parent_flags:
        yield parent_flags
        return
    path = directory / "jobserver"
    os.mkfifo(path, 0o600)
    fd = os.open(path, os.O_RDWR)
    try:
        os.write(fd, b"+" * max(1, cpus - 1))
        yield f"{parent_flags} --jobserver-auth=fifo:{path}".strip()
    finally:
        os.close(fd)


CSS_ARGS = ["-i", "tailwind.css", "-o", "assets/tailwind.css"]


@contextmanager
def tailwind_env(env):
    """The standalone CLI extracts native modules even for --help. Keep them child-local."""
    with tempfile.TemporaryDirectory(prefix="bs-tw-", dir=env.get("TMPDIR")) as tmp:
        yield dict(env, TMPDIR=str(Path(tmp).resolve()))


def css_environment(command, env):
    """Leave unrelated commands and the dx fallback on their original environment."""
    return tailwind_env(env) if command[1:] == CSS_ARGS else nullcontext(env)


def tailwind_cli() -> Path | None:
    """A standalone Tailwind v4 CLI: $BOARDSTUDIO_TAILWINDCSS, PATH, then the newest dx-installed one."""
    def is_v4(path: Path) -> bool:
        try:
            with tailwind_env(os.environ) as env:
                result = subprocess.run([str(path), "--help"], env=env, capture_output=True, text=True)
        except OSError:
            return False
        return "tailwindcss v4." in result.stdout + result.stderr

    if explicit := os.environ.get(TAILWIND_ENV):
        # An explicit pin is trusted without executing it: the --help probe rejects the
        # sha-verified CI install on hosted runners while the same binary runs fine when
        # invoked for real. Auto-discovered candidates below are still probed.
        candidate = Path(explicit)
        if not (candidate.is_file() and os.access(candidate, os.X_OK)):
            raise ValueError(f"{TAILWIND_ENV}={explicit} is not an executable file")
        return candidate
    candidates = [Path(found)] if (found := shutil.which("tailwindcss")) else []
    installed = [path / "tailwindcss" if path.is_dir() else path for path in DX_TOOLS.glob("tailwindcss-*")]
    candidates += sorted((path for path in installed if path.is_file() and os.access(path, os.X_OK)),
                         key=lambda path: path.stat().st_mtime, reverse=True)
    return next((path for path in candidates if is_v4(path)), None)


def test_css_command() -> list[str]:
    """Generate the web test stylesheet, with Dioxus as the fallback."""
    if compiler := tailwind_cli():
        return [str(compiler), *CSS_ARGS]
    return ["dx", "build", "--web", "--profile", "wasm-check", "--debug-symbols", "false",
            "--wasm-js-cfg", "false", "--no-default-features", "--features", "page",
            "--cargo-args=--locked"]
