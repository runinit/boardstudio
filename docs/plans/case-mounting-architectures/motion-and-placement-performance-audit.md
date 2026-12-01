# Motion and placement performance audit

Audited BoardStudio revision `21e8b0d7fffee95f7e0748a2672533c5bf733333`.

1. **Swept motion ranks first on the dense wired inputs.** It took 7.9 ms per resolver call, of which about 5.5 ms was the band-to-body collision checker. The fixed-case probe reached 11.6 ms with 64 clear bands and 512 moving bodies, and 15.9 ms with a sculpted profile that repeatedly triggered the ordered fallback.
2. **Gasket support and closure placement ranks second on those inputs.** The grid cut the two planning stages from 1.50/0.39 ms to 0.92/0.18 ms on the dense concave fixture and from 1.15/0.25 ms to 0.48/0.10 ms on the dense split fixture. It improved total resolver time by 5.1–5.6% there and regressed the empty, one-component collision and sparse concave controls.
3. **Wired component and port searches rank third.** Part collection took about 0.21 ms, automatic ports about 0.43 ms and finished-wall fitting at most 0.011 ms on the dense wired rows. Wireless can change the order. Even the first-fit battery cases took about 2.8 ms on the concave outline.

| Public resolver input | Total, linear → grid | Closure, linear → grid | Support, linear → grid | Motion, linear | Collision checker, linear | Port search, linear → grid |
|---|---:|---:|---:|---:|---:|---:|
| Rectangle, empty | 0.484 → 0.489 | 0.146 → 0.154 | 0.013 → 0.013 | 0.249 | 0.245 | <0.001 → <0.001 |
| Rectangle, rear socket collision | 0.991 → 1.017 | 0.146 → 0.166 | 0.015 → 0.016 | 0.702 | 0.700 | 0.001 → 0.001 |
| Concave, 16 components and 4 ports | 2.208 → 2.247 | 0.911 → 0.934 | 0.063 → 0.068 | 0.988 | 0.865 | 0.007 → 0.008 |
| Concave, 128 components and 16 ports | 4.665 → 4.543 | 1.043 → 0.932 | 0.162 → 0.137 | 2.193 | 1.591 | 0.046 → 0.047 |
| Concave, 512 components and 32 ports | 15.248 → 14.471 | 1.502 → 0.924 | 0.394 → 0.183 | 7.928 | 5.497 | 0.429 → 0.406 |
| Split, 128 components and 16 ports | 4.748 → 4.604 | 0.634 → 0.494 | 0.090 → 0.075 | 2.606 | 1.983 | 0.054 → 0.053 |
| Split, 512 components and 32 ports | 14.601 → 13.789 | 1.152 → 0.482 | 0.253 → 0.099 | 7.906 | 5.453 | 0.438 → 0.415 |
| Concave wireless, 16 components | 4.917 → 4.941 | 0.881 → 0.910 | 0.039 → 0.040 | 0.893 | 0.771 | 0.002 → 0.002 |
| Concave wireless, 512 components | 14.620 → 14.199 | 1.456 → 0.924 | 0.048 → 0.041 | 5.134 | 2.692 | 0.320 → 0.320 |

Medians are in milliseconds. Motion includes moving footprint construction and the collision checker. All public rows generated successfully except the intentional rear-socket collision. Concave rows produced four supports and six closures. Split rows produced eight of each. The timing cost of the empty grid, cell lookups and ordered candidate collection is visible even with fewer entry visits. Sparse local queries on the dense concave and split inputs recovered this cost. Measure the entry count, query footprint size and local occupancy distribution on a representative release capture before choosing an adaptive path. Keep direct scans for small or poorly selective workloads.

The dense concave total p90 was 15.629 → 14.675 ms. The dense split total p90 was 14.951 → 14.099 ms. The resolver median wins were below 1 ms. Prioritize release profiling of the motion fallback and the wireless search controls before making architecture-wide changes.

## Measurement and parity

The probe runs the normal `mechanical::resolve(&ProjectDoc, &[Contour])` entry point with the repository's internal-v1 gasket inputs. It places rotated pentagonal clearance volumes at evenly sampled interior sites and varies component population from 16 to 512. The port fixtures pair declarative interfaces along an angled or split perimeter. Some cannot reach the wall, while others compete for overlapping access corridors. The wireless rows run the automatic battery search. One intentional public collision brings a rear socket into the daughterboard boss sweep.

Two builds use the repository's release profile and the locked dependency graph on Linux x86-64, Rust 1.98.0, AMD Ryzen 9 8945HS. The count build collects predicate and candidate counts once per fixture and mode. The timing build compiles those counters out, pins the test to logical CPU 4, alternates the mode order, discards four warm rounds, and records 15 samples per mode. Both modes use the same instrumented binary in each build. Logs label the linear scan mode 0 and the grid mode 1. Stage medians are elapsed times inside the process. They include stage timer overhead and exclude output comparison. The totals include grid insertion, query materialization and all other resolver work. Summed nested scopes would double-count work. This is warm native resolver evidence, with separate fixed-case measurements for motion. Browser, edit-to-frame and fabrication export were outside this run.

The trial replaces linear polygon keepout scans with a mutable 12 mm XY grid. The grid visits every cell touched by each closed entry or query AABB. Entries spanning more than 64 cells go into a shared list and queries spanning more than 64 fall back to the linear scan. Merge, sort and deduplicate the candidate entry indices before running the existing owner, kind, Z, bounds and exact predicates in insertion order. The map indexes newly accepted port corridors immediately. Circle queries, motion predicates, geometry operations and placement scores run as before. The placement trial covers the internal-v1 automatic screw closure and support paths.

The parity gate compares the complete `MechanicalAssembly` and its serialized bytes after each resolver call. This covers ordered case bodies, contours and features, ports, support and mount order, diagnostics and generation status. Focused grid controls assert first blocker identity across negative coordinates, a shared cell boundary, an owner exemption, a Z rejection, a wide query and an inserted corridor. Motion controls compare exact error strings across repeat calls and explicitly require the first true collision to follow the rejected coarse match in the exact-recheck case. All fixture labels select test setup only.

## Gasket support and closure placement

The closure resolver builds candidate lands around each region, checks containment using that region's outer contour, then rejects overlaps and scores the remaining candidates against already selected closures. Support planning checks pad and tower clearance, pocket containment and remaining wall. Each keepout query stops at the first blocker and scans the map in insertion order. The existing per-entry AABB comparison already rejects disjoint entries before reaching the polygon or circle predicate.

| Fixture and query path | Attempts | XY queries | Entries visited, linear → grid | Post-AABB predicate calls, both |
|---|---:|---:|---:|---:|
| Concave, 16 components, closures | 551 | 551 | 9,906 → 68 | 40 |
| Concave, 128 components, closures | 551 | 551 | 74,594 → 364 | 160 |
| Concave, 512 components, closures | 551 | 551 | 289,761 → 782 | 225 |
| Concave, 16 components, supports | 40 | 61 | 1,098 → 23 | 23 |
| Concave, 128 components, supports | 153 | 173 | 23,125 → 280 | 167 |
| Concave, 512 components, supports | 185 | 212 | 110,690 → 812 | 234 |
| Split, 512 components, closures | 616 | 616 | 324,099 → 932 | 146 |
| Split, 512 components, supports | 154 | 162 | 84,411 → 1,148 | 146 |

In this table an attempt is a generated closure candidate or a call to `valid_support`. The final column counts `Keepout::overlaps` dispatches after its AABB guard. A dispatch can use the segment fast path, circle distance or an overlay fallback. On the dense concave input the closure stage also ran 551 containment predicate calls and 4,064 placement overlap calls outside the keepout filter. The support stage ran 12 containment and 343 placement overlap calls. These counts match in both modes. The gathered grid candidates outnumber visits when the exact predicate short-circuits. The dense concave support run collected 1,095 cell candidates after deduplication and visited 812.

The next closure optimization to test is reuse of the repeated candidate/selected land polygons and their bounds in slot scoring. The dense split row executed 6,178 candidate-to-selected pairs and 6,172 placement overlap calls after generating its candidate pool. Keep different expanded or inset land variants separate, and compare the selected order, endpoints and saved-mount matching before accepting the change. [Closure and support predicates](../../../core/crates/mechanical/src/mechanical/gasket/internal/planning.rs)

## Swept motion

The public runs with 18, 130 and 514 moving bodies on the concave board considered 11 static Z bands. They materialized five bands and made 54, 390 and 1,542 moving-body candidate visits. The earlier Z-existence gate visited another 116, 788 and 3,092 entries. After XY and Z filtering the checker retained 35, 259 and 1,027 candidates across these bands. All three runs made two batched intersection calls and one ordered per-body intersection call. No moving profile crossed the coarsening threshold in those runs. The blocked rear-socket run instead stopped on its first ordered intersection, reporting the expected 0.100 mm downward-travel deficit.

The fixed-case probe varies the band and moving-body counts independently. Each band is a 0.125 mm annulus with a concave exterior and a rectangular hole. The moving rectangles lie in the hole and overlap the whole Z range. Their bounds overlap the overall band bounds, so the calls exercise the batch overlay even for clear fixtures. The shaped control adds an identity-pose oblique clip plane. The tilted control uses a 0.07 radian frame rotation and exercises the conservative projected hull. The dense exact-recheck control uses 512-point profiles placed so the first coarsened footprint overlaps and its exact source clears. Of the two following true contacts, the checker reports the earlier one.

| Fixed case | Bands visited | Moving candidate visits | Batch / ordered / exact recheck calls | Result | Median / p90, ms |
|---|---:|---:|---:|---|---:|
| 8 bands, 32 moving | 8 | 256 | 8 / 0 / 0 | Clear | 0.080 / 0.080 |
| 32 bands, 32 moving | 32 | 1,024 | 32 / 0 / 0 | Clear | 0.322 / 0.324 |
| 32 bands, 128 moving | 32 | 4,096 | 32 / 0 / 0 | Clear | 1.118 / 1.123 |
| 32 bands, 512 moving | 32 | 16,384 | 32 / 0 / 0 | Clear | 5.828 / 5.906 |
| 64 bands, 512 moving | 64 | 32,768 | 64 / 0 / 0 | Clear | 11.596 / 11.664 |
| 32 bands, 131 moving, dense near contact | 1 | 131 | 1 / 130 / 2 | One exact miss, then first true contact | 0.870 / 0.878 |
| 32 bands, 131 moving, sculpted | 32 | 4,192 | 32 / 4,192 / 0 | Clear after sculpting | 15.879 / 15.951 |
| 32 bands, 131 moving, tilted | 1 | 131 | 1 / 1 / 0 | First projected overlap | 0.095 / 0.126 |

The fixed case measures `check_case` with prepared material inputs and prebuilt swept moving footprints. It includes section extraction and per-band material construction. At a fixed 32 bands, raising the moving population from 32 to 512 increased check time by 18.1×. Doubling the bands at 512 nearly doubled time. The sculpted case had a batch hit in every band, then found all moving bodies clear against the sculpted material. The 32-band clear row with 128 moving bodies took 1.118 ms with zero ordered tests. The tilted row returned immediately on the hull projection and gives the early-exit cost on that path.

An interval index can cut repeated Z scans when swept ranges are sparse and the body pose permits a conservative pre-material world-Z range. The clear annulus rows keep every candidate, so a Z index alone would still submit every footprint to the same batch work. On a release capture, record how many moving bodies survive the Z gate and how much material remains inside the global XY bounds. Test a narrower conservative bound only where the recorded geometry shows room for pruning. For shaped profiles, measure reuse of a sculpted profile keyed by the exact overlap interval within a band. Keep hard-stop subtraction, conservative projection, original moving-body order and the stored exact coarsening source in the parity gate. The batch and its narrower rechecks use the existing float overlay semantics. Any proposal that changes operands needs near-contact and full first-diagnostic comparisons. [Motion validation and collision check](../../../core/crates/mechanical/src/mechanical/gasket/internal/motion.rs#L1031)

## Component and port placement

The part geometry pass builds board membership and definition maps once. The separate automatic-port enumeration walks the entire part list, comparing each ID against the board part list and searching definitions before discovering whether a part has an interface. For each usable interface, wall reach tests the two jambs and center against contours and scans their ray/segment intersections. A successful corridor becomes an obstacle for later interfaces. Finished-wall fitting does another ray pass and matches openings by equality against the automatic list.

| Fixture | Parts visited | Board-ID comparisons | Interfaces → reserved openings | Initial wall segments | Obstacle visits, linear → grid | Post-AABB predicates, both |
|---|---:|---:|---:|---:|---:|---:|
| Concave, 16 components | 20 | 210 | 4 → 2 | 200 | 50 → 1 | 1 |
| Concave, 128 components | 144 | 10,440 | 16 → 8 | 800 | 1,580 → 13 | 4 |
| Concave, 512 components | 544 | 148,240 | 32 → 16 | 1,600 | 12,472 → 102 | 23 |
| Split, 512 components | 544 | 148,240 | 32 → 16 | 320 | 12,468 → 108 | 8 |

The dense concave row made 2,592 definition comparisons and another 1,920 ray/segment tests in finished-wall fitting. It made 336 opening comparisons during that fit. The part count quadrupled from 144 to 544 with port count doubling, while board-membership comparisons grew 14.2×. Build a board membership set and a first-match definition lookup once for `port_parts`, and keep the iteration over parts and their interfaces in document order. The existing indexed geometry collector is a useful model. Include ordered skipped findings, disabled ports and an earlier corridor blocking a later one in the comparison. [Part collection](../../../core/crates/mechanical/src/mechanical/part_geometry.rs#L42) · [Port enumeration, reach and reservations](../../../core/crates/mechanical/src/mechanical/ports.rs#L264)

The wireless search sorts positions by distance from the board center and tries two battery sizes, two orientations and four cable exits per position. The initial wireless rows each tried one battery variant.

| Wireless input | Candidate variants | Entry visits, linear → grid | Post-AABB keepout predicates | Battery search, linear → grid |
|---|---:|---:|---:|---:|
| Concave, 16 components | 1 | 16 → 4 | 0 | 2.796 → 2.798 ms |
| Concave, 512 components | 1 | 512 → 69 | 0 | 2.783 → 2.792 ms |

The authored volumes on these wireless rows were above the battery's Z query, including for back-face parts. Each run reached one polygon containment check. The battery time includes constructing and sorting the sampled positions before the first check. Split that setup from candidate rejection in the next profile. For occupied underside cases, add nominal board-space volumes in the battery Z band and preserve the exact order of tied positions, orientations and cable exits. [Automatic battery search](../../../core/crates/mechanical/src/mechanical/placement.rs#L32) · [Authored volume Z](../../../core/crates/mechanical/src/mechanical/part_geometry.rs#L423)

## Reproduce

Run the fenced Bash script from the repository root or extract it with the command below. It creates an archived copy of the audited source, applies only the probe instrumentation there and leaves count and timing logs in the printed directory. Set `AUDIT_CPU` to an available logical CPU if CPU 4 is unavailable.

```sh
awk '/^<!-- replay-start -->$/{active=1;next} /^<!-- replay-end -->$/{exit} active && $0 !~ /^~~~/{print}' \
  docs/plans/case-mounting-architectures/motion-and-placement-performance-audit.md | bash
```

<details>
<summary>Replay script</summary>

<!-- replay-start -->
~~~bash
set -euo pipefail
audit_base=21e8b0d7fffee95f7e0748a2672533c5bf733333
audit_dir=$(mktemp -d "$HOME/.cache/tmp/boardstudio-motion-audit.XXXXXX")
git archive "$audit_base" | tar -x -C "$audit_dir"
cd "$audit_dir"
python3 - <<'PYTHON'
from pathlib import Path

root = Path("core/crates/mechanical/src")
m = root / "mechanical"
g = m / "gasket/internal"

def edit(path, old, new):
    data = path.read_text()
    assert data.count(old) == 1, (path, old, data.count(old))
    path.write_text(data.replace(old, new))

def scope(path, anchor, name):
    edit(path, anchor, anchor + f'\n    let _audit = crate::motion_audit::scope("{name}");')

def count(path, anchor, name):
    edit(path, anchor, anchor + f'\n    crate::motion_audit::count("{name}", 1);')

edit(root / "lib.rs", "pub mod electrical;", "mod motion_audit;\npub mod electrical;")
k = m / "keepouts.rs"
edit(k, "    controllers: Vec<Vec2>,", "    controllers: Vec<Vec2>,\n    audit_grid: Option<crate::motion_audit::Grid>,")
edit(k, "            controllers: Vec::new(),", "            controllers: Vec::new(),\n            audit_grid: crate::motion_audit::use_grid().then(crate::motion_audit::Grid::default),")
edit(k, "            self.entries.push(Keepout {", """            let bounds = points_bounds(&points);
            if let Some(grid) = &mut self.audit_grid {
                grid.insert(self.entries.len(), bounds);
            }
            self.entries.push(Keepout {""")
edit(k, "                bounds: points_bounds(&points),", "                bounds,")
edit(k, "        self.entries.iter().all(|entry| {", """        crate::motion_audit::count("circle_queries", 1);
        self.entries.iter().all(|entry| {
            crate::motion_audit::count("circle_visits", 1);""")
edit(k, """        self.entries
            .iter()
            .any(|entry| entry.intersects_z_range(z_min, z_max) && entry.overlaps(points, bounds))
    }""", """        self.any_xy(bounds, |entry| {
            entry.intersects_z_range(z_min, z_max) && entry.overlaps(points, bounds)
        })
    }

    pub(super) fn any_xy(
        &self,
        bounds: (Vec2, Vec2),
        mut predicate: impl FnMut(&Keepout) -> bool,
    ) -> bool {
        use crate::motion_audit::count;
        count("xy_queries", 1);
        let mut visit = |entry: &Keepout| {
            count("xy_visits", 1);
            predicate(entry)
        };
        if let Some(ids) = self.audit_grid.as_ref().and_then(|grid| grid.query(bounds)) {
            count("grid_ids", ids.len());
            ids.into_iter().any(|id| visit(&self.entries[id]))
        } else {
            self.entries.iter().any(visit)
        }
    }""")
edit(k, "        if let Some((at, radius)) = self.circle {", """        crate::motion_audit::count("keep_exact", 1);
        if let Some((at, radius)) = self.circle {""")
edit(k, "        if let Some((center, other)) = self.circle {", """        crate::motion_audit::count("circle_exact", 1);
        if let Some((center, other)) = self.circle {""")
scope(k, ") -> super::PlacementGeometry {", "build_map")

p = g / "planning.rs"
edit(p, """        !self
            .keepouts
            .entries()
            .iter()
            .any(|entry| owner != Some(entry.owner.as_str()) && entry.overlaps(polygon, bounds))""", """        !self.keepouts.any_xy(bounds, |entry| {
            owner != Some(entry.owner.as_str()) && entry.overlaps(polygon, bounds)
        })""")
edit(p, "use super::*;", """use super::*;

fn contained(points: &[Vec2], contours: &[Contour]) -> bool {
    crate::motion_audit::count("contain_calls", 1);
    super::contained(points, contours)
}

fn overlaps(a: &[Vec2], b: &[Vec2]) -> bool {
    crate::motion_audit::count("overlap_calls", 1);
    super::overlaps(a, b)
}""")
scope(p, "        policy: &ClosureSitePolicy<'_>,\n    ) -> Result<(), String> {", "gasket_closure")
count(p, "            .filter(|c| {\n                let land = (policy.land_poly)(c, 0., self.settings.tolerance);", "raw_candidates")
count(p, "                    !closures.iter().any(|(other_id, other)| {", "selected_pairs")
count(p, "        owner: Option<&str>,\n    ) -> bool {", "support_tries")
edit(p, "    pub(super) fn plan_supports(", "    pub(super) fn plan_supports(")
data = p.read_text()
anchor = data[data.index("    pub(super) fn plan_supports("):].split(" {", 1)[0] + " {"
scope(p, anchor, "gasket_support")

p = m / "ports.rs"
scope(p, ") -> Vec<AutoPort> {\n    let mut openings = Vec::new();", "ports")
count(p, "    for (part, definition, spec_result) in port_parts(document, &config.board_id) {", "interfaces")
edit(p, """        if !board.is_some_and(|board| board.part_ids.contains(&part.id)) {""", """        crate::motion_audit::count("parts", 1);
        if !board.is_some_and(|board| {
            board.part_ids.iter().any(|id| {
                crate::motion_audit::count("board_id_cmp", 1);
                id == &part.id
            })
        }) {""")
edit(p, "            .find(|def| def.id == part.definition_id)", """            .find(|def| {
                crate::motion_audit::count("definition_cmp", 1);
                def.id == part.definition_id
            })""")
count(p, "        .filter_map(|(&start, &end)| {", "ray_segments")
edit(p, ".all(|&point| polygon_contains(&ring.points, point))", """.all(|&point| {
                    crate::motion_audit::count("anchor_contains", 1);
                    polygon_contains(&ring.points, point)
                })""")
edit(p, "        if map.entries().iter().any(|obstacle| {", "        if map.any_xy(bounds, |obstacle| {")
count(p, "        let max_corner = ((top - z) / 2.0).min(half_width);", "accepted_openings")
scope(p, ") {\n    let mut reported = std::collections::BTreeSet::new();", "fit_ports")
count(p, "        openings.retain_mut(|opening| {", "fit_candidates")
edit(p, "automatic.iter().position(|port| port.opening == *opening)", """automatic.iter().position(|port| {
                crate::motion_audit::count("opening_cmp", 1);
                port.opening == *opening
            })""")

p = m / "placement.rs"
scope(p, ") -> Option<MechanicalBattery> {", "battery")
count(p, "                for cable_exit in exits {", "variants")
edit(p, "            && polygon_within_contours(&points, contours)", """            && {
                crate::motion_audit::count("contain_calls", 1);
                polygon_within_contours(&points, contours)
            }""")

p = m / "part_geometry.rs"
scope(p, ") -> PartGeometry {", "part_geometry")
count(p, "        let definition_id = part.definition_id.as_str();", "parts")

p = g / "motion.rs"
scope(p, "    document: Option<&ProjectDoc>,\n) -> Result<(), String> {", "motion")
edit(p, "    check_case(prepared, &moving, &travel)", """    crate::motion_audit::count("moving", moving.len());
    crate::motion_audit::count("coarsened", moving.iter().filter(|part| part.coarsened).count());
    check_case(prepared, &moving, &travel)""")
scope(p, "    travel: &Travel,\n) -> Result<(), String> {", "check")
count(p, "            let pose = body.body.pose;", "bands")
count(p, "                && !moving.iter().any(|part| {", "z_pre_visits")
count(p, "            let material = section_material(sections.iter(), band, &mut clipper);", "material_bands")
count(p, "                .filter_map(|(idx, part)| {", "candidate_visits")
edit(p, "            if candidates.is_empty() {", """            crate::motion_audit::count("aabb_candidates", candidates.len());
            if candidates.is_empty() {""")
count(p, "            if candidates.len() > 1 {", "batch_overlays")
count(p, "            for (idx, overlap) in candidates {", "ordered_overlays")
edit(p, """                    && clipper
                        .intersect(
                            profile,
                            &travel
                                .build_footprint(
                                    source,
                                    travel.tolerance + 2.0 * ARC_CHORD_ERROR,
                                    false,
                                )
                                .0,
                        )
                        .is_empty()""", """                    && {
                        crate::motion_audit::count("exact_rechecks", 1);
                        let clear = clipper
                            .intersect(
                                profile,
                                &travel
                                    .build_footprint(
                                        source,
                                        travel.tolerance + 2.0 * ARC_CHORD_ERROR,
                                        false,
                                    )
                                    .0,
                            )
                            .is_empty();
                        crate::motion_audit::count("exact_misses", usize::from(clear));
                        clear
                    }""")
edit(p, "mod tests {", """#[path = "motion_audit_cases.rs"]
mod motion_audit_cases;

#[cfg(test)]
mod tests {""")
PYTHON
cat > core/crates/mechanical/src/motion_audit.rs <<'COUNTERS'
use crate::model::Vec2;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    time::{Duration, Instant},
};

pub const COUNT: bool = option_env!("BOARDSTUDIO_MOTION_AUDIT_COUNT").is_some();

thread_local! {
    pub static TRIAL: Cell<bool> = const { Cell::new(false) };
    static STAGE: Cell<&'static str> = const { Cell::new("") };
    static COUNTS: RefCell<BTreeMap<(&'static str, &'static str), usize>> = RefCell::default();
    static TIMES: RefCell<BTreeMap<&'static str, Duration>> = RefCell::default();
}

pub fn use_grid() -> bool {
    TRIAL.get()
}

#[inline(always)]
pub fn count(name: &'static str, n: usize) {
    if COUNT {
        COUNTS.with_borrow_mut(|counts| *counts.entry((STAGE.get(), name)).or_default() += n);
    }
}

pub struct Scope {
    name: &'static str,
    outer: &'static str,
    start: Option<Instant>,
}

pub fn scope(name: &'static str) -> Scope {
    Scope {
        name,
        outer: if COUNT { STAGE.replace(name) } else { "" },
        start: (!COUNT).then(Instant::now),
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if COUNT {
            STAGE.set(self.outer);
        } else if let Some(start) = self.start {
            TIMES.with_borrow_mut(|times| *times.entry(self.name).or_default() += start.elapsed());
        }
    }
}

#[cfg(test)]
pub fn counts() -> BTreeMap<(&'static str, &'static str), usize> {
    COUNTS.with_borrow_mut(std::mem::take)
}

#[cfg(test)]
pub fn times() -> BTreeMap<&'static str, Duration> {
    TIMES.with_borrow_mut(std::mem::take)
}

type CellKey = (i64, i64);

#[derive(Default)]
pub struct Grid {
    cells: HashMap<CellKey, Vec<usize>>,
    large: Vec<usize>,
}

impl Grid {
    fn cells(bounds: (Vec2, Vec2)) -> Option<impl Iterator<Item = CellKey>> {
        const CELL: f64 = 12.0;
        const MAX_CELLS: u128 = 64;
        let cell = |coordinate: f64| (coordinate / CELL).floor() as i64;
        let (min, max) = bounds;
        let (x0, x1, y0, y1) = (cell(min.x), cell(max.x), cell(min.y), cell(max.y));
        let w = (i128::from(x1) - i128::from(x0) + 1) as u128;
        let h = (i128::from(y1) - i128::from(y0) + 1) as u128;
        (w.saturating_mul(h) <= MAX_CELLS)
            .then(|| (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y))))
    }

    pub fn insert(&mut self, index: usize, bounds: (Vec2, Vec2)) {
        if let Some(cells) = Self::cells(bounds) {
            for cell in cells {
                self.cells.entry(cell).or_default().push(index);
            }
        } else {
            self.large.push(index);
        }
    }

    pub fn query(&self, bounds: (Vec2, Vec2)) -> Option<Vec<usize>> {
        let mut indices = self.large.clone();
        for cell in Self::cells(bounds)? {
            if let Some(matches) = self.cells.get(&cell) {
                indices.extend(matches);
            }
        }
        indices.sort_unstable();
        indices.dedup();
        Some(indices)
    }
}
COUNTERS
cat > core/crates/mechanical/src/mechanical/gasket/internal/motion_audit_cases.rs <<'FIXTURES'
use super::*;
use crate::{
    model::{HardwareConfiguration, HardwareTransport, PortInterface},
    motion_audit::{COUNT, TRIAL, counts, times},
    test_support::{definition, part_at, rectangle},
};
use boardstudio_contracts::Pose3;
use std::{collections::BTreeMap, hint::black_box, time::Instant};

fn resolve_input(shape: &str, population: usize, port_count: usize, wireless: bool)
    -> (ProjectDoc, Vec<Contour>)
{
    let input = match shape {
        "rect" => include_str!("../../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"),
        "concave" => include_str!("../../../../../../tests/fixtures/internal-gasket-v1/rotated-concave.json"),
        "split" => include_str!("../../../../../../tests/fixtures/internal-gasket-v1/split.json"),
        _ => unreachable!(),
    };
    let input: serde_json::Value = serde_json::from_str(input).unwrap();
    let mut doc: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
    let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
    let config = doc.mechanical.as_mut().unwrap();
    for i in 0..8 {
        let id = format!("body-{i}");
        doc.definitions.push(definition(&id, "utility", None));
        let points = [
            [-1.05, -0.85], [0.9, -0.85], [1.05, -0.25],
            [0.85, 0.85], [-1.05, 0.85],
        ].map(|[x, y]| Vec2 { x, y });
        config.profiles.push(serde_json::from_value(serde_json::json!({
            "definitionId": id, "source": "audit", "cutouts": [], "plateToPcb": 5.,
            "clearanceVolumes": [{"points": points, "z": 0.0, "height": 0.9 + 0.13 * i as f64}]
        })).unwrap());
    }
    let mut sites = Vec::new();
    for contour in &contours {
        let (lo, hi) = crate::geometry2d::points_bounds(&contour.points);
        for iy in 0..=((hi.y - lo.y) / 3.5) as usize {
            for ix in 0..=((hi.x - lo.x) / 3.5) as usize {
                let at = Vec2 { x: lo.x + 3.5 * ix as f64, y: lo.y + 3.5 * iy as f64 };
                if crate::mechanical::inside_outline(at, std::slice::from_ref(contour))
                    && crate::mechanical::keepouts::edge_distance(&contour.points, at) > 9.
                {
                    sites.push(at);
                }
            }
        }
    }
    assert!(sites.len() >= population);
    for i in 0..population {
        let at = sites[i * sites.len() / population];
        let id = format!("component-{i:04}");
        let mut part = part_at(&id, &format!("body-{}", i % 8), at.x, at.y);
        part.side = if wireless || i % 3 == 0 { Side::Back } else { Side::Front };
        part.pose.rotation = (i % 8) as f64 * 11.;
        doc.boards[0].part_ids.push(id);
        doc.parts.push(part);
    }
    let mut connector = definition("connector", "connector", None);
    connector.port_interfaces.push(PortInterface {
        id: "edge".into(), label: "Edge access".into(), at: Vec2::default(),
        out: Vec2 { x: 0., y: -1. }, width: 2.8, z_bottom: 0.7, height: 1.2,
        corner_radius: 0.3, max_reach: Some(18.),
    });
    doc.definitions.push(connector);
    for i in 0..port_count {
        let region = i % contours.len();
        let rank = i / contours.len();
        let slots = port_count.div_ceil(contours.len());
        let ring = &contours[region].points;
        let d = Vec2 { x: ring[1].x - ring[0].x, y: ring[1].y - ring[0].y };
        let length = d.x.hypot(d.y);
        let t = Vec2 { x: d.x / length, y: d.y / length };
        // Crowded pairs exercise access-corridor insertion and first obstruction.
        let offset = 15. + (length - 30.) * (rank / 2) as f64 / slots.div_ceil(2) as f64
            + if rank % 2 == 0 { 0. } else { 1.1 };
        let inset = if rank % 4 == 3 { 24. } else { 4. };
        let at = Vec2 { x: ring[0].x + t.x * offset - t.y * inset, y: ring[0].y + t.y * offset + t.x * inset };
        let id = format!("port-{i:03}");
        let mut part = part_at(&id, "connector", at.x, at.y);
        part.pose.rotation = t.y.atan2(t.x).to_degrees();
        doc.boards[0].part_ids.push(id);
        doc.parts.push(part);
    }
    if wireless {
        doc.hardware = Some(HardwareConfiguration {
            transport: HardwareTransport::Wireless, ..Default::default()
        });
    }
    (doc, contours)
}

fn add_collision(doc: &mut ProjectDoc) {
    doc.definitions.push(definition("socket", "utility", None));
    let mut part = part_at("back-socket", "socket", 39.8, 29.0);
    part.side = Side::Back;
    doc.boards[0].part_ids.push(part.id.clone());
    doc.parts.push(part);
    let config = doc.mechanical.as_mut().unwrap();
    config.profiles.push(serde_json::from_value(serde_json::json!({
        "definitionId": "socket", "source": "audit", "cutouts": [], "plateToPcb": 5.0,
        "clearanceVolumes": [{"points": rectangle(-0.2, -0.2, 0.2, 0.2).points, "z": -4.5, "height": 1.0}]
    })).unwrap());
    config.attachments.daughterboard = Some(DaughterboardSpec {
        id: "usb-bay".into(), preset: DaughterboardPreset::UnifiedC3,
        width: 36., depth: 20., thickness: 0.1, offset: Vec2::default(),
    });
}

fn run_paths() {
    for (label, shape, n, ports, wireless) in [
        ("rect-0", "rect", 0, 0, false),
        ("rect-collision", "rect", 0, 0, false),
        ("concave-16", "concave", 16, 4, false),
        ("concave-128", "concave", 128, 16, false),
        ("concave-512", "concave", 512, 32, false),
        ("split-128", "split", 128, 16, false),
        ("split-512", "split", 512, 32, false),
        ("wireless-16", "concave", 16, 0, true),
        ("wireless-512", "concave", 512, 0, true),
    ] {
        let (mut doc, contours) = resolve_input(shape, n, ports, wireless);
        if label == "rect-collision" {
            add_collision(&mut doc);
        }
        let mut reference = None;
        let mut measurements = [BTreeMap::<&str, Vec<f64>>::new(), BTreeMap::new()];
        let rounds = if COUNT { 1 } else { 19 };
        for round in 0..rounds {
            for mode in [round % 2, 1 - (round % 2)] {
                TRIAL.set(mode == 1);
                let started = Instant::now();
                let result = black_box(crate::mechanical::resolve(black_box(&doc), black_box(&contours)));
                let total = started.elapsed();
                let stages = times();
                let encoded = serde_json::to_vec(&result).unwrap();
                if label == "rect-collision" {
                    assert!(result.generation_blocked);
                    assert!(result.diagnostics.iter().any(|finding| finding.id == "mechanical:gasket-motion"
                        && finding.message.contains("back-socket collides with bottom during downward travel")
                        && finding.message.contains("Z clearance deficit 0.100 mm")));
                }
                if let Some((expected, bytes)) = &reference {
                    assert_eq!(&result, expected, "{label}, mode {mode}");
                    assert!(encoded == *bytes, "{label}, serialized order or values changed");
                } else {
                    reference = Some((result.clone(), encoded));
                    println!("fixture {label} generation_blocked={} supports={} closures={} findings={:?}",
                        result.generation_blocked, result.gasket_supports.len(), result.suggested_mounts.len(),
                        result.diagnostics.iter().map(|d| d.id.as_str()).collect::<Vec<_>>());
                    if result.generation_blocked {
                        println!("blocked {label}: {:?}", result.diagnostics.iter()
                            .filter(|f| f.severity == Severity::Error)
                            .map(|f| (&f.id, &f.message)).collect::<Vec<_>>());
                    }
                }
                if COUNT {
                    show_counts(label, mode);
                } else if round >= 4 {
                    let row = &mut measurements[mode];
                    row.entry("total").or_default().push(total.as_secs_f64() * 1e3);
                    for (stage, duration) in stages {
                        row.entry(stage).or_default().push(duration.as_secs_f64() * 1e3);
                    }
                }
            }
        }
        for (mode, rows) in measurements.iter_mut().enumerate() {
            for (stage, values) in rows {
                show_time(label, mode, stage, values);
            }
        }
    }
    TRIAL.set(false);
}

fn show_counts(label: &str, mode: usize) {
    let mut by_stage = BTreeMap::<_, Vec<_>>::new();
    for ((stage, key), n) in counts() {
        by_stage.entry(stage).or_default().push(format!("{key}={n}"));
    }
    for (stage, entries) in by_stage {
        println!("count {label} {mode} {stage} {}", entries.join(" "));
    }
}

fn show_time(label: &str, mode: usize, stage: &str, samples: &mut [f64]) {
    samples.sort_by(f64::total_cmp);
    println!("time {label} {mode} {stage} n={} median_ms={:.6} p90_ms={:.6}",
        samples.len(), samples[samples.len() / 2], samples[(samples.len() * 9).div_ceil(10) - 1]);
}

fn motion_inputs(bands: usize, n: usize, shaped: bool, tilted: bool)
    -> (PreparedCaseAssemblyIR, Vec<MovingBody>, Travel)
{
    let (doc, contours) = resolve_input("rect", 0, 0, false);
    let assembly = crate::mechanical::resolve(&doc, &contours);
    let mut floor = assembly.case.bodies.into_iter().find(|b| b.body.id == "bottom").unwrap();
    floor.body.gasket = None;
    floor.body.pcb_source = None;
    floor.body.features = None;
    floor.body.mounts = None;
    floor.body.openings = None;
    floor.contours.clear();
    let shell = [
        [-50., -40.], [50., -40.], [50., 40.], [8., 40.],
        [8., 34.], [-8., 34.], [-8., 40.], [-50., 40.],
    ].map(|[x, y]| Vec2 { x, y });
    let hole = rectangle(-46., -36., 46., 32.).points.into_iter().rev().collect::<Vec<_>>();
    floor.body.ops = (0..bands).map(|i| BodyOp::Extrude {
        id: format!("ring-{i}"), outer: ExactRing::from_polygon(&shell),
        holes: vec![ExactRing::from_polygon(&hole)], z_min: i as f64 * 0.125,
        z_max: (i + 1) as f64 * 0.125, semantic: None,
    }).collect();
    if shaped {
        floor.body.ops.push(BodyOp::ClipPlane {
            id: "trim".into(), origin: Vec3 { x: 45.82, y: 0., z: 0. },
            normal: Vec3 { x: 1., y: 0., z: 0.2 }, semantic: None,
        });
    }
    if tilted {
        let (s, c) = 0.07_f64.sin_cos();
        floor.body.pose = Pose3 {
            x_axis: Vec3 { x: c, y: 0., z: -s },
            z_axis: Vec3 { x: s, y: 0., z: c },
            ..Pose3::IDENTITY
        };
    }
    let prepared = crate::case::prepare(&CaseAssemblyIR { revision: assembly.revision, bodies: vec![floor] }).unwrap();
    let travel = Travel { down: 0.1, up: 0.1, tolerance: 0.05 };
    let moving = (0..n).map(|i| {
        let x = -42. + (i % 32) as f64 * 2.7;
        let y = -29. + (i / 32) as f64 * 3.8;
        travel.body(format!("moving-{i:04}"),
            vec![polygon_path(&rectangle(x - 0.8, y - 0.6, x + 0.8, y + 0.6).points)],
            ZRange::new(-4., bands as f64 * 0.125 + 4.), false)
    }).collect();
    (prepared, moving, travel)
}

fn run_motion_cases() {
    for (label, bands, n, shaped, tilted) in [
        ("bands-8-32", 8, 32, false, false),
        ("bands-32-32", 32, 32, false, false),
        ("bands-32-128", 32, 128, false, false),
        ("bands-32-512", 32, 512, false, false),
        ("bands-64-512", 64, 512, false, false),
        ("exact-32-128", 32, 128, false, false),
        ("sculpted-32-128", 32, 128, true, false),
        ("tilted-32-128", 32, 128, false, true),
    ] {
        let (prepared, mut moving, travel) = motion_inputs(bands, n, shaped, tilted);
        if label == "exact-32-128" || shaped || tilted {
            let dense = |x: f64, y| (0..512).map(|i| {
                let (s, c) = (i as f64 * std::f64::consts::TAU / 512.).sin_cos();
                [x + c, y + s]
            }).collect::<FloatPath>();
            let origin = vec![dense(0., 0.)];
            let exact = travel.build_footprint(&origin, travel.tolerance + 2. * ARC_CHORD_ERROR, false).0;
            let coarse = travel.build_footprint(&origin, travel.tolerance + 2. * ARC_CHORD_ERROR, true).0;
            let exact_max = profile_bounds(&exact).unwrap().1.x;
            let coarse_max = profile_bounds(&coarse).unwrap().1.x;
            assert!(coarse_max > exact_max);
            let x = 46. - (exact_max + coarse_max) / 2.;
            for (id, x, y) in [("coarse-contact", x, 1.), ("other-contact", 47., 4.), ("later-contact", 47., 8.)] {
                moving.push(travel.body(id.into(), vec![dense(x, y)], ZRange::new(-4., 8.), false));
            }
            assert!(moving[moving.len() - 3].coarsened);
        }
        let _ = counts();
        let _ = times();
        let mut samples = Vec::new();
        let rounds = if COUNT { 1 } else { 19 };
        let mut first = None;
        for i in 0..rounds {
            let started = Instant::now();
            let result = black_box(check_case(black_box(&prepared), black_box(&moving), &travel));
            let elapsed = started.elapsed();
            if label == "exact-32-128" {
                assert!(result.as_ref().is_err_and(|message| message.starts_with("Moving other-contact collides with bottom")));
            }
            if let Some(expected) = &first {
                assert_eq!(&result, expected);
            } else {
                println!("motion {label} moving={} result={result:?}", moving.len());
                first = Some(result);
            }
            if COUNT {
                show_counts(label, 0);
            } else if i >= 4 {
                samples.push(elapsed.as_secs_f64() * 1e3);
            }
        }
        if !COUNT {
            show_time(label, 0, "check_standalone", &mut samples);
        }
    }
}

fn grid_controls() {
    use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
    let (doc, _) = resolve_input("rect", 0, 0, false);
    let config = doc.mechanical.as_ref().unwrap();
    for grid in [false, true] {
        TRIAL.set(grid);
        let mut map = KeepoutMap::from_configuration(config);
        for (owner, xy, z) in [
            ("wrong-z", [-200., -200., 200., 200.], (-20., -10.)),
            ("first", [-24., -4., -12., 4.], (-3., 1.)),
            ("second", [-24., -4., -12., 4.], (-2., 2.)),
        ] {
            let [x0, y0, x1, y1] = xy;
            map.add_with_z(owner, KeepoutKind::ComponentBody, rectangle(x0, y0, x1, y1).points, z);
        }
        let first = |map: &KeepoutMap, xy: [f64; 4], ignored: &str| {
            let [x0, y0, x1, y1] = xy;
            let polygon = rectangle(x0, y0, x1, y1).points;
            let bounds = crate::geometry2d::points_bounds(&polygon);
            let mut first = None;
            map.any_xy(bounds, |entry| {
                if entry.owner != ignored && entry.intersects_z_range(-1., 0.)
                    && entry.overlaps(&polygon, bounds)
                {
                    first = Some(entry.owner.clone());
                    true
                } else {
                    false
                }
            });
            first
        };
        assert_eq!(first(&map, [-13., -1., -11., 1.], "").as_deref(), Some("first"));
        assert_eq!(first(&map, [-13., -1., -11., 1.], "first").as_deref(), Some("second"));
        assert_eq!(first(&map, [-12., -1., -11., 1.], ""), None);
        assert_eq!(first(&map, [-100., -100., 100., 100.], "").as_deref(), Some("first"));
        map.add_with_z("new-corridor", KeepoutKind::PortAccessCorridor,
            rectangle(6., 7., 9., 10.).points, (-1., 1.));
        assert_eq!(first(&map, [7., 8., 8., 9.], "").as_deref(), Some("new-corridor"));
    }
    let _ = counts();
}

#[test]
fn research_motion_and_placement() {
    grid_controls();
    run_paths();
    run_motion_cases();
}
FIXTURES
exec 9>"$HOME/.cache/tmp/boardstudio-build.lock"
flock 9
export BOARDSTUDIO_BUILD_LOCK_FD=9 TMPDIR="$HOME/.cache/tmp"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="taskset -c ${AUDIT_CPU:-4}"
audit_command=(cargo test --locked --offline --release -p boardstudio-core-mechanical --lib
    research_motion_and_placement -- --nocapture --test-threads=1)
BOARDSTUDIO_MOTION_AUDIT_COUNT=1 "${audit_command[@]}" 2>&1 | tee "$audit_dir/counts.log"
env -u BOARDSTUDIO_MOTION_AUDIT_COUNT "${audit_command[@]}" 2>&1 | tee "$audit_dir/timings.log"
printf 'Evidence directory %s\n' "$audit_dir"
~~~
<!-- replay-end -->

</details>
