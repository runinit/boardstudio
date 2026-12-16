#!/usr/bin/env python3
"""Fail when an ADR in docs/adr/ is not listed in docs/adr/README.md.

The index is how a reader (or an agent) sees the whole set of decisions; an ADR that only a
plan happens to link is effectively hidden.

Usage: check-adr-index.py [ROOT] [--touched-by REV] [--json]
"""

from __future__ import annotations

import argparse
from collections.abc import Iterable
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys

ADRS = Path("docs/adr")
INDEX = ADRS / "README.md"
NAME = re.compile(r"^\d{4}-.+\.md$")


def unlisted(root: Path) -> list[str]:
    index = root / INDEX
    listing = index.read_text(encoding="utf-8") if index.is_file() else ""
    return [
        f"unlisted-adr: {ADRS.as_posix()}/{file.name} — not named in {INDEX.as_posix()}; add a row for it"
        for file in sorted((root / ADRS).glob("*.md"))
        if NAME.match(file.name) and not re.search(rf"(?<![\w.-]){re.escape(file.name)}", listing)
    ]


def _frontmatter_status_and_touches(text: str) -> tuple[str | None, list[str]]:
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return None, []
    status: str | None = None
    touches: list[str] = []
    in_touches = False
    for line in lines[1:]:
        stripped = line.strip()
        if stripped == "---":
            break
        if in_touches:
            if stripped.startswith("- "):
                item = stripped[2:].strip().strip("\"'")
                if item:
                    touches.append(item)
                continue
            if stripped and not line.startswith((" ", "\t")):
                in_touches = False
            else:
                continue
        if stripped.startswith("status:"):
            status = stripped.split(":", 1)[1].strip().strip("\"'").lower()
        elif stripped == "touches:":
            in_touches = True
    return status, touches


def missing_anchors(root: Path) -> list[str]:
    issues: list[str] = []
    for file in sorted((root / ADRS).glob("*.md")):
        if not NAME.match(file.name):
            continue
        status, touches = _frontmatter_status_and_touches(file.read_text(encoding="utf-8"))
        if status != "accepted":
            continue
        for rel in touches:
            target = (root / rel).resolve()
            if not target.is_relative_to(root.resolve()) or not target.exists():
                issues.append(
                    f"missing-adr-anchor: {ADRS.as_posix()}/{file.name} touches '{rel}' which does not exist; update the reference or supersede the ADR"
                )
    return issues


def _adr_title(text: str, fallback: str) -> str:
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("# "):
            return stripped[2:].strip()
    return fallback


def _normalize_rel(rel: str) -> str:
    return PurePosixPath(rel.replace("\\", "/").lstrip("./")).as_posix().rstrip("/")


def _anchor_matches(root: Path, anchor: str, changed: str) -> bool:
    is_dir = anchor.endswith("/") or (root / anchor).is_dir()
    norm_anchor = _normalize_rel(anchor)
    norm_changed = _normalize_rel(changed)
    if not norm_anchor or norm_anchor == ".":
        return False
    if is_dir:
        return norm_changed == norm_anchor or norm_changed.startswith(f"{norm_anchor}/")
    return norm_changed == norm_anchor


def touched_adrs(root: Path, changed_files: Iterable[str]) -> list[dict[str, object]]:
    files = sorted({_normalize_rel(item) for item in changed_files if _normalize_rel(item)})
    if not files:
        return []
    hits: list[dict[str, object]] = []
    for file in sorted((root / ADRS).glob("*.md")):
        if not NAME.match(file.name):
            continue
        text = file.read_text(encoding="utf-8")
        status, touches = _frontmatter_status_and_touches(text)
        if status != "accepted" or not touches:
            continue
        matched = [
            changed
            for changed in files
            if any(_anchor_matches(root, anchor, changed) for anchor in touches)
        ]
        if matched:
            hits.append(
                {
                    "path": f"{ADRS.as_posix()}/{file.name}",
                    "title": _adr_title(text, file.name),
                    "files": matched,
                }
            )
    return hits


def _changed_files_since(root: Path, rev: str) -> list[str]:
    proc = subprocess.run(
        ["git", "-C", str(root), "diff", "--name-only", f"{rev}..HEAD"],
        text=True,
        capture_output=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr.strip() or f"git diff --name-only {rev}..HEAD failed")
    return [line.strip() for line in proc.stdout.splitlines() if line.strip()]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", nargs="?", type=Path, default=None, help="Repository root")
    parser.add_argument(
        "--touched-by",
        metavar="REV",
        help="List accepted ADRs whose touches anchors overlap REV..HEAD changes",
    )
    parser.add_argument("--json", action="store_true", help="Emit JSON for --touched-by")
    args = parser.parse_args(sys.argv[1:] if argv is None else argv)
    root = (args.root if args.root is not None else Path(__file__).resolve().parents[1]).resolve()

    if args.touched_by is not None:
        try:
            changed = _changed_files_since(root, args.touched_by)
        except RuntimeError as error:
            print(str(error), file=sys.stderr)
            return 2
        hits = touched_adrs(root, changed)
        if args.json:
            print(json.dumps({"base": args.touched_by, "touched_adrs": hits}, indent=2))
        elif not hits:
            print(f"No accepted ADRs touched by {args.touched_by}..HEAD.")
        else:
            print(f"Accepted ADRs touched by {args.touched_by}..HEAD ({len(hits)}):")
            for item in hits:
                print(f"  {item['path']}: {item['title']}")
                for path in item["files"]:
                    print(f"    - {path}")
        return 0

    messages = unlisted(root) + missing_anchors(root)
    for message in messages:
        print(message, file=sys.stderr)
    if messages:
        return 1
    print(f"ADR index check passed: {len([f for f in (root / ADRS).glob('*.md') if NAME.match(f.name)])} ADRs.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
