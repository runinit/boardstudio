use boardstudio_model::model::{
    BoardReference, Contour, KeycapSpec, PartKind, PcbModel, PcbPreview, ProjectDoc, Side,
    Transform, Vec2,
};
use boardstudio_web_host::renderer_host::SceneMeshEntry;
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

/// Board-local part placement, then the board reference (rotation about Z,
/// translation and elevation) exactly as `physical_pcb_transform` applies it.
#[derive(Clone, Copy)]
pub(super) struct PrismPlacement {
    pub(super) center: Vec2,
    pub(super) rotation_deg: f64,
    pub(super) reference: Option<(Vec2, f64, f32)>,
}

impl PrismPlacement {
    pub(super) fn apply(self, lx: f32, ly: f32, z: f32) -> [f32; 3] {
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
        } else if !skip_component_part_ids.contains(part.id.as_str())
            && definition.kind != PartKind::Utility
            && !part.is_visual_only()
        {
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
            // Seat the prism on the courtyard centroid (mirrored on the back
            // face, like pads and delivered models) so asymmetric footprints
            // align with their pads instead of the pose origin.
            let center = if min_x.is_finite() && min_y.is_finite() {
                boardstudio_core_kernel::geometry::part_to_world(
                    Vec2 {
                        x: (min_x + max_x) * 0.5,
                        y: (min_y + max_y) * 0.5,
                    },
                    &pose,
                    part.side.clone(),
                )
            } else {
                pose.at
            };
            let placement = PrismPlacement {
                center,
                ..placement
            };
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

    #[test]
    fn procedural_bodies_skip_utility_and_visual_only_parts() {
        use boardstudio_model::model::{Part, PartDefinition, Pose2};
        use boardstudio_web_runtime::test_support::TestDoc;

        let doc = TestDoc::new("proc")
            .board("board-1", &["sw1", "u1", "fix1"])
            .part("sw1", 0.0, 0.0)
            .with(|doc| {
                let base = doc.definitions[0].clone();
                for (id, kind, courtyard) in [
                    ("def-util", PartKind::Utility, Vec::new()),
                    (
                        "def-fix",
                        PartKind::Controller,
                        vec![
                            Vec2 { x: -9.0, y: -17.0 },
                            Vec2 { x: 9.0, y: -17.0 },
                            Vec2 { x: 9.0, y: 17.0 },
                        ],
                    ),
                ] {
                    doc.definitions.push(PartDefinition {
                        id: id.into(),
                        kind,
                        courtyard,
                        ..base.clone()
                    });
                }
                for (id, definition_id, visual_only) in
                    [("u1", "def-util", false), ("fix1", "def-fix", true)]
                {
                    doc.parts.push(Part {
                        id: id.into(),
                        definition_id: definition_id.into(),
                        reference: id.to_uppercase(),
                        pose: Pose2 {
                            at: Vec2 { x: 30.0, y: 10.0 },
                            rotation: 0.0,
                        },
                        side: Side::Front,
                        anchor: None,
                        keycap: None,
                        outline: None,
                        locked: None,
                        properties: visual_only.then(|| {
                            BTreeMap::from([("visualOnly".to_string(), Value::Bool(true))])
                        }),
                        generator_parameters: None,
                    });
                }
            })
            .build();
        let none = BTreeSet::new();
        let bodies =
            procedural_layout_bodies_filtered(&doc, None, false, "board-1", 1.6, &none, &none);
        assert_eq!(
            bodies
                .iter()
                .map(|body| body.id.as_str())
                .collect::<Vec<_>>(),
            ["sw1", "keycap-prism:sw1"],
            "utility parts and visual-only assembly members emit no fallback prisms"
        );
    }

    #[test]
    fn procedural_component_prisms_center_on_asymmetric_courtyard_centroids() {
        use boardstudio_model::model::{Part, Pose2};
        use boardstudio_web_runtime::test_support::TestDoc;

        // Courtyard x in [4, 12], y in [-3, 1]: centroid (8, -1), size 8 x 4.
        let courtyard = vec![
            Vec2 { x: 4.0, y: -3.0 },
            Vec2 { x: 12.0, y: -3.0 },
            Vec2 { x: 12.0, y: 1.0 },
            Vec2 { x: 4.0, y: 1.0 },
        ];
        for (side, expected) in [(Side::Front, (18.0, 19.0)), (Side::Back, (2.0, 19.0))] {
            let doc = TestDoc::new("proc")
                .board("board-1", &["u1"])
                .switch_definition()
                .with(|doc| {
                    let mut definition = doc.definitions[0].clone();
                    definition.id = "def-comp".into();
                    definition.kind = PartKind::Controller;
                    definition.courtyard.clone_from(&courtyard);
                    doc.definitions.push(definition);
                    doc.parts.push(Part {
                        id: "u1".into(),
                        definition_id: "def-comp".into(),
                        reference: "U1".into(),
                        pose: Pose2 {
                            at: Vec2 { x: 10.0, y: 20.0 },
                            rotation: 0.0,
                        },
                        side: side.clone(),
                        anchor: None,
                        keycap: None,
                        outline: None,
                        locked: None,
                        properties: None,
                        generator_parameters: None,
                    });
                })
                .build();
            let none = BTreeSet::new();
            let bodies =
                procedural_layout_bodies_filtered(&doc, None, false, "board-1", 1.6, &none, &none);
            assert_eq!(bodies.len(), 1, "{side:?}");
            let (mut min_x, mut max_x, mut min_y, mut max_y) = (
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
            );
            for vertex in bodies[0].positions.as_chunks::<3>().0 {
                min_x = min_x.min(vertex[0]);
                max_x = max_x.max(vertex[0]);
                min_y = min_y.min(vertex[1]);
                max_y = max_y.max(vertex[1]);
            }
            assert_eq!((max_x - min_x) as f64, 8.0, "width from bounds, {side:?}");
            assert_eq!((max_y - min_y) as f64, 4.0, "depth from bounds, {side:?}");
            let center = (
                f64::from((min_x + max_x) * 0.5),
                f64::from((min_y + max_y) * 0.5),
            );
            assert!(
                (center.0 - expected.0).abs() < 1e-4 && (center.1 - expected.1).abs() < 1e-4,
                "{center:?} != {expected:?} on {side:?}"
            );
        }
    }
}
