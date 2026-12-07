use super::*;
use crate::viewport_3d::geometry::{ProceduralLayoutFilter, procedural_layout_geometry};
use boardstudio_model::model::{Board, BodyRole, Contour, PartKind, ProjectDoc, Transform};
use boardstudio_web_host::renderer_host::{
    CaseSceneBase, HalfSceneMeshBuffers, LegendDecal, SceneMeshBuffers, SceneMeshEntry,
};
use boardstudio_web_runtime::case_preview::{CapturedCaseInputs, preview_model_part_ids};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
};

use super::entries::{append_keycap_bodies_for_scope, body_entry, model_entries};
use super::warm_key::{
    body_geometry_hash, cad_keycap_parts, hash_contours, hash_models, hash_procedural,
    hash_reference, hash_scope,
};

pub(in crate::viewport_3d::host) struct WarmBaseScene {
    key: u64,
    bodies: Vec<SceneMeshEntry>,
    models: Vec<SceneMeshEntry>,
    layers: Vec<(String, String)>,
    /// Cached content hashes parallel to `bodies` for the appended keycap
    /// bodies, so warm `patchBodies` diffs skip re-hashing them on remount.
    /// Procedural/board entries keep `None` and match by buffer identity.
    body_hashes: Vec<Option<u64>>,
    legends: Rc<[LegendDecal]>,
}

pub(in crate::viewport_3d::host) const WARM_BASE_CACHE_CAPACITY: usize = 4;

pub(in crate::viewport_3d::host) type BaseSceneSlot = RefCell<Vec<Rc<WarmBaseScene>>>;

thread_local! {
    // Warm Case keys own the slot. Clearing the warm projection cache drops
    // those keys and releases all cached bases without affecting mounted payloads.
    pub(in crate::viewport_3d::host) static WARM_BASE_SCENE: RefCell<Weak<BaseSceneSlot>> = const { RefCell::new(Weak::new()) };
}

#[derive(Clone)]
pub(in crate::viewport_3d::host) struct WarmBaseOwner(Rc<BaseSceneSlot>);

impl PartialEq for WarmBaseOwner {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl WarmBaseOwner {
    pub(super) fn acquire() -> Self {
        Self(WARM_BASE_SCENE.with(|entry| {
            let mut entry = entry.borrow_mut();
            entry.upgrade().unwrap_or_else(|| {
                let slot = Rc::new(RefCell::new(Vec::new()));
                *entry = Rc::downgrade(&slot);
                slot
            })
        }))
    }
}

pub(in crate::viewport_3d::host) struct ProjectedCaseHalf {
    bodies: Vec<SceneMeshEntry>,
    body_hashes: Vec<Option<u64>>,
    models: Vec<SceneMeshEntry>,
    layers: Vec<(String, String)>,
    legends: Rc<[LegendDecal]>,
    stack: Value,
    battery: Value,
    assembly_roles: Value,
    base_scene: Option<Rc<CaseSceneBase>>,
}

pub(in crate::viewport_3d::host) fn body_role_key(role: BodyRole) -> &'static str {
    match role {
        BodyRole::TopCase | BodyRole::Weight | BodyRole::Badge | BodyRole::SidePanel => "top-shell",
        BodyRole::BottomCase => "bottom-shell",
        BodyRole::Plate => "plate",
        BodyRole::PortInsert => "port",
        BodyRole::Foam | BodyRole::GasketElement | BodyRole::Spacer | BodyRole::MidLayer => "inner",
    }
}

pub(in crate::viewport_3d::host) fn part_kind_role_key(kind: PartKind) -> &'static str {
    match kind {
        PartKind::Switch => "switch",
        PartKind::Controller => "controller",
        PartKind::Connector => "connector",
        PartKind::Encoder => "encoder",
        PartKind::Passive | PartKind::Custom | PartKind::Utility => "passive",
    }
}

pub(in crate::viewport_3d::host) fn build_case_assembly_roles(
    document: &ProjectDoc,
    board_id: &str,
    transforms: &[Transform],
    cad_scene: Option<&CadScene>,
    preview: Option<&NativePreviewSnapshot>,
) -> Value {
    let mut roles = serde_json::Map::new();
    roles.insert("pcb".into(), json!("pcb"));
    roles.insert("pcb-selection".into(), json!("pcb"));
    roles.insert("battery".into(), json!("battery"));

    if let Some(scene) = cad_scene {
        let descriptors = scene
            .mechanical
            .as_ref()
            .map(|assembly| assembly.part_descriptors.as_slice())
            .unwrap_or_default();
        for body in &scene.result.bodies {
            let descriptor = descriptors.iter().find(|d| d.id == body.id);
            let source_body = if scene.prepared.bodies.is_empty() {
                scene.mechanical.as_ref().and_then(|assembly| {
                    assembly
                        .case
                        .bodies
                        .iter()
                        .map(|ir| &ir.body)
                        .find(|b| b.id == body.id)
                })
            } else {
                scene
                    .prepared
                    .bodies
                    .iter()
                    .map(|ir| &ir.body)
                    .find(|b| b.id == body.id)
            };
            let role = descriptor
                .map(|d| d.role)
                .or_else(|| source_body.map(|b| b.effective_role()));
            if let Some(role) = role {
                roles.insert(body.id.clone(), json!(body_role_key(role)));
            }
        }
    }

    let definitions: HashMap<&str, PartKind> = document
        .definitions
        .iter()
        .map(|def| (def.id.as_str(), def.kind))
        .collect();
    let visible_parts = boardstudio_web_ui_model::tree::board_visible_parts(document, board_id);
    let mut part_roles: HashMap<&str, &'static str> = HashMap::new();
    for part in visible_parts {
        let Some(&kind) = definitions.get(part.definition_id.as_str()) else {
            continue;
        };
        let role = part_kind_role_key(kind);
        part_roles.insert(part.id.as_str(), role);
        roles.insert(part.id.clone(), json!(role));
        if !part.reference.is_empty() {
            roles.insert(part.reference.clone(), json!(role));
        }
        if kind == PartKind::Switch {
            roles.insert(format!("keycap:{}", part.id), json!("switch"));
        }
    }

    if let Some(preview) = preview {
        let model_parts =
            preview_model_part_ids(document, transforms, board_id, preview.pcb.preview());
        for (model_id, part_id) in model_parts {
            if let Some(&role) = part_roles.get(part_id.as_str()) {
                roles.insert(model_id, json!(role));
            }
        }
    }

    Value::Object(roles)
}

pub(in crate::viewport_3d::host) fn transform_point_f32(m: &[f64; 16], p: [f32; 3]) -> [f32; 3] {
    let x = f64::from(p[0]);
    let y = f64::from(p[1]);
    let z = f64::from(p[2]);
    [
        (m[0] * x + m[4] * y + m[8] * z + m[12]) as f32,
        (m[1] * x + m[5] * y + m[9] * z + m[13]) as f32,
        (m[2] * x + m[6] * y + m[10] * z + m[14]) as f32,
    ]
}

#[allow(clippy::too_many_arguments)]
pub(in crate::viewport_3d::host) fn project_case_half(
    scope: &Scope,
    cad_scene: Option<&CadScene>,
    preview: Option<&NativePreviewSnapshot>,
    model_rows: Option<&ModelDeliveryRows>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    theme: &str,
    board_style: &'static str,
) -> Result<ProjectedCaseHalf, String> {
    if keycaps_preview.is_some_and(|keycaps| !keycaps.scope.same_location(scope)) {
        return Err("Keycap preview does not match the current viewer source".into());
    }
    let captured = match (cad_scene, preview) {
        // A live PCB lease can survive a later revision with identical PCB
        // inputs. The newer Case capture can then supply updated legends.
        (Some(scene), preview)
            if preview
                .is_none_or(|p| scene.snapshot.document.revision > p.pcb.preview().revision) =>
        {
            boardstudio_web_runtime::captured_case::captured_case_inputs_cached(
                &scene.snapshot,
                &scene.scope,
            )
            .map_err(|error| format!("Case scene projection failed: {error:?}"))?
        }
        (_, Some(preview)) => preview.inputs.clone(),
        _ => return Err("3D preview source is unavailable.".into()),
    };
    let (document, projected_scene) = captured.as_ref();
    let board = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
        .ok_or("Case board is unavailable in the selected scene")?;
    let (thickness, contours) = if let Some(preview) = preview {
        (preview.pcb.preview().thickness, preview.pcb.contours())
    } else {
        let scene = cad_scene.ok_or("Case scene is unavailable")?;
        (board.thickness, scene.contours.as_ref())
    };
    let stack = cad_scene
        .and_then(|scene| scene.mechanical.as_ref())
        .map_or(&[][..], |assembly| assembly.stack.as_slice());
    let base = CaseBaseInputs {
        theme,
        board_style,
        scope,
        preview,
        model_rows,
        keycaps_preview,
        captured: &captured,
        board,
        thickness,
        contours,
        stack_empty: stack.is_empty(),
    }
    .warm_base()?;

    let mut bodies = Vec::new();
    let mut body_hashes = Vec::new();
    let mut layers = vec![("pcb".into(), "PCB".into())];
    if let Some(scene) = cad_scene {
        append_case_bodies(scene, &mut bodies, &mut body_hashes, &mut layers);
    }
    let battery = cad_scene
        .and_then(|scene| scene.mechanical.as_ref())
        .and_then(|assembly| assembly.battery.as_ref())
        .or_else(|| {
            document
                .mechanical
                .as_ref()
                .filter(|config| config.board_id == board.id)
                .and_then(|config| config.battery.as_ref())
        });
    if battery.is_some() && !layers.iter().any(|(id, _)| id == "battery") {
        layers.push(("battery".into(), "Battery".into()));
    }
    bodies.extend(base.bodies.iter().cloned());
    body_hashes.extend(base.body_hashes.iter().copied());
    layers.extend(base.layers.iter().cloned());
    let battery_input = battery.map(|battery| {
        json!({
            "at": battery.at,
            "size": battery.size,
            "cableExit": battery.cable_exit,
        })
    });
    let assembly_roles = build_case_assembly_roles(
        document,
        &board.id,
        &projected_scene.transforms,
        cad_scene,
        preview,
    );
    Ok(ProjectedCaseHalf {
        bodies,
        body_hashes,
        models: base.models.clone(),
        layers,
        legends: base.legends.clone(),
        stack: json!(stack),
        battery: json!(battery_input),
        assembly_roles,
        base_scene: Some(preview.map_or_else(
            || Rc::new(CaseSceneBase::outline(thickness, contours.to_vec())),
            |preview| preview.pcb.clone(),
        )),
    })
}

pub(in crate::viewport_3d::host) fn project_case(
    case: &CaseViewerSource,
    identity: &ViewerIdentity,
    input: SceneProjectionInput<'_>,
) -> Result<ProjectedScenePayload, String> {
    let SceneProjectionInput {
        theme,
        board_style,
        preview,
        model_rows,
        keycaps_preview,
        warm_scene_key,
        companion,
    } = input;
    let primary = project_case_half(
        &identity.scope,
        case.scene.as_deref(),
        preview,
        model_rows,
        keycaps_preview,
        theme,
        board_style,
    )?;
    let mut header = scene_header(theme, board_style);
    header.insert("mechanicalStack".into(), primary.stack);
    header.insert("battery".into(), primary.battery);
    header.insert("assemblyRoles".into(), primary.assembly_roles);

    let mut legends = primary.legends.to_vec();
    let mut halves = Vec::new();
    let mut half_inputs = Vec::new();
    if let Some(comp) = companion {
        if comp.identity.half_id.trim().is_empty() {
            return Err("Companion half requires a non-empty half id".into());
        }
        let comp_half = project_case_half(
            &comp.scope,
            comp.scene.as_deref(),
            comp.preview.as_deref(),
            comp.model_rows.as_ref(),
            comp.keycaps_preview.as_ref(),
            theme,
            board_style,
        )?;
        for mut decal in comp_half.legends.iter().cloned() {
            decal.owner_id = half_object_id(&comp.identity.half_id, &decal.owner_id);
            for pos in &mut decal.positions {
                *pos = transform_point_f32(&comp.identity.transform, *pos);
            }
            legends.push(decal);
        }
        let mut comp_header = scene_header(theme, board_style);
        comp_header.insert("mechanicalStack".into(), comp_half.stack);
        comp_header.insert("battery".into(), comp_half.battery);
        comp_header.insert("assemblyRoles".into(), comp_half.assembly_roles);
        half_inputs.push(Value::Object(comp_header));
        halves.push(HalfSceneMeshBuffers {
            half_id: comp.identity.half_id.clone(),
            transform: comp.identity.transform_f32(),
            mirrored: comp.identity.mirrored,
            meshes: SceneMeshBuffers {
                bodies: comp_half.bodies,
                models: comp_half.models,
                base_scene: comp_half.base_scene,
                body_hashes: comp_half.body_hashes,
                legends: Rc::from([]),
                halves: Vec::new(),
            },
        });
    }
    if !half_inputs.is_empty() {
        header.insert("halves".into(), Value::Array(half_inputs));
    }
    Ok(ProjectedScenePayload {
        warm_scene_key,
        input: Value::Object(header),
        meshes: SceneMeshBuffers {
            bodies: primary.bodies,
            models: primary.models,
            base_scene: primary.base_scene,
            body_hashes: primary.body_hashes,
            legends: legends.into(),
            halves,
        },
        layers: primary.layers,
        transient: false,
    })
}

/// Everything the warm Case base scene (procedural board parts, delivered
/// models and keycap bodies) is keyed on and built from.
pub(in crate::viewport_3d::host) struct CaseBaseInputs<'a> {
    theme: &'a str,
    board_style: &'static str,
    scope: &'a Scope,
    preview: Option<&'a NativePreviewSnapshot>,
    model_rows: Option<&'a ModelDeliveryRows>,
    keycaps_preview: Option<&'a KeycapsCadPreview>,
    captured: &'a Rc<CapturedCaseInputs>,
    board: &'a Board,
    thickness: f64,
    contours: &'a [Contour],
    stack_empty: bool,
}

impl CaseBaseInputs<'_> {
    /// The shared base for these inputs: the warm slot's matching entry (preserving
    /// concurrent intra-project bases across scope switches) or a fresh build.
    fn warm_base(&self) -> Result<Rc<WarmBaseScene>, String> {
        let (document, projected_scene) = self.captured.as_ref();
        let transforms = &projected_scene.transforms;
        let proc_top = if self.stack_empty {
            self.thickness
        } else {
            0.0
        };
        let model_parts = self
            .preview
            .filter(|_| {
                self.model_rows
                    .is_some_and(|rows| !rows.delivered.is_empty())
            })
            .map(|p| preview_model_part_ids(document, transforms, &self.board.id, p.pcb.preview()));
        let delivered_parts: BTreeSet<&str> = self
            .model_rows
            .into_iter()
            .flat_map(|rows| &rows.delivered)
            .filter(|model| model.matrix.is_none())
            .filter_map(|model| model_parts.as_ref()?.get(&model.id).map(String::as_str))
            .collect();
        let keycap_parts = cad_keycap_parts(self.keycaps_preview);
        let key = self.key(proc_top, &delivered_parts, &keycap_parts)?;
        let slot = WARM_BASE_SCENE.with(|entry| entry.borrow().upgrade());
        if let Some(slot) = &slot {
            let mut entries = slot.borrow_mut();
            if let Some(pos) = entries.iter().position(|base| base.key == key) {
                let hit = entries.remove(pos);
                entries.push(hit.clone());
                return Ok(hit);
            }
        }
        let (mut bodies, mut legends) = procedural_layout_geometry(
            document,
            Some(transforms),
            &ProceduralLayoutFilter {
                board_id: &self.board.id,
                thickness: proc_top,
                theme: self.theme,
                transient: false,
                skip_component_part_ids: &delivered_parts,
                skip_keycap_part_ids: &keycap_parts,
            },
        );
        let mut layers = Vec::new();
        let models = model_entries(&mut bodies, &mut layers, self.model_rows, None);
        let keycap_base = bodies.len();
        append_keycap_bodies_for_scope(
            &mut bodies,
            &mut layers,
            &mut legends,
            self.keycaps_preview,
            self.scope,
        )?;
        let mut body_hashes = vec![None; bodies.len()];
        for (entry, slot) in bodies
            .iter()
            .skip(keycap_base)
            .zip(body_hashes.iter_mut().skip(keycap_base))
        {
            *slot = Some(body_geometry_hash(&entry.positions, &entry.normals));
        }
        let base = Rc::new(WarmBaseScene {
            key,
            bodies,
            models,
            layers,
            body_hashes,
            legends: legends.into(),
        });
        if let Some(slot) = slot {
            let mut entries = slot.borrow_mut();
            entries.push(base.clone());
            if entries.len() > WARM_BASE_CACHE_CAPACITY {
                entries.remove(0);
            }
        }
        Ok(base)
    }

    fn key(
        &self,
        proc_top: f64,
        delivered_parts: &BTreeSet<&str>,
        keycap_parts: &BTreeSet<&str>,
    ) -> Result<u64, String> {
        let (document, projected_scene) = self.captured.as_ref();
        let mut hash = DefaultHasher::new();
        (
            self.theme,
            self.board_style,
            self.stack_empty,
            proc_top.to_bits(),
        )
            .hash(&mut hash);
        hash_scope(self.scope, &mut hash);
        self.keycaps_preview
            .map(|preview| preview.generation)
            .hash(&mut hash);
        delivered_parts.hash(&mut hash);
        keycap_parts.hash(&mut hash);
        hash_models(self.model_rows, &mut hash);
        if let Some(preview) = self.preview {
            Some(preview.content_fingerprint).hash(&mut hash);
            hash_reference(preview.pcb.reference(), &mut hash);
        } else {
            Option::<[u8; 32]>::None.hash(&mut hash);
            hash_contours(self.thickness, self.contours, &mut hash);
        }
        // The captured tuple is immutable, so its allocation identity pins the
        // procedural inputs; the memoized serializer skips repeat `to_vec` work.
        hash_procedural(
            self.captured,
            self.scope,
            document,
            &projected_scene.transforms,
            self.board,
            &mut hash,
        )?;
        Ok(hash.finish())
    }
}

/// Appends the generated mechanical bodies of `scene`, colored by role, with
/// one layer per body id.
pub(in crate::viewport_3d::host) fn append_case_bodies(
    scene: &CadScene,
    bodies: &mut Vec<SceneMeshEntry>,
    body_hashes: &mut Vec<Option<u64>>,
    layers: &mut Vec<(String, String)>,
) {
    let descriptors = scene
        .mechanical
        .as_ref()
        .map(|assembly| assembly.part_descriptors.as_slice())
        .unwrap_or_default();
    for body in &scene.result.bodies {
        let descriptor = descriptors.iter().find(|d| d.id == body.id);
        let source_body = if scene.prepared.bodies.is_empty() {
            scene.mechanical.as_ref().and_then(|assembly| {
                assembly
                    .case
                    .bodies
                    .iter()
                    .map(|ir| &ir.body)
                    .find(|b| b.id == body.id)
            })
        } else {
            scene
                .prepared
                .bodies
                .iter()
                .map(|ir| &ir.body)
                .find(|b| b.id == body.id)
        };
        let role = descriptor
            .map(|d| d.role)
            .or_else(|| source_body.map(|b| b.effective_role()));
        let explosion_group = source_body
            .and_then(|b| b.explosion_group)
            .map(|group| group.as_str());
        let color = role.map(crate::viewport_3d::assembly_projection::body_role_color);
        bodies.push(body_entry(body, color, explosion_group));
        body_hashes.push(Some(body_geometry_hash(&body.positions, &body.normals)));
        if !layers.iter().any(|(id, _)| id == &body.id) {
            let label = descriptor
                .map(|d| d.label.clone())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| {
                    if !body.name.is_empty() {
                        body.name.clone()
                    } else {
                        role.map_or_else(|| body.id.clone(), |r| r.default_label().to_owned())
                    }
                });
            layers.push((body.id.clone(), label));
        }
    }
}
