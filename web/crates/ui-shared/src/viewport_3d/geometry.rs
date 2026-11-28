use boardstudio_model::model::{
    BoardReference, Contour, KeycapSpec, PartKind, PcbModel, PcbPreview, Pose2, ProjectDoc,
    ResolvedModule, SceneDelta, Side, Transform, Vec2,
};
use boardstudio_web_host::renderer_host::{
    LivePreviewBuffers, OutlineContour, SceneMeshEntry, TransientBoardOutline,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

pub(super) fn board_packet(
    revision: u64,
    thickness: f64,
    contours: &[Contour],
    pcb: Option<&PcbPreview>,
    models: &[PcbModel],
) -> Value {
    json!({
        "revision": revision,
        "thickness": thickness,
        "contours": contours,
        "surfaces": pcb.map_or(&[][..], |pcb| &pcb.surfaces),
        "holes": pcb.map_or(&[][..], |pcb| &pcb.holes),
        "models": models
    })
}

pub(super) fn reference_packet(reference: &BoardReference) -> Value {
    json!({ "pose": reference.pose, "elevation": reference.elevation })
}

pub(super) fn keycap_style<'a>(body: &str, specs: &'a [KeycapSpec]) -> Option<(&'a str, String)> {
    let (kind, id) = body.split_once(':')?;
    let spec = specs.iter().find(|spec| spec.id == id)?;
    match kind {
        "keycap" => Some((&spec.color, spec.reference.clone())),
        "keycap-legend" => Some((&spec.legend_color, format!("{} legend", spec.reference))),
        _ => None,
    }
}

/// Apply Core's column-major affine transform exactly once before generic mesh
/// bodies enter the renderer. Core owns module pose and model offsets.
pub(super) fn transformed_module_points(source_positions: &[f32], matrix: &[f64; 16]) -> Vec<f32> {
    let mut positions = vec![0.0; source_positions.len()];
    for index in (0..source_positions.len()).step_by(3) {
        let x = source_positions[index];
        let y = source_positions[index + 1];
        let z = source_positions[index + 2];
        positions[index] = (matrix[0] as f32) * x
            + (matrix[4] as f32) * y
            + (matrix[8] as f32) * z
            + matrix[12] as f32;
        positions[index + 1] = (matrix[1] as f32) * x
            + (matrix[5] as f32) * y
            + (matrix[9] as f32) * z
            + matrix[13] as f32;
        positions[index + 2] = (matrix[2] as f32) * x
            + (matrix[6] as f32) * y
            + (matrix[10] as f32) * z
            + matrix[14] as f32;
    }
    positions
}

pub(super) fn transformed_module_mesh(
    source_positions: &[f32],
    source_normals: &[f32],
    matrix: &[f64; 16],
) -> (Vec<f32>, Vec<f32>) {
    let squared_lengths = [0, 4, 8].map(|index| {
        (matrix[index].powi(2) + matrix[index + 1].powi(2) + matrix[index + 2].powi(2)) as f32
    });
    let positions = transformed_module_points(source_positions, matrix);
    let mut normals = vec![0.0; source_normals.len()];
    for index in (0..source_normals.len()).step_by(3) {
        let nx = source_normals[index] / squared_lengths[0].max(f32::MIN_POSITIVE);
        let ny = source_normals[index + 1] / squared_lengths[1].max(f32::MIN_POSITIVE);
        let nz = source_normals[index + 2] / squared_lengths[2].max(f32::MIN_POSITIVE);
        let a = matrix[0] as f32 * nx + matrix[4] as f32 * ny + matrix[8] as f32 * nz;
        let b = matrix[1] as f32 * nx + matrix[5] as f32 * ny + matrix[9] as f32 * nz;
        let c = matrix[2] as f32 * nx + matrix[6] as f32 * ny + matrix[10] as f32 * nz;
        let length = (a * a + b * b + c * c).sqrt();
        let length = if length > 0.0 { length } else { 1.0 };
        normals[index] = a / length;
        normals[index + 1] = b / length;
        normals[index + 2] = c / length;
    }
    (positions, normals)
}

pub(super) fn layout_module_bodies(
    modules: &[boardstudio_model::model::ResolvedModule],
    document: &boardstudio_model::model::ProjectDoc,
    board_id: &str,
    pcb_top_z: f64,
) -> Vec<serde_json::Value> {
    modules
        .iter()
        .flat_map(|module| {
            let Some(instance) = document
                .modules
                .iter()
                .find(|instance| instance.id == module.id && instance.host_board_id == board_id)
            else {
                return Vec::new();
            };
            let name = document
                .module_definitions
                .iter()
                .find(|definition| definition.id == instance.definition_id)
                .map(|definition| definition.name.as_str())
                .unwrap_or("Mounted module");
            let contour =
                |points: &[_], hole: bool| serde_json::json!({ "points": points, "hole": hole });
            let mut bodies = module
                .board
                .iter()
                .enumerate()
                .map(|(index, solid)| {
                    let mut contours = vec![contour(&solid.points, false)];
                    contours.extend(
                        module
                            .board_holes
                            .iter()
                            .map(|hole| contour(&hole.points, true)),
                    );
                    serde_json::json!({
                        "id": format!("module:{}:pcb:{index}", module.id),
                        "name": format!("{name} · PCB"),
                        "z": solid.z + pcb_top_z,
                        "thickness": solid.height,
                        "contours": contours,
                    })
                })
                .collect::<Vec<_>>();
            bodies.extend(module.volumes.iter().enumerate().map(|(index, volume)| {
                serde_json::json!({
                    "id": format!("module:{}:volume:{index}", module.id),
                    "name": format!("{name} · Assembly volume"),
                    "z": volume.geometry.z + pcb_top_z,
                    "thickness": volume.geometry.height,
                    "contours": [contour(&volume.geometry.points, false)],
                })
            }));
            if instance.attachment == boardstudio_model::model::ModuleAttachment::Board {
                for support in &module.mount_supports {
                    let ring = |diameter: f64, clockwise: bool| {
                        (0..48)
                            .map(|index| {
                                let direction = if clockwise { -1.0 } else { 1.0 };
                                let angle = std::f64::consts::TAU * index as f64 / 48.0;
                                boardstudio_model::model::Vec2 {
                                    x: support.at.x + diameter / 2.0 * (direction * angle).cos(),
                                    y: support.at.y + diameter / 2.0 * (direction * angle).sin(),
                                }
                            })
                            .collect::<Vec<_>>()
                    };
                    bodies.push(serde_json::json!({
                        "id": format!("module:{}:standoff:{}", module.id, support.mount_id),
                        "name": format!("{} · PCB standoff", module.id),
                        "z": support.z + pcb_top_z,
                        "thickness": support.height,
                        "contours": [
                            contour(&ring(support.outer_diameter, false), false),
                            contour(&ring(support.hole_diameter, true), true),
                        ],
                    }));
                }
            }
            bodies
        })
        .collect()
}

/// The single enabled imported-board source for `board_id`, as the canonical
/// preview captures it. The renderer places the PCB, its models and module bodies
/// through this reference (`renderer::math::physical_pcb_transform`), so procedural
/// bodies and Layout 3D picks/projections must use the same board-local -> world map.
#[must_use]
pub fn enabled_board_reference<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> Option<&'a BoardReference> {
    let mut enabled = document
        .board_references
        .iter()
        .filter(|reference| reference.board_id == board_id && reference.enabled);
    let reference = enabled.next()?;
    enabled.next().is_none().then_some(reference)
}

pub(super) const PROCEDURAL_KEYCAP_PREFIX: &str = "keycap-prism:";

/// A procedural or retained mesh resolves picks to its exact Layout part.
#[must_use]
pub fn procedural_part_for_pick(
    document: &ProjectDoc,
    board_id: &str,
    reference: &str,
) -> Option<String> {
    let reference = reference
        .strip_prefix(PROCEDURAL_KEYCAP_PREFIX)
        .unwrap_or(reference);
    let board = document.boards.iter().find(|board| board.id == board_id)?;
    document
        .parts
        .iter()
        .find(|part| part.id == reference && board.part_ids.contains(&part.id))
        .map(|part| part.id.clone())
}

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
/// - placeholders (`part.id`) and procedural keycap prisms (`keycap-prism:<part.id>`) move about their
///   evaluated seat, through the board reference like their geometry;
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
        if switch_definitions.contains(part.definition_id.as_str())
            && !baseline
                .keycap_body_ids
                .contains(format!("keycap:{}", part.id).as_str())
        {
            push(
                format!("{PROCEDURAL_KEYCAP_PREFIX}{}", part.id),
                rigid_2d_delta_matrix(from, to, baseline.board_reference),
            );
        }
        if !baseline.delivered_parts.contains(part.id.as_str()) {
            push(
                part.id.clone(),
                rigid_2d_delta_matrix(from, to, baseline.board_reference),
            );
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
    }))
}

/// Whether `next` still renders `board_id` as the canonical scene captured from
/// `prev` apart from part placement: same parts, nets, routing, thickness, board
/// reference, mounted modules (and their resolved scenes), referenced definitions,
/// and every board Part equal except `pose`/`anchor`. Only then may a retained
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
    if a.part_ids != b.part_ids
        || a.net_ids != b.net_ids
        || a.traces != b.traces
        || a.vias != b.vias
        || a.thickness != b.thickness
        || prev.assets != next.assets
        || prev.keycaps != next.keycaps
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

/// Board-local part placement, then the board reference (rotation about Z,
/// translation and elevation) exactly as `physical_pcb_transform` applies it.
#[derive(Clone, Copy)]
struct PrismPlacement {
    center: Vec2,
    rotation_deg: f64,
    reference: Option<(Vec2, f64, f32)>,
}

impl PrismPlacement {
    fn apply(self, lx: f32, ly: f32, z: f32) -> [f32; 3] {
        let (sin, cos) = (self.rotation_deg as f32).to_radians().sin_cos();
        let x = self.center.x as f32 + lx * cos - ly * sin;
        let y = self.center.y as f32 + lx * sin + ly * cos;
        let Some((at, rotation, elevation)) = self.reference else {
            return [x, y, z];
        };
        let (sin, cos) = (rotation as f32).to_radians().sin_cos();
        [
            at.x as f32 + x * cos - y * sin,
            at.y as f32 + x * sin + y * cos,
            z + elevation,
        ]
    }
}

fn push_tapered_prism(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    placement: PrismPlacement,
    near: (f32, f32),
    far: (f32, f32),
    z_range: (f32, f32),
) {
    // `near` sits at `z_range.0` (the board face). Back-side parts grow toward -Z,
    // so order the faces by Z to keep the quad winding outward under `Cull::Back`.
    let (bottom, top, (z0, z1)) = if z_range.0 <= z_range.1 {
        (near, far, z_range)
    } else {
        (far, near, (z_range.1, z_range.0))
    };
    let (bw, bd) = (bottom.0 * 0.5, bottom.1 * 0.5);
    let (tw, td) = (top.0 * 0.5, top.1 * 0.5);
    let xform = |lx: f32, ly: f32, z: f32| placement.apply(lx, ly, z);
    let c = [
        xform(-bw, -bd, z0),
        xform(bw, -bd, z0),
        xform(bw, bd, z0),
        xform(-bw, bd, z0),
        xform(-tw, -td, z1),
        xform(tw, -td, z1),
        xform(tw, td, z1),
        xform(-tw, td, z1),
    ];
    let quads = [
        [3, 2, 1, 0], // bottom
        [4, 5, 6, 7], // top
        [0, 1, 5, 4], // front (-y)
        [1, 2, 6, 5], // right (+x)
        [2, 3, 7, 6], // back (+y)
        [3, 0, 4, 7], // left (-x)
    ];
    for [i0, i1, i2, i3] in quads {
        let (p0, p1, p2, p3) = (c[i0], c[i1], c[i2], c[i3]);
        let ax = p1[0] - p0[0];
        let ay = p1[1] - p0[1];
        let az = p1[2] - p0[2];
        let bx = p2[0] - p0[0];
        let by = p2[1] - p0[1];
        let bz = p2[2] - p0[2];
        let nx = ay * bz - az * by;
        let ny = az * bx - ax * bz;
        let nz = ax * by - ay * bx;
        let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-6);
        let n = [nx / len, ny / len, nz / len];
        for p in [p0, p1, p2, p0, p2, p3] {
            positions.extend_from_slice(&p);
            normals.extend_from_slice(&n);
        }
    }
}

/// Canonical PCB-preview model albedo (`renderer` loaded-model colour
/// `[0.70, 0.73, 0.77]`, theme-independent), so the in-place upgrade from
/// procedural prisms to vendor models does not flash a different palette.
const CANONICAL_MODEL_COLOR: &str = "#b3bac4";

/// Build procedural 3D bodies/keycaps for visible parts on `board_id`, skipping
/// component housings whose `part.id` already has a delivered 3D model (keyed by
/// Part, never by the `reference` mirrored halves share) and switch keycaps whose
/// `part.id` already has a generated CAD keycap.
pub(super) fn procedural_layout_bodies_filtered(
    document: &ProjectDoc,
    scene_transforms: Option<&[Transform]>,
    transient: bool,
    board_id: &str,
    thickness: f64,
    skip_component_part_ids: &BTreeSet<&str>,
    skip_keycap_part_ids: &BTreeSet<&str>,
) -> Vec<SceneMeshEntry> {
    let visible = boardstudio_web_ui_model::tree::board_visible_parts(document, board_id);
    let definitions: BTreeMap<_, _> = document
        .definitions
        .iter()
        .map(|def| (def.id.as_str(), def))
        .collect();
    let transforms: BTreeMap<_, _> = scene_transforms
        .into_iter()
        .flatten()
        .map(|t| (t.id.as_str(), t.pose))
        .collect();
    let reference = enabled_board_reference(document, board_id).map(|reference| {
        (
            reference.pose.at,
            reference.pose.rotation,
            reference.elevation as f32,
        )
    });
    let board_top = thickness as f32;
    let entry = |part: &boardstudio_model::model::Part,
                 (positions, normals): (Vec<f32>, Vec<f32>)| {
        SceneMeshEntry {
            id: part.id.clone(),
            name: Some(part.reference.clone()),
            color: Some(CANONICAL_MODEL_COLOR.to_owned()),
            positions: Rc::from(positions),
            normals: Rc::from(normals),
            colors: None,
            lines: None,
        }
    };
    let prism = |placement, near, far, z_range| {
        let mut mesh = (Vec::with_capacity(108), Vec::with_capacity(108));
        push_tapered_prism(&mut mesh.0, &mut mesh.1, placement, near, far, z_range);
        mesh
    };
    let mut entries = Vec::with_capacity(visible.len() * 2);
    for part in visible {
        if transient && !transforms.contains_key(part.id.as_str()) {
            continue;
        }
        let Some(definition) = definitions.get(part.definition_id.as_str()).copied() else {
            continue;
        };
        let pose = transforms
            .get(part.id.as_str())
            .copied()
            .unwrap_or(part.pose);
        let placement = PrismPlacement {
            center: pose.at,
            rotation_deg: pose.rotation,
            reference,
        };
        let dir = if part.side == Side::Back { -1.0 } else { 1.0 };
        let z_base = if part.side == Side::Back {
            0.0
        } else {
            board_top
        };
        if definition.kind == PartKind::Switch {
            if !skip_component_part_ids.contains(part.id.as_str()) {
                entries.push(entry(
                    part,
                    prism(
                        placement,
                        (
                            boardstudio_model::courtyard::SWITCH_BODY_MM as f32,
                            boardstudio_model::courtyard::SWITCH_BODY_MM as f32,
                        ),
                        (13.2, 13.2),
                        (z_base, z_base + dir * 3.2),
                    ),
                ));
            }
            if !skip_keycap_part_ids.contains(part.id.as_str()) {
                let cap = part
                    .keycap
                    .or(definition.keycap)
                    .unwrap_or(Vec2 { x: 18.0, y: 18.0 });
                let bw = (cap.x as f32 - 0.9).max(6.0);
                let bd = (cap.y as f32 - 0.9).max(6.0);
                let mut cap = entry(
                    part,
                    prism(
                        placement,
                        (bw, bd),
                        ((bw - 3.6).max(4.0), (bd - 3.6).max(4.0)),
                        (z_base + dir * 3.2, z_base + dir * 9.0),
                    ),
                );
                cap.id = format!("{PROCEDURAL_KEYCAP_PREFIX}{}", part.id);
                entries.push(cap);
            }
        } else if !skip_component_part_ids.contains(part.id.as_str()) {
            let courtyard = definition.effective_courtyard(part.keycap);
            let (min_x, max_x, min_y, max_y) = courtyard.points.iter().fold(
                (
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                ),
                |(x0, x1, y0, y1), p| (x0.min(p.x), x1.max(p.x), y0.min(p.y), y1.max(p.y)),
            );
            let w = if min_x.is_finite() {
                (max_x - min_x).clamp(2.0, 60.0) as f32
            } else {
                8.0
            };
            let d = if min_y.is_finite() {
                (max_y - min_y).clamp(2.0, 60.0) as f32
            } else {
                8.0
            };
            let h = match definition.kind {
                PartKind::Encoder => 6.0,
                PartKind::Controller => 3.6,
                _ => 2.4,
            };
            entries.push(entry(
                part,
                prism(
                    placement,
                    (w, d),
                    (w * 0.96, d * 0.96),
                    (z_base, z_base + dir * h),
                ),
            ));
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    use boardstudio_model::model::{
        BoardContours, CopperTrace, CopperVia, ModuleDefinition, MountedModule, Net, PartAnchor,
        PartOutline, Vec3,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};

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
    fn live_buffers_follow_mirrored_ids_model_seats_and_cad_keycap_bodies() {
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
            assert_eq!(buffers.ids[0], cap_id);
            assert_eq!(
                buffers.ids.len(),
                if board_reference.is_some() { 1 } else { 2 }
            );
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: board_reference
                    .map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let before = placement(transforms[0].pose).apply(2., -1., 8.);
            let after = placement(target.transforms[0].pose).apply(2., -1., 8.);
            let cap_matrix = buffers.matrices.as_chunks::<16>().0[0].map(f64::from);
            for (actual, expected) in transformed_module_points(&before, &cap_matrix)
                .iter()
                .zip(after)
            {
                assert!((actual - expected).abs() < 1e-5);
            }
            assert_eq!(
                procedural_part_for_pick(&document, "board", cap_id).as_deref(),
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
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(
            fallback
                .iter()
                .map(|body| body.id.as_str())
                .collect::<Vec<_>>(),
            ["left/sw", "keycap-prism:left/sw"]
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
        let changes: [(&str, DocumentEdit); 15] = [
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

    #[test]
    fn imported_board_preserves_contours_and_reference_transform() {
        use boardstudio_model::model::{Pose2, Vec2};
        let contours = [Contour {
            points: vec![Vec2 { x: 10., y: 20. }],
            hole: true,
        }];
        let reference = BoardReference {
            id: "ref".into(),
            board_id: "board".into(),
            asset_id: "asset".into(),
            enabled: true,
            pose: Pose2 {
                at: Vec2 { x: 17.25, y: -8.5 },
                rotation: 31.,
            },
            elevation: 4.75,
            model_assets: Default::default(),
        };
        assert_eq!(
            board_packet(8, 1.6, &contours, None, &[])["contours"],
            json!(contours)
        );
        assert_eq!(
            reference_packet(&reference),
            json!({
                "pose": { "at": { "x": 17.25, "y": -8.5 }, "rotation": 31.0 },
                "elevation": 4.75
            })
        );
    }

    #[test]
    fn keycap_and_legend_use_their_qualified_specification() {
        use boardstudio_model::model::{KeycapMount, KeycapProfile, Pose2, Side, Vec2};
        let point = Vec2 { x: 1., y: 1. };
        let spec = KeycapSpec {
            id: "left:part".into(),
            reference: "SW1".into(),
            profile: KeycapProfile::Sa,
            mount: KeycapMount::Mx,
            row: 1,
            size: point,
            top_size: point,
            height: 3.,
            tilt: 0.,
            dish_depth: 0.,
            spherical: true,
            wall_thickness: 1.,
            pose: Pose2 {
                at: point,
                rotation: 0.,
            },
            side: Side::Front,
            z: 2.,
            travel: 4.,
            legend: "A".into(),
            color: "#000000".into(),
            legend_color: "#ffffff".into(),
        };
        let specs = [spec];
        assert_eq!(
            keycap_style("keycap:left:part", &specs),
            Some(("#000000", "SW1".into()))
        );
        assert_eq!(
            keycap_style("keycap-legend:left:part", &specs),
            Some(("#ffffff", "SW1 legend".into()))
        );
        assert!(keycap_style("keycap:right:part", &specs).is_none());
        assert!(keycap_style("other:left:part", &specs).is_none());
    }

    #[test]
    fn generic_layout_module_projection_preserves_board_holes_and_omits_opening_voids() {
        use boardstudio_model::model::{
            CaseOpening, ModuleAttachment, ModuleSupportGeometry, MountedModule, ProjectDoc,
            ResolvedModule, Side, Vec2,
        };

        let mut document = ProjectDoc::empty("project-1", "Generic module");
        document.modules.push(MountedModule {
            id: "placement-generic".into(),
            definition_id: "definition-generic".into(),
            host_board_id: "board-1".into(),
            host_instance_id: None,
            host_face: Side::Front,
            facing_face: Side::Front,
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
            gap: 0.0,
            attachment: ModuleAttachment::Board,
            detached: false,
            connection: None,
            service_clearance: 0.0,
            mount_supports: vec![],
        });
        let polygon = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 6.0, y: 0.0 },
            Vec2 { x: 6.0, y: 2.0 },
            Vec2 { x: 2.0, y: 2.0 },
            Vec2 { x: 2.0, y: 6.0 },
            Vec2 { x: 0.0, y: 6.0 },
        ];
        let module = ResolvedModule {
            id: "placement-generic".into(),
            definition_id: "definition-generic".into(),
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
            midplane_z: 1.6,
            flipped: false,
            board: vec![CaseOpening {
                points: polygon.clone(),
                z: 0.0,
                height: 1.2,
            }],
            pcb_source: None,
            round_drills: vec![],
            board_holes: vec![boardstudio_model::model::Contour {
                points: vec![
                    Vec2 { x: 0.5, y: 0.5 },
                    Vec2 { x: 0.5, y: 1.5 },
                    Vec2 { x: 1.5, y: 1.5 },
                    Vec2 { x: 1.5, y: 0.5 },
                ],
                hole: true,
            }],
            volumes: vec![boardstudio_model::model::ModuleVolume {
                id: "volume-1".into(),
                geometry: CaseOpening {
                    points: polygon,
                    z: 1.2,
                    height: 0.4,
                },
                purpose: "assembly".into(),
                source: "fixture".into(),
                qualified: true,
            }],
            openings: vec![boardstudio_model::model::ModuleVolume {
                id: "clearance-void".into(),
                geometry: CaseOpening {
                    points: vec![
                        Vec2 { x: 2.5, y: 2.5 },
                        Vec2 { x: 3.5, y: 2.5 },
                        Vec2 { x: 3.5, y: 3.5 },
                    ],
                    z: 1.0,
                    height: 3.0,
                },
                purpose: "connector-clearance".into(),
                source: "fixture".into(),
                qualified: true,
            }],
            mounts: vec![],
            mount_supports: vec![ModuleSupportGeometry {
                mount_id: "support-1".into(),
                at: Vec2 { x: 4.0, y: 1.0 },
                outer_diameter: 2.0,
                hole_diameter: 0.8,
                z: 0.0,
                height: 1.0,
            }],
            footprints: vec![],
            models: vec![],
            gates: vec![],
        };

        let bodies = layout_module_bodies(&[module], &document, "board-1", 1.6);
        assert_eq!(bodies.len(), 3, "PCB, assembly volume and standoff only");
        assert_eq!(bodies[0]["id"], "module:placement-generic:pcb:0");
        assert_eq!(bodies[0]["contours"].as_array().unwrap().len(), 2);
        assert_eq!(bodies[0]["contours"][1]["hole"], true);
        assert_eq!(
            bodies[0]["contours"][0]["points"].as_array().unwrap().len(),
            6
        );
        assert_eq!(bodies[1]["id"], "module:placement-generic:volume:0");
        assert_eq!(
            bodies[2]["id"],
            "module:placement-generic:standoff:support-1"
        );
        assert_eq!(bodies[2]["contours"][1]["hole"], true);
        assert!(
            bodies
                .iter()
                .all(|body| !body["id"].as_str().unwrap().contains("clearance-void"))
        );
    }
    #[test]
    fn layout_module_model_normals_follow_nonuniform_core_scale() {
        let diagonal = std::f32::consts::FRAC_1_SQRT_2;
        let matrix = [
            2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let (_, normals) =
            transformed_module_mesh(&[0.0, 0.0, 0.0], &[diagonal, diagonal, 0.0], &matrix);
        assert!((normals[0] - 1.0 / 5.0_f32.sqrt()).abs() < 1e-5);
        assert!((normals[1] - 2.0 / 5.0_f32.sqrt()).abs() < 1e-5);
    }

    #[test]
    fn module_edges_use_the_same_transform_as_the_mesh() {
        let matrix = [
            2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 10.0, 20.0, 30.0, 1.0,
        ];
        assert_eq!(
            transformed_module_points(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &matrix),
            [12.0, 26.0, 42.0, 18.0, 35.0, 54.0],
        );
    }

    #[test]
    fn procedural_layout_bodies_generate_switch_keycap_and_component_meshes() {
        use boardstudio_model::model::{Part, PartDefinition, Pose2, Side, Transform, Vec2};
        use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};

        let doc = TestDoc::new("proc")
            .board("board-1", &["sw1", "u1"])
            .part("sw1", 0.0, 0.0)
            .with(|doc| {
                let mut mcu_def: PartDefinition = doc.definitions[0].clone();
                mcu_def.id = "def-mcu".into();
                mcu_def.name = "Controller".into();
                mcu_def.kind = PartKind::Controller;
                mcu_def.courtyard = vec![
                    Vec2 { x: -9.0, y: -17.0 },
                    Vec2 { x: 9.0, y: -17.0 },
                    Vec2 { x: 9.0, y: 17.0 },
                    Vec2 { x: -9.0, y: 17.0 },
                ];
                doc.definitions.push(mcu_def);
                doc.parts.push(Part {
                    id: "u1".into(),
                    definition_id: "def-mcu".into(),
                    reference: "U1".into(),
                    pose: Pose2 {
                        at: Vec2 { x: 30.0, y: 10.0 },
                        rotation: 0.0,
                    },
                    side: Side::Front,
                    anchor: None,
                    keycap: None,
                    outline: None,
                    locked: None,
                    properties: None,
                    generator_parameters: None,
                });
            })
            .build();
        let mut scene = (*empty_scene(1)).clone();
        scene.transforms = vec![Transform {
            id: "sw1".into(),
            pose: Pose2 {
                at: Vec2 { x: 5.0, y: -5.0 },
                rotation: 15.0,
            },
        }];
        let none = BTreeSet::new();
        let bodies = procedural_layout_bodies_filtered(
            &doc,
            Some(&scene.transforms),
            false,
            "board-1",
            1.6,
            &none,
            &none,
        );
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[0].id, "sw1");
        assert_eq!(bodies[1].id, "keycap-prism:sw1");
        assert_eq!(bodies[2].id, "u1");
        for entry in &bodies {
            assert_eq!(entry.positions.len(), 108);
            assert_eq!(entry.normals.len(), 108);
            assert!(entry.positions.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn delivered_model_skips_only_its_own_mirrored_half() {
        use boardstudio_web_runtime::test_support::TestDoc;
        let doc = TestDoc::new("proc")
            .board("board-1", &["u1", "mirror/u1"])
            .part("u1", 10.0, 0.0)
            .part("mirror/u1", -10.0, 0.0)
            .with(|doc| {
                doc.definitions[0].kind = PartKind::Controller;
                for part in &mut doc.parts {
                    part.reference = "U1".into();
                }
            })
            .build();
        let bodies = procedural_layout_bodies_filtered(
            &doc,
            None,
            false,
            "board-1",
            1.6,
            &BTreeSet::from(["u1"]),
            &BTreeSet::new(),
        );
        let ids: Vec<_> = bodies.iter().map(|body| body.id.as_str()).collect();
        assert_eq!(ids, ["mirror/u1"]);
    }

    /// Every triangle's stored normal and winding point away from its prism centre,
    /// so back-face culling keeps front and back parts solid.
    #[test]
    fn procedural_prisms_face_outward_on_both_board_sides() {
        use boardstudio_web_runtime::test_support::TestDoc;
        let none = BTreeSet::new();

        for side in [Side::Front, Side::Back] {
            let doc = TestDoc::new("proc")
                .board("board-1", &["sw1"])
                .part("sw1", 4.0, -3.0)
                .with(|doc| doc.parts[0].side = side.clone())
                .build();
            let bodies =
                procedural_layout_bodies_filtered(&doc, None, false, "board-1", 1.6, &none, &none);
            assert_eq!(bodies.len(), 2);
            for body in &bodies {
                let points = body.positions.as_chunks::<3>().0;
                let centre = points.iter().fold([0.0_f32; 3], |acc, p| {
                    [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]]
                });
                let centre = centre.map(|v| v / points.len() as f32);
                if side == Side::Back {
                    assert!(
                        points.iter().all(|p| p[2] <= 0.0),
                        "back parts hang below the board"
                    );
                }
                for (triangle, normal) in points
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .zip(body.normals.as_chunks::<3>().0.iter().step_by(3))
                {
                    let [a, b, c] = triangle;
                    let (u, v) = (
                        [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                        [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                    );
                    let winding = [
                        u[1] * v[2] - u[2] * v[1],
                        u[2] * v[0] - u[0] * v[2],
                        u[0] * v[1] - u[1] * v[0],
                    ];
                    let outward = [a[0] - centre[0], a[1] - centre[1], a[2] - centre[2]];
                    let dot =
                        |n: &[f32; 3]| n[0] * outward[0] + n[1] * outward[1] + n[2] * outward[2];
                    assert!(dot(&winding) > 0.0, "{side:?} winding faces inward");
                    assert!(dot(normal) > 0.0, "{side:?} normal faces inward");
                }
            }
        }
    }

    #[test]
    fn procedural_bodies_and_picks_follow_the_enabled_board_reference() {
        use boardstudio_model::model::{Pose2, Vec2};
        use boardstudio_web_runtime::test_support::TestDoc;
        let none = BTreeSet::new();

        let reference = BoardReference {
            id: "ref".into(),
            board_id: "board-1".into(),
            asset_id: "asset".into(),
            enabled: true,
            pose: Pose2 {
                at: Vec2 { x: 100.0, y: 50.0 },
                rotation: 90.0,
            },
            elevation: 2.0,
            model_assets: Default::default(),
        };
        let doc = TestDoc::new("proc")
            .board("board-1", &["sw1"])
            .part("sw1", 10.0, 0.0)
            .with(|doc| doc.board_references.push(reference.clone()))
            .build();
        assert_eq!(enabled_board_reference(&doc, "board-1"), Some(&reference));
        let bodies =
            procedural_layout_bodies_filtered(&doc, None, false, "board-1", 1.6, &none, &none);
        let points = bodies[0].positions.as_chunks::<3>().0;
        let centre = points.iter().fold([0.0_f32; 3], |acc, p| {
            [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]]
        });
        let [x, y, z] = centre.map(|v| v / points.len() as f32);
        // Board-local (10, 0) rotated 90 degrees then offset by (100, 50); lifted by elevation.
        assert!(
            (x - 100.0).abs() < 1e-3 && (y - 60.0).abs() < 1e-3,
            "({x}, {y})"
        );
        assert!(z > 1.6 + 2.0);

        assert_eq!(
            procedural_part_for_pick(&doc, "board-1", "sw1").as_deref(),
            Some("sw1")
        );
        assert_eq!(procedural_part_for_pick(&doc, "board-2", "sw1"), None);
        assert_eq!(procedural_part_for_pick(&doc, "board-1", "pcb"), None);

        let mut duplicate = doc.clone();
        duplicate.board_references.push(BoardReference {
            id: "ref-2".into(),
            ..reference
        });
        assert_eq!(enabled_board_reference(&duplicate, "board-1"), None);
    }

    #[test]
    fn filtered_procedural_bodies_skip_delivered_models_and_cad_keycaps() {
        use boardstudio_web_runtime::test_support::TestDoc;

        let doc = TestDoc::new("proc")
            .board("board-1", &["sw1"])
            .part("sw1", 0.0, 0.0)
            .build();
        let empty = BTreeSet::new();
        let model_delivered = BTreeSet::from(["sw1"]);
        let keycap_ready = BTreeSet::from(["sw1"]);

        assert_eq!(
            procedural_layout_bodies_filtered(&doc, None, false, "board-1", 1.6, &empty, &empty)
                .len(),
            2,
            "missing model + missing CAD keycap -> housing and keycap"
        );
        assert_eq!(
            procedural_layout_bodies_filtered(
                &doc,
                None,
                false,
                "board-1",
                1.6,
                &model_delivered,
                &empty
            )
            .len(),
            1,
            "delivered switch model keeps procedural keycap until CAD keycap arrives"
        );
        assert_eq!(
            procedural_layout_bodies_filtered(
                &doc,
                None,
                false,
                "board-1",
                1.6,
                &model_delivered,
                &keycap_ready,
            )
            .len(),
            0,
            "delivered switch model + CAD keycap emits zero fallback prisms"
        );
    }
}
