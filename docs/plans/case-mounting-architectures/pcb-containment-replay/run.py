"""Build the two clipper variants out of tree from the common renderer source."""

import argparse
from pathlib import Path
import shutil
import subprocess

from fixtures import main as write_fixtures

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
SOURCE_REV = "093ff9fec83d2fe42c742520b9b7e9ba31134e26"
TARGET = "wasm32-unknown-unknown"


def source(path):
    return subprocess.check_output(["git", "show", f"{SOURCE_REV}:{path}"], cwd=ROOT, text=True)


def replace(text, old, new, count=1):
    if text.count(old) != count:
        raise ValueError(f"expected {count} sites for {old!r}")
    return text.replace(old, new)


def count(text, before, field, count_sites=1):
    return replace(text, before, before + f"\ncrate::count!({field});", count_sites)


def instrument(text):
    text = count(text, "for triangle in mesh.indices.as_chunks::<3>().0.iter() {", "input_triangles")
    text = count(text, "if overlapping.is_empty() {", "without_outline")
    text = replace(text, "self.holes.iter().any(|r| overlap(bbox, r.bounds))",
                   "self.holes.iter().any(|r| { crate::count!(hole_aabb_tests); overlap(bbox, r.bounds) })")
    text = replace(text, ".filter(|r| overlap(bbox, r.bounds))\n                        .map",
                   ".filter(|r| { crate::count!(hole_aabb_tests); overlap(bbox, r.bounds) })\n                        .map")
    text = replace(text, "let start = result.positions.len() as u32;",
                   "crate::count!(direct_triangles); let start = result.positions.len() as u32;", 2)
    text = replace(text, "polygon_vec.overlay(", "{ crate::count!(intersections); } polygon_vec.overlay(")
    text = count(text, "if !hole_shapes.is_empty() {", "differences")
    text = replace(text, "triangle_fully_inside(&polygon, &ring.points)",
                   "{ crate::count!(containment_calls); triangle_fully_inside(&polygon, &ring.points) }")
    text = replace(text, "triangle_fully_inside(&polygon, &r.points)",
                   "{ crate::count!(containment_calls); triangle_fully_inside(&polygon, &r.points) }")
    text = count(text, "fn polygon_contains(point: [f32; 2], polygon: &[[f32; 2]]) -> bool {", "ray_queries")
    text = count(text, "for (index, a) in polygon.iter().enumerate() {", "ray_candidates")
    text = count(text, "fn polygon_near_edge(point: [f32; 2], polygon: &[[f32; 2]], tolerance: f32) -> bool {",
                 "near_queries")
    text = count(text, "polygon.iter().enumerate().any(|(index, a)| {", "near_candidates")
    text = replace(text, "&& !outline.iter().enumerate().any(|(i, a)| {",
                   "&& { crate::count!(cross_queries); !outline.iter().enumerate().any(|(i, a)| {")
    text = replace(text, "(0..3).any(|j| {", "(0..3).any(|j| { crate::count!(cross_candidates);")
    return replace(text, "\n        })\n}\n\nfn segments_cross", "\n        }) }\n}\n\nfn segments_cross")


def indexed(baseline, deferred):
    from re import DOTALL, subn
    candidate, matches = subn(
        r"#\[derive\(Clone, Debug, Default\)\].*?\npub\(crate\) fn polygon_area",
        'pub(crate) use crate::geometry::{BoardContour, MeshData};\n'
        '#[path = "index.rs"] mod index;\n'
        'pub(crate) fn verify_index() -> (usize, usize) { index::verify() }\n'
        'pub(crate) fn polygon_area',
        baseline, flags=DOTALL,
    )
    assert matches == 1
    candidate = replace(candidate, "struct ClipRing {", "struct ClipRing {\n    index: Option<Box<index::EdgeIndex>>,")
    candidate = replace(candidate, "let ring = |points: &[[f32; 2]]| ClipRing {",
                        "let ring = |points: &[[f32; 2]], prepare: bool| ClipRing {\n"
                        "    index: if prepare { index::EdgeIndex::new(points).map(Box::new) } else { None },")
    candidate = replace(candidate, ".map(|c| ring(c.points))", ".map(|c| ring(c.points, true))")
    candidate = replace(candidate, ".map(|p| ring(p))", ".map(|p| ring(p, false))")
    for receiver in ("ring", "r"):
        candidate = replace(candidate, f"triangle_fully_inside(&polygon, &{receiver}.points)",
                            f"{receiver}.contains(&polygon)")
    candidate += """
impl ClipRing {
    fn contains(&self, polygon: &[[f32; 2]; 3]) -> bool {
        if let Some(index) = &self.index {
            crate::count!(indexed_calls);
            index.contains(polygon, &self.points)
        } else {
            triangle_fully_inside(polygon, &self.points)
        }
    }
}

impl SurfaceClipper {
    pub(crate) fn index_bytes(&self) -> (usize, usize) {
        let pointer_bytes = size_of::<Option<Box<index::EdgeIndex>>>();
        let added_inline = pointer_bytes * (self.outlines.capacity() + self.holes.capacity());
        let index_heap: usize = self.outlines.iter().filter_map(|r| r.index.as_ref())
            .map(|index| size_of::<index::EdgeIndex>() + index.payload_bytes()).sum();
        let retained = added_inline + index_heap;
        // Tree build partitions in place. A failed build can allocate its edge
        // array before discovering an unsupported ring, but only one at a time.
        let abandoned = self.outlines.iter()
            .filter(|r| index::eligible(&r.points) && r.index.is_none())
            .map(|r| index::edge_bytes(r.points.len())).max().unwrap_or(0);
        (retained, retained + abandoned)
    }
}
"""


    if deferred:
        candidate = replace(candidate, '#[path = "index.rs"] mod index;',
                            '#[path = "index.rs"] mod index;\n'
                            '#[path = "deferred.rs"] mod deferred;\n'
                            'use deferred::DeferredIndex;')
        candidate = replace(candidate, "Option<Box<index::EdgeIndex>>", "Option<Box<DeferredIndex>>", 2)
        candidate = replace(candidate, "index::EdgeIndex::new(points).map(Box::new)", "DeferredIndex::new(points)")
        candidate = replace(candidate, "if let Some(index) = &self.index",
                            "if let Some(index) = self.index.as_ref().and_then(|i| i.probe(&self.points))")
        candidate = replace(candidate, "size_of::<index::EdgeIndex>() + index.payload_bytes()",
                            "index.payload_bytes()")
        candidate = replace(candidate, "index::eligible(&r.points) && r.index.is_none()",
                            "r.index.as_ref().is_some_and(|i| i.failed())")
    return candidate


def prepare(crate, deferred):
    src = crate / "src"
    src.mkdir(parents=True, exist_ok=True)
    geometry = source("renderer/src/geometry.rs")
    mesh_edges = "/// Unique boundary and crease edges, independent of flat tessellation diagonals."
    assert geometry.count(mesh_edges) == 1
    baseline = instrument(geometry.split(mesh_edges, 1)[0])
    (src / "geometry_baseline.rs").write_text(baseline + """
impl SurfaceClipper {
    pub(crate) fn index_bytes(&self) -> (usize, usize) { (0, 0) }
}
""")
    (src / "geometry_candidate.rs").write_text(indexed(baseline, deferred))
    (src / "text.rs").write_text(source("renderer/src/wasm/text.rs"))
    for filename in ("replay.rs", "index.rs", "heap.rs", "deferred.rs"):
        shutil.copy(HERE / filename, src / filename)
    (src / "main.rs").write_text("""
fn main() {
    let mut args = std::env::args().skip(1);
    let repeats = args.next().unwrap().parse().unwrap();
    pcb_containment_replay::verify();
    for path in args {
        pcb_containment_replay::run_file(&path, repeats);
    }
}
""")
    (crate / "Cargo.lock").write_text(source("Cargo.lock"))
    (crate / ".cargo").mkdir(exist_ok=True)
    (crate / ".cargo/config.toml").write_text(source(".cargo/config.toml"))
    # Same renderer and Lyon release codegen policies as the workspace.
    vendor = ROOT / "core/vendor/i_overlay-9.0.0"
    (crate / "Cargo.toml").write_text(f"""
[package]
name = "pcb-containment-replay"
version = "0.0.0"
edition = "2024"

[lib]
path = "src/replay.rs"
crate-type = ["rlib", "cdylib"]

[features]
counts = []

[dependencies]
i_overlay = "=9.0.0"
lyon_path = "=1.0.19"
lyon_tessellation = "=1.0.22"
serde = {{ version = "=1.0.229", features = ["derive"] }}
serde_json = {{ version = "=1.0.151", features = ["float_roundtrip"] }}

[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
libc = "=0.2.189"

[patch.crates-io]
i_overlay = {{ path = "{vendor}" }}

[profile.release]
codegen-units = 1
lto = "fat"
opt-level = 2
panic = "abort"
strip = "debuginfo"

[profile.release.package.pcb-containment-replay]
opt-level = "z"

[profile.release.package.lyon_path]
opt-level = "z"

[profile.release.package.lyon_tessellation]
opt-level = "z"

[lints.rust]
dead_code = "allow"
""")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("captured", type=Path, nargs="*")
    parser.add_argument("--repeats", type=int, default=15)
    parser.add_argument("--counts", action="store_true")
    parser.add_argument("--deferred", action="store_true", help="defer costly indexes until repeated probes")
    parser.add_argument("--native-only", action="store_true")
    args = parser.parse_args()
    crate = args.scratch.resolve() / ("replay-deferred" if args.deferred else "replay")
    fixtures = args.scratch.resolve() / "fixtures"
    prepare(crate, args.deferred)
    write_fixtures(fixtures)
    paths = sorted(fixtures.glob("*.json")) + [p.resolve(strict=True) for p in args.captured]
    repeats = str(0 if args.counts else args.repeats)
    cargo = ["cargo", "build", "--offline", "--release"]
    if args.counts:
        cargo += ["--features", "counts"]
    subprocess.run(cargo, cwd=crate, check=True)
    subprocess.run([crate / "target/release/pcb-containment-replay", repeats, *paths], check=True)
    if args.native_only:
        return
    subprocess.run(cargo + ["--target", TARGET, "--lib"], cwd=crate, check=True)
    wasm = crate / f"target/{TARGET}/release/pcb_containment_replay.wasm"
    print(f"WASM bytes {wasm.stat().st_size}", flush=True)
    subprocess.run(["node", HERE / "replay.mjs", wasm, repeats, *paths], check=True)


if __name__ == "__main__":
    main()
