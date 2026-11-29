//! Automatic perimeter construction in board coordinates. Authored cutouts are composed later.
use super::{
    FeatureShape, MAX_ARC_SEGMENTS, MAX_CHORD_ERROR_MM, OutlineClipper, Path, SCALE, Shapes,
    cleanup, rect, snap,
};
use crate::geometry2d::{add, distance, polygon_path, scale, shapes_ref_to_contours, sub as delta};
use crate::model::{
    Board, Contour, CornerStyle, CourtyardSource, ExactRing, FlexSlotSpec, MountingTabInterface,
    OutlineSettings, PartKind, Pose2, ProjectDoc, ResolvedMountingTab, RingSegment, Side, Vec2,
};
use boardstudio_contracts::{path_contains, path_signed_area};
use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    i_float::{
        adapter::FloatPointAdapter,
        float::rect::FloatRect,
        int::{angle::Angle, point::IntPoint},
    },
    i_shape::{float::adapter::ShapesToFloat, int::shape::IntShapes},
    mesh::{
        float::{
            outline::offset::OutlineOffset,
            style::{LineJoin, OutlineStyle},
        },
        int::{
            outline::offset::IntOutlineOffset,
            style::{IntLineJoin, IntOutlineStyle},
        },
    },
};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

pub(super) fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
pub(super) fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn length(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}
fn on_segment(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    cross(sub(b, a), sub(p, a)).abs() < 1e-8
        && (0..2).all(|i| p[i] >= a[i].min(b[i]) - 1e-8 && p[i] <= a[i].max(b[i]) + 1e-8)
}

pub(super) const MAX_PERSISTED_OUTLINE_POINTS: usize = 1024;
type GridPoint = [i64; 2];

fn grid_point(point: [f64; 2]) -> Option<GridPoint> {
    let [x, y] = point.map(|value| value * SCALE);
    let limit = (1_i64 << 61) as f64;
    (x.is_finite() && y.is_finite() && x.abs() <= limit && y.abs() <= limit)
        .then(|| [x.round() as i64, y.round() as i64])
}

fn orient(a: GridPoint, b: GridPoint, c: GridPoint) -> Option<i128> {
    let ab_x = b[0] as i128 - a[0] as i128;
    let ab_y = b[1] as i128 - a[1] as i128;
    let ac_x = c[0] as i128 - a[0] as i128;
    let ac_y = c[1] as i128 - a[1] as i128;
    ab_x.checked_mul(ac_y)?.checked_sub(ab_y.checked_mul(ac_x)?)
}

fn grid_on_segment(a: GridPoint, b: GridPoint, p: GridPoint) -> bool {
    orient(a, b, p) == Some(0)
        && (0..2).all(|axis| p[axis] >= a[axis].min(b[axis]) && p[axis] <= a[axis].max(b[axis]))
}

fn segments_intersect(a: GridPoint, b: GridPoint, c: GridPoint, d: GridPoint) -> bool {
    let (Some(ab_c), Some(ab_d), Some(cd_a), Some(cd_b)) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    ) else {
        return true;
    };
    ((ab_c < 0 && ab_d > 0 || ab_c > 0 && ab_d < 0)
        && (cd_a < 0 && cd_b > 0 || cd_a > 0 && cd_b < 0))
        || grid_on_segment(a, b, c)
        || grid_on_segment(a, b, d)
        || grid_on_segment(c, d, a)
        || grid_on_segment(c, d, b)
}

fn adjacent_edges_meet_only_at(
    a: GridPoint,
    b: GridPoint,
    c: GridPoint,
    d: GridPoint,
    shared: GridPoint,
) -> bool {
    let other_a = if a == shared { b } else { a };
    let other_b = if c == shared { d } else { c };
    !grid_on_segment(a, b, other_b) && !grid_on_segment(c, d, other_a)
}

// shortcut: x-overlapping boxes can still produce quadratic candidate work; persisted rings stop at 1024 points, upgrade if generated outlines profile too slowly.
pub(super) fn simple(p: &Path) -> bool {
    if p.len() < 3 || p.iter().flatten().any(|x| !x.is_finite()) || path_signed_area(p).abs() < 1e-6
    {
        return false;
    }
    let Some(points): Option<Vec<_>> = p.iter().copied().map(grid_point).collect() else {
        return false;
    };
    let mut edges: Vec<_> = (0..points.len())
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % points.len()]);
            (
                i,
                a,
                b,
                a[0].min(b[0]),
                a[0].max(b[0]),
                a[1].min(b[1]),
                a[1].max(b[1]),
            )
        })
        .collect();
    edges.sort_unstable_by_key(|edge| (edge.3, edge.5, edge.0));
    for i in 0..edges.len() {
        let (edge_i, a, b, _, max_x, min_y, max_y) = edges[i];
        if a == b {
            return false;
        }
        for &(edge_j, c, d, min_x, _, other_min_y, other_max_y) in edges.iter().skip(i + 1) {
            if min_x > max_x {
                break;
            }
            if other_min_y > max_y || other_max_y < min_y {
                continue;
            }
            if !segments_intersect(a, b, c, d) {
                continue;
            }
            let adjacent =
                (edge_i + 1) % points.len() == edge_j || (edge_j + 1) % points.len() == edge_i;
            if !adjacent {
                return false;
            }
            let shared = if (edge_i + 1) % points.len() == edge_j {
                b
            } else {
                a
            };
            if !adjacent_edges_meet_only_at(a, b, c, d, shared) {
                return false;
            }
        }
    }
    true
}

pub(super) fn check_persisted_path_size(point_count: usize) -> Result<(), String> {
    if point_count > MAX_PERSISTED_OUTLINE_POINTS {
        return Err(format!(
            "Outline paths are limited to {MAX_PERSISTED_OUTLINE_POINTS} points for validation"
        ));
    }
    Ok(())
}

pub(super) fn persisted_simple(p: &Path) -> Result<bool, String> {
    check_persisted_path_size(p.len())?;
    Ok(simple(p))
}

fn snap_shapes(shapes: &mut Shapes) {
    for shape in shapes {
        for ring in shape {
            for point in ring {
                point[0] = snap(point[0]);
                point[1] = snap(point[1]);
            }
        }
    }
}

struct PlacedTab {
    part_id: String,
    tab_id: String,
    interface: MountingTabInterface,
}

fn is_tab_provider(definition: &crate::model::PartDefinition) -> bool {
    !definition.mounting_tabs.is_empty() || crate::generators::is_gasket_tab(definition)
}

pub(super) fn has_pcb_features(doc: &ProjectDoc) -> bool {
    doc.flex_slots.values().any(|slots| !slots.is_empty())
        || doc
            .definitions
            .iter()
            .filter(|definition| is_tab_provider(definition))
            .any(|definition| {
                doc.parts
                    .iter()
                    .any(|part| part.definition_id == definition.id && !part.is_visual_only())
            })
}

fn placed_tabs(doc: &ProjectDoc, board: &Board) -> Result<Vec<PlacedTab>, String> {
    let definitions: BTreeMap<_, _> = doc
        .definitions
        .iter()
        .filter(|definition| is_tab_provider(definition))
        .map(|definition| (&definition.id, definition))
        .collect();
    if definitions.is_empty() {
        return Ok(Vec::new());
    }
    let members: BTreeSet<_> = board.part_ids.iter().collect();
    let mut tabs = Vec::new();
    let mut ids = BTreeSet::new();
    for part in doc
        .parts
        .iter()
        .filter(|part| members.contains(&part.id) && !part.is_visual_only())
    {
        let Some(definition) = definitions.get(&part.definition_id) else {
            continue;
        };
        let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
        let world = |p| super::part_to_world(p, &pose, part.side.clone());
        let world_ring = |ring: &mut ExactRing| {
            ring.start = world(ring.start);
            for segment in &mut ring.segments {
                match segment {
                    RingSegment::Line { end } => *end = world(*end),
                    RingSegment::Arc { end, center, ccw } => {
                        *end = world(*end);
                        *center = world(*center);
                        *ccw ^= part.side == Side::Back;
                    }
                }
            }
        };
        for mut interface in crate::generators::mounting_tabs(part, definition)? {
            let tab_id = format!("{}:{}", part.id, interface.local_id);
            if interface.local_id.is_empty() || !ids.insert(tab_id.clone()) {
                return Err(format!("Gasket tab {tab_id} needs a unique local ID"));
            }
            interface.outward_normal = super::part_to_world(
                interface.outward_normal,
                &Pose2 {
                    at: Vec2::default(),
                    rotation: pose.rotation,
                },
                part.side.clone(),
            );
            world_ring(&mut interface.material_polygon);
            interface
                .root_relief_cutouts
                .iter_mut()
                .for_each(world_ring);
            for pad in &mut interface.contact_pads {
                pad.points
                    .iter_mut()
                    .for_each(|point| *point = world(*point));
            }
            tabs.push(PlacedTab {
                part_id: part.id.clone(),
                tab_id,
                interface,
            });
        }
    }
    Ok(tabs)
}

fn slot_ring(slot: &FlexSlotSpec) -> Result<ExactRing, String> {
    let length = distance(slot.start, slot.end);
    let radius = slot.end_radius_mm;
    if !length.is_finite()
        || length <= 0.0
        || !radius.is_finite()
        || radius <= 0.0
        || !slot.width_mm.is_finite()
        || (slot.width_mm - 2.0 * radius).abs() > 1e-9
    {
        return Err(format!(
            "Flex slot {} needs distinct endpoints and a positive width twice its end radius",
            slot.id
        ));
    }
    let direction = delta(slot.end, slot.start);
    let offset = scale(
        Vec2 {
            x: -direction.y,
            y: direction.x,
        },
        radius / length,
    );
    let start = add(slot.start, offset);
    Ok(ExactRing {
        start,
        segments: vec![
            RingSegment::Line {
                end: add(slot.end, offset),
            },
            RingSegment::Arc {
                end: delta(slot.end, offset),
                center: slot.end,
                ccw: false,
            },
            RingSegment::Line {
                end: delta(slot.start, offset),
            },
            RingSegment::Arc {
                end: start,
                center: slot.start,
                ccw: false,
            },
        ],
    })
}

fn slots<'a>(doc: &'a ProjectDoc, board: &Board) -> impl Iterator<Item = &'a FlexSlotSpec> {
    doc.flex_slots.get(&board.id).into_iter().flatten()
}

fn arc_parameters(start: Vec2, end: Vec2, center: Vec2, ccw: bool) -> Option<(f64, f64, f64)> {
    let a = delta(start, center);
    let b = delta(end, center);
    let radius = a.x.hypot(a.y);
    let first = a.y.atan2(a.x);
    let direction = if ccw { 1.0 } else { -1.0 };
    let sweep = ((b.y.atan2(b.x) - first) * direction).rem_euclid(TAU) * direction;
    (radius.is_finite()
        && radius > 0.0
        && (b.x.hypot(b.y) - radius).abs() <= 1e-8
        && sweep.is_finite()
        && sweep.abs() > 1e-9)
        .then_some((first, sweep, radius))
}

fn arc_point(center: Vec2, angle: f64, radius: f64) -> Vec2 {
    let (sin, cos) = angle.sin_cos();
    add(
        center,
        Vec2 {
            x: radius * cos,
            y: radius * sin,
        },
    )
}

fn fabrication_path(ring: &ExactRing) -> Option<Path> {
    // Allow room for grid rounding within KiCad's 0.001 mm arc fitting tolerance.
    const CHORD_ERROR_MM: f64 = 0.00025;
    let mut previous = ring.start;
    let mut path = vec![ring.start];
    for &segment in &ring.segments {
        let end =
            match segment {
                RingSegment::Line { end } => end,
                RingSegment::Arc { end, center, ccw } => {
                    let (first, sweep, radius) = arc_parameters(previous, end, center, ccw)?;
                    let step = 2.0 * (1.0 - CHORD_ERROR_MM / radius).clamp(-1.0, 1.0).acos();
                    let count = (sweep.abs() / step).ceil().max(4.0) as usize;
                    if count > MAX_ARC_SEGMENTS {
                        return None;
                    }
                    path.extend((1..count).map(|i| {
                        arc_point(center, first + sweep * i as f64 / count as f64, radius)
                    }));
                    end
                }
            };
        previous = end;
        path.push(end);
    }
    if previous != ring.start {
        return None;
    }
    let mut path = polygon_path(&path);
    super::snap_path(&mut path);
    simple(&path).then_some(path)
}

pub(super) fn pcb_feature_arcs(doc: &ProjectDoc, board: &Board) -> Vec<[Vec2; 3]> {
    let mut rings: Vec<_> = slots(doc, board)
        .filter_map(|slot| slot_ring(slot).ok())
        .collect();
    if let Ok(tabs) = placed_tabs(doc, board) {
        for tab in tabs {
            rings.push(tab.interface.material_polygon);
            rings.extend(tab.interface.root_relief_cutouts);
        }
    }
    let mut arcs = Vec::new();
    for ring in rings {
        let mut start = ring.start;
        for segment in ring.segments {
            match segment {
                RingSegment::Line { end } => start = end,
                RingSegment::Arc { end, center, ccw } => {
                    if let Some((first, sweep, radius)) = arc_parameters(start, end, center, ccw) {
                        arcs.push([start, arc_point(center, first + sweep / 2.0, radius), end]);
                    }
                    start = end;
                }
            }
        }
    }
    arcs
}

fn one_region(clipper: &mut OutlineClipper, shapes: &Shapes, path: &Path) -> Option<usize> {
    let mut regions = shapes.iter().enumerate().filter(|(_, shape)| {
        !clipper
            .overlay(*shape, path, OverlayRule::Intersect, FillRule::EvenOdd)
            .is_empty()
    });
    let (index, _) = regions.next()?;
    regions.next().is_none().then_some(index)
}

pub(super) fn compose_pcb_features(
    doc: &ProjectDoc,
    board: &Board,
    base: &[Contour],
    fixed: bool,
) -> Result<super::PcbFeatures, String> {
    let tabs = placed_tabs(doc, board)?;
    let mut slots = slots(doc, board).peekable();
    if tabs.is_empty() && slots.peek().is_none() {
        return Ok(super::PcbFeatures::default());
    }
    let mut shapes: Shapes = Vec::new();
    // The base boolean emits each outer ring followed by its own holes.
    for contour in base {
        let path = polygon_path(&contour.points);
        if contour.hole {
            if let Some(shape) = shapes.last_mut() {
                shape.push(path);
            }
        } else {
            shapes.push(vec![path]);
        }
    }
    if !fixed && shapes.len() != crate::outline_versions::expected_regions(doc, &board.id) {
        return Err("PCB tabs and flex slots need one base perimeter per physical half".into());
    }
    let mut clipper = OutlineClipper::default();
    let mut prepared = Vec::with_capacity(tabs.len());
    // Resolve ownership against the base so one tab cannot serve as another's root.
    for PlacedTab {
        part_id,
        tab_id,
        interface,
    } in tabs
    {
        let path = fabrication_path(&interface.material_polygon)
            .ok_or_else(|| format!("Gasket tab {tab_id} has an invalid material polygon"))?;
        let region_id = one_region(&mut clipper, &shapes, &path)
            .ok_or_else(|| format!("Gasket tab {tab_id} must overlap exactly one PCB body"))?;
        let tab = ResolvedMountingTab {
            part_id,
            tab_id,
            region_id,
            outward_normal: interface.outward_normal,
            contact_pads: interface.contact_pads,
            tab_outline: path.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
            keepout_policy: interface.keepout_policy,
        };
        prepared.push((tab, path, interface.root_relief_cutouts));
    }
    // Fixed outlines imported from KiCad may already include the tab geometry;
    // BoardStudio fixed snapshots taken from the pre-tab base outline do not,
    // so compose tabs whenever any tab's contact pad is not yet enclosed.
    let needs_tab_union = !fixed
        || prepared.iter().any(|(tab, _, _)| {
            let shape = &shapes[tab.region_id];
            tab.contact_pads.iter().any(|pad| {
                let path = polygon_path(&pad.points);
                !simple(&path) || !clipper.difference(&path, shape).is_empty()
            })
        });
    if needs_tab_union {
        for (tab, path, _) in &prepared {
            let shape = &mut shapes[tab.region_id];
            *shape = apply_to_region(&mut clipper, shape, path, OverlayRule::Union)
                .ok_or_else(|| format!("Gasket tab {} must join PCB material", tab.tab_id))?;
        }
        for (tab, _, cutouts) in &prepared {
            let shape = &mut shapes[tab.region_id];
            for ring in cutouts {
                let path = fabrication_path(ring)
                    .ok_or_else(|| format!("Gasket tab {} has invalid root relief", tab.tab_id))?;
                *shape = apply_to_region(&mut clipper, shape, &path, OverlayRule::Difference)
                    .ok_or_else(|| {
                        format!(
                            "Gasket tab {} root relief disconnects PCB material",
                            tab.tab_id
                        )
                    })?;
            }
        }
    }
    let changed = needs_tab_union || slots.peek().is_some();
    for slot in slots {
        let path = fabrication_path(&slot_ring(slot)?)
            .ok_or_else(|| format!("Flex slot {} collapses at PCB outline precision", slot.id))?;
        let contained = || {
            format!(
                "Flex slot {} must form a separate cutout entirely inside one PCB body",
                slot.id
            )
        };
        let region_id = one_region(&mut clipper, &shapes, &path).ok_or_else(contained)?;
        let shape = &mut shapes[region_id];
        if !clipper.difference(&path, shape).is_empty() {
            return Err(contained());
        }
        let cut = apply_to_region(&mut clipper, shape, &path, OverlayRule::Difference)
            .filter(|cut| cut.len() == shape.len() + 1);
        *shape = cut.ok_or_else(contained)?;
    }
    if changed {
        for path in shapes.iter_mut().flatten() {
            super::snap_path(path);
        }
        validate_finished_shapes(&shapes).map_err(|message| {
            format!("PCB tabs or flex slots create invalid outline geometry: {message}")
        })?;
    }
    for (tab, _, _) in &prepared {
        let shape = &shapes[tab.region_id];
        if tab.contact_pads.iter().any(|pad| {
            let path = polygon_path(&pad.points);
            !simple(&path) || !clipper.difference(&path, shape).is_empty()
        }) {
            return Err(format!(
                "Gasket tab {} has a contact pad outside its PCB body",
                tab.tab_id
            ));
        }
    }
    Ok(super::PcbFeatures {
        contours: changed.then(|| shapes_ref_to_contours(&shapes)),
        tabs: prepared.into_iter().map(|(tab, _, _)| tab).collect(),
    })
}

fn apply_to_region(
    clipper: &mut OutlineClipper,
    shape: &[Path],
    path: &Path,
    rule: OverlayRule,
) -> Option<Vec<Path>> {
    let mut result = clipper.overlay(shape, path, rule, FillRule::EvenOdd);
    (result.len() == 1).then(|| result.remove(0))
}

fn path_bounds(path: &Path) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &[x, y] in path {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    [min_x, min_y, max_x, max_y]
}

fn bounds_min_distance(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = (a[0] - b[2]).max(b[0] - a[2]).max(0.0);
    let dy = (a[1] - b[3]).max(b[1] - a[3]).max(0.0);
    dx.hypot(dy)
}

fn nearest(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let d = sub(b, a);
    let v = sub(p, a);
    let t = ((v[0] * d[0] + v[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
    [a[0] + t * d[0], a[1] + t * d[1]]
}
fn bridge(shapes: &Shapes, width: f64) -> (Path, [[f64; 2]; 2]) {
    let bounds: Vec<[f64; 4]> = shapes.iter().map(|s| path_bounds(&s[0])).collect();
    let mut best = (f64::INFINITY, [0.0; 2], [0.0; 2]);
    for i in 0..shapes.len() {
        for j in i + 1..shapes.len() {
            if bounds_min_distance(bounds[i], bounds[j]) >= best.0 {
                continue;
            }
            for (a, b) in [
                (&shapes[i][0], &shapes[j][0]),
                (&shapes[j][0], &shapes[i][0]),
            ] {
                let samples = a
                    .iter()
                    .zip(a.iter().cycle().skip(1))
                    .take(a.len())
                    .map(|(p, q)| [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0])
                    .chain(a.iter().copied());
                for p in samples {
                    for (q, r) in b.iter().zip(b.iter().cycle().skip(1)).take(b.len()) {
                        let n = nearest(p, *q, *r);
                        let distance = length(sub(n, p));
                        if distance < best.0 {
                            best = (distance, p, n);
                        }
                    }
                }
            }
        }
    }
    let (distance, a, b) = best;
    if distance < 1e-9 {
        // A point contact still needs a web with positive area.
        return (
            rect(Vec2 { x: a[0], y: a[1] }, Vec2 { x: width, y: width }, 0.0),
            [a, b],
        );
    }
    let u = [(b[0] - a[0]) / distance, (b[1] - a[1]) / distance];
    let v = [-u[1] * width / 2.0, u[0] * width / 2.0];
    // Extend into both islands so quantization cannot leave a point-only connection.
    let a = [a[0] - u[0] * width / 2.0, a[1] - u[1] * width / 2.0];
    let b = [b[0] + u[0] * width / 2.0, b[1] + u[1] * width / 2.0];
    (
        vec![
            [a[0] - v[0], a[1] - v[1]],
            [b[0] - v[0], b[1] - v[1]],
            [b[0] + v[0], b[1] + v[1]],
            [a[0] + v[0], a[1] + v[1]],
        ],
        [best.1, best.2],
    )
}
#[derive(PartialEq)]
enum LocalEnvelope<'a> {
    Keycap(Vec2),
    /// The definition plus the part keycap that can size an inferred courtyard.
    Courtyard(&'a str, Option<Vec2>),
}

type OffsetKey = (u64, Vec<[u64; 2]>);
type QuadOffsetKey = (i32, [IntPoint<i32>; 4]);
const ENVELOPE_MITER_JOIN: LineJoin<f64> = LineJoin::Miter(0.1);

// The common switch/keycap path has four points. Within a projection, reuse
// only the integer offset solution of the last matching input. Conversion in
// both directions still uses the current world path's adapter.
struct QuadOffsets {
    style: IntOutlineStyle,
    padding: f64,
    previous: Option<(QuadOffsetKey, IntShapes<i32>)>,
}

impl QuadOffsets {
    fn new() -> Self {
        let float_style = OutlineStyle::default().line_join(ENVELOPE_MITER_JOIN);
        let join = IntLineJoin::from(&float_style.join);
        let IntLineJoin::Miter(angle) = join else {
            unreachable!()
        };
        // Match i_overlay 9's OutlineSolver::prepare and int_style for
        // expand_envelope, including the padded bounds and join angle.
        let padding = 1.1 * (1_u32 << 30) as f64 / Angle::from_bits(angle.bits() / 2).sin() as f64;
        let mut style = IntOutlineStyle::new(0)
            .line_join(join)
            .math(float_style.math);
        if let Some(min_turn) = Angle::from_radians(float_style.miter_min_turn) {
            style = style.miter_min_turn(min_turn);
        }
        Self {
            style,
            padding,
            previous: None,
        }
    }

    fn expand(&mut self, path: &[[f64; 2]; 4], margin: f64) -> Option<Shapes> {
        let mut bounds = FloatRect::with_iter(path.iter()).ok()??;
        bounds.add_offset((margin + margin) * self.padding).ok()?;
        let adapter =
            FloatPointAdapter::<_, i32>::try_with_scale_conservative(bounds, SCALE).ok()?;
        let key = (
            adapter.round_len_to_int(margin),
            path.map(|point| adapter.float_to_int(&point)),
        );
        if let Some((previous, shapes)) = &self.previous
            && *previous == key
        {
            return Some(shapes.to_float(&adapter));
        }
        // These are the same default CCW/positive-fill integer offset and
        // extraction options as the float solver. Its f64/i32 route has no
        // float cleanup pass. Keep the output in the solver's contour order.
        let shapes = key.1.outline(&self.style.offset(key.0)).ok()?;
        let expanded = shapes.to_float(&adapter);
        self.previous = Some((key, shapes));
        Some(expanded)
    }
}

#[derive(Default)]
pub struct EnvelopeCache {
    pub(super) offsets: BTreeMap<OffsetKey, Shapes>,
    pub(super) prefixes: BTreeMap<usize, (usize, Shapes)>,
}

pub(super) struct EnvelopeReuse<'a> {
    pub moved: BTreeSet<&'a str>,
    pub cache: &'a mut EnvelopeCache,
    pub feature_index: usize,
}

impl EnvelopeReuse<'_> {
    fn expand(&mut self, path: &Path, margin: f64) -> Result<Shapes, String> {
        // Offset depends only on the ordered world vertices and the margin.
        // Key after orientation and rounding to preserve the original offset
        // inputs even when a part moves by less than one grid point.
        let key = (
            margin.to_bits(),
            path.iter().map(|p| p.map(f64::to_bits)).collect(),
        );
        match self.cache.offsets.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => Ok(entry.get().clone()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let expanded = expand_envelope(path, margin)?;
                entry.insert(expanded.clone());
                Ok(expanded)
            }
        }
    }
}

fn expand_envelope(path: &Path, margin: f64) -> Result<Shapes, String> {
    path.outline_fixed_scale(
        &OutlineStyle::new(margin).line_join(ENVELOPE_MITER_JOIN),
        SCALE,
    )
    .map_err(|_| "Outline offset is outside supported coordinate range".into())
}

/// Derive a temporary Case perimeter from one board's physical components.
pub fn fallback_case_contours(doc: &ProjectDoc, board_id: &str) -> Result<Vec<Contour>, String> {
    let board = doc
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .ok_or_else(|| format!("Unknown board {board_id}"))?;
    let settings = OutlineSettings {
        corners: CornerStyle::Fillet,
        size: 2.0,
        bridge_width: 6.0,
        ..Default::default()
    };
    let margin = if board.part_ids.len() > 1 { 7.0 } else { 4.0 };
    let FeatureShape { shapes, .. } =
        envelope(doc, None, &board.part_ids, margin, &settings, &[], None)?;
    let shapes = match finish(shapes.clone(), &settings) {
        Ok((finished, _, _)) => finished,
        Err(_) => {
            validate_finished_shapes(&shapes)?;
            shapes
        }
    };
    Ok(crate::geometry2d::shapes_ref_to_contours(&shapes))
}

pub(super) fn envelope(
    doc: &ProjectDoc,
    feature_id: Option<&str>,
    ids: &[String],
    margin: f64,
    settings: &OutlineSettings,
    connections: &[crate::model::OutlineConnection],
    mut reuse: Option<&mut EnvelopeReuse<'_>>,
) -> Result<FeatureShape, String> {
    let repair = settings.repair.clone().unwrap_or_default();
    cleanup::validate(&repair)?;
    if !margin.is_finite()
        || margin < 0.0
        || !settings.bridge_width.is_finite()
        || settings.bridge_width < 0.001
    {
        return Err(
            "Margins must be nonnegative and bridge width must be at least 0.001 mm".into(),
        );
    }
    let members: BTreeSet<_> = ids.iter().collect();
    let defs: BTreeMap<_, _> = doc.definitions.iter().map(|d| (&d.id, d)).collect();
    let selected: Vec<_> = doc
        .parts
        .iter()
        .filter(|p| {
            members.contains(&p.id)
                && defs.get(&p.definition_id).is_some_and(|definition| {
                    crate::outline_versions::contributes_to_base(p, definition)
                })
        })
        .collect();
    if selected.is_empty() && feature_id.is_none() {
        return Ok(FeatureShape {
            shapes: vec![],
            notices: vec![],
            bridges: vec![],
            gaps: vec![],
        });
    }
    if feature_id.is_some() {
        let boards: BTreeSet<_> = doc
            .boards
            .iter()
            .filter(|b| selected.iter().any(|p| b.part_ids.contains(&p.id)))
            .map(|b| &b.id)
            .collect();
        if boards.len() > 1 {
            return Err("An automatic outline cannot bridge separate boards".into());
        }
    }
    let feature = feature_id.unwrap_or("case-fallback");
    // Every union chooses its coordinate transform from its own operands.
    // Resume with the exact accumulator before the first moved envelope.
    let prefix_len = reuse
        .as_ref()
        .map(|reuse| {
            selected
                .iter()
                .take_while(|part| !reuse.moved.contains(part.id.as_str()))
                .count()
        })
        .filter(|&len| len >= 2)
        .unwrap_or(0);
    let prefix = reuse
        .as_ref()
        .and_then(|reuse| reuse.cache.prefixes.get(&reuse.feature_index))
        .filter(|(len, _)| *len <= prefix_len);
    let (reused_len, mut shapes) = prefix.cloned().unwrap_or_default();
    let mut clipper = OutlineClipper::default();
    let mut notices = vec![];
    let mut fallback_definitions = BTreeSet::new();
    let mut envelopes = vec![];
    // Ticket 12: envelopes read the evaluated board pose, so half-frame
    // parts outline where the canvas draws them.
    let poses: BTreeMap<&str, Pose2> = selected
        .iter()
        .map(|p| {
            (
                p.id.as_str(),
                crate::matrix::layout::evaluated_part_pose(doc, p),
            )
        })
        .collect();
    let mut last_local = None;
    let mut local_path = Vec::new();
    let mut path = Vec::new();
    let mut quad_offsets = None;
    let mut pending_batch: Shapes = Vec::new();
    for (index, p) in selected.iter().enumerate() {
        let d = defs
            .get(&p.definition_id)
            .ok_or("Outline part definition is missing")?;
        let keycap_size = if d.kind == PartKind::Switch {
            p.keycap.or(d.keycap)
        } else {
            None
        };
        if keycap_size.is_none() && d.kind == PartKind::Switch && fallback_definitions.insert(&d.id)
        {
            notices.push(format!(
                "{}: keycap dimensions are missing; using the courtyard",
                d.name
            ));
        }
        let source = (
            keycap_size.map_or(
                LocalEnvelope::Courtyard(&d.id, p.keycap),
                LocalEnvelope::Keycap,
            ),
            &p.side,
        );
        // Local validation depends only on the resolved dimensions or definition
        // courtyard and the side. World rounding and offset still use each part's pose.
        if last_local.as_ref() != Some(&source) {
            local_path = if let Some(size) = keycap_size {
                if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
                    return Err("Keycap dimensions must be positive".into());
                }
                rect(Vec2::default(), size, 0.0)
            } else {
                let courtyard = d.effective_courtyard(p.keycap);
                if courtyard.source == CourtyardSource::Missing {
                    return Err(format!(
                        "{}: footprint has no courtyard, pads or keycap to size its outline envelope",
                        p.reference
                    ));
                }
                check_persisted_path_size(courtyard.points.len())
                    .map_err(|error| format!("{}: {error}", p.reference))?;
                courtyard.points.iter().map(|p| [p.x, p.y]).collect()
            };
            for point in &mut local_path {
                point[0] = snap(point[0]);
                point[1] = snap(point[1]);
            }
            if matches!(p.side, crate::model::Side::Back) {
                for point in &mut local_path {
                    point[0] = -point[0];
                }
            }
            if !persisted_simple(&local_path)
                .map_err(|error| format!("{}: {error}", p.reference))?
            {
                return Err(format!(
                    "{}: outline envelope must be a simple polygon",
                    p.reference
                ));
            }
            last_local = Some(source);
        }
        path.clone_from(&local_path);
        let pose = poses.get(p.id.as_str()).copied().unwrap_or(p.pose);
        let (sin, cos) = pose.rotation.to_radians().sin_cos();
        for q in &mut path {
            let [x, y] = *q;
            *q = [
                snap(pose.at.x + x * cos - y * sin),
                snap(pose.at.y + x * sin + y * cos),
            ];
        }
        if path_signed_area(&path) < 0.0 {
            path.reverse();
        }
        let m = feature_id
            .and(p.outline.as_ref())
            .and_then(|o| o.margin)
            .unwrap_or(margin);
        if !m.is_finite() || m < 0.0 {
            return Err("Component margin must be nonnegative".into());
        }
        let expanded = if m == 0.0 {
            vec![vec![std::mem::take(&mut path)]]
        } else if let Some(reuse) = reuse.as_deref_mut()
            && !reuse.moved.contains(p.id.as_str())
        {
            reuse.expand(&path, m)?
        } else if reuse.is_some()
            && let Ok(quad) = path.as_slice().try_into()
            && let Some(expanded) = quad_offsets
                .get_or_insert_with(QuadOffsets::new)
                .expand(quad, m)
        {
            expanded
        } else {
            expand_envelope(&path, m)?
        };
        if index >= reused_len {
            pending_batch.extend(expanded.iter().cloned());
            if index + 1 == prefix_len
                && let Some(reuse) = reuse.as_deref_mut()
            {
                shapes = clipper.overlay(
                    &shapes,
                    &pending_batch,
                    OverlayRule::Union,
                    FillRule::NonZero,
                );
                snap_shapes(&mut shapes);
                pending_batch.clear();
                reuse
                    .cache
                    .prefixes
                    .insert(reuse.feature_index, (prefix_len, shapes.clone()));
            }
        }
        envelopes.push((p.id.as_str(), expanded));
    }
    if !pending_batch.is_empty() {
        shapes = clipper.overlay(
            &shapes,
            &pending_batch,
            OverlayRule::Union,
            FillRule::NonZero,
        );
        snap_shapes(&mut shapes);
    }
    if shapes.is_empty() {
        return Err("Outline has no included physical envelopes".into());
    }
    // Authored paths join islands before the nearest automatic bridges are chosen.
    let mut bridges = vec![];
    for connection in connections {
        if !connection.width.is_finite() || connection.width < 0.001 {
            return Err("Bridge width must be at least 0.001 mm".into());
        }
        let points = connection
            .points
            .iter()
            .map(|point| crate::outline_controls::point(doc, point))
            .collect::<Result<Vec<_>, _>>()?;
        let mut corridors: Shapes = vec![];
        for pair in points.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let distance = (b.x - a.x).hypot(b.y - a.y);
            if distance < 0.001 {
                return Err("Bridge points must be distinct at board precision".into());
            }
            let ux = (b.x - a.x) / distance;
            let uy = (b.y - a.y) / distance;
            let h = connection.width / 2.0;
            let path = vec![
                [a.x - ux * h - uy * h, a.y - uy * h + ux * h],
                [b.x + ux * h - uy * h, b.y + uy * h + ux * h],
                [b.x + ux * h + uy * h, b.y + uy * h - ux * h],
                [a.x - ux * h + uy * h, a.y - uy * h - ux * h],
            ];
            shapes = clipper.overlay(&shapes, &path, OverlayRule::Union, FillRule::NonZero);
            corridors = clipper.overlay(&corridors, &path, OverlayRule::Union, FillRule::NonZero);
        }
        if let Some(path) = corridors.first().and_then(|shape| shape.first()) {
            bridges.push(cleanup::bridge_metadata(
                doc,
                feature,
                Some(&connection.id),
                connection.width,
                path,
                &points,
                &envelopes,
            ));
        }
    }
    while shapes.len() > 1 {
        let width = if repair.enabled {
            settings.bridge_width.max(repair.minimum_connection_width)
        } else {
            settings.bridge_width
        };
        let (web, ends) = bridge(&shapes, width);
        let bridged = clipper.overlay(&shapes, &web, OverlayRule::Union, FillRule::NonZero);
        // Case preparation accepts separate regions when the default web
        // fails to join the islands or would introduce an invalid ring.
        if feature_id.is_none()
            && (bridged.is_empty()
                || bridged.len() >= shapes.len()
                || validate_finished_shapes(&bridged).is_err())
        {
            break;
        }
        if bridged.len() >= shapes.len() {
            return Err(
                "Unable to connect outline groups; adjust bridge width or placement".into(),
            );
        }
        bridges.push(cleanup::bridge_metadata(
            doc,
            feature,
            None,
            width,
            &web,
            &ends.map(|p| Vec2 { x: p[0], y: p[1] }),
            &envelopes,
        ));
        shapes = bridged;
    }
    // Only automatic voids are filled; later authored differences remain holes.
    for shape in &mut shapes {
        shape.truncate(1);
    }
    // Repair an existing narrow neck before protections/cutouts are applied.
    // A protected conflict remains visible and is reported by active-outline validation.
    if repair.enabled && repair.minimum_connection_width > 0.0 {
        for _ in 0..selected.len() {
            let style = OutlineStyle::new(-repair.minimum_connection_width / 2.0)
                .line_join(LineJoin::Miter(0.1));
            let cores = shapes
                .outline_fixed_scale(&style, SCALE)
                .map_err(|_| "Connection measurement is outside supported coordinates")?;
            if cores.len() <= shapes.len() {
                break;
            }
            let width = repair.minimum_connection_width + 0.01;
            let (web, ends) = bridge(&cores, width);
            let widened = clipper.overlay(&shapes, &web, OverlayRule::Union, FillRule::NonZero);
            let after = widened
                .outline_fixed_scale(&style, SCALE)
                .map_err(|_| "Connection repair is outside supported coordinates")?;
            if after.len() >= cores.len() {
                break;
            }
            bridges.push(cleanup::bridge_metadata(
                doc,
                feature,
                None,
                width,
                &web,
                &ends.map(|p| Vec2 { x: p[0], y: p[1] }),
                &envelopes,
            ));
            shapes = widened;
        }
    }
    let gaps = cleanup::repair(doc, feature, &mut shapes, &repair, &envelopes)?;
    Ok(FeatureShape {
        shapes,
        notices,
        bridges,
        gaps,
    })
}
// Finishing must not make a cutout cross an exterior or another cutout.
fn rings_intersect(a: &Path, b: &Path) -> bool {
    for (p, q) in a.iter().zip(a.iter().cycle().skip(1)).take(a.len()) {
        for (r, s) in b.iter().zip(b.iter().cycle().skip(1)).take(b.len()) {
            let c1 = cross(sub(*q, *p), sub(*r, *p));
            let c2 = cross(sub(*q, *p), sub(*s, *p));
            let c3 = cross(sub(*s, *r), sub(*p, *r));
            let c4 = cross(sub(*s, *r), sub(*q, *r));
            if (c1 * c2 < 0.0 && c3 * c4 < 0.0)
                || on_segment(*p, *q, *r)
                || on_segment(*p, *q, *s)
                || on_segment(*r, *s, *p)
                || on_segment(*r, *s, *q)
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn finish(
    shapes: Shapes,
    settings: &OutlineSettings,
) -> Result<(Shapes, Option<f64>, Vec<Vec2>), String> {
    if !settings.size.is_finite() || settings.size < 0.0 {
        return Err("Corner size must be nonnegative".into());
    }
    if settings.corners == CornerStyle::Sharp || settings.size == 0.0 {
        return Ok((shapes, None, vec![]));
    }
    let mut reduced: Option<f64> = None;
    let mut locations = vec![];
    let mut result = vec![];
    for shape in shapes {
        let mut finished = vec![];
        for path in shape {
            let mut out = finish_ring(
                &path,
                settings.corners,
                settings.size,
                MAX_CHORD_ERROR_MM,
                MAX_ARC_SEGMENTS,
                |actual, [x, y]| {
                    reduced = Some(reduced.map_or(actual, |old| old.min(actual)));
                    locations.push(Vec2 { x, y });
                },
            );
            for p in &mut out {
                p[0] = snap(p[0]);
                p[1] = snap(p[1]);
            }
            out.dedup();
            if out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            finished.push(out);
        }
        result.push(finished);
    }
    validate_finished_shapes(&result)?;
    Ok((result, reduced, locations))
}

fn finish_ring(
    path: &[[f64; 2]],
    corners: CornerStyle,
    size: f64,
    chord_error: f64,
    max_segments: usize,
    mut report_reduction: impl FnMut(f64, [f64; 2]),
) -> Path {
    let mut out = vec![];
    for i in 0..path.len() {
        let p = path[i];
        let a = sub(path[(i + path.len() - 1) % path.len()], p);
        let b = sub(path[(i + 1) % path.len()], p);
        let la = length(a);
        let lb = length(b);
        let u = [a[0] / la, a[1] / la];
        let v = [b[0] / lb, b[1] / lb];
        let theta = (u[0] * v[0] + u[1] * v[1]).clamp(-1.0, 1.0).acos();
        if (std::f64::consts::PI - theta).abs() < 1e-6 {
            out.push(p);
            continue;
        }
        let requested = if corners == CornerStyle::Fillet {
            size / (theta / 2.0).tan()
        } else {
            size
        };
        let tangent = requested.min(la * 0.45).min(lb * 0.45);
        if tangent + 0.001 < requested {
            let actual = if corners == CornerStyle::Fillet {
                tangent * (theta / 2.0).tan()
            } else {
                tangent
            };
            report_reduction(actual, p);
        }
        let start = [p[0] + u[0] * tangent, p[1] + u[1] * tangent];
        let end = [p[0] + v[0] * tangent, p[1] + v[1] * tangent];
        if corners == CornerStyle::Chamfer {
            out.extend([start, end]);
            continue;
        }
        let r = tangent * (theta / 2.0).tan();
        let bisector = [u[0] + v[0], u[1] + v[1]];
        let l = length(bisector);
        let center = [
            p[0] + bisector[0] / l * r / (theta / 2.0).sin(),
            p[1] + bisector[1] / l * r / (theta / 2.0).sin(),
        ];
        let a0 = (start[1] - center[1]).atan2(start[0] - center[0]);
        let a1 = (end[1] - center[1]).atan2(end[0] - center[0]);
        let mut sweep = a1 - a0;
        while sweep > std::f64::consts::PI {
            sweep -= std::f64::consts::TAU;
        }
        while sweep < -std::f64::consts::PI {
            sweep += std::f64::consts::TAU;
        }
        let step = 2.0 * (1.0 - chord_error / r).clamp(-1.0, 1.0).acos();
        let segments = ((sweep.abs() / step).ceil() as usize).clamp(1, max_segments);
        for j in 0..=segments {
            let angle = a0 + sweep * j as f64 / segments as f64;
            out.push([center[0] + r * angle.cos(), center[1] + r * angle.sin()]);
        }
    }
    out
}

pub(crate) fn fillet_case_ring(path: &[[f64; 2]], radius: f64) -> Path {
    const CASE_CHORD_ERROR_MM: f64 = 0.005;
    let mut rounded = finish_ring(
        path,
        CornerStyle::Fillet,
        radius,
        CASE_CHORD_ERROR_MM,
        usize::MAX,
        |_, _| {},
    );
    rounded.dedup();
    if rounded.len() > 1 && rounded.first() == rounded.last() {
        rounded.pop();
    }
    rounded
}

fn validate_finished_shapes(shapes: &Shapes) -> Result<(), String> {
    if shapes.iter().flatten().any(|path| !simple(path)) {
        return Err("Corner finishing creates invalid geometry; reduce its size".into());
    }
    for shape in shapes {
        if shape
            .iter()
            .skip(1)
            .any(|hole| !path_contains(&shape[0], hole[0]))
        {
            return Err(
                "Corner finishing moves a cutout outside its outline; reduce its size".into(),
            );
        }
    }
    let rings: Vec<_> = shapes.iter().flatten().collect();
    let ring_bounds: Vec<[f64; 4]> = rings.iter().map(|ring| path_bounds(ring)).collect();
    for (i, a) in rings.iter().enumerate() {
        let ba = ring_bounds[i];
        if rings.iter().enumerate().skip(i + 1).any(|(j, b)| {
            let bb = ring_bounds[j];
            !(ba[2] + 1e-8 < bb[0]
                || bb[2] + 1e-8 < ba[0]
                || ba[3] + 1e-8 < bb[1]
                || bb[3] + 1e-8 < ba[1])
                && rings_intersect(a, b)
        }) {
            return Err("Corner finishing intersects another contour; reduce its size".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod validation_tests {
    use super::*;
    use crate::model::{Board, ColumnLayout, Matrix, Part, Side};

    #[test]
    fn fallback_encloses_bare_matrix_mcu_and_splayed_islands() {
        let switch_id = "generator:ceoloide/switch_mx";
        let mcu_id = "generator:ceoloide/mcu_nice_nano";
        let definitions: Vec<_> = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .filter(|definition| [switch_id, mcu_id].contains(&definition.id.as_str()))
            .collect();
        for (rows, columns, with_mcu, split) in [
            (3, 3, false, false),
            (2, 2, true, false),
            (2, 2, false, true),
        ] {
            let mut doc = ProjectDoc::empty("case", "Case");
            doc.definitions.clone_from(&definitions);
            doc.boards.push(
                serde_json::from_value(serde_json::json!({
                    "id": "main", "name": "Main", "outlineIds": [], "partIds": [],
                    "netIds": [], "thickness": 1.6
                }))
                .unwrap(),
            );
            assert!(fallback_case_contours(&doc, "main").unwrap().is_empty());
            let mut matrix: Matrix = serde_json::from_value(serde_json::json!({
                "id": "mx", "rows": rows, "columns": columns, "boardId": "main",
                "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": 0.0, "y": 0.0},
                "definitionId": switch_id, "partIds": []
            }))
            .unwrap();
            if split {
                matrix.column_layout = vec![
                    ColumnLayout::default(),
                    ColumnLayout {
                        splay: 18.0,
                        stagger: 3.0,
                        ..Default::default()
                    },
                ];
            }
            crate::matrix::set_matrix(&mut doc, &matrix).unwrap();
            if split {
                matrix.id = "splayed-right".into();
                matrix.origin = Vec2 { x: 120.0, y: 32.0 };
                matrix.rotation = Some(-21.0);
                crate::matrix::set_matrix(&mut doc, &matrix).unwrap();
            }
            if with_mcu {
                let part: Part = serde_json::from_value(serde_json::json!({
                    "id": "mcu", "definitionId": mcu_id, "reference": "U1", "side": "front",
                    "pose": {"at": {"x": 43.0, "y": 8.0}, "rotation": 15.0}
                }))
                .unwrap();
                doc.boards[0].part_ids.push(part.id.clone());
                doc.parts.push(part);
            }
            let mut other: Board = doc.boards[0].clone();
            other.id = "other".into();
            let excluded = Part {
                id: "other-part".into(),
                side: Side::Front,
                pose: Pose2 {
                    at: Vec2 {
                        x: -200.0,
                        y: -200.0,
                    },
                    rotation: 0.0,
                },
                ..doc.parts[0].clone()
            };
            other.part_ids = vec![excluded.id.clone()];
            doc.parts.push(excluded);
            doc.boards.push(other);

            let contours = fallback_case_contours(&doc, "main").unwrap();
            assert!(doc.outline.is_empty());
            assert!(doc.boards[0].outline_ids.is_empty());
            assert!(!contours.is_empty());
            for contour in &contours {
                assert!(simple(&crate::geometry2d::polygon_path(&contour.points)));
            }
            let covered = |at| {
                contours.iter().any(|contour| {
                    !contour.hole && boardstudio_contracts::polygon_contains(&contour.points, at)
                })
            };
            assert!(!covered(doc.parts.last().unwrap().pose.at));
            for part in &doc.parts[..doc.parts.len() - 1] {
                let pose = crate::matrix::layout::evaluated_part_pose(&doc, part);
                assert!(covered(pose.at), "missing envelope for {}", part.id);
            }
            if !with_mcu && !split {
                assert_eq!(contours.iter().filter(|contour| !contour.hole).count(), 1);
                assert!(contours[0].points.len() > 4, "expected rounded corners");
            }
        }
    }

    #[test]
    fn quad_offset_matches_world_offset_bits_with_distinct_adapters() {
        let mut offsets = QuadOffsets::new();
        let local = [[-9.0, -7.0], [9.0, -7.0], [9.0, 7.0], [-9.0, 7.0]];
        let mut matched = 0;
        for (rotation, margin) in [(0.0_f64, 4.0), (0.0, 3.9995), (27.185, 1.5065)] {
            let (sin, cos) = rotation.to_radians().sin_cos();
            for (x, y) in [
                (0.0, -0.0),
                (128.0, 16.0),
                (-384.0, 17.1255),
                (-0.0005, 2.0005),
                (65536.25, -98214.75),
                (1e15, -1e15),
            ] {
                let path = local
                    .map(|[dx, dy]| [snap(x + dx * cos - dy * sin), snap(y + dx * sin + dy * cos)]);
                let before = offsets.previous.as_ref().map(|(key, _)| *key);
                let actual = offsets.expand(&path, margin).unwrap();
                matched += usize::from(before == offsets.previous.as_ref().map(|(key, _)| *key));
                let expected = expand_envelope(&path.to_vec(), margin).unwrap();
                assert_eq!(
                    serde_json::to_vec(&actual).unwrap(),
                    serde_json::to_vec(&expected).unwrap(),
                    "{path:?}, margin {margin}",
                );
            }
        }
        assert!(
            matched > 0,
            "distinct world paths must share integer operands"
        );
        assert!(offsets.expand(&local, 1e12).is_none());
        assert!(expand_envelope(&local.to_vec(), 1e12).is_err());
    }

    #[test]
    fn sweep_and_persisted_simplicity_contracts_and_point_budget() {
        let cases: &[(&str, &[[f64; 2]], bool)] = &[
            (
                "crossing",
                &[[0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]],
                false,
            ),
            (
                "non-adjacent contact",
                &[[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [1.0, 0.0], [0.0, 2.0]],
                false,
            ),
            (
                "adjacent continuing edges",
                &[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]],
                true,
            ),
            (
                "adjacent overlapping edges",
                &[[0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [1.0, 2.0], [0.0, 2.0]],
                false,
            ),
            (
                "grid zero-length edge",
                &[[0.0, 0.0], [0.0004, 0.0], [1.0, 1.0], [0.0, 1.0]],
                false,
            ),
            (
                "grid non-adjacent contact",
                &[
                    [0.0, 0.0],
                    [2.0, 0.0],
                    [2.0, 2.0],
                    [1.0004, 0.0],
                    [0.0, 2.0],
                ],
                false,
            ),
        ];
        for (label, ring, expected) in cases {
            assert_eq!(simple(&ring.to_vec()), *expected, "{label}");
        }
        assert!(persisted_simple(&vec![[0.0, 0.0]; MAX_PERSISTED_OUTLINE_POINTS + 1]).is_err());
    }
}
