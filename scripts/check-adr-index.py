#!/usr/bin/env python3
"""Fail when an ADR in docs/adr/ is not listed in docs/adr/README.md.

The index is how a reader (or an agent) sees the whole set of decisions; an ADR that only a
plan happens to link is effectively hidden.

Usage: check-adr-index.py [ROOT]
"""

from __future__ import annotations

from pathlib import Path
import re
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


def main(argv: list[str] | None = None) -> int:
    arguments = sys.argv[1:] if argv is None else argv
    root = Path(arguments[0]).resolve() if arguments else Path(__file__).resolve().parents[1]
    messages = unlisted(root) + missing_anchors(root)
    for message in messages:
        print(message, file=sys.stderr)
    if messages:
        return 1
    print(f"ADR index check passed: {len([f for f in (root / ADRS).glob('*.md') if NAME.match(f.name)])} ADRs.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
