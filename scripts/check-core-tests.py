#!/usr/bin/env python3
"""Fail when an `autotests = false` package test file is not compiled by any test target.

Every package in PACKAGES sets `autotests = false`, so a file dropped into its tests directory
runs only when a `[[test]]` target names it or one of the `[[test]]` roots declares it as a
module, with `#[path = "..."]` or a plain `mod name;`. An unregistered file passes every check
and never runs.

Usage: check-core-tests.py [ROOT]
"""

from __future__ import annotations

from pathlib import Path
import re
import sys
import tomllib

PACKAGES = (
    "application",
    "cad/core",
    "core",
    "core/crates/engine",
    "core/crates/model",
    "footprints",
)
# An optional `#[path = "..."]` directly before a `mod name;` declaration.
MODULE = re.compile(r'(?:#\[path\s*=\s*"([^"]+)"\s*\]\s*)?(?:pub\s+)?mod\s+(\w+)\s*;')
COMMENT = re.compile(r"//[^\n]*|/\*.*?\*/", re.DOTALL)


def test_files(package: Path) -> list[Path]:
    return sorted((package / "tests").glob("*.rs"))


def registered(package: Path) -> set[Path]:
    manifest = tomllib.loads((package / "Cargo.toml").read_text(encoding="utf-8"))
    targets = [Path(target.get("path", f"tests/{target['name']}.rs")) for target in manifest.get("test", [])]
    paths = set(targets)
    for target_path in targets:
        root = package / target_path
        if root.is_file():
            source = COMMENT.sub("", root.read_text(encoding="utf-8"))
            paths |= {target_path.parent / (path or f"{name}.rs") for path, name in MODULE.findall(source)}
    return {package / path for path in paths}


def unregistered_in_package(root: Path, package: str) -> list[str]:
    directory = root / package
    slug = package.replace("/", "-")
    tests = f"{package}/tests"
    known = registered(directory)
    return [
        f"unregistered-{slug}-test: {tests}/{file.name} — never compiled; add "
        f'`#[path = "{file.name}"] mod {file.stem};` to {tests}/integration.rs or a [[test]] target'
        for file in test_files(directory)
        if file not in known
    ]


def unregistered_tests(root: Path) -> list[str]:
    return [message for package in PACKAGES for message in unregistered_in_package(root, package)]


def main(argv: list[str] | None = None) -> int:
    arguments = sys.argv[1:] if argv is None else argv
    root = Path(arguments[0]).resolve() if arguments else Path(__file__).resolve().parents[1]
    messages = unregistered_tests(root)
    for message in messages:
        print(message, file=sys.stderr)
    if messages:
        return 1
    for package in PACKAGES:
        print(f"{package} test registration check passed: {len(test_files(root / package))} files.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
