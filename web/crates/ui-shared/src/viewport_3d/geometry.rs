use boardstudio_model::model::{
    BoardReference, Contour, KeycapBoardSettings, KeycapConfiguration, KeycapMount, Matrix,
    MechanicalSwitchFamily, Part, PartDefinition, PartKind, PcbModel, PcbPreview, Pose2,
    ProjectDoc, Side, Transform, Vec2,
};
use boardstudio_web_host::renderer_host::{LegendDecal, SceneMeshEntry};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

mod keycap;
mod legend;

use boardstudio_model::keycaps::{keycap_display_size, resolve_keycap_colors};
pub(super) use keycap::PrismPlacement;
#[cfg(test)]
use keycap::procedural_keycap_shape;
use keycap::{
    procedural_keycap_color, procedural_keycap_shape_for_mount, push_keycap_mesh,
    push_tapered_prism,
};
pub(super) use legend::{cad_decal, legacy_key_bindings, procedural_legend};
use legend::{key_role, legend_color, procedural_decal};

pub(super) fn board_packet(
    revision: u64,
    thickness: f64,
    contours: &[Contour],
    pcb: Option<&PcbPreview>,
    models: Value,
    board_style: &str,
) -> Value {
    let surfaces = pcb
        .filter(|_| board_style != "layout")
        .map_or(&[][..], |pcb| &pcb.surfaces);
    json!({
        "revision": revision,
        "thickness": thickness,
        "contours": contours,
        "surfaces": surfaces,
        "holes": pcb.map_or(&[][..], |pcb| &pcb.holes),
        "models": models
    })
}

/// Serialize board models, naming each delivered model after its Part so
/// renderer picks and selection highlights address one half, not a shared
/// reference. Serializes each model once instead of cloning every `PcbModel`
/// to override one field.
pub(super) fn layout_models_value(
    models: &[PcbModel],
    model_parts: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let mut out = Vec::with_capacity(models.len());
    for model in models {
        let mut value = serde_json::to_value(model).map_err(|error| error.to_string())?;
        if let Some(part) = model_parts.get(&model.id) {
            value["reference"] = Value::String(part.clone());
        }
        out.push(value);
    }
    Ok(Value::Array(out))
}

pub(super) fn reference_packet(reference: &BoardReference) -> Value {
    json!({ "pose": reference.pose, "elevation": reference.elevation })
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
/// Subtle neutral slate for switch housings and non-keycap component placeholders.
fn procedural_housing_color(theme: &str) -> &'static str {
    if theme == "dark" {
        "#606b7a"
    } else {
        "#8c98a8"
    }
}

/// Exact `part_id.contains(&format!("matrix/{matrix_id}/"))` without allocating
/// the joined prefix (hot fallback for parts missing from the direct matrix
/// index). `match_indices` reports every `"matrix/"` occurrence (`"matrix/"`
/// has no self-overlap, so none is skipped), and each candidate tail is
/// checked for `matrix_id` plus its trailing `/`.
fn matrix_prefix_hit(part_id: &str, matrix_id: &str) -> bool {
    const HEAD: &str = "matrix/";
    part_id.match_indices(HEAD).any(|(at, _)| {
        let tail = &part_id[at + HEAD.len()..];
        tail.len() > matrix_id.len()
            && tail.starts_with(matrix_id)
            && tail.as_bytes()[matrix_id.len()] == b'/'
    })
}

pub(super) struct ProceduralLayoutFilter<'a> {
    pub(super) board_id: &'a str,
    pub(super) thickness: f64,
    pub(super) theme: &'a str,
    pub(super) transient: bool,
    pub(super) skip_component_part_ids: &'a BTreeSet<&'a str>,
    pub(super) skip_keycap_part_ids: &'a BTreeSet<&'a str>,
}

/// Build procedural 3D bodies/keycaps for visible parts on `board_id`, skipping
/// component housings whose `part.id` already has a delivered 3D model (keyed by
/// Part, never by the `reference` mirrored halves share) and switch keycaps whose
/// `part.id` already has a generated CAD keycap.
pub(super) fn procedural_layout_geometry(
    document: &ProjectDoc,
    scene_transforms: Option<&[Transform]>,
    filter: &ProceduralLayoutFilter<'_>,
) -> (Vec<SceneMeshEntry>, Vec<LegendDecal>) {
    let visible = boardstudio_web_ui_model::tree::board_visible_parts(document, filter.board_id);
    let layout = ProceduralLayout::new(document, scene_transforms, filter);
    let mut entries = Vec::with_capacity(visible.len() * 2);
    // Each part emits at most one legend decal.
    let mut decals = Vec::with_capacity(visible.len());
    for part in visible {
        let posed = layout.transforms.get(part.id.as_str()).copied();
        if filter.transient && posed.is_none() {
            continue;
        }
        let Some(definition) = layout.definitions.get(part.definition_id.as_str()).copied() else {
            continue;
        };
        let pose = posed.unwrap_or(part.pose);
        let seat = ProceduralSeat {
            placement: PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: layout.reference,
            },
            dir: if part.side == Side::Back { -1.0 } else { 1.0 },
            z_base: if part.side == Side::Back {
                0.0
            } else {
                layout.board_top
            },
        };
        if definition.kind == PartKind::Switch {
            layout.push_switch(part, definition, seat, &mut entries, &mut decals);
        } else if !filter.skip_component_part_ids.contains(part.id.as_str())
            && definition.kind != PartKind::Utility
            && !part.is_visual_only()
        {
            entries.push(layout.component_body(part, definition, &pose, seat));
        }
    }
    (entries, decals)
}

/// Where one part's procedural meshes sit: its prism placement, the face it
/// extrudes from (`z_base`) and the extrusion direction (`-1.0` on the back).
#[derive(Clone, Copy)]
struct ProceduralSeat {
    placement: PrismPlacement,
    dir: f32,
    z_base: f32,
}

/// Per-document lookups and theme colors shared by every part
/// `procedural_layout_geometry` emits.
struct ProceduralLayout<'a> {
    document: &'a ProjectDoc,
    filter: &'a ProceduralLayoutFilter<'a>,
    definitions: HashMap<&'a str, &'a PartDefinition>,
    transforms: HashMap<&'a str, Pose2>,
    reference: Option<(Vec2, f64, f32)>,
    board_top: f32,
    housing_color: &'static str,
    default_keycap_color: &'static str,
    keycap_config: Option<&'a KeycapConfiguration>,
    board_keycap_settings: Option<&'a KeycapBoardSettings>,
    matrix_by_part: HashMap<&'a str, &'a Matrix>,
}

impl<'a> ProceduralLayout<'a> {
    fn new(
        document: &'a ProjectDoc,
        scene_transforms: Option<&'a [Transform]>,
        filter: &'a ProceduralLayoutFilter<'a>,
    ) -> Self {
        let mut definitions: HashMap<&str, _> = HashMap::with_capacity(document.definitions.len());
        for definition in &document.definitions {
            definitions.insert(definition.id.as_str(), definition);
        }
        let mut transforms: HashMap<&str, _> =
            HashMap::with_capacity(scene_transforms.map_or(0, |transforms| transforms.len()));
        for transform in scene_transforms.into_iter().flatten() {
            transforms.insert(transform.id.as_str(), transform.pose);
        }
        let reference = enabled_board_reference(document, filter.board_id).map(|reference| {
            (
                reference.pose.at,
                reference.pose.rotation,
                reference.elevation as f32,
            )
        });
        let keycap_config = document.keycaps.as_ref();
        // Pre-index matrices once: the switch branch below used to scan every
        // matrix and allocate a `format!` prefix per part (`O(P*M)` per frame).
        let matrix_part_slots: usize = document
            .matrices
            .iter()
            .map(|matrix| matrix.part_ids.len())
            .sum();
        let mut matrix_by_part: HashMap<&str, &Matrix> = HashMap::with_capacity(matrix_part_slots);
        for matrix in &document.matrices {
            for part_id in &matrix.part_ids {
                matrix_by_part.insert(part_id.as_str(), matrix);
            }
        }
        Self {
            document,
            filter,
            definitions,
            transforms,
            reference,
            board_top: filter.thickness as f32,
            housing_color: procedural_housing_color(filter.theme),
            default_keycap_color: procedural_keycap_color(filter.theme),
            keycap_config,
            board_keycap_settings: keycap_config
                .and_then(|config| config.boards.get(filter.board_id)),
            matrix_by_part,
        }
    }

    fn part_matrix(&self, part_id: &str) -> Option<&'a Matrix> {
        self.matrix_by_part.get(part_id).copied().or_else(|| {
            self.document
                .matrices
                .iter()
                .find(|matrix| matrix_prefix_hit(part_id, &matrix.id))
        })
    }

    /// A switch's housing prism and procedural keycap (plus its legend decal),
    /// each skipped when a delivered model or CAD keycap covers the part.
    fn push_switch(
        &self,
        part: &Part,
        definition: &PartDefinition,
        ProceduralSeat {
            placement,
            dir,
            z_base,
        }: ProceduralSeat,
        entries: &mut Vec<SceneMeshEntry>,
        decals: &mut Vec<LegendDecal>,
    ) {
        let (document, board_id) = (self.document, self.filter.board_id);
        let matrix = self.part_matrix(part.id.as_str());
        let matrix_settings = self
            .keycap_config
            .and_then(|config| matrix.and_then(|m| config.matrices.get(&m.id)));
        let key_settings = self
            .keycap_config
            .and_then(|config| config.keys.get(&part.id));
        let profile = key_settings
            .and_then(|s| s.profile)
            .or_else(|| matrix_settings.and_then(|s| s.profile));
        let mount = key_settings
            .and_then(|s| s.mount)
            .or_else(|| matrix_settings.and_then(|s| s.mount))
            .or_else(|| {
                let family = definition
                    .mechanical_profile
                    .as_ref()
                    .and_then(|p| p.switch_family)
                    .or_else(|| {
                        document
                            .mechanical
                            .as_ref()
                            .and_then(|cfg| {
                                cfg.profiles
                                    .iter()
                                    .find(|p| p.definition_id == definition.id)
                            })
                            .and_then(|p| p.switch_family)
                    });
                match family {
                    Some(MechanicalSwitchFamily::ChocV1) => Some(KeycapMount::ChocV1),
                    Some(MechanicalSwitchFamily::ChocV2) => Some(KeycapMount::ChocV2),
                    Some(MechanicalSwitchFamily::Mx) => Some(KeycapMount::Mx),
                    _ => None,
                }
            })
            .or_else(|| {
                let lower = definition.id.to_ascii_lowercase();
                if lower.contains("choc_v2") || lower.contains("choc-v2") {
                    Some(KeycapMount::ChocV2)
                } else if lower.contains("choc") {
                    Some(KeycapMount::ChocV1)
                } else {
                    None
                }
            });
        let row_index = part
            .id
            .split('/')
            .find_map(|s| {
                s.strip_prefix('r')
                    .and_then(|s| s.split('c').next())
                    .and_then(|s| s.parse::<u32>().ok())
            })
            .unwrap_or(0)
            .min(4) as u8;
        let first_row = matrix_settings.map_or(1, |s| s.first_row);
        let row = key_settings
            .and_then(|s| s.row)
            .unwrap_or_else(|| first_row.saturating_add(row_index).min(5));
        let shape = procedural_keycap_shape_for_mount(profile, mount, row);
        if !self
            .filter
            .skip_component_part_ids
            .contains(part.id.as_str())
        {
            entries.push(procedural_entry(
                part,
                self.housing_color,
                procedural_prism(
                    placement,
                    (
                        boardstudio_model::courtyard::SWITCH_BODY_MM as f32,
                        boardstudio_model::courtyard::SWITCH_BODY_MM as f32,
                    ),
                    (13.2, 13.2),
                    (z_base, z_base + dir * shape.base_lift),
                ),
            ));
        }
        if self.filter.skip_keycap_part_ids.contains(part.id.as_str()) {
            return;
        }
        let cap = keycap_display_size(part, Some(definition), key_settings.and_then(|s| s.units));
        let bw = (cap.x as f32 - 0.9).max(6.0);
        let bd = (cap.y as f32 - 0.9).max(6.0);
        // Same role palette as the 2D Keycaps view and the CAD `KeycapSpec`.
        let role_colors = self.board_keycap_settings.map(|board| {
            resolve_keycap_colors(
                &board.color,
                &board.legend_color,
                key_settings.and_then(|s| s.color.as_deref()),
                key_role(document, board_id, &part.id),
            )
        });
        let cap_color = role_colors
            .as_ref()
            .map(|colors| colors.cap.as_str())
            .or(key_settings.and_then(|s| s.color.as_deref()))
            .unwrap_or(self.default_keycap_color);
        let cap_placement = if let Some((matrix_id, row, column)) =
            boardstudio_model::matrix::parse_matrix_key_id(&part.id)
        {
            let offset = matrix
                .filter(|m| m.id == matrix_id)
                .map(|m| boardstudio_model::matrix::cell_orientation_offset(m, row, column))
                .unwrap_or_else(|| {
                    boardstudio_model::matrix::doc_part_orientation_offset(document, &part.id)
                });
            PrismPlacement {
                rotation_deg: placement.rotation_deg - offset,
                ..placement
            }
        } else {
            placement
        };
        let mut mesh = (Vec::with_capacity(324), Vec::with_capacity(324));
        let top = push_keycap_mesh(
            &mut mesh.0,
            &mut mesh.1,
            cap_placement,
            (bw, bd),
            (
                z_base + dir * shape.base_lift,
                z_base + dir * (shape.base_lift + shape.height),
            ),
            shape,
        );
        let mut cap = procedural_entry(part, cap_color, mesh);
        cap.id = format!("{PROCEDURAL_KEYCAP_PREFIX}{}", part.id);
        if let Some(legend) = procedural_legend(document, board_id, &part.id, key_settings) {
            let ink = legend_color(
                role_colors.as_ref().map(|colors| colors.legend.as_str()),
                cap_color,
            );
            decals.push(procedural_decal(
                cap.id.clone(),
                legend.into_owned(),
                ink.to_owned(),
                &top,
                cap_placement,
            ));
        }
        entries.push(cap);
    }

    /// A non-switch component placeholder prism sized from its courtyard.
    fn component_body(
        &self,
        part: &Part,
        definition: &PartDefinition,
        pose: &Pose2,
        ProceduralSeat {
            placement,
            dir,
            z_base,
        }: ProceduralSeat,
    ) -> SceneMeshEntry {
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
                pose,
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
        procedural_entry(
            part,
            self.housing_color,
            procedural_prism(
                placement,
                (w, d),
                (w * 0.96, d * 0.96),
                (z_base, z_base + dir * h),
            ),
        )
    }
}

fn procedural_entry(
    part: &Part,
    color: &str,
    (positions, normals): (Vec<f32>, Vec<f32>),
) -> SceneMeshEntry {
    SceneMeshEntry {
        id: part.id.clone(),
        name: Some(part.reference.clone()),
        color: Some(color.to_owned()),
        explosion_group: None,
        positions: Rc::from(positions),
        normals: Rc::from(normals),
        colors: None,
        lines: None,
        edge_starts: None,
        edge_ends: None,
    }
}

fn procedural_prism(
    placement: PrismPlacement,
    near: (f32, f32),
    far: (f32, f32),
    z_range: (f32, f32),
) -> (Vec<f32>, Vec<f32>) {
    let mut mesh = (Vec::with_capacity(108), Vec::with_capacity(108));
    push_tapered_prism(&mut mesh.0, &mut mesh.1, placement, near, far, z_range);
    mesh
}

#[cfg(test)]
pub(super) fn procedural_layout_bodies_filtered(
    document: &ProjectDoc,
    scene_transforms: Option<&[Transform]>,
    filter: &ProceduralLayoutFilter<'_>,
) -> Vec<SceneMeshEntry> {
    procedural_layout_geometry(document, scene_transforms, filter).0
}

#[cfg(test)]
mod tests {
    use super::legend::LEGEND_LIFT_MM;
    use super::*;
    use boardstudio_model::model::{KeyBinding, KeycapKeySettings, KeycapProfile};
    use std::borrow::Cow;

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
            board_packet(8, 1.6, &contours, None, json!([]), "layout")["contours"],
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
    fn cad_decal_uses_trimmed_primary_legend_and_placed_back_roof() {
        use boardstudio_model::model::{KeycapMount, KeycapProfile, KeycapSpec, Pose2};

        let mut spec = KeycapSpec {
            id: "left:part".into(),
            reference: "SW1".into(),
            profile: KeycapProfile::Sa,
            mount: KeycapMount::Mx,
            row: 1,
            size: Vec2 { x: 18., y: 18. },
            top_size: Vec2 { x: 14., y: 13. },
            height: 10.,
            tilt: 8.,
            dish_depth: 0.8,
            spherical: true,
            wall_thickness: 1.,
            pose: Pose2 {
                at: Vec2 { x: 11., y: 19. },
                rotation: 90.,
            },
            side: Side::Back,
            z: 2.,
            travel: 4.,
            legend: "  ⏎  ".into(),
            color: "#000000".into(),
            legend_color: "#ffffff".into(),
        };
        let center = 2.0_f32 - (10.0 - 0.8);
        // A delivered back roof triangle in world space, plus an inner shell
        // triangle with identical XY coordinates and opposite winding.
        let corner = -8.598_81_f32;
        let left = -7.333_942_f32;
        let roof = [
            [11., 19., center],
            [6.5, 23.5, left],
            [15.5, 23.5, corner],
            [11., 19., center + 1.],
            [15.5, 23.5, corner + 1.],
            [6.5, 23.5, left + 1.],
        ];
        let decal = cad_decal("keycap:left:part", &spec, roof.as_flattened()).unwrap();
        assert_eq!(decal.owner_id, "keycap:left:part");
        assert_eq!(decal.text, "⏎");
        assert_eq!(decal.color, "#ffffff");
        let center = decal.uvs.iter().position(|&uv| uv == [0.5, 0.5]).unwrap();
        let [x, y, z] = decal.positions[center];
        assert_eq!([x, y], [11., 19.]);
        assert!((z - (2. - (10. - 0.8 + LEGEND_LIFT_MM))).abs() < 1e-5);
        let top_right = decal.uvs.iter().position(|&uv| uv == [1., 0.]).unwrap();
        let [x, y, z] = decal.positions[top_right];
        // On the back, the local top right has negative Y before the Z rotation.
        assert_eq!([x, y], [15.5, 23.5]);
        assert_eq!(z, corner - LEGEND_LIFT_MM);
        assert_eq!(decal.indices.len(), 3);
        spec.legend = "   ".into();
        assert!(cad_decal("keycap:left:part", &spec, roof.as_flattened()).is_none());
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
    fn matrix_prefix_hit_matches_contains_semantics() {
        for (part_id, matrix_id, expected) in [
            ("matrix/m1/r0c0", "m1", true),
            ("left/matrix/m1/r0c0", "m1", true),
            ("matrix/matrix/m1/r0c0", "m1", true),
            ("matrix/m1", "m1", false),
            ("matrix/m10/r0c0", "m1", false),
            ("matrix/m1/r0c0", "m2", false),
            ("sw1", "m1", false),
            ("", "m1", false),
            ("matrix/m1/r0c0", "", false),
            ("matrix//r0c0", "", true),
            ("matrix//r0c0", "m1", false),
        ] {
            assert_eq!(
                matrix_prefix_hit(part_id, matrix_id),
                expected,
                "{part_id:?} vs {matrix_id:?}"
            );
            assert_eq!(
                matrix_prefix_hit(part_id, matrix_id),
                part_id.contains(&format!("matrix/{matrix_id}/")),
                "diverges from contains for {part_id:?} vs {matrix_id:?}"
            );
        }
    }

    #[test]
    fn layout_models_value_overrides_references_without_cloning_models() {
        let model = |id: &str, reference: &str| -> PcbModel {
            serde_json::from_value(json!({
                "id": id,
                "reference": reference,
                "path": "models/sw.step",
                "pose": {"at": {"x": 1.0, "y": 2.0}, "rotation": 0.0},
                "side": "front",
                "offset": {"x": 0.0, "y": 0.0, "z": 0.0},
                "rotation": {"x": 0.0, "y": 0.0, "z": 0.0},
                "scale": {"x": 1.0, "y": 1.0, "z": 1.0},
            }))
            .unwrap()
        };
        let models = [model("sw:0", "SW1"), model("sw:1", "SW1")];
        let parts = BTreeMap::from([
            ("sw:0".to_owned(), "left/sw".to_owned()),
            ("sw:1".to_owned(), "right/sw".to_owned()),
        ]);
        let value = layout_models_value(&models, &parts).unwrap();
        assert_eq!(value[0]["reference"], "left/sw");
        assert_eq!(value[1]["reference"], "right/sw");
        assert_eq!(value[0]["id"], "sw:0");
        assert_eq!(value[0]["path"], "models/sw.step");
        assert_eq!(
            value,
            Value::Array(
                models
                    .iter()
                    .zip(["left/sw", "right/sw"])
                    .map(|(model, reference)| {
                        let mut expected = serde_json::to_value(model).unwrap();
                        expected["reference"] = Value::String(reference.into());
                        expected
                    })
                    .collect()
            )
        );
        // Unmapped models keep their authored reference.
        let value = layout_models_value(&models, &BTreeMap::new()).unwrap();
        assert_eq!(value[0]["reference"], "SW1");
        assert_eq!(value[1]["reference"], "SW1");
    }

    #[test]
    fn procedural_entries_carry_no_precomputed_edges_for_mesh_batching() {
        use boardstudio_web_runtime::test_support::TestDoc;

        let doc = TestDoc::new("proc")
            .board("board-1", &["sw1", "u1"])
            .part("sw1", 0.0, 0.0)
            .part("u1", 30.0, 10.0)
            .build();
        let none = BTreeSet::new();
        for theme in ["light", "dark"] {
            let bodies = procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme,
                    transient: false,
                    skip_component_part_ids: &none,
                    skip_keycap_part_ids: &none,
                },
            );
            assert!(!bodies.is_empty());
            for body in &bodies {
                assert!(
                    body.edge_starts.is_none() && body.edge_ends.is_none(),
                    "{} must stay batchable (MeshBatch skips precomputed edges)",
                    body.id
                );
            }
        }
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
            &ProceduralLayoutFilter {
                board_id: "board-1",
                thickness: 1.6,
                theme: "light",
                transient: false,
                skip_component_part_ids: &none,
                skip_keycap_part_ids: &none,
            },
        );
        assert_eq!(bodies.len(), 3);
        assert_eq!(bodies[0].id, "sw1");
        assert_eq!(bodies[1].id, "keycap-prism:sw1");
        assert_eq!(bodies[2].id, "u1");
        assert_eq!(bodies[0].positions.len(), 108);
        assert_eq!(bodies[2].positions.len(), 108);
        let top_z = |body: &SceneMeshEntry| {
            body.positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[2])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        assert!(top_z(&bodies[1]) > top_z(&bodies[0]));
        for entry in &bodies {
            assert_eq!(entry.normals.len(), entry.positions.len());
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
            &ProceduralLayoutFilter {
                board_id: "board-1",
                thickness: 1.6,
                theme: "light",
                transient: false,
                skip_component_part_ids: &BTreeSet::from(["u1"]),
                skip_keycap_part_ids: &BTreeSet::new(),
            },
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
            let bodies = procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &none,
                    skip_keycap_part_ids: &none,
                },
            );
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
        let bodies = procedural_layout_bodies_filtered(
            &doc,
            None,
            &ProceduralLayoutFilter {
                board_id: "board-1",
                thickness: 1.6,
                theme: "light",
                transient: false,
                skip_component_part_ids: &none,
                skip_keycap_part_ids: &none,
            },
        );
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
            procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &empty,
                    skip_keycap_part_ids: &empty,
                },
            )
            .len(),
            2,
            "missing model + missing CAD keycap -> housing and keycap"
        );
        assert_eq!(
            procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &model_delivered,
                    skip_keycap_part_ids: &empty,
                },
            )
            .len(),
            1,
            "delivered switch model keeps procedural keycap until CAD keycap arrives"
        );
        assert_eq!(
            procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &model_delivered,
                    skip_keycap_part_ids: &keycap_ready,
                },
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
        let bodies = procedural_layout_bodies_filtered(
            &doc,
            None,
            &ProceduralLayoutFilter {
                board_id: "board-1",
                thickness: 1.6,
                theme: "light",
                transient: false,
                skip_component_part_ids: &none,
                skip_keycap_part_ids: &none,
            },
        );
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
            let bodies = procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &none,
                    skip_keycap_part_ids: &none,
                },
            );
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

    #[test]
    fn procedural_legend_prefers_override_then_base_layer_then_board_binding() {
        use boardstudio_model::model::{
            ElectricalBoardConfiguration, HardwareConfiguration, KeymapConfiguration, KeymapLayer,
        };
        use boardstudio_web_runtime::test_support::TestDoc;

        let mut doc = TestDoc::new("legends")
            .with(|doc| {
                doc.hardware = Some(HardwareConfiguration {
                    boards: vec![ElectricalBoardConfiguration {
                        board_id: "board".into(),
                        key_bindings: BTreeMap::from([("sw".into(), "&kp N5".into())]),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
            })
            .build();
        let label = |doc: &ProjectDoc, key: Option<&KeycapKeySettings>| {
            procedural_legend(doc, "board", "sw", key).map(Cow::into_owned)
        };
        assert_eq!(label(&doc, None).as_deref(), Some("5"));
        let mut map = KeymapConfiguration::default();
        for id in ["lower", "raise", "media"] {
            map.layers.push(KeymapLayer {
                id: id.into(),
                name: id.into(),
                bindings: BTreeMap::from([("sw".into(), KeyBinding::None)]),
                sensors: BTreeMap::new(),
            });
        }
        for (binding, expected) in [
            (
                KeyBinding::KeyPress {
                    keycode: "Q".into(),
                },
                Some("Q"),
            ),
            (
                KeyBinding::KeyPress {
                    keycode: "BSLH".into(),
                },
                Some("\\"),
            ),
            (
                KeyBinding::StickyKey {
                    keycode: "RSHFT".into(),
                },
                Some("SHFT"),
            ),
            (
                KeyBinding::LayerTap {
                    layer_id: "lower".into(),
                    tap: "ENTER".into(),
                },
                Some("ENT"),
            ),
            (
                KeyBinding::ModTap {
                    hold: "LCTRL".into(),
                    tap: "LEFT".into(),
                },
                Some("←"),
            ),
            (
                KeyBinding::MomentaryLayer {
                    layer_id: "lower".into(),
                },
                Some("LWR"),
            ),
            (
                KeyBinding::MomentaryLayer {
                    layer_id: "raise".into(),
                },
                Some("RSE"),
            ),
            (
                KeyBinding::MomentaryLayer {
                    layer_id: "media".into(),
                },
                Some("MO3"),
            ),
            (KeyBinding::None, None),
            (KeyBinding::Transparent, None),
        ] {
            map.layers[0].bindings.insert("sw".into(), binding);
            doc.keymap = Some(map.clone());
            assert_eq!(label(&doc, None).as_deref(), expected);
            let override_key = |legend: &str| KeycapKeySettings {
                legend: Some(legend.into()),
                ..Default::default()
            };
            assert_eq!(
                label(&doc, Some(&override_key("HOME"))).as_deref(),
                Some("HOME")
            );
            assert_eq!(label(&doc, Some(&override_key(""))), None);
        }
    }

    #[test]
    fn cylindrical_keycap_bevel_and_roof_share_closed_edges() {
        let placement = PrismPlacement {
            center: Vec2 { x: 15.0, y: -4.0 },
            rotation_deg: 37.0,
            reference: None,
        };
        for profile in [
            KeycapProfile::Cherry,
            KeycapProfile::Oem,
            KeycapProfile::Dcs,
        ] {
            let shape = procedural_keycap_shape(Some(profile), 1);
            for dir in [1.0, -1.0] {
                let mut positions = Vec::new();
                push_keycap_mesh(
                    &mut positions,
                    &mut Vec::new(),
                    placement,
                    (17.0, 17.0),
                    (0.0, dir * shape.height),
                    shape,
                );
                let mut edges = BTreeMap::<_, (usize, i32)>::new();
                for triangle in positions.as_chunks::<3>().0.as_chunks::<3>().0 {
                    let [a, b, c] = triangle.map(|p| p.map(f32::to_bits));
                    for (start, end) in [(a, b), (b, c), (c, a)] {
                        assert_ne!(start, end);
                        let (edge, winding) = if start < end {
                            ([start, end], 1)
                        } else {
                            ([end, start], -1)
                        };
                        let (count, orientation) = edges.entry(edge).or_default();
                        *count += 1;
                        *orientation += winding;
                    }
                }
                for (edge, counts) in edges {
                    assert_eq!(counts, (2, 0), "{profile:?}, dir={dir}, edge={edge:?}");
                }
            }
        }
    }

    #[test]
    fn sculpted_keycap_surface_follows_cad_tilt_dish_axis_and_side() {
        let placement = PrismPlacement {
            center: Vec2::default(),
            rotation_deg: 0.0,
            reference: None,
        };
        for profile in [KeycapProfile::Cherry, KeycapProfile::Sa] {
            let shape = procedural_keycap_shape(Some(profile), 5);
            for dir in [1.0, -1.0] {
                let top = push_keycap_mesh(
                    &mut Vec::new(),
                    &mut Vec::new(),
                    placement,
                    (17.0, 17.0),
                    (0.0, dir * shape.height),
                    shape,
                );
                // CAD uses height + local Y * tan(tilt) - sag, then rotates
                // the back cap around X. Compare both surfaces in board XY.
                let tilt = shape.tilt_deg.to_radians().tan();
                let tilt_across_rim = top.height(0.0, 1.0) - top.height(0.0, -1.0);
                assert!((tilt_across_rim - 2.0 * top.half_depth * tilt).abs() < 1e-5);
                let center = top.height(0.0, 0.0);
                assert!(
                    ((top.height(0.0, 1.0) - center) * dir
                        - top.half_depth * tilt * dir
                        - shape.dish_depth)
                        .abs()
                        < 1e-5
                );
                if profile == KeycapProfile::Cherry {
                    assert_eq!(top.height(0.7, 0.0), center);
                }

                let (u, v, step) = (0.25, 0.45, 0.01);
                let (_, normal) = top.vertex(placement, u, v, top.height(u, v));
                let dx = (top.height(u + step, v) - top.height(u - step, v))
                    / (2.0 * step * top.half_width);
                let dy = (top.height(u, v + step) - top.height(u, v - step))
                    / (2.0 * step * top.half_depth);
                assert!(normal[2] * dir > 0.0);
                assert!((normal[0] / normal[2] + dx).abs() < 1e-4);
                assert!((normal[1] / normal[2] + dy).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn procedural_legends_follow_rendered_dishes_and_yield_to_cad() {
        use boardstudio_model::model::{KeycapBoardSettings, KeycapConfiguration, Pose2};
        use boardstudio_web_runtime::test_support::TestDoc;

        // Recover the rendered height beneath each decal triangle using the
        // actual cap triangles, independent of the legend's surface sampler.
        let height_at = |tri: &[[f32; 3]; 3], p: [f32; 3]| {
            let [a, b, c] = *tri;
            let (ux, uy) = (b[0] - a[0], b[1] - a[1]);
            let (vx, vy) = (c[0] - a[0], c[1] - a[1]);
            let (px, py) = (p[0] - a[0], p[1] - a[1]);
            let det = ux * vy - uy * vx;
            let u = (px * vy - py * vx) / det;
            let v = (ux * py - uy * px) / det;
            (u >= -1e-5 && v >= -1e-5 && u + v <= 1.0 + 1e-5)
                .then_some(a[2] + (b[2] - a[2]) * u + (c[2] - a[2]) * v)
        };

        for profile in [KeycapProfile::Sa, KeycapProfile::Cherry] {
            for (side, dir, cap_color, ink) in [
                (Side::Front, 1.0, "#f7f9fc", "#553377"),
                (Side::Back, -1.0, "#151a20", "#453355"),
            ] {
                let mut doc = TestDoc::new("dished-legend")
                    .board("board", &["sw"])
                    .part("sw", 21.0, -3.0)
                    .with(|doc| {
                        doc.parts[0].side = side.clone();
                        doc.parts[0].pose.rotation = 32.0;
                        doc.board_references.push(BoardReference {
                            id: "ref".into(),
                            board_id: "board".into(),
                            asset_id: "board-source".into(),
                            enabled: true,
                            elevation: 5.0,
                            pose: Pose2 {
                                at: Vec2 { x: 17.0, y: 9.0 },
                                rotation: -63.0,
                            },
                            model_assets: BTreeMap::new(),
                        });
                        doc.keycaps = Some(KeycapConfiguration {
                            boards: BTreeMap::from([(
                                "board".into(),
                                KeycapBoardSettings {
                                    color: cap_color.into(),
                                    legend_color: ink.into(),
                                    ..Default::default()
                                },
                            )]),
                            keys: BTreeMap::from([(
                                "sw".into(),
                                KeycapKeySettings {
                                    legend: Some("BSPC".into()),
                                    profile: Some(profile),
                                    row: Some(1),
                                    ..Default::default()
                                },
                            )]),
                            ..Default::default()
                        });
                    })
                    .build();
                let geometry = |doc: &ProjectDoc, skip: &BTreeSet<&str>| {
                    procedural_layout_geometry(
                        doc,
                        None,
                        &ProceduralLayoutFilter {
                            board_id: "board",
                            thickness: 1.6,
                            theme: "light",
                            transient: false,
                            skip_component_part_ids: &BTreeSet::new(),
                            skip_keycap_part_ids: skip,
                        },
                    )
                };
                let (entries, legends) = geometry(&doc, &BTreeSet::new());
                let ([_, cap], [legend]) = (entries.as_slice(), legends.as_slice()) else {
                    panic!("expected switch, keycap, and one decal");
                };
                assert_eq!(legend.owner_id, cap.id);
                assert_eq!(legend.text, "BSPC");
                assert_eq!(legend.color, ink);
                assert!(!legend.indices.is_empty());
                assert_eq!(legend.positions.len(), legend.uvs.len());
                let cap_triangles = cap.positions.as_chunks::<3>().0.as_chunks::<3>().0;
                for &indices in legend.indices.as_chunks::<3>().0 {
                    let triangle = indices.map(|index| legend.positions[index as usize]);
                    let [a, b, c] = triangle;
                    let signed_area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    assert!(signed_area * dir > 0.0);
                    let centroid = std::array::from_fn(|i| (a[i] + b[i] + c[i]) / 3.0);
                    for point in [a, b, c, centroid] {
                        let surface = cap_triangles
                            .iter()
                            .filter_map(|tri| height_at(tri, point))
                            .max_by(|a, b| (dir * a).total_cmp(&(dir * b)))
                            .unwrap();
                        assert!(((point[2] - surface) * dir - LEGEND_LIFT_MM).abs() < 1e-4);
                    }
                }
                let (entries, decals) = geometry(&doc, &BTreeSet::from(["sw"]));
                assert_eq!(entries.len(), 1);
                assert!(decals.is_empty());
                // The same legend stays visible with the studio default colorway.
                doc.keycaps.as_mut().unwrap().boards.clear();
                assert_eq!(geometry(&doc, &BTreeSet::new()).1[0].color, "#2a3444");
            }
        }
    }

    #[test]
    fn procedural_keycaps_follow_selected_profile_and_colorway() {
        use boardstudio_model::model::{
            KeycapBoardSettings, KeycapConfiguration, KeycapKeySettings,
        };
        use boardstudio_web_runtime::test_support::TestDoc;

        let max_z = |entry: &SceneMeshEntry| {
            entry
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[2])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let build_with = |profile: KeycapProfile, board_color: &str, key_color: Option<&str>| {
            let doc = TestDoc::new("proc")
                .board("board-1", &["sw1"])
                .part("sw1", 0.0, 0.0)
                .with(|doc| {
                    let mut config = KeycapConfiguration::default();
                    config.boards.insert(
                        "board-1".into(),
                        KeycapBoardSettings {
                            color: board_color.into(),
                            ..Default::default()
                        },
                    );
                    config.keys.insert(
                        "sw1".into(),
                        KeycapKeySettings {
                            profile: Some(profile),
                            color: key_color.map(str::to_owned),
                            ..Default::default()
                        },
                    );
                    doc.keycaps = Some(config);
                })
                .build();
            let none = BTreeSet::new();
            procedural_layout_bodies_filtered(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: 1.6,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &none,
                    skip_keycap_part_ids: &none,
                },
            )
            .into_iter()
            .find(|body| body.id == "keycap-prism:sw1")
            .expect("procedural keycap")
        };

        let choc = build_with(KeycapProfile::Choc, "#397568", None);
        let sa = build_with(KeycapProfile::Sa, "#397568", Some("#8c4a3c"));
        assert_eq!(choc.color.as_deref(), Some("#397568"));
        assert_eq!(sa.color.as_deref(), Some("#8c4a3c"));
        assert!(
            max_z(&sa) > max_z(&choc) + 5.0,
            "SA profile ({}) should stand markedly taller than Choc ({})",
            max_z(&sa),
            max_z(&choc)
        );
    }
    #[test]
    fn procedural_keycaps_use_the_role_palette_shared_with_2d_and_cad() {
        use boardstudio_model::keycaps::{COLORWAY_PRESETS, KeycapKeyRole, classify_key_role};
        use boardstudio_model::keymap::KeyBinding;
        use boardstudio_model::model::{KeycapBoardSettings, KeycapConfiguration};
        use boardstudio_web_runtime::test_support::TestDoc;

        let preset = &COLORWAY_PRESETS[0];
        let doc = TestDoc::new("roles")
            .board("board-1", &["home", "tab", "alpha"])
            .part("home", 0.0, 0.0)
            .part("tab", 20.0, 0.0)
            .part("alpha", 40.0, 0.0)
            .with(|doc| {
                let mut config = KeycapConfiguration::default();
                config.boards.insert(
                    "board-1".into(),
                    KeycapBoardSettings {
                        color: preset.cap.into(),
                        legend_color: preset.legend.into(),
                        ..Default::default()
                    },
                );
                doc.keycaps = Some(config);
                let map = doc.keymap.get_or_insert_with(Default::default);
                for (id, code) in [("home", "F"), ("tab", "TAB"), ("alpha", "Q")] {
                    map.layers[0].bindings.insert(
                        id.into(),
                        KeyBinding::KeyPress {
                            keycode: code.into(),
                        },
                    );
                }
            })
            .build();
        let none = BTreeSet::new();
        let (bodies, decals) = procedural_layout_geometry(
            &doc,
            None,
            &ProceduralLayoutFilter {
                board_id: "board-1",
                thickness: 1.6,
                theme: "light",
                transient: false,
                skip_component_part_ids: &none,
                skip_keycap_part_ids: &none,
            },
        );
        let color = |prefix: &str, part: &str| {
            bodies
                .iter()
                .find(|body| body.id == format!("{prefix}{part}"))
                .and_then(|body| body.color.clone())
                .unwrap_or_default()
        };
        for (part, role, (cap, legend)) in [
            ("home", KeycapKeyRole::Homing, preset.homing),
            ("tab", KeycapKeyRole::Function, preset.function),
            (
                "alpha",
                KeycapKeyRole::Standard,
                (preset.cap, preset.legend),
            ),
        ] {
            assert_eq!(
                classify_key_role(
                    doc.keymap.as_ref().unwrap().layers[0].bindings.get(part),
                    None
                ),
                role
            );
            assert_eq!(color(PROCEDURAL_KEYCAP_PREFIX, part), cap, "{part} cap");
            let owner = format!("{PROCEDURAL_KEYCAP_PREFIX}{part}");
            let decal = decals.iter().find(|decal| decal.owner_id == owner).unwrap();
            assert_eq!(decal.color, legend, "{part} legend");
        }
    }

    #[test]
    fn procedural_keycap_crown_clears_mx_step_switch_and_procedural_switch_top() {
        use boardstudio_model::model::{KeycapConfiguration, KeycapKeySettings, KeycapProfile};
        use boardstudio_web_runtime::test_support::TestDoc;

        // `SW_Cherry_MX_PCB.stp` housing/stem reaches +11.67 mm above the PCB top face.
        const MX_STEP_CROWN_MM: f32 = 11.67;
        const BOARD_THICKNESS_MM: f64 = 1.6;
        let z_top = (BOARD_THICKNESS_MM * 0.5) as f32;
        let max_z = |entry: &SceneMeshEntry| {
            entry
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[2])
                .fold(f32::NEG_INFINITY, f32::max)
        };
        let none = BTreeSet::new();

        for profile in [
            None,
            Some(KeycapProfile::Cherry),
            Some(KeycapProfile::Oem),
            Some(KeycapProfile::Dcs),
            Some(KeycapProfile::Dsa),
            Some(KeycapProfile::Sa),
            Some(KeycapProfile::HiPro),
            Some(KeycapProfile::G20),
        ] {
            let doc = TestDoc::new("crown-clearance")
                .board("board-1", &["sw1"])
                .part("sw1", 0.0, 0.0)
                .with(|doc| {
                    let mut config = KeycapConfiguration::default();
                    config.keys.insert(
                        "sw1".into(),
                        KeycapKeySettings {
                            profile,
                            ..Default::default()
                        },
                    );
                    doc.keycaps = Some(config);
                })
                .build();
            let (bodies, _) = procedural_layout_geometry(
                &doc,
                None,
                &ProceduralLayoutFilter {
                    board_id: "board-1",
                    thickness: BOARD_THICKNESS_MM,
                    theme: "light",
                    transient: false,
                    skip_component_part_ids: &none,
                    skip_keycap_part_ids: &none,
                },
            );
            let switch_max_z = bodies
                .iter()
                .find(|body| body.id == "sw1")
                .map(max_z)
                .expect("procedural switch body");
            let cap = bodies
                .iter()
                .find(|body| body.id == format!("{PROCEDURAL_KEYCAP_PREFIX}sw1"))
                .expect("procedural keycap body");
            let cap_max_z = max_z(cap);
            assert!(
                cap_max_z > z_top + MX_STEP_CROWN_MM,
                "MX keycap profile {profile:?} crown ({cap_max_z:.2}) must clear loaded STEP MX switch top ({:.2})",
                z_top + MX_STEP_CROWN_MM
            );
            assert!(
                cap_max_z > switch_max_z + 5.0,
                "keycap crown ({cap_max_z:.2}) must clear procedural switch seat ({switch_max_z:.2})"
            );
        }
    }
}
