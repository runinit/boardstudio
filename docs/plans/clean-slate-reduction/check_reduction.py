#!/usr/bin/env python3
"""Mechanical LOC, deletion-manifest, and forbidden-symbol gate for clean-slate reduction tracks."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from collections import Counter
from functools import cache
from pathlib import PurePosixPath


def git(*args: str) -> str:
    return subprocess.check_output(["git", *args], text=True)


def _strip_rust_comments(src: str) -> str:
    """Strip Rust // and nested /* */ comments while preserving string/char literals and newlines."""
    out: list[str] = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        nxt = src[i + 1] if i + 1 < n else ""
        if c == "/" and nxt == "/":
            j = src.find("\n", i)
            if j == -1:
                break
            i = j
        elif c == "/" and nxt == "*":
            depth, j = 1, i + 2
            while j < n and depth > 0:
                if src[j : j + 2] == "/*":
                    depth += 1
                    j += 2
                elif src[j : j + 2] == "*/":
                    depth -= 1
                    j += 2
                else:
                    if src[j] == "\n":
                        out.append("\n")
                    j += 1
            i = j
        elif c in ("r", "b") and (not i or not (src[i - 1].isalnum() or src[i - 1] == "_")) and (
            m := re.match(r'b?r(#*)"', src[i:])
        ):
            close = '"' + m.group(1)
            j = i + len(m.group(0))
            end = src.find(close, j)
            end = n if end == -1 else end + len(close)
            out.append(src[i:end])
            i = end
        elif c == '"':
            j = i + 1
            while j < n:
                if src[j] == "\\":
                    j += 2
                elif src[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            out.append(src[i:j])
            i = j
        elif c == "'" and i + 1 < n:
            if src[i + 1] == "\\":
                end = src.find("'", i + 2)
                if end != -1 and end - i <= 8 and "\n" not in src[i:end]:
                    out.append(src[i : end + 1])
                    i = end + 1
                    continue
            elif i + 2 < n and src[i + 2] == "'" and src[i + 1] != "\n":
                out.append(src[i : i + 3])
                i += 3
                continue
            out.append(c)
            i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


@cache
def _code_lines_in_file(ref: str, path: str) -> frozenset[int]:
    if not path.endswith(".rs"):
        return frozenset()
    src = git("show", f"{ref}:{path}")
    return frozenset(
        ln for ln, line in enumerate(_strip_rust_comments(src).splitlines(), 1) if line.strip()
    )


def _strip_rust_comments_and_strings(src: str) -> str:
    """Fast lexer-free stripping of line/block comments and string literals preserving newlines."""
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        nxt = src[i + 1] if i + 1 < n else ""
        if c == "/" and nxt == "/":
            j = src.find("\n", i)
            if j == -1:
                break
            out.append(" " * (j - i) + "\n")
            i = j + 1
        elif c == "/" and nxt == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if src[j : j + 2] == "/*":
                    depth += 1
                    j += 2
                elif src[j : j + 2] == "*/":
                    depth -= 1
                    j += 2
                else:
                    out.append("\n" if src[j] == "\n" else " ")
                    j += 1
            i = j
        elif (
            c in ("r", "b")
            and (not i or not (src[i - 1].isalnum() or src[i - 1] == "_"))
            and (m := re.match(r'b?r(#*)"', src[i:]))
        ):
            close = '"' + m.group(1)
            j = i + len(m.group(0))
            end = src.find(close, j)
            end = n if end == -1 else end + len(close)
            for ch in src[i:end]:
                out.append("\n" if ch == "\n" else " ")
            i = end
        elif c == '"':
            out.append(" ")
            i += 1
            while i < n:
                if src[i] == "\\":
                    out.append("  ")
                    i += 2
                elif src[i] == '"':
                    out.append(" ")
                    i += 1
                    break
                else:
                    out.append("\n" if src[i] == "\n" else " ")
                    i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def _split_top_level(expr: str) -> list[str]:
    parts, cur, depth = [], [], 0
    for ch in expr:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        elif ch == "," and depth == 0:
            parts.append("".join(cur).strip())
            cur.clear()
            continue
        cur.append(ch)
    if cur:
        parts.append("".join(cur).strip())
    return parts


def _cfg_requires_test(expr: str) -> bool:
    expr = expr.strip()
    if expr == "test":
        return True
    if expr.startswith("all(") and expr.endswith(")"):
        return any(_cfg_requires_test(part) for part in _split_top_level(expr[4:-1]))
    return False


def _is_cfg_test_attr(s: str) -> bool:
    if not s.startswith("#[cfg("):
        return False
    start = s.find("(") + 1
    depth = 1
    for idx in range(start, len(s)):
        if s[idx] == "(":
            depth += 1
        elif s[idx] == ")":
            depth -= 1
            if depth == 0:
                return _cfg_requires_test(s[start:idx])
    return False


@cache
def _test_lines_in_file(ref: str, path: str) -> frozenset[int]:
    if not path.endswith(".rs"):
        return frozenset()
    src = git("show", f"{ref}:{path}")
    lines = _strip_rust_comments_and_strings(src).splitlines()
    result: set[int] = set()
    for i, line in enumerate(lines):
        s = line.strip()
        is_cfg_test = _is_cfg_test_attr(s)
        is_test_attr = s.startswith(("#[test]", "#[wasm_bindgen_test", "#[rstest]"))
        if not (is_cfg_test or is_test_attr):
            continue
        depth = 0
        begun = False
        for j in range(i + 1, len(lines)):
            cur = lines[j].strip()
            if not begun and (not cur or cur.startswith("#[")):
                continue
            depth += cur.count("{") - cur.count("}")
            begun = begun or ("{" in cur)
            if depth <= 0 and (begun or ";" in cur):
                result.update(range(i + 1, j + 2))
                break
    return frozenset(result)


def _category(ref: str, path: str, line_no: int) -> str:
    p = PurePosixPath(path)
    if path.endswith(".rs"):
        is_test_path = bool(
            set(p.parts) & {"tests", "test", "fixtures", "test-runtime", "benches"}
            or re.search(r"(^|[/_])(tests?|fixtures?|test_support|support_tests)([/_.]|$)", path)
        )
        return "test_rust" if (is_test_path or line_no in _test_lines_in_file(ref, path)) else "prod_rust"
    if path.startswith("scripts/"):
        return "scripts"
    return "other"


def _is_non_workbench_presentation(path: str) -> bool:
    return (
        path.startswith("web/src/presentation/")
        and not path.startswith("web/src/presentation/workbench/")
        and path
        not in {
            "web/src/presentation/workbench.rs",
            "web/src/presentation/editor.rs",
            "web/src/presentation/workspace_composition.rs",
        }
    )


WORKSPACE_CRATES = {
    "boardstudio-web-layout",
    "boardstudio-web-case",
    "boardstudio-web-pcb",
    "boardstudio-web-parts",
    "boardstudio-web-workspaces",
}
LOWER_WEB_CRATES = {
    "boardstudio-web-ui-model",
    "boardstudio-web-ui-shared",
    "boardstudio-web-runtime",
    "boardstudio-web-host",
    "boardstudio-web-worker-host",
    "boardstudio-web-catalogue",
    "boardstudio-web-layout-core",
}
ALLOWED_WORKSPACE_EDGES = {
    ("boardstudio-web-layout", "boardstudio-web-parts"),
    ("boardstudio-web-layout", "boardstudio-web-layout-core"),
    ("boardstudio-web-pcb", "boardstudio-web-parts"),
}


def _check_crate_layer_direction(head: str, tracked: list[str]) -> list[str]:
    """Enforce normal Cargo dependency and source import direction across web/crates/*."""
    import tomllib

    violations: list[str] = []
    # 1. Check normal Cargo dependencies in web/crates/*/Cargo.toml
    for path in tracked:
        if not re.fullmatch(r"web/crates/[^/]+/Cargo\.toml", path):
            continue
        data = tomllib.loads(git("show", f"{head}:{path}"))
        pkg_name = data.get("package", {}).get("name", "")
        normal_deps: set[str] = set()
        for dep_name, spec in (data.get("dependencies") or {}).items():
            normal_deps.add(spec.get("package", dep_name) if isinstance(spec, dict) else dep_name)
        for target_tbl in (data.get("target") or {}).values():
            if isinstance(target_tbl, dict):
                for dep_name, spec in (target_tbl.get("dependencies") or {}).items():
                    normal_deps.add(spec.get("package", dep_name) if isinstance(spec, dict) else dep_name)
        for dep in sorted(normal_deps):
            if dep == "boardstudio-web":
                violations.append(f"{path}: {pkg_name} must not depend on page crate {dep}")
            elif dep == "boardstudio-web-case" and pkg_name != "boardstudio-web-case":
                violations.append(f"{path}: forbidden incoming edge to case crate ({pkg_name} -> {dep})")
            elif pkg_name in LOWER_WEB_CRATES and dep in WORKSPACE_CRATES:
                violations.append(f"{path}: lower crate {pkg_name} must not depend on workspace crate {dep}")
            elif pkg_name in WORKSPACE_CRATES and dep in WORKSPACE_CRATES:
                if (pkg_name, dep) not in ALLOWED_WORKSPACE_EDGES:
                    violations.append(f"{path}: forbidden workspace-to-workspace edge {pkg_name} -> {dep}")

    # 2. Check source imports across web/crates/*/src/**/*.rs
    crate_ident_to_pkg = {
        pkg.replace("-", "_"): pkg for pkg in (WORKSPACE_CRATES | {"boardstudio-web"})
    }
    for path in tracked:
        m = re.match(r"^web/crates/([^/]+)/src/.*\.rs$", path)
        if not m:
            continue
        crate_dir = m.group(1)
        pkg_name = f"boardstudio-web-{crate_dir}"
        stripped = _strip_rust_comments_and_strings(git("show", f"{head}:{path}"))
        for ln, line in enumerate(stripped.splitlines(), 1):
            if _category(head, path, ln) != "prod_rust":
                continue
            if "editor_session::" in line:
                violations.append(f"{path}:{ln}: upward import into editor_session")
            for ident, target_pkg in crate_ident_to_pkg.items():
                if target_pkg == pkg_name:
                    continue
                if re.search(rf"\b{re.escape(ident)}::", line):
                    if target_pkg == "boardstudio-web":
                        violations.append(f"{path}:{ln}: upward import into {target_pkg}")
                    elif target_pkg == "boardstudio-web-case":
                        violations.append(f"{path}:{ln}: forbidden import of {target_pkg} from {pkg_name}")
                    elif pkg_name in LOWER_WEB_CRATES and target_pkg in WORKSPACE_CRATES:
                        violations.append(f"{path}:{ln}: lower crate {pkg_name} imports workspace crate {target_pkg}")
                    elif pkg_name in WORKSPACE_CRATES and target_pkg in WORKSPACE_CRATES:
                        if (pkg_name, target_pkg) not in ALLOWED_WORKSPACE_EDGES:
                            violations.append(f"{path}:{ln}: forbidden workspace import {pkg_name} -> {target_pkg}")
    return violations


def compute_diff_stats(
    base: str, head: str
) -> tuple[dict[str, tuple[int, int, int]], Counter[str], Counter[str], list[str]]:
    counts: Counter[tuple[str, str]] = Counter()
    file_add, file_del, upward_imports = Counter(), Counter(), []
    diff = git("diff", "--no-renames", "--no-color", "--unified=0", base, head)
    old = new = ""
    i = j = 0
    for line in diff.splitlines():
        if line.startswith("diff --git "):
            a, b = line.split(" b/", 1)
            old = a.removeprefix("diff --git a/")
            new = b
        elif line.startswith("@@ "):
            m = re.match(r"^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@", line)
            assert m is not None
            i, j = map(int, m.groups())
        elif line.startswith(("--- ", "+++ ")):
            continue
        elif line.startswith("-"):
            cat = _category(base, old, i)
            if cat in ("prod_rust", "test_rust") and i not in _code_lines_in_file(base, old):
                i += 1
                continue
            counts[cat, "-"] += 1
            if cat == "prod_rust":
                file_del[old] += 1
            i += 1
        elif line.startswith("+"):
            cat = _category(head, new, j)
            if cat == "prod_rust":
                added = line[1:].lstrip()
                if _is_non_workbench_presentation(new) and not added.startswith("//") and "editor_session::" in added:
                    upward_imports.append(f"{new}:{j}")
            if cat in ("prod_rust", "test_rust") and j not in _code_lines_in_file(head, new):
                j += 1
                continue
            counts[cat, "+"] += 1
            if cat == "prod_rust":
                file_add[new] += 1
            j += 1
    out: dict[str, tuple[int, int, int]] = {}
    for cat in ("prod_rust", "test_rust", "scripts", "other"):
        added, deleted = counts[cat, "+"], counts[cat, "-"]
        out[cat] = (added, deleted, added - deleted)
    return out, file_add, file_del, upward_imports


def compute_deltas(base: str, head: str) -> dict[str, tuple[int, int, int]]:
    return compute_diff_stats(base, head)[0]


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify clean-slate reduction budgets and deletion manifests.")
    parser.add_argument("--base", required=True, help="Base git ref (e.g. dev or 5aae86ff4).")
    parser.add_argument("--head", default="HEAD", help="Head git ref (default: HEAD).")
    parser.add_argument("--via", action="append", default=[],
                        help="Intermediate boundary ref (repeatable): report LOC per wave "
                        "base->via->...->head plus the cumulative base->head total.")
    parser.add_argument(
        "--max-prod-delta",
        type=int,
        default=0,
        help="Maximum allowed net Prod Rust LOC delta (default: 0; anti-bloat floor when --advisory-loc is set).",
    )
    parser.add_argument(
        "--max-test-delta",
        type=int,
        default=0,
        help="Maximum allowed net Test Rust LOC delta (default: 0; anti-bloat floor when --advisory-loc is set).",
    )
    parser.add_argument("--max-script-delta", type=int, default=0, help="Maximum allowed net scripts/ LOC delta.")
    parser.add_argument("--max-other-delta", type=int, default=200, help="Maximum allowed net Other LOC delta.")
    parser.add_argument("--target-prod-delta", type=int, default=None, help="Advisory stretch target for net Prod Rust LOC.")
    parser.add_argument("--target-test-delta", type=int, default=None, help="Advisory stretch target for net Test Rust LOC.")
    parser.add_argument("--target-script-delta", type=int, default=None, help="Advisory stretch target for net scripts/ LOC.")
    parser.add_argument(
        "--advisory-loc",
        action="store_true",
        help="Treat negative --max-{prod,test,script}-delta values as advisory targets while hard-enforcing <= 0 anti-bloat.",
    )
    parser.add_argument(
        "--advisory-test",
        action="store_true",
        help="Report Test Rust net delta as advisory-only (never fail on added regression tests).",
    )
    parser.add_argument(
        "--check-formatted",
        action="store_true",
        help="Run `cargo fmt --all --check` first so unformatted single-line code cannot skew LOC checks.",
    )
    parser.add_argument("--must-delete", action="append", default=[], help="Tracked path/prefix that must have 0 files.")
    parser.add_argument("--forbid-symbol", action="append", default=[], help="Symbol that must not appear in *.rs.")
    parser.add_argument(
        "--max-file-lines",
        action="append",
        default=[],
        help="Fail if PATH exceeds N code lines for .rs or lines otherwise (PATH=N).",
    )
    parser.add_argument("--max-pattern", action="append", default=[], help="Fail if non-test/non-comment REGEX matches >N under PATH_PREFIX (PATH:REGEX=N).")
    parser.add_argument("--max-relocation-ratio", type=float, default=None, help="Fail if relocated fraction of --must-delete prod LOC exceeds ratio.")
    parser.add_argument(
        "--relocation-mode",
        choices=("global", "same-dir"),
        default="global",
        help=(
            "How --max-relocation-ratio measures relocated prod LOC: 'global' uses whole-diff net prod "
            "(for pure refactors); 'same-dir' counts net prod additions only inside parent directories of "
            "--must-delete paths (for hybrid feature+refactor tracks adding new crates/features)."
        ),
    )
    args = parser.parse_args()

    def _limit_and_target(max_val: int, explicit_target: int | None, allow_advisory: bool) -> tuple[int, int | None]:
        target = explicit_target
        limit = max_val
        if args.advisory_loc and allow_advisory:
            if target is None and max_val < 0:
                target = max_val
            limit = min(0, max_val) if target is None else 0
        return limit, target

    labels = {
        "prod_rust": ("Production Rust", *_limit_and_target(args.max_prod_delta, args.target_prod_delta, True)),
        "test_rust": ("Test Rust", *_limit_and_target(args.max_test_delta, args.target_test_delta, True)),
        "scripts": ("Scripts", *_limit_and_target(args.max_script_delta, args.target_script_delta, True)),
        "other": ("Other", args.max_other_delta, None),
    }

    failures: list[str] = []
    if args.check_formatted:
        fmt_res = subprocess.run(["cargo", "fmt", "--all", "--check"], capture_output=True, text=True)
        if fmt_res.returncode != 0:
            failures.append("cargo fmt --all --check failed (format code before running LOC gates)")
            print("FORMAT FAIL: cargo fmt --all --check exited non-zero")

    def _report_loc(seg_base: str, seg_head: str, tag: str):
        deltas, file_add, file_del, upward = compute_diff_stats(seg_base, seg_head)
        print(f"Reduction Gate ({seg_base} -> {seg_head}){tag}")
        print("-" * 74)
        for cat, (label, limit, target) in labels.items():
            added, deleted, net = deltas[cat]
            if cat == "test_rust" and args.advisory_test:
                t_note = f", target {target:+8}" if target is not None else ""
                print(f"{label:18} +{added:7} -{deleted:7} net {net:+8}  (advisory{t_note})  [ADVISORY]")
                continue
            ok = net <= limit
            status = "PASS" if ok else "FAIL"
            if target is not None:
                t_status = "TARGET MET" if net <= target else "ADVISORY"
                print(
                    f"{label:18} +{added:7} -{deleted:7} net {net:+8}  "
                    f"(limit {limit:+8}, target {target:+8})  [{status} | {t_status}]"
                )
            else:
                print(f"{label:18} +{added:7} -{deleted:7} net {net:+8}  (limit {limit:+8})  [{status}]")
            if not ok:
                failures.append(f"{tag.strip() + ' ' if tag else ''}{label} net delta "
                                f"{net:+d} exceeds limit {limit:+d}")

        growing = sorted(
            ((file_add[p] - file_del[p], p) for p in set(file_add) | set(file_del)
             if file_add[p] - file_del[p] >= 100),
            reverse=True,
        )
        if growing:
            print("Top growing prod files: " + ", ".join(f"{p} ({net:+d})" for net, p in growing[:3]))
        return deltas, file_add, file_del, upward

    refs = [args.base, *args.via, args.head]
    if args.via:
        for index in range(len(refs) - 1):
            _report_loc(refs[index], refs[index + 1], f" [wave {index + 1}/{len(refs) - 1}]")
    # Structural checks below always evaluate the cumulative diff; only the LOC tables split per wave.
    deltas, file_add, file_del, upward_imports = _report_loc(
        args.base, args.head, " [cumulative]" if args.via else "")

    if args.must_delete:
        del_norms = [p.rstrip("/") for p in args.must_delete]
        matched = {p for p in file_del if any(p == n or p.startswith(n + "/") for n in del_norms)}
        manifest_del = sum(file_del[p] for p in matched)
        if manifest_del > 0:
            if args.relocation_mode == "same-dir":
                parent_dirs = {str(PurePosixPath(n).parent) for n in del_norms}
                sibling_net_added = sum(
                    max(0, file_add[p] - file_del[p])
                    for p in set(file_add) | set(file_del)
                    if p not in matched
                    and any(p == d or p.startswith(d + "/") for d in parent_dirs if d and d != ".")
                )
                ratio = max(0.0, sibling_net_added / manifest_del)
                print(
                    f"Relocation Audit (same-dir): manifest deleted {manifest_del} prod LOC, "
                    f"sibling-dir additions +{sibling_net_added} (relocation ratio {ratio:.0%})"
                )
            else:
                net_prod = deltas["prod_rust"][2]
                ratio = max(0.0, (manifest_del + net_prod) / manifest_del)
                print(f"Relocation Audit: manifest deleted {manifest_del} prod LOC, net prod {net_prod:+d} (relocation ratio {ratio:.0%})")
            if args.max_relocation_ratio is not None and ratio > args.max_relocation_ratio:
                msg = f"Relocation ratio {ratio:.0%} exceeds limit {args.max_relocation_ratio:.0%}"
                failures.append(msg)
                print(f"RELOCATION FAIL: {msg}")

    tracked = git("ls-tree", "-r", "--name-only", args.head).splitlines()
    tracked_set = set(tracked)
    must_delete_prefixes = [prefix.rstrip("/") for prefix in args.must_delete]

    def _covered_by_must_delete(path: str) -> bool:
        return any(path == p or path.startswith(p + "/") for p in must_delete_prefixes)

    def _regex_path_hint(path: str, label: str) -> str:
        if any(ch in path for ch in r"\()*?|[]"):
            return f" ({label} is a literal path prefix, not a regex)"
        return ""

    for prefix in args.must_delete:
        norm = prefix.rstrip("/")
        remaining = [p for p in tracked if p == norm or p.startswith(norm + "/")]
        if remaining:
            failures.append(f"Mandatory deletion still present ({len(remaining)} files): {prefix} -> {remaining[:3]}")
            print(f"MUST-DELETE FAIL: {prefix} still has {len(remaining)} tracked file(s): {remaining[:3]}")

    for spec in args.max_file_lines:
        path, limit_s = spec.rsplit("=", 1)
        limit = int(limit_s)
        if path in tracked_set:
            if path.endswith(".rs"):
                count = len(_code_lines_in_file(args.head, path))
                unit = "code lines"
            else:
                count = len(git("show", f"{args.head}:{path}").splitlines())
                unit = "lines"
            if count > limit:
                failures.append(f"{path} has {count} {unit} (limit {limit})")
                print(f"MAX-FILE-LINES FAIL: {path} has {count} {unit} (limit {limit})")
            print(f"File ceiling: {path} = {count}/{limit} {unit} [{'PASS' if count <= limit else 'FAIL'}]")
        elif not _covered_by_must_delete(path):
            hint = _regex_path_hint(path, "PATH")
            failures.append(f"File '{path}' not found in tracked files at {args.head}{hint}")
            print(f"MAX-FILE-LINES FAIL: target not found at {args.head}: {path}{hint}")

    for spec in args.max_pattern:
        left, limit_s = spec.rsplit("=", 1)
        prefix, pattern = left.split(":", 1)
        limit, rx, norm = int(limit_s), re.compile(pattern), prefix.rstrip("/")
        matched_files = [p for p in tracked if p.endswith(".rs") and (p == norm or p.startswith(norm + "/"))]
        if not matched_files:
            if not _covered_by_must_delete(norm):
                hint = _regex_path_hint(prefix, "PATH_PREFIX")
                failures.append(f"Pattern prefix '{prefix}' matched 0 tracked .rs files at {args.head}{hint}")
                print(f"MAX-PATTERN FAIL: prefix matched 0 tracked .rs files at {args.head}: {prefix}{hint}")
            continue
        hits = 0
        for p in matched_files:
            stripped = _strip_rust_comments_and_strings(git("show", f"{args.head}:{p}")).splitlines()
            hits += sum(len(rx.findall(line)) for ln, line in enumerate(stripped, 1) if _category(args.head, p, ln) == "prod_rust")
        if hits > limit:
            failures.append(f"Pattern '{pattern}' under {prefix} matched {hits} time(s) (limit {limit})")
            print(f"MAX-PATTERN FAIL: '{pattern}' matched {hits} time(s) under {prefix} (limit {limit})")
        print(f"Pattern gate: {prefix}:{pattern} = {hits}/{limit} ({len(matched_files)} file(s)) [{'PASS' if hits <= limit else 'FAIL'}]")

    for sym in args.forbid_symbol:
        res = subprocess.run(["git", "grep", "-l", "-F", "--", sym, args.head, "--", "*.rs"], capture_output=True, text=True)
        if res.returncode not in (0, 1):
            raise subprocess.CalledProcessError(res.returncode, res.args, res.stdout, res.stderr)
        sym_rx = re.compile(rf"\b{re.escape(sym)}\b")
        hits = []
        for line in res.stdout.splitlines():
            p = line.strip().removeprefix(f"{args.head}:")
            if not p:
                continue
            stripped = _strip_rust_comments_and_strings(git("show", f"{args.head}:{p}"))
            if sym_rx.search(stripped):
                hits.append(p)
        print(f"Forbidden symbol: {sym} = {len(hits)} file(s) [{'PASS' if not hits else 'FAIL'}]")
        if hits:
            failures.append(f"Forbidden symbol '{sym}' found in {len(hits)} file(s): {hits[:3]}")
            print(f"FORBID-SYMBOL FAIL: '{sym}' found in {hits[:3]}")

    if upward_imports:
        failures.append(f"Upward editor_session imports added in workspace layer: {upward_imports[:3]}")
        print(f"LAYER-DIRECTION FAIL: added upward import(s) into editor_session from workspace layer: {upward_imports[:3]}")

    crate_layer_violations = _check_crate_layer_direction(args.head, tracked)
    if crate_layer_violations:
        failures.append(f"Crate layer-direction violations ({len(crate_layer_violations)}): {crate_layer_violations[:3]}")
        print(f"LAYER-DIRECTION FAIL: crate graph/import violation(s): {crate_layer_violations[:5]}")

    print("-" * 74)
    if failures:
        print(f"REDUCTION GATE FAILED ({len(failures)} violation(s)):")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("REDUCTION GATE PASSED.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
