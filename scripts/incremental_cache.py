"""Local BoardStudio incremental-cache maintenance. Never clean arbitrary target paths."""

import argparse
import os
from pathlib import Path
import re
import shutil
import stat
import sys
from contextlib import ExitStack, contextmanager

import browser_tools

ROOT = Path(__file__).resolve().parents[1]
GIB = 1024**3
TRIGGER, RETAIN, MIN_FREE = 40 * GIB, 25 * GIB, 150 * GIB
PROFILES = ("target/debug", "target/wasm32-unknown-unknown/debug", "target/lint/debug",
            "target/lint/wasm32-unknown-unknown/debug", "cad/target/debug")


def owned(path):
    return not path.is_symlink() and path.stat().st_uid == os.getuid()


def entry(path):
    """Recognize complete rustc sessions only. Count hard-linked objects once per crate."""
    if not re.fullmatch(r"\w+-[a-z0-9]{13}", path.name) or not owned(path) or not path.is_dir():
        return None
    newest = path.stat().st_mtime_ns
    blocks = {}
    for item in path.iterdir():
        if not owned(item) or not re.fullmatch(r"s-[a-z0-9]+-[a-z0-9]+(?:\.lock|-[a-z0-9]{25})", item.name):
            return None
        newest = max(newest, item.stat().st_mtime_ns)
        if item.is_file() and item.suffix == ".lock":
            continue
        if not item.is_dir() or not (item / "dep-graph.bin").is_file():
            return None
        for f in item.iterdir():
            if f.name not in {"dep-graph.bin", "query-cache.bin", "work-products.bin", "metadata.rmeta",
                              "thin-lto-past-keys.bin"}:
                if not re.fullmatch(r"[a-z0-9-]+\.(?:o|pre-lto\.bc)", f.name):
                    return None
            info = f.lstat()
            if not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid():
                return None
            blocks[info.st_ino] = info.st_blocks
    return newest, sum(blocks.values()) * 512


def maintain(root, *, apply=False, preflight=False):
    import fcntl

    before = free = shutil.disk_usage(root).free
    removed = skipped = 0
    entries = []
    with ExitStack() as locks:
        for profile in PROFILES:
            cache = root / profile / "incremental"
            if (not cache.is_dir() or cache.resolve() != cache or not owned(cache)
                    or cache.stat().st_dev != root.stat().st_dev):
                continue
            # Cargo also locks this profile when launched outside our wrapper.
            lock = cache.parent / ".cargo-build-lock"
            if not lock.is_file() or not owned(lock):
                continue
            try:
                handle = locks.enter_context(lock.open("rb"))
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                print(f"cache: skipping busy {profile}", file=sys.stderr)
                continue
            for path in cache.iterdir():
                info = entry(path)
                if info and info[1]:
                    entries.append((*info, path))
                else:
                    skipped += 1
        total = remaining = sum(size for _, size, _ in entries)
        if apply and (total > TRIGGER or free < MIN_FREE):
            for _, size, path in sorted(entries):
                if remaining <= RETAIN:
                    break
                shutil.rmtree(path)
                remaining -= size
                removed += 1
            free = shutil.disk_usage(root).free
    print(f"cache: eligible incremental {total/GIB:.2f} -> {remaining/GIB:.2f} GiB, "
          f"removed {removed}, skipped {skipped}, free {before/GIB:.2f} -> {free/GIB:.2f} GiB", file=sys.stderr)
    if preflight and free < MIN_FREE:
        raise SystemExit(f"Heavy local build needs {MIN_FREE/GIB:g} GiB free on {root}. "
                         "Review disk usage before retrying.")


def local_cache(*, apply=False, preflight=False):
    if browser_tools._inherited_build_lock() is None:
        raise SystemExit("Run via scripts/with-build-lock.sh")
    target = os.environ.get("CARGO_TARGET_DIR") or os.environ.get("CARGO_BUILD_TARGET_DIR")
    if target:
        print(f"cache: leaving custom target {target} untouched", file=sys.stderr)
        probe = Path(target).resolve()
        while not probe.exists():
            probe = probe.parent
        if preflight and shutil.disk_usage(probe).free < MIN_FREE:
            raise SystemExit(f"Heavy local build needs {MIN_FREE/GIB:g} GiB free on {probe}")
        return
    maintain(ROOT, apply=apply, preflight=preflight)


@contextmanager
def build_budget():
    """One check per locked local gate, including its nested build processes."""
    marker = "BOARDSTUDIO_CACHE_CHECKED"
    if os.environ.get("CI") or marker in os.environ or browser_tools._inherited_build_lock() is None:
        yield
        return
    local_cache(apply=True, preflight=True)
    os.environ[marker] = "1"
    try:
        yield
    finally:
        del os.environ[marker]
        try:
            local_cache(apply=True)
        except OSError as error:
            print(f"cache: closeout incomplete: {error}", file=sys.stderr)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apply", action="store_true", help="prune when over budget")
    parser.add_argument("--preflight", action="store_true", help="enforce free space after pruning")
    args = parser.parse_args()
    local_cache(apply=args.apply, preflight=args.preflight)
