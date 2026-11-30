//! Live-preview pose deltas over the accepted canonical 3D scene.
//!
//! While a drag is in flight, [`build_live_preview_buffers`] poses the retained
//! canonical scene with per-object rigid overrides instead of re-projecting it,
//! as long as [`is_pose_only_board_compatible`] still holds.

use super::geometry::{
    PROCEDURAL_KEYCAP_PREFIX, PROCEDURAL_LEGEND_PREFIX, enabled_board_reference,
    legacy_key_bindings, procedural_legend,
};
use boardstudio_model::model::{
    BoardReference, Contour, PartKind, PcbModel, Pose2, ProjectDoc, ResolvedModule, SceneDelta,
    Transform, Vec2,
};
use boardstudio_web_host::renderer_host::{
    LivePreviewBuffers, OutlineContour, SceneMeshEntry, TransientBoardOutline,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// Poses closer than this (mm, degrees) count as unmoved, so a part dragged back
/// to its accepted seat gets no override and the renderer returns it to identity.
const LIVE_POSE_EPSILON: f64 = 1e-6;

/// Column-major rigid motion carrying geometry seated at `from` to `to`: a
/// rotation about Z by `to.rotation - from.rotation` plus an XY translation, in
/// board-local millimetres. Geometry already placed through the board
/// `reference` (board-local -> world) gets the conjugated motion `W·Δ·W⁻¹`; the
/// reference's elevation cancels because the motion has no Z component.
#[must_use]
pub fn rigid_2d_delta_matrix(
    from: Pose2,
    to: Pose2,
    reference: Option<&BoardReference>,
) -> [f32; 16] {
    let (sin, cos) = (to.rotation - from.rotation).to_radians().sin_cos();
    let rotate = |x: f64, y: f64, sin: f64, cos: f64| (cos * x - sin * y, sin * x + cos * y);
    let (fx, fy) = rotate(from.at.x, from.at.y, sin, cos);
    let (mut tx, mut ty) = (to.at.x - fx, to.at.y - fy);
    if let Some(reference) = reference {
        // W·Δ·W⁻¹ translation: r + R_ref·t − R_Δ·r.
        let (ref_sin, ref_cos) = reference.pose.rotation.to_radians().sin_cos();
        let (rx, ry) = (reference.pose.at.x, reference.pose.at.y);
        let (wx, wy) = rotate(tx, ty, ref_sin, ref_cos);
        let (dx, dy) = rotate(rx, ry, sin, cos);
        (tx, ty) = (rx + wx - dx, ry + wy - dy);
    }
    let (sin, cos) = (sin as f32, cos as f32);
    [
        cos, sin, 0.0, 0.0, -sin, cos, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx as f32, ty as f32, 0.0, 1.0,
    ]
}

/// Column-major pure XY translation from `from` to `to`, for proxies and
/// parts that slide without rotating (mounts, standoffs). Non-finite inputs
/// yield a non-finite matrix, which the renderer rejects atomically.
#[must_use]
pub fn live_translation_matrix(from: Vec2, to: Vec2) -> [f32; 16] {
    [
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        (to.x - from.x) as f32,
        (to.y - from.y) as f32,
        0.0,
        1.0,
    ]
}

/// Append one posed id to a live frame, keeping `ids` and `matrices` in sync.
pub fn push_live_pose(buffers: &mut LivePreviewBuffers, id: &str, matrix: [f32; 16]) {
    buffers.ids.push(id.to_owned());
    buffers.matrices.extend_from_slice(&matrix);
}

fn finite_point(point: Vec2) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

/// Ordered `(low, high)` Z band with positive thickness, in renderer `f32`.
fn z_band(z: (f64, f64)) -> Option<(f32, f32)> {
    let (low, high) = if z.0 <= z.1 { (z.0, z.1) } else { (z.1, z.0) };
    (low.is_finite() && high.is_finite() && high > low).then_some((low as f32, high as f32))
}

/// Append one flat-shaded triangle; degenerate (zero-area) triangles are skipped.
fn push_triangle(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
) {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let normal = [
        u[1] * v[2] - u[2] * v[1],
        u[2] * v[0] - u[0] * v[2],
        u[0] * v[1] - u[1] * v[0],
    ];
    let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    if !length.is_finite() || length <= 1e-12 {
        return;
    }
    let normal = [normal[0] / length, normal[1] / length, normal[2] / length];
    for point in [a, b, c] {
        positions.extend_from_slice(&point);
        normals.extend_from_slice(&normal);
    }
}

fn push_quad(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    d: [f32; 3],
) {
    push_triangle(positions, normals, a, b, c);
    push_triangle(positions, normals, a, c, d);
}

/// Package tessellated proxy geometry, rejecting empty or non-finite output.
fn proxy_entry(
    id: &str,
    positions: Vec<f32>,
    normals: Vec<f32>,
    lines: Option<Vec<f32>>,
) -> Option<SceneMeshEntry> {
    let valid = !positions.is_empty()
        && positions.len() == normals.len()
        && positions.len().is_multiple_of(9)
        && positions.iter().chain(&normals).all(|v| v.is_finite())
        && lines.as_ref().is_none_or(|lines| {
            lines.len().is_multiple_of(6) && lines.iter().all(|v| v.is_finite())
        });
    valid.then_some(SceneMeshEntry {
        id: id.to_owned(),
        name: None,
        color: None,
        explosion_group: None,
        positions: positions.into(),
        normals: normals.into(),
        colors: None,
        lines: lines.map(std::rc::Rc::from),
    })
}

/// Oriented box proxy (`length` along `tangent`, `width` along its CCW normal)
/// centred at `center` over `z` — the gasket-pad stand-in. Geometry is
/// authored in place at the gesture-start pose; frames pose it thereafter
/// with [`rigid_2d_delta_matrix`]. `None` for non-finite/degenerate input.
#[must_use]
pub fn oriented_box_proxy(
    id: &str,
    center: Vec2,
    tangent: Vec2,
    length: f64,
    width: f64,
    z: (f64, f64),
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    let tangent_len = tangent.x.hypot(tangent.y);
    if !finite_point(center)
        || !finite_point(tangent)
        || !tangent_len.is_finite()
        || tangent_len <= f64::EPSILON
        || !length.is_finite()
        || length <= 0.0
        || !width.is_finite()
        || width <= 0.0
    {
        return None;
    }
    let (tx, ty) = (tangent.x / tangent_len, tangent.y / tangent_len);
    let (nx, ny) = (-ty, tx);
    let corner = |along: f64, across: f64, z: f32| {
        [
            (center.x + tx * along + nx * across) as f32,
            (center.y + ty * along + ny * across) as f32,
            z,
        ]
    };
    let (hl, hw) = (length / 2.0, width / 2.0);
    let c = [
        corner(-hl, -hw, z0),
        corner(hl, -hw, z0),
        corner(hl, hw, z0),
        corner(-hl, hw, z0),
        corner(-hl, -hw, z1),
        corner(hl, -hw, z1),
        corner(hl, hw, z1),
        corner(-hl, hw, z1),
    ];
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    push_triangle(&mut positions, &mut normals, c[0], c[2], c[1]);
    push_triangle(&mut positions, &mut normals, c[0], c[3], c[2]);
    push_triangle(&mut positions, &mut normals, c[4], c[5], c[6]);
    push_triangle(&mut positions, &mut normals, c[4], c[6], c[7]);
    push_quad(&mut positions, &mut normals, c[0], c[1], c[5], c[4]);
    push_quad(&mut positions, &mut normals, c[1], c[2], c[6], c[5]);
    push_quad(&mut positions, &mut normals, c[2], c[3], c[7], c[6]);
    push_quad(&mut positions, &mut normals, c[3], c[0], c[4], c[7]);
    proxy_entry(id, positions, normals, None)
}

/// Sides of the boss-cylinder proxy, matching the compiler's mount tessellation.
pub const BOSS_PROXY_SEGMENTS: usize = 32;

/// Boss-cylinder proxy (32-gon) centred at `center` over `z` — the mount /
/// tray-standoff stand-in. `hole_radius` adds screw-hole ring line loops on
/// both caps (visual only; the proxy cap stays solid). Authored in place at
/// the gesture-start pose; pose thereafter with [`live_translation_matrix`].
#[must_use]
pub fn boss_cylinder_proxy(
    id: &str,
    center: Vec2,
    radius: f64,
    z: (f64, f64),
    hole_radius: Option<f64>,
) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    if !finite_point(center) || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    if let Some(hole) = hole_radius
        && (!hole.is_finite() || hole <= 0.0 || hole >= radius)
    {
        return None;
    }
    let ring = |r: f64, z: f32| {
        (0..BOSS_PROXY_SEGMENTS)
            .map(|i| {
                let angle = i as f64 * std::f64::consts::TAU / BOSS_PROXY_SEGMENTS as f64;
                [
                    (center.x + r * angle.cos()) as f32,
                    (center.y + r * angle.sin()) as f32,
                    z,
                ]
            })
            .collect::<Vec<_>>()
    };
    let (bottom, top) = (ring(radius, z0), ring(radius, z1));
    let (center_bottom, center_top) = (
        [center.x as f32, center.y as f32, z0],
        [center.x as f32, center.y as f32, z1],
    );
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    for i in 0..BOSS_PROXY_SEGMENTS {
        let j = (i + 1) % BOSS_PROXY_SEGMENTS;
        push_quad(
            &mut positions,
            &mut normals,
            bottom[i],
            bottom[j],
            top[j],
            top[i],
        );
        push_triangle(&mut positions, &mut normals, center_top, top[i], top[j]);
        push_triangle(
            &mut positions,
            &mut normals,
            center_bottom,
            bottom[j],
            bottom[i],
        );
    }
    let lines = hole_radius.map(|hole| {
        let mut lines = Vec::new();
        for cap in [ring(hole, z0), ring(hole, z1)] {
            for i in 0..BOSS_PROXY_SEGMENTS {
                let j = (i + 1) % BOSS_PROXY_SEGMENTS;
                lines.extend_from_slice(&cap[i]);
                lines.extend_from_slice(&cap[j]);
            }
        }
        lines
    });
    proxy_entry(id, positions, normals, lines)
}

fn cross2(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)
}

fn point_in_triangle(point: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let signs = [
        cross2(a, b, point),
        cross2(b, c, point),
        cross2(c, a, point),
    ];
    signs.iter().all(|s| *s > 1e-12) || signs.iter().all(|s| *s < -1e-12)
}

/// Ear-clip triangulation of a CCW simple polygon; falls back to a fan when
/// clipping stalls (collinear runs), which stays visually correct for the
/// convex/star-shaped footprints proxies use.
fn triangulate_polygon(points: &[Vec2]) -> Vec<[usize; 3]> {
    let fan = |count: usize| (1..count - 1).map(|i| [0, i, i + 1]).collect::<Vec<_>>();
    if points.len() < 3 {
        return Vec::new();
    }
    if points.len() == 3 {
        return vec![[0, 1, 2]];
    }
    let mut remaining: Vec<usize> = (0..points.len()).collect();
    let mut triangles = Vec::new();
    while remaining.len() > 3 {
        let count = remaining.len();
        let mut clipped = false;
        for index in 0..count {
            let (prev, current, next) = (
                remaining[(index + count - 1) % count],
                remaining[index],
                remaining[(index + 1) % count],
            );
            let (a, b, c) = (points[prev], points[current], points[next]);
            if cross2(a, b, c) <= 1e-9 {
                continue;
            }
            let contains = remaining
                .iter()
                .filter(|&&other| other != prev && other != current && other != next)
                .any(|&other| point_in_triangle(points[other], a, b, c));
            if !contains {
                triangles.push([prev, current, next]);
                remaining.remove(index);
                clipped = true;
                break;
            }
        }
        if !clipped {
            return fan(points.len());
        }
    }
    triangles.push([remaining[0], remaining[1], remaining[2]]);
    triangles
}

/// Polygon-extrude proxy: `points` footprint swept over `z` — the gasket-tab /
/// port-opening stand-in. Either winding is accepted (normalized to CCW).
/// Authored in place at the gesture-start pose.
#[must_use]
pub fn extruded_polygon_proxy(id: &str, points: &[Vec2], z: (f64, f64)) -> Option<SceneMeshEntry> {
    let (z0, z1) = z_band(z)?;
    if points.len() < 3 || !points.iter().all(|p| finite_point(*p)) {
        return None;
    }
    let area = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f64>()
        / 2.0;
    if !area.is_finite() || area.abs() <= 1e-12 {
        return None;
    }
    let mut outline = points.to_vec();
    if area < 0.0 {
        outline.reverse();
    }
    let at = |point: Vec2, z: f32| [point.x as f32, point.y as f32, z];
    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    for [a, b, c] in triangulate_polygon(&outline) {
        push_triangle(
            &mut positions,
            &mut normals,
            at(outline[a], z1),
            at(outline[b], z1),
            at(outline[c], z1),
        );
        push_triangle(
            &mut positions,
            &mut normals,
            at(outline[a], z0),
            at(outline[c], z0),
            at(outline[b], z0),
        );
    }
    for index in 0..outline.len() {
        let (a, b) = (outline[index], outline[(index + 1) % outline.len()]);
        push_quad(
            &mut positions,
            &mut normals,
            at(a, z0),
            at(b, z0),
            at(b, z1),
            at(a, z1),
        );
    }
    proxy_entry(id, positions, normals, None)
}

/// The accepted canonical Layout scene a live frame is posed against.
pub(super) struct LiveBaseline<'a> {
    /// Resolved document the canonical scene was projected from.
    pub document: &'a ProjectDoc,
    pub transforms: &'a [Transform],
    pub module_scenes: &'a [ResolvedModule],
    pub contours: &'a [Contour],
    pub models: &'a [PcbModel],
    pub model_parts: &'a BTreeMap<String, String>,
    /// Parts drawn by a delivered model (no placeholder housing).
    pub delivered_parts: BTreeSet<&'a str>,
    pub board_reference: Option<&'a BoardReference>,
    /// Rendered CAD keycap and legend body ids (`keycap:<part>`, `keycap-legend:<part>`).
    pub keycap_body_ids: BTreeSet<&'a str>,
}

/// How a live frame reaches the renderer's accepted canonical scene.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LivePreviewResolution {
    /// The frame matches the accepted scene.
    NoChange,
    /// Rigid poses (and maybe a board outline) over the accepted scene.
    Overrides(Rc<LivePreviewBuffers>),
    /// Not a pose-only change of the accepted scene (parts added/removed, a
    /// module moved): re-project the procedural scene instead.
    FallbackToProcedural,
}

fn transform_poses(transforms: &[Transform]) -> BTreeMap<&str, Pose2> {
    transforms.iter().map(|t| (t.id.as_str(), t.pose)).collect()
}

/// Resolved modules hosted by `board_id`, in scene order.
fn board_module_scenes<'a>(
    modules: &'a [ResolvedModule],
    document: &'a ProjectDoc,
    board_id: &'a str,
) -> impl Iterator<Item = &'a ResolvedModule> {
    modules.iter().filter(move |resolved| {
        document
            .modules
            .iter()
            .any(|module| module.id == resolved.id && module.host_board_id == board_id)
    })
}

fn board_contours<'a>(scene: &'a SceneDelta, board_id: &str) -> Option<&'a [Contour]> {
    scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
}

/// Per-object rigid overrides that move the accepted canonical scene to
/// `target_scene` (over `target_document`, resolved):
/// - placeholders (`part.id`), procedural keycaps, and their legends move about
///   their evaluated seat, through the board reference like their geometry;
/// - delivered models on authored boards (`part.id`) move about their canonical
///   `PcbModel` seat; on imported boards the asset's models stay put (they never
///   follow Layout parts), so a delivered part gets no override;
/// - CAD keycaps and legends move in board-local space, as they are drawn.
///
/// A changed board outline rides along, keeping the accepted drills only while no
/// part moved (pads move with parts; their batched copper refreshes on commit).
pub(super) fn build_live_preview_buffers(
    baseline: &LiveBaseline<'_>,
    target_document: &ProjectDoc,
    target_scene: &SceneDelta,
    board_id: &str,
) -> LivePreviewResolution {
    let base_poses = transform_poses(baseline.transforms);
    let target_poses = transform_poses(&target_scene.transforms);
    fn board_parts<'a>(document: &'a ProjectDoc, board_id: &str) -> Option<BTreeSet<&'a str>> {
        document
            .boards
            .iter()
            .find(|board| board.id == board_id)
            .map(|board| board.part_ids.iter().map(String::as_str).collect())
    }
    if !base_poses.keys().eq(target_poses.keys())
        || board_parts(baseline.document, board_id) != board_parts(target_document, board_id)
        || !board_module_scenes(baseline.module_scenes, baseline.document, board_id).eq(
            board_module_scenes(&target_scene.module_scenes, target_document, board_id),
        )
    {
        return LivePreviewResolution::FallbackToProcedural;
    }
    let base_parts: BTreeMap<_, _> = baseline
        .document
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part.pose))
        .collect();
    let mut model_seats = BTreeMap::new();
    if baseline.board_reference.is_none() {
        for model in baseline.models {
            if let Some(part_id) = baseline.model_parts.get(&model.id) {
                model_seats.entry(part_id.as_str()).or_insert(model.pose.at);
            }
        }
    }
    let switch_definitions: BTreeSet<_> = target_document
        .definitions
        .iter()
        .filter(|definition| definition.kind == PartKind::Switch)
        .map(|definition| definition.id.as_str())
        .collect();
    let mut moved = false;
    let mut ids = Vec::new();
    let mut matrices = Vec::new();
    let mut push = |id: String, matrix: [f32; 16]| {
        ids.push(id);
        matrices.extend_from_slice(&matrix);
    };
    for part in boardstudio_web_ui_model::tree::board_visible_parts(target_document, board_id) {
        let Some(from) = base_poses
            .get(part.id.as_str())
            .or_else(|| base_parts.get(part.id.as_str()))
            .copied()
        else {
            return LivePreviewResolution::FallbackToProcedural;
        };
        let to = target_poses
            .get(part.id.as_str())
            .copied()
            .unwrap_or(part.pose);
        if (to.at.x - from.at.x).abs() <= LIVE_POSE_EPSILON
            && (to.at.y - from.at.y).abs() <= LIVE_POSE_EPSILON
            && (to.rotation - from.rotation).abs() <= LIVE_POSE_EPSILON
        {
            continue;
        }
        moved = true;
        for prefix in ["keycap:", "keycap-legend:"] {
            let id = format!("{prefix}{}", part.id);
            if baseline.keycap_body_ids.contains(id.as_str()) {
                push(id, rigid_2d_delta_matrix(from, to, None));
            }
        }
        let procedural_pose = || rigid_2d_delta_matrix(from, to, baseline.board_reference);
        if switch_definitions.contains(part.definition_id.as_str())
            && !baseline
                .keycap_body_ids
                .contains(format!("keycap:{}", part.id).as_str())
        {
            let pose = procedural_pose();
            push(format!("{PROCEDURAL_KEYCAP_PREFIX}{}", part.id), pose);
            let doc = baseline.document;
            let key = doc
                .keycaps
                .as_ref()
                .and_then(|keys| keys.keys.get(&part.id));
            if procedural_legend(doc, board_id, &part.id, key).is_some() {
                push(format!("{PROCEDURAL_LEGEND_PREFIX}{}", part.id), pose);
            }
        }
        if !baseline.delivered_parts.contains(part.id.as_str()) {
            push(part.id.clone(), procedural_pose());
        } else if baseline.board_reference.is_none() {
            let pivot = Pose2 {
                at: model_seats
                    .get(part.id.as_str())
                    .copied()
                    .unwrap_or(from.at),
                rotation: from.rotation,
            };
            push(part.id.clone(), rigid_2d_delta_matrix(pivot, to, None));
        }
    }
    let board_outline = board_contours(target_scene, board_id)
        .filter(|contours| *contours != baseline.contours)
        .map(|contours| TransientBoardOutline {
            contours: contours
                .iter()
                .map(|contour| OutlineContour {
                    points: contour
                        .points
                        .iter()
                        .map(|point| [point.x as f32, point.y as f32])
                        .collect(),
                    hole: contour.hole,
                })
                .collect(),
            keep_holes: !moved,
        });
    if ids.is_empty() && board_outline.is_none() {
        return LivePreviewResolution::NoChange;
    }
    LivePreviewResolution::Overrides(Rc::new(LivePreviewBuffers {
        ids,
        matrices,
        board_outline,
        highlights: Vec::new(),
        proxies: Vec::new(),
    }))
}

/// Whether `next` still renders `board_id` as the canonical scene captured from
/// `prev` apart from part placement: same parts, nets, routing, thickness, board
/// reference, mounted modules (and their resolved scenes), referenced definitions,
/// matrix membership for keycap profiles, and every board Part equal except
/// `pose`/`anchor`. Only then may a retained
/// canonical scene, posed by live overrides, stand in for `next`.
#[must_use]
pub fn is_pose_only_board_compatible(
    prev: &ProjectDoc,
    next: &ProjectDoc,
    prev_modules: &[ResolvedModule],
    next_modules: &[ResolvedModule],
    board_id: &str,
) -> bool {
    let Some(a) = prev.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let Some(b) = next.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let keycap_matrix_members_changed = prev
        .keycaps
        .as_ref()
        .is_some_and(|keycaps| !keycaps.matrices.is_empty())
        && !prev
            .matrices
            .iter()
            .map(|matrix| (&matrix.id, &matrix.part_ids))
            .eq(next
                .matrices
                .iter()
                .map(|matrix| (&matrix.id, &matrix.part_ids)));
    if a.part_ids != b.part_ids
        || a.net_ids != b.net_ids
        || a.traces != b.traces
        || a.vias != b.vias
        || a.thickness != b.thickness
        || prev.assets != next.assets
        || prev.keycaps != next.keycaps
        || keycap_matrix_members_changed
        || prev.keymap != next.keymap
        || legacy_key_bindings(prev, board_id) != legacy_key_bindings(next, board_id)
        || !prev
            .nets
            .iter()
            .filter(|net| a.net_ids.contains(&net.id))
            .eq(next.nets.iter().filter(|net| b.net_ids.contains(&net.id)))
        || enabled_board_reference(prev, board_id) != enabled_board_reference(next, board_id)
    {
        return false;
    }
    let hosted = prev
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id);
    if !hosted.clone().eq(next
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id))
        || !board_module_scenes(prev_modules, prev, board_id).eq(board_module_scenes(
            next_modules,
            next,
            board_id,
        ))
    {
        return false;
    }
    if hosted.into_iter().any(|module| {
        prev.module_definitions
            .iter()
            .find(|definition| definition.id == module.definition_id)
            != next
                .module_definitions
                .iter()
                .find(|definition| definition.id == module.definition_id)
    }) {
        return false;
    }
    a.part_ids.iter().all(|id| {
        let before = prev.parts.iter().find(|part| part.id == *id);
        let after = next.parts.iter().find(|part| part.id == *id);
        let (Some(before), Some(after)) = (before, after) else {
            return false;
        };
        let placed = boardstudio_model::model::Part {
            pose: after.pose,
            anchor: after.anchor.clone(),
            ..before.clone()
        };
        placed == *after
            && prev
                .definitions
                .iter()
                .find(|definition| definition.id == before.definition_id)
                == next
                    .definitions
                    .iter()
                    .find(|definition| definition.id == after.definition_id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport_3d::geometry::{
        PrismPlacement, procedural_layout_bodies_filtered, procedural_part_for_pick,
        transformed_module_points,
    };
    use boardstudio_model::model::{
        BoardContours, CopperTrace, CopperVia, ModuleDefinition, MountedModule, Net, PartAnchor,
        PartOutline, Side, Vec2, Vec3,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};
    use serde_json::json;

    fn pose(x: f64, y: f64, rotation: f64) -> Pose2 {
        Pose2 {
            at: Vec2 { x, y },
            rotation,
        }
    }

    fn reference() -> BoardReference {
        BoardReference {
            id: "reference".into(),
            board_id: "board".into(),
            asset_id: "asset".into(),
            enabled: true,
            pose: pose(17.25, -8.5, 31.),
            elevation: 4.75,
            model_assets: BTreeMap::new(),
        }
    }

    #[test]
    fn rigid_delta_carries_front_and_back_geometry_through_board_placement() {
        let reference = reference();
        let from = pose(3., -5., 28.);
        let to = pose(-9., 7., -67.);
        for reference in [None, Some(&reference)] {
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: reference.map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let matrix = rigid_2d_delta_matrix(from, to, reference);
            for z in [4., -2.] {
                let before = placement(from).apply(1.3, -2.7, z);
                let expected = placement(to).apply(1.3, -2.7, z);
                let actual = transformed_module_points(&before, &matrix.map(f64::from));
                for (a, b) in actual.iter().zip(expected) {
                    assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
                }
            }
        }
    }

    fn test_module() -> (MountedModule, ResolvedModule, ModuleDefinition) {
        let placement = serde_json::from_value(json!({
            "id": "mount", "definitionId": "module", "hostBoardId": "board",
            "hostFace": "front", "facingFace": "front", "at": {"x": 0, "y": 0},
            "rotation": 0, "gap": 0, "attachment": "board"
        }))
        .unwrap();
        let resolved = serde_json::from_value(json!({
            "id": "mount", "definitionId": "module", "at": {"x": 0, "y": 0},
            "rotation": 0, "midplaneZ": 1, "flipped": false,
            "board": [], "volumes": [], "openings": [], "mounts": [], "models": [], "gates": []
        }))
        .unwrap();
        let definition = serde_json::from_value(json!({
            "id": "module", "name": "Module", "family": "test", "variant": "test",
            "source": {"repository": "fixture", "revision": "fixture", "path": "fixture", "license": "MIT"},
            "board": {"contours": []}, "electrical": {"protocol": "pass-through"}
        })).unwrap();
        (placement, resolved, definition)
    }

    #[test]
    fn live_buffers_follow_mirrored_ids_model_seats_and_keycap_markings() {
        let (mount, module, _) = test_module();
        let document = TestDoc::new("doc")
            .board("board", &["left/sw", "right/sw"])
            .part("left/sw", 2., 5.)
            .part("right/sw", 14., 5.)
            .with(|doc| {
                doc.definitions[0].kind = PartKind::Switch;
                for part in &mut doc.parts {
                    part.reference = "SW1".into();
                }
                let mut map = boardstudio_model::model::KeymapConfiguration::default();
                map.layers[0].bindings.insert(
                    "left/sw".into(),
                    boardstudio_model::model::KeyBinding::KeyPress {
                        keycode: "Q".into(),
                    },
                );
                doc.keymap = Some(map);
                doc.modules.push(mount);
            })
            .build();
        let transforms = document
            .parts
            .iter()
            .map(|part| Transform {
                id: part.id.clone(),
                pose: part.pose,
            })
            .collect::<Vec<_>>();
        let models = [PcbModel {
            id: "model-left".into(),
            reference: "SW1".into(),
            path: "fixture.step".into(),
            pose: pose(3., 5., 0.),
            side: Side::Front,
            offset: Vec3::default(),
            rotation: Vec3::default(),
            scale: Vec3 {
                x: 1.,
                y: 1.,
                z: 1.,
            },
        }];
        let model_parts = BTreeMap::from([("model-left".into(), "left/sw".into())]);
        let module_scenes = [module];
        let baseline = LiveBaseline {
            document: &document,
            transforms: &transforms,
            module_scenes: &module_scenes,
            contours: &[],
            models: &models,
            model_parts: &model_parts,
            delivered_parts: BTreeSet::from(["left/sw"]),
            board_reference: None,
            keycap_body_ids: BTreeSet::from(["keycap:left/sw", "keycap-legend:left/sw"]),
        };
        let mut target = (*empty_scene(1)).clone();
        target.transforms.clone_from(&transforms);
        target.module_scenes = module_scenes.to_vec();
        target.transforms[1].pose.at.y += 0.5e-6;
        assert_eq!(
            build_live_preview_buffers(&baseline, &document, &target, "board"),
            LivePreviewResolution::NoChange
        );

        target.transforms[0].pose = pose(10., 12., 90.);
        let LivePreviewResolution::Overrides(buffers) =
            build_live_preview_buffers(&baseline, &document, &target, "board")
        else {
            panic!("expected rigid overrides");
        };
        assert_eq!(
            buffers.ids,
            ["keycap:left/sw", "keycap-legend:left/sw", "left/sw"]
        );
        let matrices = buffers.matrices.as_chunks::<16>().0;
        assert_eq!(matrices[0], matrices[1]);
        let destination = [10., 12., 3.];
        for (matrix, seat) in [(matrices[0], [2., 5., 3.]), (matrices[2], [3., 5., 3.])] {
            assert_eq!(
                transformed_module_points(&seat, &matrix.map(f64::from)),
                destination
            );
        }

        let reference = reference();
        let imported = LiveBaseline {
            board_reference: Some(&reference),
            delivered_parts: BTreeSet::from(["left/sw", "right/sw"]),
            keycap_body_ids: BTreeSet::new(),
            ..baseline
        };
        for board_reference in [None, Some(&reference)] {
            let procedural_caps = LiveBaseline {
                board_reference,
                delivered_parts: imported.delivered_parts.clone(),
                keycap_body_ids: BTreeSet::new(),
                ..imported
            };
            let LivePreviewResolution::Overrides(buffers) =
                build_live_preview_buffers(&procedural_caps, &document, &target, "board")
            else {
                panic!("expected the procedural cap to follow the switch");
            };
            let cap_id = "keycap-prism:left/sw";
            let legend_id = "keycap-prism-legend:left/sw";
            assert_eq!(buffers.ids[0], cap_id);
            assert_eq!(buffers.ids[1], legend_id);
            assert_eq!(
                buffers.ids.len(),
                if board_reference.is_some() { 2 } else { 3 }
            );
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: board_reference
                    .map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let before = placement(transforms[0].pose).apply(2., -1., 8.);
            let after = placement(target.transforms[0].pose).apply(2., -1., 8.);
            let matrices = buffers.matrices.as_chunks::<16>().0;
            assert_eq!(matrices[0], matrices[1]);
            let cap_matrix = matrices[1].map(f64::from);
            for (actual, expected) in transformed_module_points(&before, &cap_matrix)
                .iter()
                .zip(after)
            {
                assert!((actual - expected).abs() < 1e-5);
            }
            assert_eq!(
                procedural_part_for_pick(&document, "board", legend_id).as_deref(),
                Some("left/sw")
            );
        }

        let mut changed = target.clone();
        changed.transforms.pop();
        assert_eq!(
            build_live_preview_buffers(&imported, &document, &changed, "board"),
            LivePreviewResolution::FallbackToProcedural
        );
        let fallback = procedural_layout_bodies_filtered(
            &document,
            Some(&changed.transforms),
            true,
            "board",
            1.6,
            "light",
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(
            fallback
                .iter()
                .map(|body| body.id.as_str())
                .collect::<Vec<_>>(),
            [
                "left/sw",
                "keycap-prism:left/sw",
                "keycap-prism-legend:left/sw"
            ]
        );
        let mut missing_part = document.clone();
        missing_part.boards[0].part_ids.pop();
        assert_eq!(
            build_live_preview_buffers(&imported, &missing_part, &target, "board"),
            LivePreviewResolution::FallbackToProcedural
        );
        changed = target.clone();
        changed.module_scenes[0].at.x += 3.;
        assert_eq!(
            build_live_preview_buffers(&imported, &document, &changed, "board"),
            LivePreviewResolution::FallbackToProcedural
        );

        target.board_contours.push(BoardContours {
            board_id: "board".into(),
            contours: vec![Contour {
                points: vec![
                    Vec2 { x: 0., y: 0. },
                    Vec2 { x: 5., y: 0. },
                    Vec2 { x: 0., y: 5. },
                ],
                hole: false,
            }],
        });
        for (transforms, keep_holes) in [
            (target.transforms.clone(), false),
            (transforms.clone(), true),
        ] {
            target.transforms = transforms;
            let LivePreviewResolution::Overrides(buffers) =
                build_live_preview_buffers(&imported, &document, &target, "board")
            else {
                panic!("expected changed outline");
            };
            let outline = buffers.board_outline.as_ref().unwrap();
            assert_eq!(outline.keep_holes, keep_holes);
            assert_eq!(outline.contours[0].points, [[0., 0.], [5., 0.], [0., 5.]]);
        }
    }

    #[test]
    fn retained_board_requires_matching_canonical_geometry_inputs() {
        let (mount, module, definition) = test_module();
        let base = TestDoc::new("doc")
            .board("board", &["part"])
            .part("part", 4., 5.)
            .with(|doc| {
                doc.boards[0].net_ids.push("net".into());
                doc.nets.push(Net {
                    id: "net".into(),
                    name: "net".into(),
                    pins: vec![],
                });
                doc.board_references.push(reference());
                doc.modules.push(mount);
                doc.module_definitions.push(definition);
            })
            .build();
        let current = [module];
        let compatible = |next: &ProjectDoc, modules: &[ResolvedModule]| {
            is_pose_only_board_compatible(&base, next, &current, modules, "board")
        };
        let mut moved = base.clone();
        moved.revision += 1;
        moved.parts[0].pose = pose(6., 12., 50.);
        moved.parts[0].anchor = Some(PartAnchor::default());
        assert!(compatible(&moved, &current));
        type DocumentEdit = fn(&mut ProjectDoc);
        let changes: [(&str, DocumentEdit); 17] = [
            ("keymap", |doc| {
                doc.keymap = Some(boardstudio_model::model::KeymapConfiguration::default());
            }),
            ("hardware bindings", |doc| {
                doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
                    boards: vec![boardstudio_model::model::ElectricalBoardConfiguration {
                        board_id: "board".into(),
                        key_bindings: BTreeMap::from([("part".into(), "&kp Q".into())]),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
            }),
            ("board removal", |doc| {
                doc.boards.clear();
            }),
            ("part membership", |doc| {
                doc.boards[0].part_ids.clear();
            }),
            ("part removal", |doc| {
                doc.parts.clear();
            }),
            ("net membership", |doc| {
                doc.boards[0].net_ids.clear();
            }),
            ("net content", |doc| {
                doc.nets[0].name = "other".into();
            }),
            ("trace", |doc| {
                doc.boards[0].traces.push(CopperTrace {
                    id: "trace".into(),
                    start: Vec2::default(),
                    end: Vec2 { x: 6., y: 7. },
                    width: 0.5,
                    layer: Side::Front,
                    net_id: Some("net".into()),
                })
            }),
            ("via", |doc| {
                doc.boards[0].vias.push(CopperVia {
                    id: "via".into(),
                    at: Vec2::default(),
                    size: 1.,
                    drill: 0.5,
                    net_id: None,
                })
            }),
            ("thickness", |doc| {
                doc.boards[0].thickness = 2.;
            }),
            ("reference", |doc| {
                doc.board_references[0].elevation += 2.;
            }),
            ("module placement", |doc| {
                doc.modules[0].rotation += 20.;
            }),
            ("module definition", |doc| {
                doc.module_definitions[0].board.thickness = Some(2.);
            }),
            ("part definition", |doc| {
                doc.definitions[0].courtyard[0].x += 2.;
            }),
            ("part properties", |doc| {
                doc.parts[0].properties = Some(BTreeMap::new());
            }),
            ("part outline", |doc| {
                doc.parts[0].outline = Some(PartOutline {
                    ..Default::default()
                });
            }),
            ("part side", |doc| {
                doc.parts[0].side = Side::Back;
            }),
        ];
        for (label, change) in changes {
            let mut edited = moved.clone();
            change(&mut edited);
            assert!(!compatible(&edited, &current), "{label}");
        }
        let mut moved_module = current.clone();
        moved_module[0].at.x += 5.;
        assert!(!compatible(&moved, &moved_module));
    }

    fn proxy_bounds(entry: &SceneMeshEntry) -> ([f32; 3], [f32; 3]) {
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for point in entry.positions.as_chunks::<3>().0 {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
        (low, high)
    }

    fn assert_proxy_well_formed(entry: &SceneMeshEntry, triangles: usize) {
        assert_eq!(entry.positions.len(), triangles * 9);
        assert_eq!(entry.positions.len(), entry.normals.len());
        assert!(
            entry
                .positions
                .iter()
                .chain(entry.normals.iter())
                .all(|v: &f32| v.is_finite())
        );
        for normal in entry.normals.as_chunks::<3>().0 {
            let length =
                (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
            assert!((length - 1.0).abs() < 1e-5, "unit normal: {normal:?}");
        }
    }

    #[test]
    fn oriented_box_proxy_spans_its_footprint_and_z_band() {
        let entry = oriented_box_proxy(
            "live-proxy:gasket:g1",
            Vec2 { x: 10., y: 20. },
            Vec2 { x: 1., y: 0. },
            6.,
            4.,
            (1., 3.),
        )
        .unwrap();
        assert_eq!(entry.id, "live-proxy:gasket:g1");
        assert_proxy_well_formed(&entry, 12);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [7., 18., 1.]);
        assert_eq!(high, [13., 22., 3.]);

        let diagonal = oriented_box_proxy(
            "p",
            Vec2 { x: 0., y: 0. },
            Vec2 { x: 1., y: 1. },
            6.,
            2.,
            (0., 1.),
        )
        .unwrap();
        let farthest = diagonal
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt())
            .fold(0.0_f32, f32::max);
        assert!((farthest - 10.0_f32.sqrt()).abs() < 1e-5);

        let center = Vec2 { x: 0., y: 0. };
        let east = Vec2 { x: 1., y: 0. };
        for (tangent, length, width, z) in [
            (Vec2 { x: 0., y: 0. }, 6., 4., (0., 1.)),
            (east, 0., 4., (0., 1.)),
            (east, 6., f64::NAN, (0., 1.)),
            (east, 6., 4., (2., 2.)),
            (east, 6., 4., (0., f64::INFINITY)),
        ] {
            assert!(oriented_box_proxy("p", center, tangent, length, width, z).is_none());
        }
    }

    #[test]
    fn boss_cylinder_proxy_is_a_32_gon_with_hole_rings() {
        let entry = boss_cylinder_proxy(
            "live-proxy:mount:m1",
            Vec2 { x: 0., y: 0. },
            2.5,
            (0., 4.),
            Some(1.),
        )
        .unwrap();
        assert_proxy_well_formed(&entry, 128);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [-2.5, -2.5, 0.]);
        assert_eq!(high, [2.5, 2.5, 4.]);
        let lines = entry.lines.as_deref().unwrap();
        assert_eq!(lines.len(), 2 * BOSS_PROXY_SEGMENTS * 6);
        for point in lines.as_chunks::<3>().0 {
            let radius = (point[0] * point[0] + point[1] * point[1]).sqrt();
            assert!((radius - 1.0).abs() < 1e-5, "hole ring radius: {point:?}");
            assert!(point[2] == 0. || point[2] == 4.);
        }

        let solid = boss_cylinder_proxy("p", Vec2 { x: 5., y: -2. }, 1.5, (-1., 1.), None).unwrap();
        assert!(solid.lines.is_none());
        let (low, high) = proxy_bounds(&solid);
        assert_eq!((low[2], high[2]), (-1., 1.));

        let center = Vec2 { x: 0., y: 0. };
        for (radius, hole) in [(0., None), (2., Some(2.)), (2., Some(3.)), (2., Some(0.))] {
            assert!(boss_cylinder_proxy("p", center, radius, (0., 1.), hole).is_none());
        }
    }

    #[test]
    fn extruded_polygon_proxy_triangulates_concave_footprints() {
        let triangle = [
            Vec2 { x: 0., y: 0. },
            Vec2 { x: 4., y: 0. },
            Vec2 { x: 0., y: 3. },
        ];
        let entry = extruded_polygon_proxy("p", &triangle, (-1., 2.)).unwrap();
        assert_proxy_well_formed(&entry, 8);
        let (low, high) = proxy_bounds(&entry);
        assert_eq!(low, [0., 0., -1.]);
        assert_eq!(high, [4., 3., 2.]);

        let l_shape = [
            Vec2 { x: 0., y: 0. },
            Vec2 { x: 4., y: 0. },
            Vec2 { x: 4., y: 2. },
            Vec2 { x: 2., y: 2. },
            Vec2 { x: 2., y: 4. },
            Vec2 { x: 0., y: 4. },
        ];
        let entry = extruded_polygon_proxy("p", &l_shape, (0., 1.)).unwrap();
        assert_proxy_well_formed(&entry, 20);
        let clockwise: Vec<_> = l_shape.iter().rev().copied().collect();
        let reversed = extruded_polygon_proxy("p", &clockwise, (0., 1.)).unwrap();
        assert_proxy_well_formed(&reversed, 20);
        assert_eq!(proxy_bounds(&entry), proxy_bounds(&reversed));
        assert!(
            entry.normals.as_chunks::<3>().0.iter().any(|n| n[2] > 0.99),
            "top cap faces +Z"
        );

        assert!(extruded_polygon_proxy("p", &triangle[..2], (0., 1.)).is_none());
        let collinear = [
            Vec2 { x: 0., y: 0. },
            Vec2 { x: 1., y: 0. },
            Vec2 { x: 2., y: 0. },
        ];
        assert!(extruded_polygon_proxy("p", &collinear, (0., 1.)).is_none());
        let mut nan = triangle;
        nan[1].x = f64::NAN;
        assert!(extruded_polygon_proxy("p", &nan, (0., 1.)).is_none());
    }

    #[test]
    fn live_frame_helpers_keep_ids_and_matrices_in_sync() {
        let mut buffers = LivePreviewBuffers::default();
        push_live_pose(
            &mut buffers,
            "live-proxy:mount:m1",
            live_translation_matrix(Vec2 { x: 3., y: 4. }, Vec2 { x: 10., y: -2. }),
        );
        push_live_pose(
            &mut buffers,
            "left/sw",
            rigid_2d_delta_matrix(pose(0., 0., 0.), pose(1., 1., 0.), None),
        );
        assert_eq!(buffers.ids, ["live-proxy:mount:m1", "left/sw"]);
        assert_eq!(buffers.matrices.len(), 32);
        let translation = &buffers.matrices[..16];
        assert_eq!(
            [
                translation[0],
                translation[5],
                translation[10],
                translation[15]
            ],
            [1.; 4]
        );
        assert_eq!(
            [translation[12], translation[13], translation[14]],
            [7., -6., 0.]
        );
        assert!(buffers.highlights.is_empty() && buffers.proxies.is_empty());
    }
}
