#!/usr/bin/env python3
"""Read-only campaign worktree, branch-reconciliation, and disk-space summary."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any


def git(cwd: Path, *args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        ["git", "-C", str(cwd), *args],
        text=True,
        capture_output=True,
        check=False,
    )


def parse_worktrees(porcelain: str) -> list[dict[str, str]]:
    entries: list[dict[str, str]] = []
    current: dict[str, str] = {}
    for raw in porcelain.splitlines():
        line = raw.strip()
        if not line:
            if current:
                entries.append(current)
                current = {}
            continue
        if line.startswith("worktree "):
            current["path"] = line.removeprefix("worktree ")
        elif line.startswith("HEAD "):
            current["head"] = line.removeprefix("HEAD ")
        elif line.startswith("branch "):
            current["branch"] = line.removeprefix("branch refs/heads/")
        elif line == "detached":
            current["branch"] = "(detached)"
    if current:
        entries.append(current)
    return entries


def classify_merge(repo: Path, base: str, head: str) -> str:
    if git(repo, "merge-base", "--is-ancestor", head, base).returncode == 0:
        return "merged"
    probe = git(repo, "merge-tree", "--write-tree", base, head)
    return "clean" if probe.returncode == 0 else "conflict"


def inspect_worktrees(repo: Path, base: str) -> dict[str, Any]:
    wt_proc = git(repo, "worktree", "list", "--porcelain")
    if wt_proc.returncode != 0:
        raise RuntimeError(wt_proc.stderr.strip() or "git worktree list failed")
    usage = shutil.disk_usage(repo)
    rows: list[dict[str, Any]] = []
    for entry in parse_worktrees(wt_proc.stdout):
        wt_path = Path(entry["path"])
        head = entry.get("head", "")
        branch = entry.get("branch", "(unknown)")
        status_lines = [
            line for line in git(wt_path, "status", "--short").stdout.splitlines() if line.strip()
        ]
        subject = git(wt_path, "log", "-1", "--format=%s").stdout.strip()
        ahead_behind = git(repo, "rev-list", "--left-right", "--count", f"{base}...{head}").stdout.split()
        behind = int(ahead_behind[0]) if len(ahead_behind) == 2 else 0
        ahead = int(ahead_behind[1]) if len(ahead_behind) == 2 else 0
        rows.append(
            {
                "path": str(wt_path),
                "branch": branch,
                "head": head[:9],
                "dirty": len(status_lines),
                "ahead": ahead,
                "behind": behind,
                "merge": "base" if branch == base else classify_merge(repo, base, head),
                "subject": subject,
            }
        )
    repo_stat = os.stat(repo)
    known_devs = {repo_stat.st_dev}
    out: dict[str, Any] = {
        "base": base,
        "free_gib": round(usage.free / (1024**3), 1),
        "worktrees": rows,
    }
    tmp_dir = Path("/tmp")
    if tmp_dir.is_dir():
        try:
            tmp_stat = os.stat(tmp_dir)
            known_devs.add(tmp_stat.st_dev)
            out["tmp_free_gib"] = round(shutil.disk_usage(tmp_dir).free / (1024**3), 1)
        except OSError:
            pass
    cache_tmp_env = os.environ.get("HOME")
    if cache_tmp_env:
        cache_tmp = Path(cache_tmp_env) / ".cache/tmp"
        if cache_tmp.is_dir():
            try:
                if os.stat(cache_tmp).st_dev not in known_devs:
                    out["cache_tmp_free_gib"] = round(
                        shutil.disk_usage(cache_tmp).free / (1024**3), 1
                    )
            except OSError:
                pass
    return out


def format_report(data: dict[str, Any]) -> str:
    parts = [f"base={data['base']}", f"free={data['free_gib']} GiB"]
    if "tmp_free_gib" in data and data["tmp_free_gib"] is not None:
        parts.append(f"tmp={data['tmp_free_gib']} GiB")
    if "cache_tmp_free_gib" in data and data["cache_tmp_free_gib"] is not None:
        parts.append(f"cache_tmp={data['cache_tmp_free_gib']} GiB")
    parts.append(f"worktrees={len(data['worktrees'])}")
    lines = ["  ".join(parts)]
    for row in data["worktrees"]:
        dirty = "clean" if row["dirty"] == 0 else f"dirty({row['dirty']})"
        lines.append(
            f"  {row['branch']}  {row['head']}  {dirty}  "
            f"+{row['ahead']}/-{row['behind']}  [{row['merge']}]  {row['path']}"
        )
        if row["subject"]:
            lines.append(f"    {row['subject']}")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd(), help="Repository path")
    parser.add_argument("--base", default="dev", help="Base ref to check ancestry/merges against")
    parser.add_argument("--json", action="store_true", help="Emit JSON output")
    args = parser.parse_args(argv)
    data = inspect_worktrees(args.repo.resolve(), args.base)
    if args.json:
        print(json.dumps(data, indent=2))
    else:
        print(format_report(data))
    return 0


if __name__ == "__main__":
    sys.exit(main())
