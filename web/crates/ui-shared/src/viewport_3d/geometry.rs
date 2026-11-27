use boardstudio_model::model::{
    BoardReference, Contour, KeycapSpec, PartKind, PcbPreview, ProjectDoc, SceneDelta, Side, Vec2,
};
use boardstudio_web_host::renderer_host::SceneMeshEntry;
use serde_json::{Value, json};
use std::{collections::BTreeMap, rc::Rc};

pub(super) fn board_packet(
    revision: u64,
    thickness: f64,
    contours: &[Contour],
    pcb: Option<&PcbPreview>,
) -> Value {
    json!({
        "revision": revision,
        "thickness": thickness,
        "contours": contours,
        "surfaces": pcb.map_or(&[][..], |pcb| &pcb.surfaces),
        "holes": pcb.map_or(&[][..], |pcb| &pcb.holes),
        "models": pcb.map_or(&[][..], |pcb| &pcb.models)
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

fn push_tapered_prism(
    positions: &mut Vec<f32>,
    normals: &mut Vec<f32>,
    center: Vec2,
    rotation_deg: f64,
    bottom: (f32, f32),
    top: (f32, f32),
    z_range: (f32, f32),
) {
    let (bw, bd) = (bottom.0 * 0.5, bottom.1 * 0.5);
    let (tw, td) = (top.0 * 0.5, top.1 * 0.5);
    let (z0, z1) = z_range;
    let (sin, cos) = (rotation_deg as f32).to_radians().sin_cos();
    let xform = |lx: f32, ly: f32, z: f32| -> [f32; 3] {
        [
            center.x as f32 + lx * cos - ly * sin,
            center.y as f32 + lx * sin + ly * cos,
            z,
        ]
    };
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

/// Build fast synchronous procedural 3D meshes (switches, keycaps, and parts)
/// directly from `ProjectDoc` + `SceneDelta` so frame 0 renders immediately
/// without waiting on `preview_pcb` or vendor `.wrl`/`.step` decoding.
pub(super) fn procedural_layout_bodies(
    document: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    thickness: f64,
    theme: &str,
) -> Vec<SceneMeshEntry> {
    let visible = boardstudio_web_ui_model::tree::board_visible_parts(document, board_id);
    let definitions: BTreeMap<_, _> = document
        .definitions
        .iter()
        .map(|def| (def.id.as_str(), def))
        .collect();
    let transforms: BTreeMap<_, _> = scene
        .transforms
        .iter()
        .map(|t| (t.id.as_str(), t.pose))
        .collect();
    let keycap_color = if theme == "dark" {
        "#323846"
    } else {
        "#f1f4f8"
    };
    let switch_color = if theme == "dark" {
        "#505a6b"
    } else {
        "#7d8a99"
    };
    let part_color = if theme == "dark" {
        "#7c899b"
    } else {
        "#596c86"
    };
    let board_top = thickness as f32;
    let mut entries = Vec::with_capacity(visible.len() * 2);
    for part in visible {
        let Some(definition) = definitions.get(part.definition_id.as_str()).copied() else {
            continue;
        };
        let pose = transforms
            .get(part.id.as_str())
            .copied()
            .unwrap_or(part.pose);
        let dir = if part.side == Side::Back { -1.0 } else { 1.0 };
        let z_base = if part.side == Side::Back {
            0.0
        } else {
            board_top
        };
        if definition.kind == PartKind::Switch {
            let cap = part
                .keycap
                .or(definition.keycap)
                .unwrap_or(Vec2 { x: 18.0, y: 18.0 });
            let (mut sw_pos, mut sw_norm) = (Vec::with_capacity(108), Vec::with_capacity(108));
            push_tapered_prism(
                &mut sw_pos,
                &mut sw_norm,
                pose.at,
                pose.rotation,
                (14.0, 14.0),
                (13.2, 13.2),
                (z_base, z_base + dir * 3.2),
            );
            entries.push(SceneMeshEntry {
                id: part.id.clone(),
                name: Some(part.reference.clone()),
                color: Some(switch_color.to_owned()),
                positions: Rc::from(sw_pos),
                normals: Rc::from(sw_norm),
                colors: None,
                lines: None,
            });
            let (mut cap_pos, mut cap_norm) = (Vec::with_capacity(108), Vec::with_capacity(108));
            let bw = (cap.x as f32 - 0.9).max(6.0);
            let bd = (cap.y as f32 - 0.9).max(6.0);
            push_tapered_prism(
                &mut cap_pos,
                &mut cap_norm,
                pose.at,
                pose.rotation,
                (bw, bd),
                ((bw - 3.6).max(4.0), (bd - 3.6).max(4.0)),
                (z_base + dir * 3.2, z_base + dir * 9.0),
            );
            entries.push(SceneMeshEntry {
                id: part.id.clone(),
                name: Some(part.reference.clone()),
                color: Some(keycap_color.to_owned()),
                positions: Rc::from(cap_pos),
                normals: Rc::from(cap_norm),
                colors: None,
                lines: None,
            });
        } else {
            let (min_x, max_x, min_y, max_y) = definition.courtyard.iter().fold(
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
            let (mut pos, mut norm) = (Vec::with_capacity(108), Vec::with_capacity(108));
            push_tapered_prism(
                &mut pos,
                &mut norm,
                pose.at,
                pose.rotation,
                (w, d),
                (w * 0.96, d * 0.96),
                (z_base, z_base + dir * h),
            );
            entries.push(SceneMeshEntry {
                id: part.id.clone(),
                name: Some(part.reference.clone()),
                color: Some(part_color.to_owned()),
                positions: Rc::from(pos),
                normals: Rc::from(norm),
                colors: None,
                lines: None,
            });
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
            board_packet(8, 1.6, &contours, None)["contours"],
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
        let bodies = procedural_layout_bodies(&doc, &scene, "board-1", 1.6, "dark");
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[0].id, "sw1");
        assert_eq!(bodies[1].id, "sw1");
        assert_eq!(bodies[2].id, "u1");
        for entry in &bodies {
            assert_eq!(entry.positions.len(), 108);
            assert_eq!(entry.normals.len(), 108);
            assert!(entry.positions.iter().all(|v| v.is_finite()));
        }
    }
}
