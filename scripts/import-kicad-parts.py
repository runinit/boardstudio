#!/usr/bin/env python3
"""Reviewed KiCad sources -> reusable Board Studio definitions via the Rust importer.

Build the driver first: cargo build --manifest-path Cargo.toml --workspace --locked --example artifact_request

Usage: import-kicad-parts.py [--check] [MANIFEST [OUTPUT]]
"""

from __future__ import annotations

import hashlib
import json
import math
import os
from pathlib import Path
import sys
import tempfile

import artifact_driver
from catalogue_json import dumps

ROOT = Path(__file__).resolve().parents[1]
KINDS = ("switch", "controller", "connector", "encoder", "passive", "custom", "utility")
REQUIRED = ("id", "name", "kind", "file", "sha256", "repository", "revision", "sourcePath", "license", "licenseFile")


def artifact(payload: dict) -> dict:
    reply = artifact_driver.request({"id": "catalogue-import", **payload}, "Rust importer failed")
    if reply["kind"] == "error":
        raise RuntimeError(reply["error"]["message"])
    if reply["kind"] != payload["kind"]:
        raise RuntimeError("Unexpected importer response")
    return reply["result"]


def _orientation(a: dict, b: dict, c: dict):
    return (b["x"] - a["x"]) * (c["y"] - a["y"]) - (b["y"] - a["y"]) * (c["x"] - a["x"])


def _segments_intersect(p1: dict, p2: dict, p3: dict, p4: dict) -> bool:
    """Whether two segments cross or touch, matching the kernel simplicity check."""
    d1 = _orientation(p3, p4, p1)
    d2 = _orientation(p3, p4, p2)
    d3 = _orientation(p1, p2, p3)
    d4 = _orientation(p1, p2, p4)
    if (d1 > 0) != (d2 > 0) and (d1 < 0) != (d2 < 0) and (d3 > 0) != (d4 > 0) and (d3 < 0) != (d4 < 0):
        return True
    for zero, a, b, point in ((d1, p3, p4, p1), (d2, p3, p4, p2), (d3, p1, p2, p3), (d4, p1, p2, p4)):
        if zero != 0:
            continue
        if min(a["x"], b["x"]) <= point["x"] <= max(a["x"], b["x"]) and min(a["y"], b["y"]) <= point["y"] <= max(a["y"], b["y"]):
            return True
    return False


def reviewed_courtyard(entry: dict) -> list[dict]:
    courtyard = entry["courtyard"]
    if not isinstance(courtyard, list) or len(courtyard) < 3:
        raise ValueError(f"Invalid courtyard for {entry['id']}: expected at least three points")
    for index, point in enumerate(courtyard):
        # Match the finite range of the Rust f64 coordinates, including for JSON integers.
        if not isinstance(point, dict) or point.keys() != {"x", "y"} or not all(
            type(value) in (int, float) and -sys.float_info.max <= value <= sys.float_info.max
            for value in point.values()
        ):
            raise ValueError(f"Invalid courtyard for {entry['id']}: point {index + 1} must have finite numeric x and y")
    twice_area = sum(
        courtyard[i]["x"] * courtyard[(i + 1) % len(courtyard)]["y"]
        - courtyard[(i + 1) % len(courtyard)]["x"] * courtyard[i]["y"]
        for i in range(len(courtyard))
    )
    if not math.isfinite(twice_area):
        raise ValueError(f"Invalid courtyard for {entry['id']}: polygon area is not finite")
    if abs(twice_area) <= 1e-9:
        raise ValueError(f"Invalid courtyard for {entry['id']}: polygon must have non-zero area")
    count = len(courtyard)
    for i in range(count):
        prev_pt, curr_pt, next_pt = courtyard[i - 1], courtyard[i], courtyard[(i + 1) % count]
        e1 = (curr_pt["x"] - prev_pt["x"], curr_pt["y"] - prev_pt["y"])
        e2 = (next_pt["x"] - curr_pt["x"], next_pt["y"] - curr_pt["y"])
        if e1[0] * e2[1] - e1[1] * e2[0] == 0 and e1[0] * e2[0] + e1[1] * e2[1] < 0:
            raise ValueError(f"Invalid courtyard for {entry['id']}: polygon must not self-intersect")
    for i in range(count):
        for j in range(i + 1, count):
            if j == i + 1 or (i == 0 and j == count - 1):
                continue
            edge = (courtyard[i], courtyard[(i + 1) % count])
            other = (courtyard[j], courtyard[(j + 1) % count])
            if _segments_intersect(*edge, *other):
                raise ValueError(f"Invalid courtyard for {entry['id']}: polygon must not self-intersect")
    return courtyard


def import_parts(manifest_path: Path) -> list[dict]:
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("formatVersion") != 1 or not isinstance(manifest.get("entries"), list):
        raise ValueError("Expected a version 1 import manifest")
    base = manifest_path.parent
    ids: set[str] = set()
    parts = []
    for entry in manifest["entries"]:
        for field in REQUIRED:
            if not isinstance(entry.get(field), str) or not entry[field].strip():
                raise ValueError(f"Missing {field}")
        if entry["id"] in ids:
            raise ValueError(f"Duplicate definition ID: {entry['id']}")
        ids.add(entry["id"])
        courtyard = reviewed_courtyard(entry) if "courtyard" in entry else None
        (base / entry["licenseFile"]).read_bytes()
        raw = (base / entry["file"]).read_bytes()
        if hashlib.sha256(raw).hexdigest() != entry["sha256"]:
            raise ValueError(f"Source hash mismatch: {entry['file']}")
        source = raw.decode("utf-8")
        imported = artifact({"kind": "import-footprint", "definitionId": entry["id"], "source": source})
        definition = {**imported["definition"], "name": entry["name"], "kind": entry["kind"]}
        if courtyard is not None:
            definition["courtyard"] = courtyard
            definition["envelopeSource"] = {**(definition.get("envelopeSource") or {}), "courtyard": "authored"}
            definition.pop("envelopeNotice", None)
        if entry["kind"] not in KINDS:
            raise ValueError(f"Invalid kind: {entry['kind']}")
        # Roles are explicit review decisions; never guess a circuit from pad numbers.
        if entry.get("terminals"):
            terminals = {}
            for role, numbers in entry["terminals"].items():
                if not isinstance(numbers, list) or not numbers or any(not isinstance(number, str) or not number for number in numbers):
                    raise ValueError(f"Invalid terminal mapping: {role}")
                pads = []
                for number in numbers:
                    matches = [pad for pad in definition["pads"] if pad["number"] == number and not (pad.get("drill") and pad.get("plated") is False)]
                    if not matches:
                        raise ValueError(f"Missing conductive pad {number} for {role}")
                    pads.extend(pad["id"] for pad in matches)
                terminals[role] = list(dict.fromkeys(pads))
            definition["terminals"] = terminals
        if entry.get("matrixTerminals"):
            for role in (entry["matrixTerminals"]["row"], entry["matrixTerminals"]["column"]):
                if not definition.get("terminals", {}).get(role):
                    raise ValueError(f"Missing matrix terminal: {role}")
            definition["matrixTerminals"] = entry["matrixTerminals"]
        for field in ("inputProfile", "hardwareProfile", "models"):
            if entry.get(field):
                definition[field] = entry[field]
        mechanical = entry.get("mechanical")
        if mechanical:
            extracted = artifact({"kind": "extract-mechanical", "source": source, "mappings": mechanical["mappings"], "maxDeviationMm": 0.02})
            definition["mechanicalProfile"] = {
                "definitionId": entry["id"],
                "source": f"{entry['repository']}/blob/{entry['revision']}/{entry['sourcePath']}",
                "cutouts": extracted["plateCutouts"], "pcbHoles": extracted["pcbHoles"],
                "clearances": extracted["clearanceEnvelopes"], "sourceGeometry": extracted["sourceGeometry"],
                "plateToPcb": mechanical["plateToPcb"],
                **({"switchFamily": mechanical["switchFamily"]} if mechanical.get("switchFamily") else {}),
            }
            if mechanical.get("clearanceVolumes"):
                definition["mechanicalProfile"]["clearanceVolumes"] = mechanical["clearanceVolumes"]
        parts.append({
            "definition": definition, "diagnostics": imported["diagnostics"],
            "provenance": {key: entry[key] for key in ("repository", "revision", "sourcePath", "sha256", "license", "licenseFile")},
        })
    return parts


def main(argv: list[str]) -> int:
    check = "--check" in argv
    args = [arg for arg in argv if arg != "--check"]
    manifest_path = Path(args[0]).resolve() if args else ROOT / "catalogue/parts/import-manifest.json"
    output_path = Path(args[1]).resolve() if len(args) > 1 else manifest_path.parent / "imported-parts.json"
    try:
        parts = import_parts(manifest_path)
        output = dumps({"formatVersion": 1, "parts": parts}) + "\n"
        if check:
            if output_path.read_bytes().decode("utf-8") != output:
                raise ValueError("Imported catalogue drift: regenerate and review the changed definitions")
            print(f"Verified {len(parts)} imported parts")
        else:
            # All sources and conversions must succeed before publishing a catalogue.
            tmp_path: Path | None = None
            try:
                with tempfile.NamedTemporaryFile(dir=output_path.parent, delete=False) as tmp:
                    tmp_path = Path(tmp.name)
                    tmp.write(output.encode("utf-8"))
                os.chmod(tmp_path, 0o644)
                os.replace(tmp_path, output_path)
            except BaseException:
                if tmp_path is not None:
                    tmp_path.unlink(missing_ok=True)
                raise
            print(f"Imported {len(parts)} parts into {output_path}")
    except (ValueError, RuntimeError, OSError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
