//! Application-owned part interaction geometry copied from the accepted editor policy.
use boardstudio_core_engine::{EvaluatedPartIndex, ports};
use boardstudio_model::model::{
    Contour, OutlineFeature, Part, PartDefinition, PartKind, Pose2, Position, ProjectDoc,
    SceneDelta, Side, Vec2, polygon_signed_area,
};
use std::borrow::Cow;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapGuideKind {
    AlignmentX,
    AlignmentY,
    Collinear,
    Point,
    EnvelopeGap,
    BoardEdge,
    PortFlush,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapGuideLine {
    pub from: Vec2,
    pub to: Vec2,
    pub kind: SnapGuideKind,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SnapGuide {
    pub at: Vec2,
    pub from: Vec2,
    pub to: Vec2,
    pub label: String,
    pub lines: Vec<SnapGuideLine>,
}

const SNAP_PULL_RADIUS_PX: f64 = 8.0;
const SNAP_CAPTURE_RADIUS_PX: f64 = 3.0;
const SNAP_RELEASE_RADIUS_PX: f64 = 14.0;
const PORT_NORMAL_DOT_MIN: f64 = 0.7;

#[derive(Clone, Debug, PartialEq)]
pub struct MagneticSnapTarget {
    pub at: Vec2,
    pub guide: Option<SnapGuide>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SnapSource {
    Geometry,
    Grid,
}

#[derive(Clone, Debug, PartialEq)]
struct LatchedSnap {
    source: SnapSource,
    target: MagneticSnapTarget,
}

#[derive(Clone, Debug, PartialEq)]
struct LatchedAxisSnap {
    source: SnapSource,
    target_delta: f64,
    line: Option<SnapGuideLine>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct AxisSnapState {
    latched: Option<LatchedAxisSnap>,
}

impl AxisSnapState {
    fn clear(&mut self) {
        self.latched = None;
    }

    fn clear_geometry(&mut self) {
        if self
            .latched
            .as_ref()
            .is_some_and(|latched| latched.source == SnapSource::Geometry)
        {
            self.latched = None;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct LatchedCollinear {
    normal: Vec2,
    anchor_delta: f64,
    line: SnapGuideLine,
}

/// A captured angled board edge: the part slides along it and only the perpendicular
/// offset is held, like a rotated collinear latch.
#[derive(Clone, Debug, PartialEq)]
struct LatchedAngled {
    edge: LatchedCollinear,
    port_flush: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MagneticSnapState {
    latched: Option<LatchedSnap>,
    x: AxisSnapState,
    y: AxisSnapState,
    collinear: [Option<LatchedCollinear>; 2],
    angled: Option<LatchedAngled>,
}

impl MagneticSnapState {
    pub fn clear(&mut self) {
        self.latched = None;
        self.clear_axes();
    }

    /// Clears every latch except the coupled 2D point latch.
    fn clear_axes(&mut self) {
        self.x.clear();
        self.y.clear();
        self.collinear = [None, None];
        self.angled = None;
    }
}

fn make_snap_guide(at: Vec2, lines: Vec<SnapGuideLine>) -> SnapGuide {
    let from = lines.first().map_or(at, |line| line.from);
    let to = lines.first().map_or(at, |line| line.to);
    let label = snap_guide_label(&lines);
    SnapGuide {
        at,
        from,
        to,
        label,
        lines,
    }
}

/// One-line readout for a set of guide lines: an envelope gap paired with an alignment reads
/// as "gap · edges aligned", repeated labels collapse, and two same-target axis labels merge
/// into "align X + Y" / "center X + Y". Empty when no line carries a label.
pub fn snap_guide_label(lines: &[SnapGuideLine]) -> String {
    let is_alignment =
        |kind: SnapGuideKind| matches!(kind, SnapGuideKind::AlignmentX | SnapGuideKind::AlignmentY);
    if let [first, second] = lines {
        let gap_line = match (first.kind, second.kind) {
            (SnapGuideKind::EnvelopeGap, other) if is_alignment(other) => Some(first),
            (other, SnapGuideKind::EnvelopeGap) if is_alignment(other) => Some(second),
            _ => None,
        };
        if let Some(gap_line) = gap_line
            && !gap_line.label.trim().is_empty()
        {
            return format!("{} · edges aligned", gap_line.label.trim());
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    for line in lines {
        let label = line.label.trim();
        if !label.is_empty() && !parts.contains(&label) {
            parts.push(label);
        }
    }
    if let [first, second] = parts.as_slice()
        && let (Some((p1, s1)), Some((p2, s2))) =
            (first.split_once(" · "), second.split_once(" · "))
        && p1 == p2
    {
        return match (s1, s2) {
            ("align X", "align Y") | ("align Y", "align X") => format!("{p1} · align X + Y"),
            ("center X", "center Y") | ("center Y", "center X") => format!("{p1} · center X + Y"),
            _ => format!("{p1} · {s1} · {s2}"),
        };
    }
    parts.join(" · ")
}

fn smoothstep_pull_weight(distance_px: f64) -> f64 {
    let linear = ((SNAP_PULL_RADIUS_PX - distance_px)
        / (SNAP_PULL_RADIUS_PX - SNAP_CAPTURE_RADIUS_PX))
        .clamp(0.0, 1.0);
    linear * linear * (3.0 - 2.0 * linear)
}

/// Pull a point toward the nearest eligible target, capturing exactly near the target and
/// retaining an exact capture until the pointer leaves its wider release radius.
pub fn magnetic_snap(
    raw: Vec2,
    geometry: Option<MagneticSnapTarget>,
    grid: Option<Vec2>,
    pixels_per_world: f64,
    state: &mut MagneticSnapState,
) -> (Vec2, Option<SnapGuide>) {
    if !pixels_per_world.is_finite()
        || pixels_per_world <= 0.0
        || !raw.x.is_finite()
        || !raw.y.is_finite()
    {
        state.clear();
        return (raw, None);
    }

    let geometry = geometry
        .filter(|target| screen_distance(raw, target.at, pixels_per_world) <= SNAP_PULL_RADIUS_PX);
    if let Some(latched) = state.latched.take() {
        let still_latched =
            screen_distance(raw, latched.target.at, pixels_per_world) <= SNAP_RELEASE_RADIUS_PX;
        let geometry_preempts_grid = latched.source == SnapSource::Grid && geometry.is_some();
        if still_latched && !geometry_preempts_grid {
            let result = (latched.target.at, latched.target.guide.clone());
            state.latched = Some(latched);
            return result;
        }
    }

    if let Some(target) = geometry {
        return attract(raw, target, SnapSource::Geometry, pixels_per_world, state);
    }
    if let Some(at) =
        grid.filter(|at| screen_distance(raw, *at, pixels_per_world) <= SNAP_PULL_RADIUS_PX)
    {
        return attract(
            raw,
            MagneticSnapTarget { at, guide: None },
            SnapSource::Grid,
            pixels_per_world,
            state,
        );
    }
    (raw, None)
}

fn attract(
    raw: Vec2,
    target: MagneticSnapTarget,
    source: SnapSource,
    pixels_per_world: f64,
    state: &mut MagneticSnapState,
) -> (Vec2, Option<SnapGuide>) {
    let distance = screen_distance(raw, target.at, pixels_per_world);
    if distance <= SNAP_CAPTURE_RADIUS_PX {
        state.latched = Some(LatchedSnap {
            source,
            target: target.clone(),
        });
        return (target.at, target.guide);
    }

    let weight = smoothstep_pull_weight(distance);
    (
        Vec2 {
            x: raw.x + (target.at.x - raw.x) * weight,
            y: raw.y + (target.at.y - raw.y) * weight,
        },
        target.guide,
    )
}

struct AxisSnapTarget {
    target_delta: f64,
    line: Option<SnapGuideLine>,
}

fn magnetic_snap_axis(
    raw: f64,
    geometry: Option<AxisSnapTarget>,
    grid: Option<f64>,
    pixels_per_world: f64,
    state: &mut AxisSnapState,
) -> (f64, Option<SnapGuideLine>) {
    let geometry = geometry.filter(|target| {
        (raw - target.target_delta).abs() * pixels_per_world <= SNAP_PULL_RADIUS_PX
    });
    if let Some(mut latched) = state.latched.take() {
        let still_latched =
            (raw - latched.target_delta).abs() * pixels_per_world <= SNAP_RELEASE_RADIUS_PX;
        let geometry_preempts_grid = latched.source == SnapSource::Grid && geometry.is_some();
        if still_latched && !geometry_preempts_grid {
            if latched.source == SnapSource::Geometry
                && let Some(ref current) = geometry
                && (current.target_delta - latched.target_delta).abs() < 1e-6
            {
                latched.line = current.line.clone();
            }
            let result = (latched.target_delta, latched.line.clone());
            state.latched = Some(latched);
            return result;
        }
    }

    if let Some(target) = geometry {
        return attract_axis(raw, target, SnapSource::Geometry, pixels_per_world, state);
    }
    if let Some(at) = grid.filter(|at| (raw - *at).abs() * pixels_per_world <= SNAP_PULL_RADIUS_PX)
    {
        return attract_axis(
            raw,
            AxisSnapTarget {
                target_delta: at,
                line: None,
            },
            SnapSource::Grid,
            pixels_per_world,
            state,
        );
    }
    (raw, None)
}

fn attract_axis(
    raw: f64,
    target: AxisSnapTarget,
    source: SnapSource,
    pixels_per_world: f64,
    state: &mut AxisSnapState,
) -> (f64, Option<SnapGuideLine>) {
    let distance = (raw - target.target_delta).abs() * pixels_per_world;
    if distance <= SNAP_CAPTURE_RADIUS_PX {
        state.latched = Some(LatchedAxisSnap {
            source,
            target_delta: target.target_delta,
            line: target.line.clone(),
        });
        return (target.target_delta, target.line);
    }
    let weight = smoothstep_pull_weight(distance);
    (raw + (target.target_delta - raw) * weight, target.line)
}

fn screen_distance(a: Vec2, b: Vec2, pixels_per_world: f64) -> f64 {
    (a.x - b.x).hypot(a.y - b.y) * pixels_per_world
}

fn part_to_world(point: Vec2, pose: &Pose2, side: &Side) -> Vec2 {
    let x = if *side == Side::Back {
        -point.x
    } else {
        point.x
    };
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    Vec2 {
        x: pose.at.x + x * cos - point.y * sin,
        y: pose.at.y + x * sin + point.y * cos,
    }
}

#[derive(Clone, Copy)]
struct Bounds {
    min_x: f64,
    max_x: f64,
    min_y: f64,
    max_y: f64,
}

fn selection_outline(parts: &[Part], definitions: &[PartDefinition]) -> Vec<Vec2> {
    let mut points = parts
        .iter()
        .flat_map(|part| {
            let definition = definitions
                .iter()
                .find(|definition| definition.id == part.definition_id);
            let cap = definition.and_then(|definition| {
                if definition.kind == PartKind::Switch {
                    part.keycap.or(definition.keycap)
                } else {
                    None
                }
            });
            let corners = if let Some(cap) = cap {
                vec![
                    Vec2 {
                        x: -cap.x / 2.0,
                        y: -cap.y / 2.0,
                    },
                    Vec2 {
                        x: cap.x / 2.0,
                        y: -cap.y / 2.0,
                    },
                    Vec2 {
                        x: cap.x / 2.0,
                        y: cap.y / 2.0,
                    },
                    Vec2 {
                        x: -cap.x / 2.0,
                        y: cap.y / 2.0,
                    },
                ]
            } else {
                definition.map_or_else(Vec::new, |definition| definition.courtyard.clone())
            };
            let pose = part.pose;
            let side = part.side.clone();
            corners
                .into_iter()
                .map(move |point| part_to_world(point, &pose, &side))
        })
        .collect::<Vec<_>>();
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let cross = |a: Vec2, b: Vec2, c: Vec2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let half = |ordered: Vec<Vec2>| {
        let mut result: Vec<Vec2> = Vec::new();
        for point in ordered {
            while result.len() >= 2
                && cross(result[result.len() - 2], result[result.len() - 1], point) <= 0.0
            {
                result.pop();
            }
            result.push(point);
        }
        result.truncate(result.len().saturating_sub(1));
        result
    };
    let upper = half(points.iter().copied().rev().collect());
    let mut result = half(points);
    result.extend(upper);
    result
}

fn bounds(points: &[Vec2]) -> Option<Bounds> {
    Some(Bounds {
        min_x: points.iter().map(|p| p.x).min_by(f64::total_cmp)?,
        max_x: points.iter().map(|p| p.x).max_by(f64::total_cmp)?,
        min_y: points.iter().map(|p| p.y).min_by(f64::total_cmp)?,
        max_y: points.iter().map(|p| p.y).max_by(f64::total_cmp)?,
    })
}

fn axis_aligned(points: &[Vec2]) -> bool {
    points.len() == 4
        && points.iter().enumerate().all(|(i, p)| {
            let q = points[(i + 1) % points.len()];
            (p.x - q.x).abs() < 0.0001 || (p.y - q.y).abs() < 0.0001
        })
}

fn landmarks(points: &[Vec2], center: Vec2) -> Vec<Vec2> {
    if points.is_empty() {
        return Vec::new();
    }
    let mut result = vec![center];
    result.extend_from_slice(points);
    result.extend(points.iter().enumerate().map(|(i, p)| {
        let q = points[(i + 1) % points.len()];
        Vec2 {
            x: (p.x + q.x) / 2.0,
            y: (p.y + q.y) / 2.0,
        }
    }));
    result
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum AxisPriority {
    PortFlush = 0,
    EnvelopeGap = 1,
    BoardEdge = 2,
    Alignment = 3,
}

#[derive(Clone, Debug)]
struct AxisCandidate {
    priority: AxisPriority,
    delta: f64,
    dist: f64,
    line: SnapGuideLine,
}

impl AxisCandidate {
    fn better_than(&self, current: &Self) -> bool {
        self.priority < current.priority
            || (self.priority == current.priority && self.dist <= current.dist)
    }
}

#[derive(Clone, Debug)]
struct CollinearCandidate {
    normal: Vec2,
    perp_delta: f64,
    dist: f64,
    line: SnapGuideLine,
}

#[derive(Clone, Debug)]
struct PointCandidate {
    delta: Vec2,
    dist: f64,
    line: SnapGuideLine,
}

#[derive(Clone, Debug)]
struct AngledCandidate {
    is_port_flush: bool,
    /// Unit normal of the board edge; `delta` is `normal` times the signed perpendicular gap.
    normal: Vec2,
    delta: Vec2,
    dist: f64,
    line: SnapGuideLine,
}

#[derive(Default)]
struct SnapPlan {
    best_x: Option<AxisCandidate>,
    best_y: Option<AxisCandidate>,
    angled: Option<AngledCandidate>,
    collinear: [Option<CollinearCandidate>; 2],
    point: Option<PointCandidate>,
}

struct WorldPort {
    label: String,
    at: Vec2,
    out: Vec2,
}

struct BoardEdgeSeg {
    a: Vec2,
    b: Vec2,
    len: f64,
    tangent: Vec2,
    normal: Vec2,
}

/// World port datums through the kernel resolver the envelope and validation also use.
fn resolved_world_ports(part: &Part, definition: Option<&PartDefinition>) -> Vec<WorldPort> {
    let Some(definition) = definition else {
        return Vec::new();
    };
    ports::resolve_interfaces(part, definition)
        .into_iter()
        .filter_map(|interface| {
            let datum = ports::datum_world(part.side.clone(), &part.pose, &interface)?;
            Some(WorldPort {
                label: interface.label,
                at: datum.at,
                out: datum.out,
            })
        })
        .collect()
}

/// Shortest board-outline segment offered as a snap target. Fillets are drawn as runs of
/// short chords; snapping to those would flip between neighbours near every corner.
const MIN_BOARD_EDGE_MM: f64 = 1.0;

/// The active board's outline contours from a scene, falling back to the legacy
/// single-board `scene.contours` when `board_contours` has no entry.
pub fn board_contours_for<'a>(
    document: &ProjectDoc,
    scene: &'a SceneDelta,
    board_id: &str,
) -> Option<&'a [Contour]> {
    scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
        .or_else(|| {
            (document.boards.len() <= 1 && !scene.contours.is_empty())
                .then_some(scene.contours.as_slice())
        })
}

/// Whether the board's live outline is an automatic envelope wrapped around `part_id`. Its
/// edges then sit wherever the part already is and regenerate on commit, so they are not
/// snap targets. A fixed outline version freezes the edges and keeps them snappable.
fn outline_follows_part(document: &ProjectDoc, board_id: &str, part_id: &str) -> bool {
    if document
        .board_outlines
        .iter()
        .any(|state| state.board_id == board_id && state.active_version_id.is_some())
    {
        return false;
    }
    let excluded = document
        .parts
        .iter()
        .find(|part| part.id == part_id)
        .and_then(|part| part.outline.as_ref())
        .is_some_and(|outline| outline.excluded);
    if excluded {
        return false;
    }
    let board = document.boards.iter().find(|board| board.id == board_id);
    document.outline.iter().any(|feature| {
        matches!(feature, OutlineFeature::PartEnvelope { id, part_ids, .. }
            if board.is_none_or(|board| board.outline_ids.contains(id))
                && part_ids.iter().any(|id| id == part_id))
    })
}

fn collect_board_edges(contours: Option<&[Contour]>) -> Vec<BoardEdgeSeg> {
    let Some(contours) = contours else {
        return Vec::new();
    };
    let mut edges = Vec::new();
    for contour in contours {
        if contour.hole || contour.points.len() < 3 {
            continue;
        }
        let area = polygon_signed_area(&contour.points);
        if !area.is_finite() || area.abs() <= 1e-9 {
            continue;
        }
        let ccw_sign = if area >= 0.0 { 1.0 } else { -1.0 };
        let count = contour.points.len();
        for i in 0..count {
            let a = contour.points[i];
            let b = contour.points[(i + 1) % count];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let len = dx.hypot(dy);
            if !len.is_finite() || len < MIN_BOARD_EDGE_MM {
                continue;
            }
            let tangent = Vec2 {
                x: dx / len,
                y: dy / len,
            };
            let normal = Vec2 {
                x: ccw_sign * dy / len,
                y: -ccw_sign * dx / len,
            };
            edges.push(BoardEdgeSeg {
                a,
                b,
                len,
                tangent,
                normal,
            });
        }
    }
    edges
}

fn update_axis(best: &mut Option<AxisCandidate>, candidate: AxisCandidate) {
    if best
        .as_ref()
        .is_none_or(|current| candidate.better_than(current))
    {
        *best = Some(candidate);
    }
}

fn update_angled(best: &mut Option<AngledCandidate>, candidate: AngledCandidate) {
    let replaces = best.as_ref().is_none_or(|current| {
        (candidate.is_port_flush && !current.is_port_flush)
            || (candidate.is_port_flush == current.is_port_flush && candidate.dist <= current.dist)
    });
    if replaces {
        *best = Some(candidate);
    }
}

fn angle_mod_90(deg: f64) -> f64 {
    deg - 90.0 * (deg / 90.0).round()
}

fn dot(a: Vec2, b: Vec2) -> f64 {
    a.x * b.x + a.y * b.y
}

fn plan_port_and_board_edges(
    ports: &[WorldPort],
    moving_poly: &[Vec2],
    moving_bounds: Bounds,
    board_edges: &[BoardEdgeSeg],
    tolerance: f64,
    plan: &mut SnapPlan,
) {
    if board_edges.is_empty() {
        return;
    }

    if !ports.is_empty() {
        for port in ports {
            for edge in board_edges {
                if dot(port.out, edge.normal) <= PORT_NORMAL_DOT_MIN {
                    continue;
                }
                let rel_x = port.at.x - edge.a.x;
                let rel_y = port.at.y - edge.a.y;
                let s = rel_x * edge.tangent.x + rel_y * edge.tangent.y;
                let clamped_s = s.clamp(0.0, edge.len);
                let closest = Vec2 {
                    x: edge.a.x + edge.tangent.x * clamped_s,
                    y: edge.a.y + edge.tangent.y * clamped_s,
                };
                if (port.at.x - closest.x).hypot(port.at.y - closest.y) > tolerance {
                    continue;
                }
                let signed_perp =
                    (edge.a.x - port.at.x) * edge.normal.x + (edge.a.y - port.at.y) * edge.normal.y;
                if signed_perp.abs() > tolerance {
                    continue;
                }
                let t0 = s.min(0.0);
                let t1 = s.max(edge.len);
                let line = SnapGuideLine {
                    from: Vec2 {
                        x: edge.a.x + edge.tangent.x * t0,
                        y: edge.a.y + edge.tangent.y * t0,
                    },
                    to: Vec2 {
                        x: edge.a.x + edge.tangent.x * t1,
                        y: edge.a.y + edge.tangent.y * t1,
                    },
                    kind: SnapGuideKind::PortFlush,
                    label: format!("{} flush with board edge", port.label),
                };
                if edge.normal.x.abs() > 0.9999 {
                    let delta = edge.a.x - port.at.x;
                    if delta.abs() <= tolerance {
                        update_axis(
                            &mut plan.best_x,
                            AxisCandidate {
                                priority: AxisPriority::PortFlush,
                                delta,
                                dist: delta.abs(),
                                line,
                            },
                        );
                    }
                } else if edge.normal.y.abs() > 0.9999 {
                    let delta = edge.a.y - port.at.y;
                    if delta.abs() <= tolerance {
                        update_axis(
                            &mut plan.best_y,
                            AxisCandidate {
                                priority: AxisPriority::PortFlush,
                                delta,
                                dist: delta.abs(),
                                line,
                            },
                        );
                    }
                } else {
                    update_angled(
                        &mut plan.angled,
                        AngledCandidate {
                            is_port_flush: true,
                            normal: edge.normal,
                            delta: Vec2 {
                                x: edge.normal.x * signed_perp,
                                y: edge.normal.y * signed_perp,
                            },
                            dist: signed_perp.abs(),
                            line,
                        },
                    );
                }
            }
        }
        return;
    }

    // Non-port parts: allow bounding edges flush/parallel to straight board-outline edges.
    for edge in board_edges {
        if edge.normal.x.abs() > 0.9999 {
            let edge_min_y = edge.a.y.min(edge.b.y);
            let edge_max_y = edge.a.y.max(edge.b.y);
            if moving_bounds.max_y + tolerance >= edge_min_y
                && moving_bounds.min_y - tolerance <= edge_max_y
            {
                let ex = edge.a.x;
                let line = SnapGuideLine {
                    from: Vec2 {
                        x: ex,
                        y: edge_min_y.min(moving_bounds.min_y),
                    },
                    to: Vec2 {
                        x: ex,
                        y: edge_max_y.max(moving_bounds.max_y),
                    },
                    kind: SnapGuideKind::BoardEdge,
                    label: "Board edge".into(),
                };
                for edge_x in [moving_bounds.min_x, moving_bounds.max_x] {
                    let delta = ex - edge_x;
                    if delta.abs() <= tolerance {
                        update_axis(
                            &mut plan.best_x,
                            AxisCandidate {
                                priority: AxisPriority::BoardEdge,
                                delta,
                                dist: delta.abs(),
                                line: line.clone(),
                            },
                        );
                    }
                }
            }
        } else if edge.normal.y.abs() > 0.9999 {
            let edge_min_x = edge.a.x.min(edge.b.x);
            let edge_max_x = edge.a.x.max(edge.b.x);
            if moving_bounds.max_x + tolerance >= edge_min_x
                && moving_bounds.min_x - tolerance <= edge_max_x
            {
                let ey = edge.a.y;
                let line = SnapGuideLine {
                    from: Vec2 {
                        x: edge_min_x.min(moving_bounds.min_x),
                        y: ey,
                    },
                    to: Vec2 {
                        x: edge_max_x.max(moving_bounds.max_x),
                        y: ey,
                    },
                    kind: SnapGuideKind::BoardEdge,
                    label: "Board edge".into(),
                };
                for edge_y in [moving_bounds.min_y, moving_bounds.max_y] {
                    let delta = ey - edge_y;
                    if delta.abs() <= tolerance {
                        update_axis(
                            &mut plan.best_y,
                            AxisCandidate {
                                priority: AxisPriority::BoardEdge,
                                delta,
                                dist: delta.abs(),
                                line: line.clone(),
                            },
                        );
                    }
                }
            }
        } else if moving_poly.len() >= 2 {
            let count = moving_poly.len();
            for i in 0..count {
                let p0 = moving_poly[i];
                let p1 = moving_poly[(i + 1) % count];
                let mdx = p1.x - p0.x;
                let mdy = p1.y - p0.y;
                let mlen = mdx.hypot(mdy);
                if mlen <= 1e-6 {
                    continue;
                }
                let mdir = Vec2 {
                    x: mdx / mlen,
                    y: mdy / mlen,
                };
                if dot(mdir, edge.tangent).abs() <= 0.9999 {
                    continue;
                }
                let s0 = (p0.x - edge.a.x) * edge.tangent.x + (p0.y - edge.a.y) * edge.tangent.y;
                let s1 = (p1.x - edge.a.x) * edge.tangent.x + (p1.y - edge.a.y) * edge.tangent.y;
                if s0.max(s1) < -tolerance || s0.min(s1) > edge.len + tolerance {
                    continue;
                }
                let signed_perp =
                    (edge.a.x - p0.x) * edge.normal.x + (edge.a.y - p0.y) * edge.normal.y;
                if signed_perp.abs() > tolerance {
                    continue;
                }
                let t0 = s0.min(s1).min(0.0);
                let t1 = s0.max(s1).max(edge.len);
                update_angled(
                    &mut plan.angled,
                    AngledCandidate {
                        is_port_flush: false,
                        normal: edge.normal,
                        delta: Vec2 {
                            x: edge.normal.x * signed_perp,
                            y: edge.normal.y * signed_perp,
                        },
                        dist: signed_perp.abs(),
                        line: SnapGuideLine {
                            from: Vec2 {
                                x: edge.a.x + edge.tangent.x * t0,
                                y: edge.a.y + edge.tangent.y * t0,
                            },
                            to: Vec2 {
                                x: edge.a.x + edge.tangent.x * t1,
                                y: edge.a.y + edge.tangent.y * t1,
                            },
                            kind: SnapGuideKind::BoardEdge,
                            label: "Board edge".into(),
                        },
                    },
                );
            }
        }
    }
}

struct MovingSnapEnvelope<'a> {
    part: &'a Part,
    bounds: Bounds,
    axis_aligned: bool,
}

fn plan_alignment_and_gap(
    moving: &MovingSnapEnvelope<'_>,
    target: &Part,
    target_poly: &[Vec2],
    target_bounds: Bounds,
    tolerance: f64,
    gap: Option<f64>,
    plan: &mut SnapPlan,
) {
    let moving_bounds = moving.bounds;
    let span_y_min = moving_bounds.min_y.min(target_bounds.min_y);
    let span_y_max = moving_bounds.max_y.max(target_bounds.max_y);
    let span_x_min = moving_bounds.min_x.min(target_bounds.min_x);
    let span_x_max = moving_bounds.max_x.max(target_bounds.max_x);

    // 1D X bounding edge alignments (left/right to left/right) and center-to-center.
    for mx in [moving_bounds.min_x, moving_bounds.max_x] {
        for tx in [target_bounds.min_x, target_bounds.max_x] {
            let delta = tx - mx;
            if delta.abs() <= tolerance {
                update_axis(
                    &mut plan.best_x,
                    AxisCandidate {
                        priority: AxisPriority::Alignment,
                        delta,
                        dist: delta.abs(),
                        line: SnapGuideLine {
                            from: Vec2 {
                                x: tx,
                                y: span_y_min,
                            },
                            to: Vec2 {
                                x: tx,
                                y: span_y_max,
                            },
                            kind: SnapGuideKind::AlignmentX,
                            label: format!("{} · align X", target.reference),
                        },
                    },
                );
            }
        }
    }
    let center_dx = target.pose.at.x - moving.part.pose.at.x;
    if center_dx.abs() <= tolerance {
        update_axis(
            &mut plan.best_x,
            AxisCandidate {
                priority: AxisPriority::Alignment,
                delta: center_dx,
                dist: center_dx.abs(),
                line: SnapGuideLine {
                    from: Vec2 {
                        x: target.pose.at.x,
                        y: span_y_min,
                    },
                    to: Vec2 {
                        x: target.pose.at.x,
                        y: span_y_max,
                    },
                    kind: SnapGuideKind::AlignmentX,
                    label: format!("{} · center X", target.reference),
                },
            },
        );
    }

    // 1D Y bounding edge alignments (bottom/top to bottom/top) and center-to-center.
    for my in [moving_bounds.min_y, moving_bounds.max_y] {
        for ty in [target_bounds.min_y, target_bounds.max_y] {
            let delta = ty - my;
            if delta.abs() <= tolerance {
                update_axis(
                    &mut plan.best_y,
                    AxisCandidate {
                        priority: AxisPriority::Alignment,
                        delta,
                        dist: delta.abs(),
                        line: SnapGuideLine {
                            from: Vec2 {
                                x: span_x_min,
                                y: ty,
                            },
                            to: Vec2 {
                                x: span_x_max,
                                y: ty,
                            },
                            kind: SnapGuideKind::AlignmentY,
                            label: format!("{} · align Y", target.reference),
                        },
                    },
                );
            }
        }
    }
    let center_dy = target.pose.at.y - moving.part.pose.at.y;
    if center_dy.abs() <= tolerance {
        update_axis(
            &mut plan.best_y,
            AxisCandidate {
                priority: AxisPriority::Alignment,
                delta: center_dy,
                dist: center_dy.abs(),
                line: SnapGuideLine {
                    from: Vec2 {
                        x: span_x_min,
                        y: target.pose.at.y,
                    },
                    to: Vec2 {
                        x: span_x_max,
                        y: target.pose.at.y,
                    },
                    kind: SnapGuideKind::AlignmentY,
                    label: format!("{} · center Y", target.reference),
                },
            },
        );
    }

    // Envelope gap snapping (axis-aligned envelopes).
    let Some(gap) = gap else {
        return;
    };
    if !moving.axis_aligned || !axis_aligned(target_poly) {
        return;
    }
    if moving_bounds.max_y.min(target_bounds.max_y) > moving_bounds.min_y.max(target_bounds.min_y) {
        let y = (moving_bounds.min_y.max(target_bounds.min_y)
            + moving_bounds.max_y.min(target_bounds.max_y))
            / 2.0;
        for (from_x, to_x, gap_from_x, gap_to_x) in [
            (
                moving_bounds.min_x,
                target_bounds.max_x + gap,
                target_bounds.max_x,
                target_bounds.max_x + gap,
            ),
            (
                moving_bounds.max_x,
                target_bounds.min_x - gap,
                target_bounds.min_x - gap,
                target_bounds.min_x,
            ),
        ] {
            let delta = to_x - from_x;
            if delta.abs() <= tolerance {
                update_axis(
                    &mut plan.best_x,
                    AxisCandidate {
                        priority: AxisPriority::EnvelopeGap,
                        delta,
                        dist: delta.abs(),
                        line: SnapGuideLine {
                            from: Vec2 { x: gap_from_x, y },
                            to: Vec2 { x: gap_to_x, y },
                            kind: SnapGuideKind::EnvelopeGap,
                            label: format!("{} · envelope gap {gap:.2} mm", target.reference),
                        },
                    },
                );
            }
        }
    }
    if moving_bounds.max_x.min(target_bounds.max_x) > moving_bounds.min_x.max(target_bounds.min_x) {
        let x = (moving_bounds.min_x.max(target_bounds.min_x)
            + moving_bounds.max_x.min(target_bounds.max_x))
            / 2.0;
        for (from_y, to_y, gap_from_y, gap_to_y) in [
            (
                moving_bounds.min_y,
                target_bounds.max_y + gap,
                target_bounds.max_y,
                target_bounds.max_y + gap,
            ),
            (
                moving_bounds.max_y,
                target_bounds.min_y - gap,
                target_bounds.min_y - gap,
                target_bounds.min_y,
            ),
        ] {
            let delta = to_y - from_y;
            if delta.abs() <= tolerance {
                update_axis(
                    &mut plan.best_y,
                    AxisCandidate {
                        priority: AxisPriority::EnvelopeGap,
                        delta,
                        dist: delta.abs(),
                        line: SnapGuideLine {
                            from: Vec2 { x, y: gap_from_y },
                            to: Vec2 { x, y: gap_to_y },
                            kind: SnapGuideKind::EnvelopeGap,
                            label: format!("{} · envelope gap {gap:.2} mm", target.reference),
                        },
                    },
                );
            }
        }
    }
}

fn plan_collinear_rotated(
    moving: &Part,
    moving_poly: &[Vec2],
    target: &Part,
    target_poly: &[Vec2],
    tolerance: f64,
    plan: &mut SnapPlan,
) {
    if angle_mod_90(moving.pose.rotation).abs() <= 0.01
        || angle_mod_90(moving.pose.rotation - target.pose.rotation).abs() > 0.5
    {
        return;
    }
    let (sin, cos) = moving.pose.rotation.to_radians().sin_cos();
    let axis_u = Vec2 { x: cos, y: sin };
    let axis_v = Vec2 { x: -sin, y: cos };

    let mut consider_line = |slot: usize, normal: Vec2, dir: Vec2, anchor: Vec2, feat: Vec2| {
        let perp_delta = (anchor.x - feat.x) * normal.x + (anchor.y - feat.y) * normal.y;
        let dist = perp_delta.abs();
        if dist > tolerance {
            return;
        }
        let shift = Vec2 {
            x: normal.x * perp_delta,
            y: normal.y * perp_delta,
        };
        let mut t_min = f64::INFINITY;
        let mut t_max = f64::NEG_INFINITY;
        for &p in target_poly {
            let t = dot(p, dir);
            t_min = t_min.min(t);
            t_max = t_max.max(t);
        }
        for &p in moving_poly {
            let shifted = Vec2 {
                x: p.x + shift.x,
                y: p.y + shift.y,
            };
            let t = dot(shifted, dir);
            t_min = t_min.min(t);
            t_max = t_max.max(t);
        }
        let anchor_t = dot(anchor, dir);
        let from = Vec2 {
            x: anchor.x + dir.x * (t_min - anchor_t),
            y: anchor.y + dir.y * (t_min - anchor_t),
        };
        let to = Vec2 {
            x: anchor.x + dir.x * (t_max - anchor_t),
            y: anchor.y + dir.y * (t_max - anchor_t),
        };
        let cand = CollinearCandidate {
            normal,
            perp_delta,
            dist,
            line: SnapGuideLine {
                from,
                to,
                kind: SnapGuideKind::Collinear,
                label: format!("{} · collinear", target.reference),
            },
        };
        if plan.collinear[slot]
            .as_ref()
            .is_none_or(|current| cand.dist <= current.dist)
        {
            plan.collinear[slot] = Some(cand);
        }
    };

    // Rotated centerlines (slot 0: normal axis_u, dir axis_v; slot 1: normal axis_v, dir axis_u).
    consider_line(0, axis_u, axis_v, target.pose.at, moving.pose.at);
    consider_line(1, axis_v, axis_u, target.pose.at, moving.pose.at);

    // Rotated polygon edges.
    if target_poly.len() >= 2 {
        let count = target_poly.len();
        for i in 0..count {
            let a = target_poly[i];
            let b = target_poly[(i + 1) % count];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let len = dx.hypot(dy);
            if len <= 1e-6 {
                continue;
            }
            let e_dir = Vec2 {
                x: dx / len,
                y: dy / len,
            };
            if dot(e_dir, axis_v).abs() > 0.99 {
                for &p in moving_poly {
                    consider_line(0, axis_u, axis_v, a, p);
                }
            } else if dot(e_dir, axis_u).abs() > 0.99 {
                for &p in moving_poly {
                    consider_line(1, axis_v, axis_u, a, p);
                }
            }
        }
    }
}

fn plan_part_snap<'a>(
    document: &ProjectDoc,
    board_id: &str,
    moving: &Part,
    tolerance: f64,
    gap: Option<f64>,
    candidates: impl Iterator<Item = &'a Part>,
    board_contours: Option<&[Contour]>,
) -> SnapPlan {
    let mut plan = SnapPlan::default();
    // Board contours and the canvas live in evaluated board space, while gestures move
    // stored half-frame poses. Plan on evaluated parts: the moving part shifts by its
    // half offset (anchors would discard the dragged pose) and candidates take their full
    // evaluated pose. Snap deltas are translation-only, so they apply to stored poses as is.
    let index = EvaluatedPartIndex::build(document);
    let moving = match index.part_half_offset(&moving.id) {
        Some(offset) => Cow::Owned(Part {
            pose: Pose2 {
                at: Vec2 {
                    x: moving.pose.at.x + offset.x,
                    y: moving.pose.at.y + offset.y,
                },
                rotation: moving.pose.rotation,
            },
            ..moving.clone()
        }),
        None => Cow::Borrowed(moving),
    };
    let moving: &Part = &moving;
    let board_contours =
        board_contours.filter(|_| !outline_follows_part(document, board_id, &moving.id));
    let moving_poly = selection_outline(std::slice::from_ref(moving), &document.definitions);
    if moving_poly.is_empty() || tolerance < 0.0 {
        return plan;
    }
    let Some(moving_bounds) = bounds(&moving_poly) else {
        return plan;
    };
    let moving_axis_aligned = axis_aligned(&moving_poly);
    let moving_landmarks = landmarks(&moving_poly, moving.pose.at);
    let moving_def = document
        .definitions
        .iter()
        .find(|definition| definition.id == moving.definition_id);
    let ports = resolved_world_ports(moving, moving_def);
    let board_edges = collect_board_edges(board_contours);

    plan_port_and_board_edges(
        &ports,
        &moving_poly,
        moving_bounds,
        &board_edges,
        tolerance,
        &mut plan,
    );

    let moving_envelope = MovingSnapEnvelope {
        part: moving,
        bounds: moving_bounds,
        axis_aligned: moving_axis_aligned,
    };

    let mut point_dist_sq = tolerance * tolerance;
    for target in candidates {
        if target.id == moving.id {
            continue;
        }
        let target = index.evaluated_part(target);
        let target: &Part = &target;
        let target_poly = selection_outline(std::slice::from_ref(target), &document.definitions);
        let Some(target_bounds) = bounds(&target_poly) else {
            continue;
        };

        plan_alignment_and_gap(
            &moving_envelope,
            target,
            &target_poly,
            target_bounds,
            tolerance,
            gap,
            &mut plan,
        );
        plan_collinear_rotated(
            moving,
            &moving_poly,
            target,
            &target_poly,
            tolerance,
            &mut plan,
        );

        let target_landmarks = landmarks(&target_poly, target.pose.at);
        for &from in &moving_landmarks {
            for &to in &target_landmarks {
                let dx = to.x - from.x;
                let dy = to.y - from.y;
                let d_sq = dx * dx + dy * dy;
                if d_sq <= point_dist_sq {
                    point_dist_sq = d_sq;
                    plan.point = Some(PointCandidate {
                        delta: Vec2 { x: dx, y: dy },
                        dist: d_sq.sqrt(),
                        line: SnapGuideLine {
                            from,
                            to,
                            kind: SnapGuideKind::Point,
                            label: format!("{} · corner / midpoint / center", target.reference),
                        },
                    });
                }
            }
        }
    }

    plan
}

fn board_candidates<'a>(document: &'a ProjectDoc, board_id: &str) -> Option<Vec<&'a Part>> {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return document
            .boards
            .is_empty()
            .then(|| document.parts.iter().collect());
    };
    if document.boards.len() == 1 && board.part_ids.is_empty() {
        // Legacy single-board documents may omit the part index entirely.
        return Some(document.parts.iter().collect());
    }
    let part_ids: HashSet<_> = board.part_ids.iter().map(String::as_str).collect();
    Some(
        document
            .parts
            .iter()
            .filter(|part| part_ids.contains(part.id.as_str()))
            .collect(),
    )
}

/// Snap against only parts owned by the selected board.
pub fn snap_part_in_board(
    document: &ProjectDoc,
    board_id: &str,
    moving: &Part,
    tolerance: f64,
    gap: Option<f64>,
) -> Option<SnapGuide> {
    snap_part_in_board_with_contours(document, board_id, moving, tolerance, gap, None)
}

/// Snap against parts owned by the selected board and optional board outline contours.
pub fn snap_part_in_board_with_contours(
    document: &ProjectDoc,
    board_id: &str,
    moving: &Part,
    tolerance: f64,
    gap: Option<f64>,
    board_contours: Option<&[Contour]>,
) -> Option<SnapGuide> {
    let candidates = board_candidates(document, board_id)?;
    let plan = plan_part_snap(
        document,
        board_id,
        moving,
        tolerance,
        gap,
        candidates.into_iter(),
        board_contours,
    );
    resolve_single_shot_plan(
        moving.pose.at,
        tolerance,
        plan,
        angle_mod_90(moving.pose.rotation).abs() > 0.01,
    )
}

fn resolve_single_shot_plan(
    origin_at: Vec2,
    tolerance: f64,
    plan: SnapPlan,
    is_non_axis_rotated: bool,
) -> Option<SnapGuide> {
    let has_port_axis = plan
        .best_x
        .as_ref()
        .is_some_and(|c| c.priority == AxisPriority::PortFlush)
        || plan
            .best_y
            .as_ref()
            .is_some_and(|c| c.priority == AxisPriority::PortFlush);
    let has_port_angled = plan.angled.as_ref().is_some_and(|c| c.is_port_flush);

    if has_port_axis || has_port_angled {
        let axis_port_dist = [plan.best_x.as_ref(), plan.best_y.as_ref()]
            .into_iter()
            .flatten()
            .filter(|c| c.priority == AxisPriority::PortFlush)
            .map(|c| c.dist)
            .min_by(f64::total_cmp);
        if let Some(angled) = &plan.angled
            && angled.is_port_flush
            && axis_port_dist.is_none_or(|d| angled.dist < d)
        {
            let at = Vec2 {
                x: origin_at.x + angled.delta.x,
                y: origin_at.y + angled.delta.y,
            };
            return Some(make_snap_guide(at, vec![angled.line.clone()]));
        }
        return combine_axes_within_tolerance(origin_at, tolerance, plan.best_x, plan.best_y);
    }

    let has_gap = plan
        .best_x
        .as_ref()
        .is_some_and(|c| c.priority == AxisPriority::EnvelopeGap)
        || plan
            .best_y
            .as_ref()
            .is_some_and(|c| c.priority == AxisPriority::EnvelopeGap);
    if has_gap {
        return combine_axes_within_tolerance(origin_at, tolerance, plan.best_x, plan.best_y);
    }

    if is_non_axis_rotated && (plan.collinear[0].is_some() || plan.collinear[1].is_some()) {
        let (dx, dy, lines) = resolve_collinear_delta(&plan.collinear, tolerance);
        if !lines.is_empty() {
            let at = Vec2 {
                x: origin_at.x + dx,
                y: origin_at.y + dy,
            };
            return Some(make_snap_guide(at, lines));
        }
    }

    if let Some(angled) = &plan.angled {
        let axes_guide = combine_axes_within_tolerance(
            origin_at,
            tolerance,
            plan.best_x.clone(),
            plan.best_y.clone(),
        );
        let axes_dist = axes_guide
            .as_ref()
            .map(|g| (g.at.x - origin_at.x).hypot(g.at.y - origin_at.y));
        if axes_dist.is_none_or(|d| angled.dist < d) {
            let at = Vec2 {
                x: origin_at.x + angled.delta.x,
                y: origin_at.y + angled.delta.y,
            };
            return Some(make_snap_guide(at, vec![angled.line.clone()]));
        }
    }

    let axes_guide = combine_axes_within_tolerance(origin_at, tolerance, plan.best_x, plan.best_y);
    match (&plan.point, axes_guide) {
        (Some(point), Some(axes)) => {
            let axes_dist = (axes.at.x - origin_at.x).hypot(axes.at.y - origin_at.y);
            if point.dist < axes_dist - 1e-6 {
                let at = Vec2 {
                    x: origin_at.x + point.delta.x,
                    y: origin_at.y + point.delta.y,
                };
                Some(make_snap_guide(at, vec![point.line.clone()]))
            } else {
                Some(axes)
            }
        }
        (Some(point), None) => {
            let at = Vec2 {
                x: origin_at.x + point.delta.x,
                y: origin_at.y + point.delta.y,
            };
            Some(make_snap_guide(at, vec![point.line.clone()]))
        }
        (None, Some(axes)) => Some(axes),
        (None, None) => None,
    }
}

fn resolve_collinear_delta(
    collinear: &[Option<CollinearCandidate>; 2],
    tolerance: f64,
) -> (f64, f64, Vec<SnapGuideLine>) {
    match (&collinear[0], &collinear[1]) {
        (Some(c0), Some(c1)) => {
            let dx = c0.normal.x * c0.perp_delta + c1.normal.x * c1.perp_delta;
            let dy = c0.normal.y * c0.perp_delta + c1.normal.y * c1.perp_delta;
            if dx.hypot(dy) <= tolerance {
                (dx, dy, vec![c0.line.clone(), c1.line.clone()])
            } else if c0.dist <= c1.dist {
                (
                    c0.normal.x * c0.perp_delta,
                    c0.normal.y * c0.perp_delta,
                    vec![c0.line.clone()],
                )
            } else {
                (
                    c1.normal.x * c1.perp_delta,
                    c1.normal.y * c1.perp_delta,
                    vec![c1.line.clone()],
                )
            }
        }
        (Some(c0), None) => (
            c0.normal.x * c0.perp_delta,
            c0.normal.y * c0.perp_delta,
            vec![c0.line.clone()],
        ),
        (None, Some(c1)) => (
            c1.normal.x * c1.perp_delta,
            c1.normal.y * c1.perp_delta,
            vec![c1.line.clone()],
        ),
        (None, None) => (0.0, 0.0, Vec::new()),
    }
}

fn combine_axes_within_tolerance(
    origin_at: Vec2,
    tolerance: f64,
    best_x: Option<AxisCandidate>,
    best_y: Option<AxisCandidate>,
) -> Option<SnapGuide> {
    match (best_x, best_y) {
        (Some(cx), Some(cy)) => {
            if cx.delta.hypot(cy.delta) <= tolerance {
                let at = Vec2 {
                    x: origin_at.x + cx.delta,
                    y: origin_at.y + cy.delta,
                };
                Some(make_snap_guide(at, vec![cx.line, cy.line]))
            } else if cx.priority < cy.priority
                || (cx.priority == cy.priority && cx.dist <= cy.dist)
            {
                let at = Vec2 {
                    x: origin_at.x + cx.delta,
                    y: origin_at.y,
                };
                Some(make_snap_guide(at, vec![cx.line]))
            } else {
                let at = Vec2 {
                    x: origin_at.x,
                    y: origin_at.y + cy.delta,
                };
                Some(make_snap_guide(at, vec![cy.line]))
            }
        }
        (Some(cx), None) => {
            let at = Vec2 {
                x: origin_at.x + cx.delta,
                y: origin_at.y,
            };
            Some(make_snap_guide(at, vec![cx.line]))
        }
        (None, Some(cy)) => {
            let at = Vec2 {
                x: origin_at.x,
                y: origin_at.y + cy.delta,
            };
            Some(make_snap_guide(at, vec![cy.line]))
        }
        (None, None) => None,
    }
}

/// Options captured at gesture start and updated only for the live Alt modifier.
pub struct DragSnapOptions<'a> {
    pub board_id: &'a str,
    pub pitch: Vec2,
    pub fraction: f64,
    pub geometry_snap: bool,
    pub gap: Option<f64>,
    pub targets: &'a [String],
    pub alt: bool,
    pub pixels_per_world: Option<f64>,
    pub state: &'a mut MagneticSnapState,
}

/// Apply Layout's drag-relative grid and magnetic geometry snapping to a pointer sample.
pub fn normalize_drag(
    document: &ProjectDoc,
    start: &[Position],
    raw: Vec<Position>,
    options: DragSnapOptions<'_>,
) -> (Vec<Position>, Option<SnapGuide>) {
    normalize_drag_with_contours(document, start, raw, options, None)
}

/// Apply drag-relative grid and magnetic geometry snapping with optional board outline contours.
pub fn normalize_drag_with_contours(
    document: &ProjectDoc,
    start: &[Position],
    raw: Vec<Position>,
    options: DragSnapOptions<'_>,
    board_contours: Option<&[Contour]>,
) -> (Vec<Position>, Option<SnapGuide>) {
    if options.alt {
        options.state.clear();
        return (raw, None);
    }

    let Some(pixels_per_world) = options.pixels_per_world else {
        options.state.clear();
        return normalize_drag_stepped(document, start, raw, options, board_contours);
    };
    if !pixels_per_world.is_finite() || pixels_per_world <= 0.0 {
        options.state.clear();
        return (raw, None);
    }

    let DragSnapOptions {
        board_id,
        pitch,
        fraction,
        geometry_snap,
        gap,
        targets,
        state,
        ..
    } = options;

    let selected_id = targets.first();
    let selected_position = selected_id
        .and_then(|id| raw.iter().find(|position| &position.id == id))
        .or_else(|| raw.first());
    let Some(selected_position) = selected_position else {
        state.clear();
        return (raw, None);
    };
    let Some(origin) = start
        .iter()
        .find(|origin| origin.id == selected_position.id)
    else {
        state.clear();
        return (raw, None);
    };
    let raw_delta = Vec2 {
        x: selected_position.at.x - origin.at.x,
        y: selected_position.at.y - origin.at.y,
    };
    if !raw_delta.x.is_finite() || !raw_delta.y.is_finite() {
        state.clear();
        return (raw, None);
    }
    let grid = grid_delta(raw_delta, pitch, fraction);

    let (delta, guide) = if geometry_snap
        && targets.len() == 1
        && let Some(original) = document
            .parts
            .iter()
            .find(|part| part.id == selected_position.id)
        && let Some(candidates) = board_candidates(document, board_id)
    {
        let moving = Part {
            pose: Pose2 {
                at: selected_position.at,
                ..original.pose
            },
            ..original.clone()
        };
        let plan = plan_part_snap(
            document,
            board_id,
            &moving,
            SNAP_PULL_RADIUS_PX / pixels_per_world,
            gap,
            candidates.into_iter(),
            board_contours,
        );
        resolve_drag_snap(
            origin.at,
            raw_delta,
            grid,
            plan,
            angle_mod_90(moving.pose.rotation).abs() > 0.01,
            pixels_per_world,
            state,
        )
    } else {
        state.latched = None;
        state.collinear = [None, None];
        state.angled = None;
        state.x.clear_geometry();
        state.y.clear_geometry();
        let (dx, _) = magnetic_snap_axis(
            raw_delta.x,
            None,
            grid.map(|g| g.x),
            pixels_per_world,
            &mut state.x,
        );
        let (dy, _) = magnetic_snap_axis(
            raw_delta.y,
            None,
            grid.map(|g| g.y),
            pixels_per_world,
            &mut state.y,
        );
        (Vec2 { x: dx, y: dy }, None)
    };

    let positions = apply_delta(start, raw, delta);
    (positions, guide)
}

fn grid_delta(raw_delta: Vec2, pitch: Vec2, fraction: f64) -> Option<Vec2> {
    (fraction != 0.0).then(|| {
        let sx = (if fraction < 0.0 {
            -fraction
        } else {
            pitch.x * fraction
        })
        .max(0.001);
        let sy = (if fraction < 0.0 {
            -fraction
        } else {
            pitch.y * fraction
        })
        .max(0.001);
        Vec2 {
            x: (raw_delta.x / sx).round() * sx,
            y: (raw_delta.y / sy).round() * sy,
        }
    })
}

fn apply_delta(start: &[Position], raw: Vec<Position>, delta: Vec2) -> Vec<Position> {
    raw.into_iter()
        .map(|mut position| {
            if let Some(origin) = start.iter().find(|origin| origin.id == position.id) {
                position.at.x = origin.at.x + delta.x;
                position.at.y = origin.at.y + delta.y;
            }
            position
        })
        .collect()
}

fn resolve_drag_snap(
    origin_at: Vec2,
    raw_delta: Vec2,
    grid: Option<Vec2>,
    plan: SnapPlan,
    is_non_axis_rotated: bool,
    pixels_per_world: f64,
    state: &mut MagneticSnapState,
) -> (Vec2, Option<SnapGuide>) {
    let has_port_axis = plan
        .best_x
        .as_ref()
        .is_some_and(|c| c.priority == AxisPriority::PortFlush)
        || plan
            .best_y
            .as_ref()
            .is_some_and(|c| c.priority == AxisPriority::PortFlush);
    let has_port_angled = plan.angled.as_ref().is_some_and(|c| c.is_port_flush);

    // 1. Existing 2D coupled `Point` latch; any port-flush candidate overrides it.
    if let Some(latched) = state.latched.take() {
        let still_latched = screen_distance(raw_delta, latched.target.at, pixels_per_world)
            <= SNAP_RELEASE_RADIUS_PX;
        if still_latched && !has_port_axis && !has_port_angled {
            let result = (latched.target.at, latched.target.guide.clone());
            state.latched = Some(latched);
            return result;
        }
    }

    // 1b. Existing angled `PortFlush` / `BoardEdge` line latch: slide along the edge and
    //     hold the perpendicular offset until the release radius. Only a port-flush
    //     candidate preempts a plain board-edge latch.
    if let Some(active) = state.angled.take() {
        let normal = active.edge.normal;
        let perp_err = active.edge.anchor_delta - dot(raw_delta, normal);
        let port_preempts = !active.port_flush && (has_port_axis || has_port_angled);
        if perp_err.abs() * pixels_per_world <= SNAP_RELEASE_RADIUS_PX && !port_preempts {
            let line = plan
                .angled
                .as_ref()
                .filter(|c| {
                    c.is_port_flush == active.port_flush
                        && dot(c.normal, normal) > 0.9999
                        && (dot(raw_delta, normal) + dot(c.delta, normal)
                            - active.edge.anchor_delta)
                            .abs()
                            < 1e-6
                })
                .map_or_else(|| active.edge.line.clone(), |c| c.line.clone());
            let delta = Vec2 {
                x: raw_delta.x + normal.x * perp_err,
                y: raw_delta.y + normal.y * perp_err,
            };
            state.clear_axes();
            state.angled = Some(LatchedAngled {
                edge: LatchedCollinear {
                    normal,
                    anchor_delta: active.edge.anchor_delta,
                    line: line.clone(),
                },
                port_flush: active.port_flush,
            });
            let guide_at = Vec2 {
                x: origin_at.x + delta.x,
                y: origin_at.y + delta.y,
            };
            return (delta, Some(make_snap_guide(guide_at, vec![line])));
        }
    }

    // 2. Angled `PortFlush` or `BoardEdge` (non-axis-aligned board edge).
    if let Some(angled) = &plan.angled {
        let axis_port_dist = [plan.best_x.as_ref(), plan.best_y.as_ref()]
            .into_iter()
            .flatten()
            .filter(|c| c.priority == AxisPriority::PortFlush)
            .map(|c| c.dist)
            .min_by(f64::total_cmp);
        let angled_wins = if angled.is_port_flush {
            axis_port_dist.is_none_or(|d| angled.dist < d)
        } else {
            !has_port_axis && plan.best_x.is_none() && plan.best_y.is_none()
        };
        if angled_wins {
            let dist_px = angled.dist * pixels_per_world;
            state.clear_axes();
            let weight = if dist_px <= SNAP_CAPTURE_RADIUS_PX {
                state.angled = Some(LatchedAngled {
                    edge: LatchedCollinear {
                        normal: angled.normal,
                        anchor_delta: dot(raw_delta, angled.normal)
                            + dot(angled.delta, angled.normal),
                        line: angled.line.clone(),
                    },
                    port_flush: angled.is_port_flush,
                });
                1.0
            } else {
                smoothstep_pull_weight(dist_px)
            };
            let guide_at = Vec2 {
                x: origin_at.x + raw_delta.x + angled.delta.x,
                y: origin_at.y + raw_delta.y + angled.delta.y,
            };
            return (
                Vec2 {
                    x: raw_delta.x + angled.delta.x * weight,
                    y: raw_delta.y + angled.delta.y * weight,
                },
                Some(make_snap_guide(guide_at, vec![angled.line.clone()])),
            );
        }
    }

    // 3. Rotated collinear alignment (sliding along rotated axes with perpendicular hysteresis).
    let has_gap = plan
        .best_x
        .as_ref()
        .is_some_and(|c| c.priority == AxisPriority::EnvelopeGap)
        || plan
            .best_y
            .as_ref()
            .is_some_and(|c| c.priority == AxisPriority::EnvelopeGap);
    if !has_port_axis
        && !has_gap
        && (state.collinear.iter().any(Option::is_some)
            || (is_non_axis_rotated
                && (plan.collinear[0].is_some() || plan.collinear[1].is_some())))
    {
        if let Some((delta, lines)) = resolve_collinear_drag(
            raw_delta,
            &plan.collinear,
            pixels_per_world,
            &mut state.collinear,
        ) {
            state.x.clear();
            state.y.clear();
            let guide_at = Vec2 {
                x: origin_at.x + delta.x,
                y: origin_at.y + delta.y,
            };
            return (delta, Some(make_snap_guide(guide_at, lines)));
        }
    } else {
        state.collinear = [None, None];
    }

    // 4. Coupled 2D `Point` snap when strictly closer than independent X/Y and not fighting
    //    active axis latches, `PortFlush`, or `EnvelopeGap`.
    let x_geometry_latched = state
        .x
        .latched
        .as_ref()
        .is_some_and(|l| l.source == SnapSource::Geometry);
    let y_geometry_latched = state
        .y
        .latched
        .as_ref()
        .is_some_and(|l| l.source == SnapSource::Geometry);
    if !has_port_axis
        && !has_gap
        && !x_geometry_latched
        && !y_geometry_latched
        && let Some(point) = &plan.point
    {
        let axes_dist = match (&plan.best_x, &plan.best_y) {
            (Some(cx), Some(cy)) => Some(cx.dist.hypot(cy.dist)),
            (Some(cx), None) => Some(cx.dist),
            (None, Some(cy)) => Some(cy.dist),
            (None, None) => None,
        };
        if axes_dist.is_none_or(|d| point.dist < d - 1e-6) {
            let target_at = Vec2 {
                x: raw_delta.x + point.delta.x,
                y: raw_delta.y + point.delta.y,
            };
            let guide_at = Vec2 {
                x: origin_at.x + target_at.x,
                y: origin_at.y + target_at.y,
            };
            state.clear_axes();
            return magnetic_snap(
                raw_delta,
                Some(MagneticSnapTarget {
                    at: target_at,
                    guide: Some(make_snap_guide(guide_at, vec![point.line.clone()])),
                }),
                grid,
                pixels_per_world,
                state,
            );
        }
    }

    // 5. Independent 1D X and Y snapping (each axis attracts, captures, and releases independently).
    let target_x = plan.best_x.map(|c| AxisSnapTarget {
        target_delta: raw_delta.x + c.delta,
        line: Some(c.line),
    });
    let target_y = plan.best_y.map(|c| AxisSnapTarget {
        target_delta: raw_delta.y + c.delta,
        line: Some(c.line),
    });
    let guide_x_target = target_x.as_ref().map(|t| t.target_delta);
    let guide_y_target = target_y.as_ref().map(|t| t.target_delta);

    let (dx, line_x) = magnetic_snap_axis(
        raw_delta.x,
        target_x,
        grid.map(|g| g.x),
        pixels_per_world,
        &mut state.x,
    );
    let (dy, line_y) = magnetic_snap_axis(
        raw_delta.y,
        target_y,
        grid.map(|g| g.y),
        pixels_per_world,
        &mut state.y,
    );

    let lines: Vec<SnapGuideLine> = [line_x, line_y].into_iter().flatten().collect();
    let guide = (!lines.is_empty()).then(|| {
        let guide_at = Vec2 {
            x: origin_at.x + guide_x_target.unwrap_or(dx),
            y: origin_at.y + guide_y_target.unwrap_or(dy),
        };
        make_snap_guide(guide_at, lines)
    });
    (Vec2 { x: dx, y: dy }, guide)
}

fn resolve_collinear_drag(
    raw_delta: Vec2,
    candidates: &[Option<CollinearCandidate>; 2],
    pixels_per_world: f64,
    latched: &mut [Option<LatchedCollinear>; 2],
) -> Option<(Vec2, Vec<SnapGuideLine>)> {
    let mut delta = raw_delta;
    let mut lines = Vec::new();
    for slot in 0..2 {
        let cand = candidates[slot].as_ref();
        if let Some(active) = latched[slot].take() {
            let perp_err = active.anchor_delta - dot(raw_delta, active.normal);
            if perp_err.abs() * pixels_per_world <= SNAP_RELEASE_RADIUS_PX {
                let updated_line = cand
                    .filter(|c| {
                        (dot(raw_delta, c.normal) + c.perp_delta - active.anchor_delta).abs() < 1e-6
                    })
                    .map_or_else(|| active.line.clone(), |c| c.line.clone());
                delta.x += active.normal.x * perp_err;
                delta.y += active.normal.y * perp_err;
                lines.push(updated_line.clone());
                latched[slot] = Some(LatchedCollinear {
                    normal: active.normal,
                    anchor_delta: active.anchor_delta,
                    line: updated_line,
                });
                continue;
            }
        }
        if let Some(c) = cand {
            let dist_px = c.dist * pixels_per_world;
            if dist_px <= SNAP_PULL_RADIUS_PX {
                let anchor_delta = dot(raw_delta, c.normal) + c.perp_delta;
                if dist_px <= SNAP_CAPTURE_RADIUS_PX {
                    delta.x += c.normal.x * c.perp_delta;
                    delta.y += c.normal.y * c.perp_delta;
                    latched[slot] = Some(LatchedCollinear {
                        normal: c.normal,
                        anchor_delta,
                        line: c.line.clone(),
                    });
                } else {
                    let weight = smoothstep_pull_weight(dist_px);
                    delta.x += c.normal.x * c.perp_delta * weight;
                    delta.y += c.normal.y * c.perp_delta * weight;
                }
                lines.push(c.line.clone());
            }
        }
    }
    (!lines.is_empty()).then_some((delta, lines))
}

fn normalize_drag_stepped(
    document: &ProjectDoc,
    start: &[Position],
    raw: Vec<Position>,
    options: DragSnapOptions<'_>,
    board_contours: Option<&[Contour]>,
) -> (Vec<Position>, Option<SnapGuide>) {
    let DragSnapOptions {
        board_id,
        pitch,
        fraction,
        geometry_snap,
        gap,
        targets,
        ..
    } = options;
    let mut positions = raw
        .into_iter()
        .map(|mut position| {
            if let Some(origin) = start.iter().find(|origin| origin.id == position.id)
                && fraction != 0.0
            {
                let sx = (if fraction < 0.0 {
                    -fraction
                } else {
                    pitch.x * fraction
                })
                .max(0.001);
                let sy = (if fraction < 0.0 {
                    -fraction
                } else {
                    pitch.y * fraction
                })
                .max(0.001);
                position.at.x = origin.at.x + ((position.at.x - origin.at.x) / sx).round() * sx;
                position.at.y = origin.at.y + ((position.at.y - origin.at.y) / sy).round() * sy;
            }
            position
        })
        .collect::<Vec<_>>();
    let mut guide = None;
    if geometry_snap
        && targets.len() == 1
        && let Some(position) = positions
            .iter_mut()
            .find(|position| position.id == targets[0])
        && let Some(original) = document.parts.iter().find(|part| part.id == position.id)
    {
        let moving = Part {
            pose: Pose2 {
                at: position.at,
                ..original.pose
            },
            ..original.clone()
        };
        guide =
            snap_part_in_board_with_contours(document, board_id, &moving, 2.0, gap, board_contours);
        if let Some(snap) = &guide {
            position.at = snap.at;
        }
    }
    (positions, guide)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rect_courtyard(w: f64, h: f64) -> Vec<Vec2> {
        vec![
            Vec2 {
                x: -w / 2.0,
                y: -h / 2.0,
            },
            Vec2 {
                x: w / 2.0,
                y: -h / 2.0,
            },
            Vec2 {
                x: w / 2.0,
                y: h / 2.0,
            },
            Vec2 {
                x: -w / 2.0,
                y: h / 2.0,
            },
        ]
    }

    fn make_part(id: &str, def_id: &str, x: f64, y: f64, rotation: f64, side: Side) -> Part {
        serde_json::from_value(json!({
            "id": id,
            "definitionId": def_id,
            "reference": id,
            "pose": { "at": { "x": x, "y": y }, "rotation": rotation },
            "side": side,
        }))
        .unwrap()
    }

    fn make_switch_def(id: &str, w: f64, h: f64) -> PartDefinition {
        serde_json::from_value(json!({
            "id": id,
            "name": id,
            "kind": "switch",
            "courtyard": [],
            "pads": [],
            "keycap": { "x": w, "y": h },
        }))
        .unwrap()
    }

    fn make_doc(definitions: Vec<PartDefinition>, parts: Vec<Part>) -> ProjectDoc {
        let mut doc = ProjectDoc::empty("snap-unit", "Snap Unit");
        let part_ids = parts.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        doc.definitions = definitions;
        doc.parts = parts;
        doc.boards.push(
            serde_json::from_value(json!({
                "id": "main",
                "name": "Main",
                "outlineIds": [],
                "partIds": part_ids,
                "netIds": [],
                "thickness": 1.6,
            }))
            .unwrap(),
        );
        doc
    }

    fn drag_sample(
        doc: &ProjectDoc,
        id: &str,
        start_at: Vec2,
        raw_at: Vec2,
        alt: bool,
        state: &mut MagneticSnapState,
        contours: Option<&[Contour]>,
    ) -> (Vec2, Option<SnapGuide>) {
        let start = vec![Position {
            id: id.into(),
            at: start_at,
        }];
        let raw = vec![Position {
            id: id.into(),
            at: raw_at,
        }];
        let targets = [id.to_string()];
        let (positions, guide) = normalize_drag_with_contours(
            doc,
            &start,
            raw,
            DragSnapOptions {
                board_id: "main",
                pitch: Vec2 { x: 19.05, y: 19.05 },
                fraction: 0.0,
                geometry_snap: true,
                gap: None,
                targets: &targets,
                alt,
                pixels_per_world: Some(1.0),
                state,
            },
            contours,
        );
        (positions[0].at, guide)
    }

    #[test]
    fn independent_x_and_y_collinear_snapping_allows_sliding_along_guide() {
        let doc = make_doc(
            vec![make_switch_def("sw", 18.0, 18.0)],
            vec![
                make_part("moving", "sw", 0.0, 0.0, 0.0, Side::Front),
                make_part("anchor", "sw", 30.0, 40.0, 0.0, Side::Front),
            ],
        );
        let mut state = MagneticSnapState::default();

        // X aligns to anchor center (30.0) while Y slides freely far away (-40.0 -> -60.0).
        let (p1, g1) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 28.0, y: -40.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p1, Vec2 { x: 30.0, y: -40.0 });
        let g1 = g1.expect("X guide should be emitted");
        assert_eq!(g1.lines.len(), 1);
        assert_eq!(g1.lines[0].kind, SnapGuideKind::AlignmentX);
        assert_eq!(g1.lines[0].from.x, 30.0);
        assert_eq!(g1.lines[0].to.x, 30.0);

        let (p2, g2) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 31.0, y: -65.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p2, Vec2 { x: 30.0, y: -65.0 });
        let g2 = g2.expect("X guide should stay latched while sliding in Y");
        assert_eq!(g2.lines[0].kind, SnapGuideKind::AlignmentX);
        assert!(g2.lines[0].from.y <= -74.0);

        // Now test Y-only alignment while sliding freely in X.
        state.clear();
        let (p3, g3) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: -45.0, y: 41.5 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p3, Vec2 { x: -45.0, y: 40.0 });
        let g3 = g3.expect("Y guide should be emitted");
        assert_eq!(g3.lines.len(), 1);
        assert_eq!(g3.lines[0].kind, SnapGuideKind::AlignmentY);
        assert_eq!(g3.lines[0].from.y, 40.0);
        assert_eq!(g3.lines[0].to.y, 40.0);

        let (p4, _) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: -80.0, y: 39.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p4, Vec2 { x: -80.0, y: 40.0 });
    }

    #[test]
    fn dual_axis_simultaneous_snapping_emits_two_guide_lines() {
        let doc = make_doc(
            vec![make_switch_def("sw", 18.0, 18.0)],
            vec![
                make_part("moving", "sw", 0.0, 0.0, 0.0, Side::Front),
                make_part("x_ref", "sw", 30.0, 100.0, 0.0, Side::Front),
                make_part("y_ref", "sw", -100.0, 40.0, 0.0, Side::Front),
            ],
        );
        let mut state = MagneticSnapState::default();
        let (pos, guide) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 28.5, y: 41.2 },
            false,
            &mut state,
            None,
        );
        assert_eq!(pos, Vec2 { x: 30.0, y: 40.0 });
        let guide = guide.expect("dual-axis guide should be emitted");
        assert_eq!(guide.lines.len(), 2);
        assert_eq!(guide.lines[0].kind, SnapGuideKind::AlignmentX);
        assert_eq!(guide.lines[1].kind, SnapGuideKind::AlignmentY);
        assert!(guide.label.contains("x_ref"));
        assert!(guide.label.contains("y_ref"));
    }

    #[test]
    fn rotated_collinear_snapping_projects_and_slides_along_shared_angle() {
        let doc = make_doc(
            vec![make_switch_def("sw", 18.0, 18.0)],
            vec![
                make_part("moving", "sw", 0.0, 0.0, 30.0, Side::Front),
                make_part("rot_ref", "sw", 0.0, 0.0, 120.0, Side::Front),
            ],
        );
        let theta = 30.0_f64.to_radians();
        let dir = Vec2 {
            x: theta.cos(),
            y: theta.sin(),
        };
        let normal = Vec2 {
            x: -theta.sin(),
            y: theta.cos(),
        };

        // 40mm along the 30-deg centerline, 1.5mm off perpendicular.
        let mut state = MagneticSnapState::default();
        let raw_1 = Vec2 {
            x: dir.x * 40.0 + normal.x * 1.5,
            y: dir.y * 40.0 + normal.y * 1.5,
        };
        let (p1, g1) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            raw_1,
            false,
            &mut state,
            None,
        );
        assert!((p1.x - dir.x * 40.0).abs() < 1e-9);
        assert!((p1.y - dir.y * 40.0).abs() < 1e-9);
        let g1 = g1.expect("collinear guide expected");
        assert!(g1.lines.iter().all(|l| l.kind == SnapGuideKind::Collinear));

        // Slide further along the 30-deg axis (60mm) with 2mm perpendicular drift (still latched).
        let raw_2 = Vec2 {
            x: dir.x * 60.0 + normal.x * 2.0,
            y: dir.y * 60.0 + normal.y * 2.0,
        };
        let (p2, g2) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            raw_2,
            false,
            &mut state,
            None,
        );
        assert!((p2.x - dir.x * 60.0).abs() < 1e-9);
        assert!((p2.y - dir.y * 60.0).abs() < 1e-9);
        assert!(g2.is_some());
    }

    #[test]
    fn port_flush_snapping_aligns_usb_c_and_side_switch_to_board_edges() {
        let mcu_def: PartDefinition = serde_json::from_value(json!({
            "id": "mcu",
            "name": "nice!nano",
            "kind": "controller",
            "courtyard": rect_courtyard(18.0, 34.0),
            "pads": [],
            "generator": {
                "source": "ceoloide/mcu_nice_nano",
                "version": "bundled-1",
                "parameters": {}
            }
        }))
        .unwrap();
        let switch_def: PartDefinition = serde_json::from_value(json!({
            "id": "pwr",
            "name": "Power Switch",
            "kind": "passive",
            "courtyard": rect_courtyard(6.0, 8.8),
            "pads": [],
            "portInterfaces": [{
                "id": "power-switch",
                "label": "Power switch",
                "at": { "x": 2.845, "y": 0.0 },
                "out": { "x": 1.0, "y": 0.0 },
                "width": 7.0,
                "zBottom": 0.0,
                "height": 2.5,
                "cornerRadius": 0.5
            }]
        }))
        .unwrap();

        let board_contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 0.0 },
                Vec2 { x: 100.0, y: 60.0 },
                Vec2 { x: 0.0, y: 60.0 },
            ],
        }];

        let doc = make_doc(
            vec![mcu_def, switch_def],
            vec![
                make_part("mcu1", "mcu", 50.0, 40.0, 0.0, Side::Front),
                make_part("pwr1", "pwr", 95.0, 30.0, 0.0, Side::Front),
                make_part("pwr_back", "pwr", 5.0, 30.0, 0.0, Side::Back),
            ],
        );

        // MCU USB-C (registry fallback: at.y = 18.034, out = (0, 1)) near top board edge y = 60.0.
        let mut moving_mcu = doc.parts[0].clone();
        moving_mcu.pose.at = Vec2 { x: 50.0, y: 40.0 };
        let snap_mcu = snap_part_in_board_with_contours(
            &doc,
            "main",
            &moving_mcu,
            4.0,
            None,
            Some(&board_contours),
        )
        .expect("USB-C port should snap flush to top board edge");
        assert!((snap_mcu.at.y - (60.0 - 18.034)).abs() < 1e-6);
        assert_eq!(snap_mcu.lines[0].kind, SnapGuideKind::PortFlush);
        assert!(snap_mcu.label.contains("USB-C flush with board edge"));

        // Front-side power switch (at.x = 2.845, out = (1, 0)) near right edge x = 100.0.
        let mut moving_pwr = doc.parts[1].clone();
        moving_pwr.pose.at = Vec2 { x: 95.5, y: 30.0 };
        let snap_pwr = snap_part_in_board_with_contours(
            &doc,
            "main",
            &moving_pwr,
            4.0,
            None,
            Some(&board_contours),
        )
        .expect("Front power switch should snap flush to right board edge");
        assert!((snap_pwr.at.x - (100.0 - 2.845)).abs() < 1e-6);
        assert_eq!(snap_pwr.at.y, 30.0);
        assert_eq!(snap_pwr.lines[0].kind, SnapGuideKind::PortFlush);
        assert!(
            snap_pwr
                .label
                .contains("Power switch flush with board edge")
        );

        // Back-side power switch mirrors X: world at.x = pose.x - 2.845, world out = (-1, 0) -> left edge x = 0.0.
        let mut moving_back = doc.parts[2].clone();
        moving_back.pose.at = Vec2 { x: 4.5, y: 30.0 };
        let snap_back = snap_part_in_board_with_contours(
            &doc,
            "main",
            &moving_back,
            4.0,
            None,
            Some(&board_contours),
        )
        .expect("Back-side power switch should mirror X and snap flush to left board edge");
        assert!((snap_back.at.x - 2.845).abs() < 1e-6);
        assert_eq!(snap_back.lines[0].kind, SnapGuideKind::PortFlush);
    }

    #[test]
    fn non_port_part_snaps_bounding_edge_flush_to_board_outline() {
        let doc = make_doc(
            vec![make_switch_def("sw", 18.0, 18.0)],
            vec![make_part("moving", "sw", 11.0, 30.0, 0.0, Side::Front)],
        );
        let board_contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 0.0 },
                Vec2 { x: 100.0, y: 60.0 },
                Vec2 { x: 0.0, y: 60.0 },
            ],
        }];
        let mut moving = doc.parts[0].clone();
        moving.pose.at = Vec2 { x: 11.0, y: 30.0 };
        let snap = snap_part_in_board_with_contours(
            &doc,
            "main",
            &moving,
            4.0,
            None,
            Some(&board_contours),
        )
        .expect("non-port switch left edge should snap flush to x = 0");
        assert!((snap.at.x - 9.0).abs() < 1e-9);
        assert_eq!(snap.lines[0].kind, SnapGuideKind::BoardEdge);
    }

    #[test]
    fn alt_bypass_and_axis_latch_release_hysteresis() {
        let doc = make_doc(
            vec![make_switch_def("small", 2.0, 2.0)],
            vec![
                make_part("moving", "small", 0.0, 0.0, 0.0, Side::Front),
                make_part("anchor", "small", 30.0, 100.0, 0.0, Side::Front),
            ],
        );
        let mut state = MagneticSnapState::default();

        // Capture within SNAP_CAPTURE_RADIUS_PX (3px -> 3mm at ppw = 1.0).
        let (p_cap, g_cap) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 29.5, y: 0.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p_cap.x, 30.0);
        assert!(g_cap.is_some());

        // Hold latch up to SNAP_RELEASE_RADIUS_PX (14px -> 14mm at ppw = 1.0).
        let (p_hold, g_hold) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 43.0, y: 0.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p_hold.x, 30.0);
        assert!(g_hold.is_some());

        // Release beyond 14px (and outside any edge alignment pull radius).
        let (p_rel, g_rel) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 45.0, y: 0.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p_rel.x, 45.0);
        assert!(g_rel.is_none());

        // Re-latch then verify Alt bypass clears state and returns raw.
        let (p_relatch, _) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 29.5, y: 0.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p_relatch.x, 30.0);

        let (p_alt, g_alt) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 35.0, y: 0.0 },
            true,
            &mut state,
            None,
        );
        assert_eq!(p_alt.x, 35.0);
        assert!(g_alt.is_none());

        // After Alt cleared state, x = 42.0 (12px from 30.0, > 8px from 32.0) stays unlatched.
        let (p_after, g_after) = drag_sample(
            &doc,
            "moving",
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 42.0, y: 0.0 },
            false,
            &mut state,
            None,
        );
        assert_eq!(p_after.x, 42.0);
        assert!(g_after.is_none());
    }
    fn rect_board(w: f64, h: f64) -> Vec<Contour> {
        vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: w, y: 0.0 },
                Vec2 { x: w, y: h },
                Vec2 { x: 0.0, y: h },
            ],
        }]
    }

    #[test]
    fn rotated_port_flush_latches_and_slides_along_the_angled_edge() {
        let switch_def: PartDefinition = serde_json::from_value(json!({
            "id": "pwr",
            "name": "Power Switch",
            "kind": "passive",
            "courtyard": rect_courtyard(6.0, 8.8),
            "pads": [],
            "portInterfaces": [{
                "id": "power-switch",
                "label": "Power switch",
                "at": { "x": 2.845, "y": 0.0 },
                "out": { "x": 1.0, "y": 0.0 },
                "width": 7.0,
                "zBottom": 0.0,
                "height": 2.5,
                "cornerRadius": 0.5
            }]
        }))
        .unwrap();
        // Edge B -> C has outward normal n = (cos 30°, sin 30°), matching the rotated port.
        let theta = 30.0_f64.to_radians();
        let n = Vec2 {
            x: theta.cos(),
            y: theta.sin(),
        };
        let t = Vec2 { x: -n.y, y: n.x };
        let b = Vec2 { x: 100.0, y: 0.0 };
        let c = Vec2 {
            x: b.x + t.x * 80.0,
            y: b.y + t.y * 80.0,
        };
        let contours = vec![Contour {
            hole: false,
            points: vec![Vec2 { x: 0.0, y: 0.0 }, b, c, Vec2 { x: 0.0, y: c.y }],
        }];
        let mid = Vec2 {
            x: b.x + t.x * 40.0,
            y: b.y + t.y * 40.0,
        };
        // Pose whose port datum sits exactly on the edge midpoint.
        let flush = Vec2 {
            x: mid.x - n.x * 2.845,
            y: mid.y - n.y * 2.845,
        };
        let start = Vec2 {
            x: flush.x - n.x * 20.0,
            y: flush.y - n.y * 20.0,
        };
        let doc = make_doc(
            vec![switch_def],
            vec![make_part(
                "pwr1",
                "pwr",
                start.x,
                start.y,
                30.0,
                Side::Front,
            )],
        );
        let at = |along: f64, off: f64| Vec2 {
            x: flush.x + t.x * along - n.x * off,
            y: flush.y + t.y * along - n.y * off,
        };
        let mut state = MagneticSnapState::default();

        // Capture 2 mm inside the edge (2 px <= 3 px capture radius at 1 px/mm).
        let (p1, g1) = drag_sample(
            &doc,
            "pwr1",
            start,
            at(0.0, 2.0),
            false,
            &mut state,
            Some(&contours),
        );
        assert!((p1.x - flush.x).abs() < 1e-9 && (p1.y - flush.y).abs() < 1e-9);
        assert_eq!(
            g1.expect("port-flush guide").lines[0].kind,
            SnapGuideKind::PortFlush
        );

        // 10 mm inside and 10 mm along: beyond the 8 px pull radius but inside the 14 px
        // release radius, so the latch holds flush while the part slides along the edge.
        let (p2, g2) = drag_sample(
            &doc,
            "pwr1",
            start,
            at(10.0, 10.0),
            false,
            &mut state,
            Some(&contours),
        );
        let slid = at(10.0, 0.0);
        assert!((p2.x - slid.x).abs() < 1e-9 && (p2.y - slid.y).abs() < 1e-9);
        assert_eq!(
            g2.expect("latched port-flush guide").lines[0].kind,
            SnapGuideKind::PortFlush
        );

        // 15 mm inside releases the latch.
        let raw = at(10.0, 15.0);
        let (p3, g3) = drag_sample(&doc, "pwr1", start, raw, false, &mut state, Some(&contours));
        assert!((p3.x - raw.x).abs() < 1e-9 && (p3.y - raw.y).abs() < 1e-9);
        assert!(g3.is_none());
    }

    #[test]
    fn live_envelope_around_the_moving_part_is_not_a_snap_target() {
        let mut doc = make_doc(
            vec![make_switch_def("sw", 18.0, 18.0)],
            vec![make_part("moving", "sw", 11.0, 30.0, 0.0, Side::Front)],
        );
        doc.outline.push(
            serde_json::from_value(json!({
                "kind": "part-envelope",
                "id": "env",
                "partIds": ["moving"],
                "margin": 2.0,
                "operation": "add",
            }))
            .unwrap(),
        );
        doc.boards[0].outline_ids = vec!["env".into()];
        let contours = rect_board(100.0, 60.0);
        let moving = doc.parts[0].clone();
        assert_eq!(
            snap_part_in_board_with_contours(&doc, "main", &moving, 4.0, None, Some(&contours)),
            None,
            "the envelope regenerates around the dragged part, so its edges are not targets"
        );

        // A fixed outline version freezes the edges, which become targets again.
        doc.board_outlines.push(
            serde_json::from_value(json!({
                "boardId": "main",
                "activeVersionId": "v1",
                "versions": [],
            }))
            .unwrap(),
        );
        let snap =
            snap_part_in_board_with_contours(&doc, "main", &moving, 4.0, None, Some(&contours))
                .expect("fixed outline edges stay snappable");
        assert_eq!(snap.lines[0].kind, SnapGuideKind::BoardEdge);
    }

    #[test]
    fn half_frame_parts_snap_to_board_edges_at_their_evaluated_pose() {
        let mut doc = make_doc(
            vec![make_switch_def("sw", 18.0, 18.0)],
            vec![make_part("moving", "sw", 70.0, 30.0, 0.0, Side::Front)],
        );
        doc.layouts = serde_json::from_value(json!([
            { "id": "left", "name": "Left", "boardId": "main", "matrixIds": [], "partIds": [] },
            {
                "id": "right", "name": "Right", "boardId": "main", "matrixIds": [],
                "partIds": ["moving"],
                "mirrorLink": { "sourceId": "left", "axisX": 0.0, "splitGap": 40.0 }
            }
        ]))
        .unwrap();
        let contours = rect_board(100.0, 60.0);
        // Stored x = 70 evaluates to 90 (half offset +20): the right keycap edge is at 99.
        let moving = doc.parts[0].clone();
        let snap =
            snap_part_in_board_with_contours(&doc, "main", &moving, 4.0, None, Some(&contours))
                .expect("evaluated keycap edge snaps flush to x = 100");
        assert!(
            (snap.at.x - 71.0).abs() < 1e-9,
            "delta applies to the stored pose"
        );
        assert_eq!(snap.lines[0].kind, SnapGuideKind::BoardEdge);
        assert!(
            (snap.lines[0].from.x - 100.0).abs() < 1e-9,
            "guide is drawn in board space"
        );
    }

    #[test]
    fn board_edges_shorter_than_a_millimetre_are_not_snap_targets() {
        let contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0.0, y: 0.0 },
                Vec2 { x: 100.0, y: 0.0 },
                Vec2 { x: 100.0, y: 59.6 },
                Vec2 { x: 99.6, y: 60.0 },
                Vec2 { x: 0.0, y: 60.0 },
            ],
        }];
        assert_eq!(collect_board_edges(Some(&contours)).len(), 4);
    }

    #[test]
    fn snap_guide_label_merges_same_target_axes_and_drops_repeats() {
        let line = |kind, label: &str| SnapGuideLine {
            from: Vec2::default(),
            to: Vec2::default(),
            kind,
            label: label.into(),
        };
        assert_eq!(
            snap_guide_label(&[
                line(SnapGuideKind::AlignmentX, "SW1 · align X"),
                line(SnapGuideKind::AlignmentY, "SW1 · align Y"),
            ]),
            "SW1 · align X + Y"
        );
        assert_eq!(
            snap_guide_label(&[
                line(SnapGuideKind::PortFlush, "USB-C flush with board edge"),
                line(SnapGuideKind::PortFlush, "USB-C flush with board edge"),
            ]),
            "USB-C flush with board edge"
        );
        assert_eq!(
            snap_guide_label(&[
                line(SnapGuideKind::EnvelopeGap, "SW2 · envelope gap 1.00 mm"),
                line(SnapGuideKind::AlignmentY, "SW2 · align Y"),
            ]),
            "SW2 · envelope gap 1.00 mm · edges aligned"
        );
    }
}
