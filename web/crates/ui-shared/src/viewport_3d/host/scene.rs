use super::*;
use crate::viewport_3d::geometry::{
    ProceduralLayoutFilter, board_packet, cad_decal, enabled_board_reference, layout_models_value,
    layout_module_bodies, legacy_key_bindings, procedural_layout_geometry, reference_packet,
    transformed_module_mesh, transformed_module_points,
};
use boardstudio_model::model::{Board, BodyRole, Contour, PartKind, ProjectDoc, Transform};
use boardstudio_web_host::renderer_host::{
    CaseSceneBase, HalfSceneMeshBuffers, LegendDecal, SceneMeshBuffers, SceneMeshEntry,
};
use boardstudio_web_runtime::case_generation_lifecycle::CaseSceneFidelity;
use boardstudio_web_runtime::case_preview::{CapturedCaseInputs, preview_model_part_ids};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
};

struct LayoutBodiesInput<'a> {
    document: &'a ProjectDoc,
    transforms: &'a [Transform],
    module_scenes: &'a [boardstudio_model::model::ResolvedModule],
    transient_preview: bool,
    board_id: &'a str,
    thickness: f64,
    theme: &'a str,
    delivered_parts: &'a BTreeSet<&'a str>,
    keycaps_preview: Option<&'a KeycapsCadPreview>,
}

fn append_layout_bodies(
    bodies: &mut Vec<SceneMeshEntry>,
    layers: &mut Vec<(String, String)>,
    legends: &mut Vec<LegendDecal>,
    input: &LayoutBodiesInput<'_>,
) -> Vec<Value> {
    let keycap_parts = cad_keycap_parts(input.keycaps_preview);
    let (procedural_bodies, procedural_legends) = procedural_layout_geometry(
        input.document,
        Some(input.transforms),
        &ProceduralLayoutFilter {
            board_id: input.board_id,
            thickness: input.thickness,
            theme: input.theme,
            transient: input.transient_preview,
            skip_component_part_ids: input.delivered_parts,
            skip_keycap_part_ids: &keycap_parts,
        },
    );
    bodies.extend(procedural_bodies);
    legends.extend(procedural_legends);
    let module_bodies = layout_module_bodies(
        input.module_scenes,
        input.document,
        input.board_id,
        input.thickness,
    );
    layers.extend(module_bodies.iter().map(|body| {
        (
            body["id"].as_str().unwrap_or_default().to_owned(),
            body["name"].as_str().unwrap_or_default().to_owned(),
        )
    }));
    module_bodies
}

pub(super) struct SceneProjectionInput<'a> {
    pub(super) theme: &'a str,
    pub(super) board_style: &'static str,
    pub(super) preview: Option<&'a NativePreviewSnapshot>,
    pub(super) model_rows: Option<&'a ModelDeliveryRows>,
    pub(super) keycaps_preview: Option<&'a KeycapsCadPreview>,
    pub(super) warm_scene_key: Option<String>,
    pub(super) companion: Option<&'a CompanionHalfSource>,
}

/// Project `source` into a renderer payload. The payload is independent of the
/// renderer sequence (`stamp_scene` stamps `revision` and `board.revision` at
/// submit time), so a warm cached payload can be resubmitted under any identity.
pub(super) fn project_source(
    source: &ViewportSource,
    identity: &ViewerIdentity,
    input: SceneProjectionInput<'_>,
) -> Result<ProjectedScenePayload, String> {
    let SceneProjectionInput {
        theme,
        board_style,
        preview: _,
        model_rows,
        keycaps_preview,
        ref warm_scene_key,
        companion: _,
    } = input;
    let mut bodies: Vec<SceneMeshEntry> = Vec::new();
    let mut legends = Vec::new();
    let mut layers = vec![("pcb".to_owned(), "PCB".to_owned())];
    let mut module_bodies = Vec::new();
    let mut layout_document = None;
    let mut reference = None;
    let (thickness, contours, pcb) = match source {
        ViewportSource::Case(case) => {
            return project_case(case, identity, input);
        }
        ViewportSource::Layout(preview, _) => {
            reference = preview
                .board_reference
                .as_ref()
                .filter(|reference| reference.enabled);
            // Placeholders are keyed by Part ID: a model delivered for one mirrored
            // half never hides the other half's placeholder.
            let delivered_parts = layout_delivered_parts(preview, model_rows);
            module_bodies = append_layout_bodies(
                &mut bodies,
                &mut layers,
                &mut legends,
                &LayoutBodiesInput {
                    document: &preview.resolved_document,
                    transforms: &preview.transforms,
                    module_scenes: &preview.module_scenes,
                    transient_preview: false,
                    board_id: &identity.scope.board_id,
                    thickness: preview.preview.thickness,
                    theme,
                    delivered_parts: &delivered_parts,
                    keycaps_preview,
                },
            );
            layout_document = Some(preview.resolved_document.as_ref());
            (
                preview.preview.thickness,
                &preview.contours,
                Some(&preview.preview),
            )
        }
        ViewportSource::ProceduralLayout(procedural) => {
            // Same board-local -> world placement the canonical preview captures.
            reference = enabled_board_reference(&procedural.document, &identity.scope.board_id);
            let empty = BTreeSet::new();
            module_bodies = append_layout_bodies(
                &mut bodies,
                &mut layers,
                &mut legends,
                &LayoutBodiesInput {
                    document: &procedural.document,
                    transforms: &procedural.scene.transforms,
                    module_scenes: &procedural.scene.module_scenes,
                    transient_preview: procedural.transient_preview,
                    board_id: &identity.scope.board_id,
                    thickness: procedural.thickness,
                    theme,
                    delivered_parts: &empty,
                    keycaps_preview,
                },
            );
            (procedural.thickness, &procedural.contours, None)
        }
        ViewportSource::Parts(preview, _) => {
            let board = preview
                .sample_document
                .boards
                .iter()
                .find(|board| board.id == "sample-board")
                .ok_or("Parts sample board is unavailable")?;
            (board.thickness, &preview.contours, Some(&preview.preview))
        }
    };
    let models = model_entries(&mut bodies, &mut layers, model_rows, layout_document);
    if !matches!(source, ViewportSource::Parts(..)) {
        append_keycap_bodies(
            &mut bodies,
            &mut layers,
            &mut legends,
            keycaps_preview,
            identity,
        )?;
    }
    let mut input = scene_header(theme, board_style);
    // Layout names each delivered model after its Part (see
    // `layout_models_value`); other sources serialize the preview models
    // directly without cloning them.
    let models_value = match source {
        ViewportSource::Layout(preview, _) => {
            layout_models_value(&preview.preview.models, &preview.model_parts)?
        }
        _ => json!(pcb.map_or(&[][..], |pcb| &pcb.models)),
    };
    input.insert(
        "board".into(),
        board_packet(0, thickness, contours, pcb, models_value, board_style),
    );
    input.insert("reference".into(), json!(reference.map(reference_packet)));
    input.insert("mechanicalStack".into(), json!([]));
    input.insert("moduleBodies".into(), json!(module_bodies));
    let input = Value::Object(input);
    Ok(ProjectedScenePayload {
        warm_scene_key: warm_scene_key.clone(),
        input,
        meshes: SceneMeshBuffers {
            bodies,
            models,
            legends: legends.into(),
            ..SceneMeshBuffers::default()
        },
        layers,
        transient: matches!(source, ViewportSource::ProceduralLayout(procedural) if procedural.transient_preview),
    })
}

struct WarmBaseScene {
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

const WARM_BASE_CACHE_CAPACITY: usize = 4;

type BaseSceneSlot = RefCell<Vec<Rc<WarmBaseScene>>>;

thread_local! {
    // Warm Case keys own the slot. Clearing the warm projection cache drops
    // those keys and releases all cached bases without affecting mounted payloads.
    static WARM_BASE_SCENE: RefCell<Weak<BaseSceneSlot>> = const { RefCell::new(Weak::new()) };
}

#[derive(Clone)]
struct WarmBaseOwner(Rc<BaseSceneSlot>);

impl PartialEq for WarmBaseOwner {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl WarmBaseOwner {
    fn acquire() -> Self {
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

struct ProjectedCaseHalf {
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

fn body_role_key(role: BodyRole) -> &'static str {
    match role {
        BodyRole::TopCase | BodyRole::Weight | BodyRole::Badge | BodyRole::SidePanel => "top-shell",
        BodyRole::BottomCase => "bottom-shell",
        BodyRole::Plate => "plate",
        BodyRole::PortInsert => "port",
        BodyRole::Foam | BodyRole::GasketElement | BodyRole::Spacer | BodyRole::MidLayer => "inner",
    }
}

fn part_kind_role_key(kind: PartKind) -> &'static str {
    match kind {
        PartKind::Switch => "switch",
        PartKind::Controller => "controller",
        PartKind::Connector => "connector",
        PartKind::Encoder => "encoder",
        PartKind::Passive | PartKind::Custom | PartKind::Utility => "passive",
    }
}

fn build_case_assembly_roles(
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

fn transform_point_f32(m: &[f64; 16], p: [f32; 3]) -> [f32; 3] {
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
fn project_case_half(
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

fn project_case(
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
struct CaseBaseInputs<'a> {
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
fn append_case_bodies(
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

fn scene_header(theme: &str, board_style: &str) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    map.insert("revision".into(), json!(0));
    map.insert("theme".into(), json!(theme));
    map.insert("boardStyle".into(), json!(board_style));
    map.insert("view".into(), json!("assembled"));
    map.insert("keepCamera".into(), json!(true));
    map.insert("selectedLayer".into(), json!(""));
    map.insert("hidden".into(), json!([]));
    map
}

fn hash_scope(scope: &Scope, hash: &mut DefaultHasher) {
    (
        scope.session_epoch.0,
        &scope.document_id,
        &scope.board_id,
        &scope.instance_id,
    )
        .hash(hash);
}

fn hash_models(rows: Option<&ModelDeliveryRows>, hash: &mut DefaultHasher) {
    let models = rows.map_or(&[][..], |rows| rows.delivered.as_slice());
    models.len().hash(hash);
    for model in models {
        model.id.hash(hash);
        model
            .matrix
            .map(|matrix| matrix.map(f64::to_bits))
            .hash(hash);
        Rc::as_ptr(&model.mesh).hash(hash);
        // The saved scene retains its buffers even after a new delivery replaces
        // the outer ValidatedMesh allocation.
        model.mesh.positions.as_ptr().hash(hash);
        model.mesh.normals.as_ptr().hash(hash);
        model.mesh.colors.as_deref().map(<[f32]>::as_ptr).hash(hash);
        if let Some(step) = &model.mesh.vendor_step {
            hash_floats(&step.line_render_positions, hash);
        }
    }
}

fn hash_contours(thickness: f64, contours: &[Contour], hash: &mut DefaultHasher) {
    thickness.to_bits().hash(hash);
    contours.len().hash(hash);
    for contour in contours {
        (contour.hole, contour.points.len()).hash(hash);
        for point in &contour.points {
            (point.x.to_bits(), point.y.to_bits()).hash(hash);
        }
    }
}

fn hash_reference(
    reference: Option<&boardstudio_model::model::BoardReference>,
    hash: &mut DefaultHasher,
) {
    reference
        .map(|reference| {
            [
                reference.pose.at.x,
                reference.pose.at.y,
                reference.pose.rotation,
                reference.elevation,
            ]
            .map(f64::to_bits)
        })
        .hash(hash);
}

// Memoized `hash_procedural` serialization keyed by the captured-case
// allocation identity PLUS session/document/revision/board. The `Weak`
// keeps the allocation's address reserved (no ABA: a freed captured tuple's
// address can never be matched by a later allocation while an entry lives),
// and the session epoch + document id keep projects that share a board id
// and revision (e.g. all demos at `demo-board` revision 0) apart.
// A small `Vec` (linear scan, cleared past 8 entries) keeps the
// `thread_local!` initializer `const` without a `HashMap`.
struct ProceduralInputsKey {
    captured: std::rc::Weak<CapturedCaseInputs>,
    session_epoch: boardstudio_application::SessionEpoch,
    document_id: String,
    revision: u64,
    board_id: String,
}

impl PartialEq for ProceduralInputsKey {
    fn eq(&self, other: &Self) -> bool {
        std::rc::Weak::ptr_eq(&self.captured, &other.captured)
            && self.session_epoch == other.session_epoch
            && self.document_id == other.document_id
            && self.revision == other.revision
            && self.board_id == other.board_id
    }
}

thread_local! {
    static PROCEDURAL_INPUTS_CACHE: RefCell<Vec<(ProceduralInputsKey, Vec<u8>)>> =
        const { RefCell::new(Vec::new()) };
}

pub(super) fn clear_procedural_inputs_cache() {
    PROCEDURAL_INPUTS_CACHE.with(|cache| cache.borrow_mut().clear());
}

fn procedural_cache_get(key: &ProceduralInputsKey) -> Option<Vec<u8>> {
    PROCEDURAL_INPUTS_CACHE.with(|cache| {
        cache
            .borrow()
            .iter()
            .find(|(entry, _)| entry == key)
            .map(|(_, bytes)| bytes.clone())
    })
}

fn procedural_cache_insert(key: ProceduralInputsKey, bytes: Vec<u8>) -> Vec<u8> {
    PROCEDURAL_INPUTS_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        // Drop entries whose captured tuple is gone before the size cap.
        cache.retain(|(entry, _)| entry.captured.strong_count() > 0);
        if cache.len() >= 8 {
            cache.clear();
        }
        cache.push((key, bytes.clone()));
    });
    bytes
}

fn procedural_hash_inputs(
    captured: &Rc<CapturedCaseInputs>,
    scope: &Scope,
    document: &ProjectDoc,
    transforms: &[Transform],
    board: &Board,
) -> Result<Vec<u8>, String> {
    let key = ProceduralInputsKey {
        captured: Rc::downgrade(captured),
        session_epoch: scope.session_epoch,
        document_id: document.id.clone(),
        revision: document.revision,
        board_id: board.id.clone(),
    };
    if let Some(hit) = procedural_cache_get(&key) {
        return Ok(hit);
    }
    // The Case revision, board surfaces and CAD meshes never enter this fingerprint.
    let parts = boardstudio_web_ui_model::tree::board_visible_parts(document, &board.id);
    let definitions: BTreeSet<_> = parts.iter().map(|part| &part.definition_id).collect();
    let definitions: Vec<_> = document
        .definitions
        .iter()
        .filter(|definition| definitions.contains(&definition.id))
        .map(|definition| {
            let inferred_pads = (definition.courtyard.len() < 3).then(|| {
                definition
                    .pads
                    .iter()
                    .map(|pad| (pad.at, pad.size, pad.rotation))
                    .collect::<Vec<_>>()
            });
            (
                &definition.id,
                &definition.kind,
                definition.keycap,
                &definition.courtyard,
                inferred_pads,
            )
        })
        .collect();
    let parts: Vec<_> = parts
        .into_iter()
        .map(|part| {
            (
                &part.id,
                &part.definition_id,
                &part.reference,
                part.pose,
                &part.side,
                part.keycap,
                part.is_visual_only(),
            )
        })
        .collect();
    let inputs = serde_json::to_vec(&(
        &document.id,
        &board.id,
        parts,
        definitions,
        transforms,
        &document.matrices,
        &document.keycaps,
        &document.keymap,
        legacy_key_bindings(document, &board.id),
    ))
    .map_err(|error| error.to_string())?;
    Ok(procedural_cache_insert(key, inputs))
}

fn hash_procedural(
    captured: &Rc<CapturedCaseInputs>,
    scope: &Scope,
    document: &ProjectDoc,
    transforms: &[Transform],
    board: &Board,
    hash: &mut DefaultHasher,
) -> Result<(), String> {
    procedural_hash_inputs(captured, scope, document, transforms, board)?.hash(hash);
    hash_reference(enabled_board_reference(document, &board.id), hash);
    Ok(())
}

fn hash_floats(values: &[f32], hash: &mut DefaultHasher) {
    values.len().hash(hash);
    for chunk in values.chunks(64) {
        let mut bytes = [[0; 4]; 64];
        for (dst, value) in bytes.iter_mut().zip(chunk) {
            *dst = value.to_le_bytes();
        }
        hash.write(bytes[..chunk.len()].as_flattened());
    }
}

fn body_geometry_hash(positions: &[f32], normals: &[f32]) -> u64 {
    let mut hash = DefaultHasher::new();
    hash_floats(positions, &mut hash);
    hash_floats(normals, &mut hash);
    hash.finish()
}

/// Parts whose keycap is a generated CAD body, so no procedural keycap is drawn.
fn cad_keycap_parts(keycaps_preview: Option<&KeycapsCadPreview>) -> BTreeSet<&str> {
    keycaps_preview
        .into_iter()
        .flat_map(|keycaps| keycaps.bodies.iter())
        .filter_map(|body| body.id.strip_prefix("keycap:"))
        .collect()
}

/// Pointer identity of a shared allocation. Holding the `Weak` keeps the
/// allocation's address reserved, so a later allocation can never reuse it (no
/// ABA) while the scene contents it identifies stay owned by the runtime.
pub(super) struct SameRc<T: ?Sized>(Weak<T>);

impl<T: ?Sized> Clone for SameRc<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> PartialEq for SameRc<T> {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.0, &other.0)
    }
}

pub(super) struct SameArc<T: ?Sized>(std::sync::Weak<T>);

impl<T: ?Sized> Clone for SameArc<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: ?Sized> PartialEq for SameArc<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Weak::ptr_eq(&self.0, &other.0)
    }
}

/// A `Scope` with the visit epoch removed: warm keys must survive tab
/// round trips, which bump `scope_epoch` without moving location.
pub(super) type ScopeLocation = (
    boardstudio_application::SessionEpoch,
    String,
    String,
    Option<String>,
);

pub(super) fn scope_location(scope: &Scope) -> ScopeLocation {
    (
        scope.session_epoch,
        scope.document_id.clone(),
        scope.board_id.clone(),
        scope.instance_id.clone(),
    )
}

/// Every input `project_source` reads for a warm-cacheable source. Two equal
/// keys project identical payloads, so a cached payload can stand in for a
/// fresh projection.
#[derive(Clone, PartialEq)]
pub(super) struct WarmSceneKey {
    source: WarmSource,
    theme: String,
    board_style: &'static str,
    /// The generation and location of the keycap bodies appended.
    keycaps: Option<(u64, ScopeLocation)>,
}

/// A Case result body's id + mesh buffer identities (positions, normals).
pub(super) type WarmBodyMesh = (String, SameRc<[f32]>, SameRc<[f32]>);

/// A delivered model's id, mesh identity (a re-delivered STEP/normals/colors
/// mesh is a new allocation even at the same vertex count) and placement.
pub(super) type WarmModel = (
    String,
    SameRc<boardstudio_web_runtime::model_delivery::ValidatedMesh>,
    Option<[f64; 16]>,
);

pub(super) fn warm_models(model_rows: Option<&ModelDeliveryRows>) -> Vec<WarmModel> {
    model_rows
        .into_iter()
        .flat_map(|rows| &rows.delivered)
        .map(|model| {
            (
                model.id.clone(),
                SameRc(Rc::downgrade(&model.mesh)),
                model.matrix,
            )
        })
        .collect()
}

#[derive(Clone, PartialEq)]
struct WarmCompanionCase {
    identity: HalfSceneIdentity,
    scope: ScopeLocation,
    fidelity: Option<CaseSceneFidelity>,
    prepared: Option<SameRc<boardstudio_model::model::PreparedCaseAssemblyIR>>,
    mechanical: Option<SameRc<boardstudio_model::model::MechanicalAssembly>>,
    token: Option<SnapshotToken>,
    bodies: Vec<WarmBodyMesh>,
    preview: Option<SameRc<NativePreviewSnapshot>>,
    models: Vec<WarmModel>,
    keycaps: Option<(u64, ScopeLocation)>,
}

#[allow(clippy::type_complexity)]
fn warm_case_half_parts(
    scope: &Scope,
    cad_scene: Option<&CadScene>,
    preview: Option<&Rc<NativePreviewSnapshot>>,
    model_rows: Option<&ModelDeliveryRows>,
) -> Option<(
    Option<CaseSceneFidelity>,
    Option<SameRc<boardstudio_model::model::PreparedCaseAssemblyIR>>,
    Option<SameRc<boardstudio_model::model::MechanicalAssembly>>,
    Option<SnapshotToken>,
    Vec<WarmBodyMesh>,
    Option<SameRc<NativePreviewSnapshot>>,
    Vec<WarmModel>,
)> {
    let prepared = cad_scene.map(|scene| SameRc(Rc::downgrade(&scene.prepared)));
    let mechanical = cad_scene
        .and_then(|scene| scene.mechanical.as_ref())
        .map(|assembly| SameRc(Rc::downgrade(assembly)));
    let bodies = cad_scene.map_or_else(Vec::new, |scene| {
        scene
            .result
            .bodies
            .iter()
            .map(|body| {
                (
                    body.id.clone(),
                    SameRc(Rc::downgrade(&body.positions)),
                    SameRc(Rc::downgrade(&body.normals)),
                )
            })
            .collect()
    });
    let preview = preview
        .filter(|preview| {
            preview.owner.scope.same_location(scope) && preview.lease.matches(&preview.owner)
        })
        .map(|preview| SameRc(Rc::downgrade(preview)));
    if prepared.is_none() && preview.is_none() {
        return None;
    }
    Some((
        cad_scene.map(|scene| scene.fidelity),
        prepared,
        mechanical,
        cad_scene.map(|scene| scene.token),
        bodies,
        preview,
        warm_models(model_rows),
    ))
}

#[derive(Clone, PartialEq)]
enum WarmSource {
    Case {
        /// `Exact` scenes stay warm so an unedited return skips reprojection;
        /// only `Draft` stays unkeyed. `fidelity` pins whether the scene
        /// came from completed worker output or preview-only Case data.
        fidelity: Option<CaseSceneFidelity>,
        // Content identities, not the `CadScene` allocation: scope-epoch
        // rebinds re-wrap the same payloads in a fresh `Rc`. `prepared`
        // pins the geometry recipe; `bodies` pins the actual result mesh
        // buffers the payload is built from (a regenerated result must
        // miss even when it shares the recipe).
        prepared: Option<SameRc<boardstudio_model::model::PreparedCaseAssemblyIR>>,
        // Pin the resolved mechanical assembly too so battery placement, stack
        // Z, and layer changes invalidate warm scene reuse even if meshes stay
        // unchanged.
        mechanical: Option<SameRc<boardstudio_model::model::MechanicalAssembly>>,
        // The scene's snapshot token: payload identities survive a
        // scope-epoch rebind (same token, warm hit) but a token rebind
        // must miss even if a future rebind keeps payloads in place.
        token: Option<SnapshotToken>,
        bodies: Vec<WarmBodyMesh>,
        preview: Option<SameRc<NativePreviewSnapshot>>,
        base_owner: WarmBaseOwner,
        models: Vec<WarmModel>,
        companion: Option<Box<WarmCompanionCase>>,
    },
    Layout {
        preview: SameRc<LayoutPreviewSnapshot>,
        models: Vec<WarmModel>,
    },
    Procedural {
        location: ScopeLocation,
        token: SnapshotToken,
        revision: u64,
        // Matches `ProceduralLayoutSnapshot::PartialEq`; its contours and
        // thickness derive from this document and scene.
        document: SameArc<boardstudio_model::model::ProjectDoc>,
        scene: SameArc<boardstudio_model::model::SceneDelta>,
    },
}

/// The warm cache key for `source`, or `None` when the projection must not be
/// cached: draft Case or interactive Parts sources, and keycap bodies outside
/// `identity` (so `project_source` still reports that mismatch).
pub(super) fn warm_scene_key(
    source: &ViewportSource,
    identity: (&Scope, SnapshotToken, u64),
    theme: &str,
    board_style: &'static str,
    model_rows: Option<&ModelDeliveryRows>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    companion: Option<&CompanionHalfSource>,
) -> Option<WarmSceneKey> {
    let (scope, _, _) = identity;
    let source = match source {
        ViewportSource::Layout(preview, _) => WarmSource::Layout {
            preview: SameRc(Rc::downgrade(preview)),
            models: warm_models(model_rows),
        },
        ViewportSource::ProceduralLayout(procedural) => {
            if procedural.transient_preview {
                return None;
            }
            WarmSource::Procedural {
                location: scope_location(&procedural.scope),
                token: procedural.snapshot_token,
                revision: procedural.revision,
                document: SameArc(std::sync::Arc::downgrade(&procedural.document)),
                scene: SameArc(std::sync::Arc::downgrade(&procedural.scene)),
            }
        }
        ViewportSource::Case(case) => {
            if case.scene.as_ref().is_some_and(|scene| scene.is_draft()) {
                return None;
            }
            let (fidelity, prepared, mechanical, token, bodies, preview, models) =
                warm_case_half_parts(
                    scope,
                    case.scene.as_deref(),
                    case.preview.as_ref(),
                    model_rows,
                )?;
            let companion_key = if let Some(comp) = companion {
                if comp.scene.as_ref().is_some_and(|scene| scene.is_draft()) {
                    return None;
                }
                let (c_fid, c_prep, c_mech, c_tok, c_bodies, c_prev, c_models) =
                    warm_case_half_parts(
                        &comp.scope,
                        comp.scene.as_deref(),
                        comp.preview.as_ref(),
                        comp.model_rows.as_ref(),
                    )?;
                let c_keycaps = match &comp.keycaps_preview {
                    Some(k) if !k.scope.same_location(&comp.scope) => return None,
                    Some(k) => Some((k.generation, scope_location(&k.scope))),
                    None => None,
                };
                Some(Box::new(WarmCompanionCase {
                    identity: comp.identity.clone(),
                    scope: scope_location(&comp.scope),
                    fidelity: c_fid,
                    prepared: c_prep,
                    mechanical: c_mech,
                    token: c_tok,
                    bodies: c_bodies,
                    preview: c_prev,
                    models: c_models,
                    keycaps: c_keycaps,
                }))
            } else {
                None
            };
            WarmSource::Case {
                fidelity,
                prepared,
                mechanical,
                token,
                bodies,
                preview,
                base_owner: WarmBaseOwner::acquire(),
                models,
                companion: companion_key,
            }
        }
        ViewportSource::Parts(_, _) => return None,
    };
    let keycaps = match keycaps_preview {
        Some(keycaps) if !keycaps.scope.same_location(scope) => return None,
        Some(keycaps) => Some((keycaps.generation, scope_location(&keycaps.scope))),
        None => None,
    };
    Some(WarmSceneKey {
        source,
        theme: theme.to_owned(),
        board_style,
        keycaps,
    })
}

/// Delivered board models replace the procedural housing for their exact Part.
pub(in crate::viewport_3d) fn layout_delivered_parts<'a>(
    preview: &'a LayoutPreviewSnapshot,
    model_rows: Option<&ModelDeliveryRows>,
) -> BTreeSet<&'a str> {
    model_rows
        .into_iter()
        .flat_map(|rows| &rows.delivered)
        .filter(|model| model.matrix.is_none())
        .filter_map(|model| preview.model_parts.get(&model.id))
        .map(String::as_str)
        .collect()
}

pub(super) fn js_obj(
    fields: impl IntoIterator<Item = (&'static str, Value)>,
) -> Result<Value, String> {
    let mut object = serde_json::Map::new();
    for (key, value) in fields {
        object.insert(key.to_owned(), value);
    }
    Ok(Value::Object(object))
}

fn body_entry(
    body: &boardstudio_web_host::cad_jobs::CadBodyMesh,
    color: Option<&str>,
    explosion_group: Option<&str>,
) -> SceneMeshEntry {
    SceneMeshEntry {
        id: body.id.clone(),
        name: Some(body.name.clone()),
        color: color.map(str::to_owned),
        explosion_group: explosion_group.map(str::to_owned),
        // Zero-copy: the shared buffers move straight into the scene entry.
        positions: Rc::clone(&body.positions),
        normals: Rc::clone(&body.normals),
        colors: None,
        lines: None,
        edge_starts: body.edge_starts.clone(),
        edge_ends: body.edge_ends.clone(),
    }
}

fn append_keycap_bodies(
    bodies: &mut Vec<SceneMeshEntry>,
    layers: &mut Vec<(String, String)>,
    legends: &mut Vec<LegendDecal>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    identity: &ViewerIdentity,
) -> Result<(), String> {
    append_keycap_bodies_for_scope(bodies, layers, legends, keycaps_preview, &identity.scope)
}

fn append_keycap_bodies_for_scope(
    bodies: &mut Vec<SceneMeshEntry>,
    layers: &mut Vec<(String, String)>,
    legends: &mut Vec<LegendDecal>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    scope: &Scope,
) -> Result<(), String> {
    if let Some(keycaps) = keycaps_preview {
        if !keycaps.scope.same_location(scope) {
            return Err("Keycap preview does not match the current viewer source".into());
        }
        let specs: HashMap<_, _> = keycaps
            .specs
            .iter()
            .map(|spec| (spec.id.as_str(), spec))
            .collect();
        for body in &keycaps.bodies {
            let spec = body
                .id
                .strip_prefix("keycap:")
                .and_then(|id| specs.get(id))
                .ok_or("Keycap preview body does not match its accepted specification")?;
            bodies.push(body_entry(body, Some(&spec.color), None));
            layers.push((body.id.clone(), spec.reference.clone()));
            legends.extend(cad_decal(&body.id, spec, &body.positions));
        }
    }
    Ok(())
}

fn model_entries(
    bodies: &mut Vec<SceneMeshEntry>,
    layers: &mut Vec<(String, String)>,
    rows: Option<&ModelDeliveryRows>,
    layout_document: Option<&boardstudio_model::model::ProjectDoc>,
) -> Vec<SceneMeshEntry> {
    let mut models = Vec::new();
    for model in rows.into_iter().flat_map(|rows| &rows.delivered) {
        let mesh = &model.mesh;
        let lines = mesh
            .vendor_step
            .as_ref()
            .map(|step| step.line_render_positions.as_slice())
            .filter(|lines| !lines.is_empty());
        if let Some(matrix) = model.matrix {
            let Some((document, (module_id, _))) = layout_document.zip(
                model
                    .id
                    .strip_prefix("module-model/")
                    .and_then(|id| id.rsplit_once('/')),
            ) else {
                continue;
            };
            let name = document
                .modules
                .iter()
                .find(|module| module.id == module_id)
                .and_then(|module| {
                    document
                        .module_definitions
                        .iter()
                        .find(|def| def.id == module.definition_id)
                })
                .map_or("Mounted module", |def| def.name.as_str());
            let name = format!("{name} · 3D model");
            layers.push((model.id.clone(), name.clone()));
            let (positions, normals) =
                transformed_module_mesh(&mesh.positions, &mesh.normals, &matrix);
            bodies.push(SceneMeshEntry {
                id: model.id.clone(),
                name: Some(name),
                color: Some("#8f9b9e".to_owned()),
                explosion_group: None,
                positions: Rc::from(positions),
                normals: Rc::from(normals),
                colors: mesh.colors.clone(),
                lines: lines.map(|lines| Rc::from(transformed_module_points(lines, &matrix))),
                edge_starts: None,
                edge_ends: None,
            });
        } else {
            models.push(SceneMeshEntry {
                id: model.id.clone(),
                name: None,
                color: None,
                explosion_group: None,
                positions: mesh.positions.clone(),
                normals: mesh.normals.clone(),
                colors: mesh.colors.clone(),
                lines: lines.map(Rc::from),
                edge_starts: None,
                edge_ends: None,
            });
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{ExplosionGroup, PreparedCaseAssemblyIR, Vec2};
    use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadResult};
    use boardstudio_web_runtime::captured_case::resolved_mechanical_cached;
    use boardstudio_web_runtime::case_generation_lifecycle::CaseSceneFidelity;
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};

    fn draft_case() -> (Rc<Runtime>, ViewerIdentity, Rc<CadScene>) {
        let runtime = new_native_runtime();
        let document = TestDoc::new("draft-renderer")
            .part("switch", 20., 20.)
            .board("board", &["switch"])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80., y: 60. })
            .with(|doc| doc.mechanical = Some(default_mech_config("board")))
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let snapshot = runtime.model().accepted.unwrap();
        let revision = snapshot.document.revision;
        let identity = ViewerIdentity {
            scope: scope.clone(),
            snapshot_token: snapshot.token,
            revision,
            renderer_sequence: 1,
        };
        let (assembly, _) = resolved_mechanical_cached(&snapshot, &scope).unwrap();
        let mut assembly = (*assembly).clone();
        let body = &mut assembly.case.bodies[0].body;
        body.explosion_group = Some(ExplosionGroup::LowerGasket);
        let body_id = body.id.clone();
        let draft = Rc::new(CadScene {
            scope,
            token: snapshot.token,
            contours: snapshot.scene.board_contours[0].contours.clone().into(),
            snapshot,
            result: CadResult {
                revision,
                bodies: vec![CadBodyMesh {
                    id: body_id.clone(),
                    name: body.name.clone(),
                    positions: vec![0., 0., 1., 1., 0., 1., 0., 1., 1.].into(),
                    normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.].into(),
                    edge_starts: None,
                    edge_ends: None,
                }],
                ..CadResult::default()
            },
            prepared: Rc::new(PreparedCaseAssemblyIR {
                revision,
                bodies: Vec::new(),
            }),
            physical_fingerprint: None,
            mechanical: Some(Rc::new(assembly)),
            fidelity: CaseSceneFidelity::Draft,
        });
        (runtime, identity, draft)
    }

    fn case_source(
        scene: Rc<CadScene>,
        preview: Option<Rc<NativePreviewSnapshot>>,
    ) -> ViewportSource {
        ViewportSource::Case(CaseViewerSource {
            scene: Some(scene),
            preview,
            toolbar_extra: None,
            edit_labels: Vec::new(),
            edit_mode: None,
            handle_source: None,
            handles: Vec::new(),
            handle_preview: None,
            gesture_message: None,
            selected_reference: None,
        })
    }

    #[test]
    fn accepted_pcb_moves_procedural_parts_while_mechanical_bodies_stay_retained() {
        use boardstudio_application::Resolution;
        use boardstudio_model::model::{EditOperation, Position};
        use boardstudio_web_runtime::test_support::block_on;

        let (runtime, identity, draft) = draft_case();
        let mut historical = (*draft).clone();
        historical.fidelity = CaseSceneFidelity::Exact;
        let historical = Rc::new(historical);
        let old_source = case_source(historical.clone(), None);
        let old = project_source(
            &old_source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: None,
                companion: None,
            },
        )
        .unwrap();

        let accepted = runtime
            .commit_with("Move switch", |_| {
                Resolution::submit(
                    vec!["switch".into()],
                    EditOperation::MoveParts {
                        positions: vec![Position {
                            id: "switch".into(),
                            at: Vec2 { x: 24., y: 20. },
                        }],
                    },
                )
            })
            .unwrap();
        block_on(runtime.prepare_native_case_preview(
            identity.scope.clone(),
            accepted.token,
            accepted.document.revision,
        ))
        .unwrap();
        let preview = runtime.native_case_preview().unwrap();
        let source = case_source(historical.clone(), Some(preview.clone()));
        let next = project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: Some(&preview),
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: None,
                companion: None,
            },
        )
        .unwrap();
        let positions = |scene: &ProjectedScenePayload, id| {
            scene
                .meshes
                .bodies
                .iter()
                .find(|body| body.id == id)
                .unwrap()
                .positions
                .clone()
        };
        assert!(Rc::ptr_eq(
            &positions(&old, historical.result.bodies[0].id.as_str()),
            &positions(&next, historical.result.bodies[0].id.as_str())
        ));
        let old_part = positions(&old, "switch");
        let new_part = positions(&next, "switch");
        assert_eq!(old_part.len(), new_part.len());
        let (old_vertices, remainder) = old_part.as_chunks::<3>();
        assert!(remainder.is_empty());
        assert!(!old_vertices.is_empty());
        for (old, new) in old_vertices.iter().zip(new_part.as_chunks::<3>().0) {
            assert_eq!(*new, [old[0] + 4., old[1], old[2]]);
        }
    }

    #[test]
    fn current_local_draft_projects_with_explosion_group_until_exact_arrives() {
        let (runtime, identity, draft) = draft_case();
        let body_id = &draft.result.bodies[0].id;
        let source = case_source(draft.clone(), None);
        assert!(source.is_current(&runtime));
        let payload = project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: None,
                companion: None,
            },
        )
        .unwrap();
        let mesh = payload
            .meshes
            .bodies
            .iter()
            .find(|mesh| &mesh.id == body_id)
            .unwrap();
        assert_eq!(mesh.explosion_group.as_deref(), Some("lower-gasket"));
        assert_eq!(payload.input["keepCamera"], true);

        let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
        assert!(warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).is_none());

        let exact = Rc::new(CadScene {
            fidelity: CaseSceneFidelity::Exact,
            ..(*draft).clone()
        });
        runtime.set_cad_scene_test(Some(exact.clone()));
        assert!(!source.is_current(&runtime));
        let ViewportSource::Case(mut case) = source else {
            unreachable!()
        };
        case.scene = Some(exact);
        let source = ViewportSource::Case(case);
        let key = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None);
        assert!(key.is_some());
        let first = warm_projection(key.clone(), |key| {
            project_source(
                &source,
                &identity,
                SceneProjectionInput {
                    theme: "dark",
                    board_style: "pcb",
                    preview: None,
                    model_rows: None,
                    keycaps_preview: None,
                    warm_scene_key: key,
                    companion: None,
                },
            )
        })
        .unwrap();
        let warm = warm_projection(key, |_| panic!("exact Case remount reprojected")).unwrap();
        assert!(Rc::ptr_eq(&first, &warm));
        crate::viewport_3d::clear_warm_projection_cache();
    }

    #[test]
    fn warm_key_survives_scope_epoch_round_trip() {
        // Tab round trip: the runtime rebinds the retained scene into a
        // fresh `Rc<CadScene>` at a newer `scope_epoch`, sharing the
        // `prepared` payload. The warm key must stay equal so the remount
        // hits the projection cache instead of rebuilding the payload.
        let (_runtime, identity, draft) = draft_case();
        let exact = Rc::new(CadScene {
            fidelity: CaseSceneFidelity::Exact,
            ..(*draft).clone()
        });
        let source = case_source(exact.clone(), None);
        let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
        let key = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).unwrap();
        let first = warm_projection(Some(key.clone()), |key| {
            project_source(
                &source,
                &identity,
                SceneProjectionInput {
                    theme: "dark",
                    board_style: "pcb",
                    preview: None,
                    model_rows: None,
                    keycaps_preview: None,
                    warm_scene_key: key,
                    companion: None,
                },
            )
        })
        .unwrap();

        let mut returned_scope = identity.scope.clone();
        returned_scope.scope_epoch += 2;
        let rebound = Rc::new(CadScene {
            scope: returned_scope.clone(),
            ..(*exact).clone()
        });
        assert!(Rc::ptr_eq(&rebound.prepared, &exact.prepared));
        let source = case_source(rebound, None);
        let viewer = (&returned_scope, identity.snapshot_token, identity.revision);
        let key_after = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).unwrap();
        assert!(key == key_after, "warm key changed across scope_epoch bump");
        let warm = warm_projection(Some(key_after), |_| panic!("round trip reprojected")).unwrap();
        assert!(Rc::ptr_eq(&first, &warm));
        crate::viewport_3d::clear_warm_projection_cache();
    }
    #[test]
    fn case_base_reuses_board_and_meshes_until_inputs_change_or_cache_clears() {
        use boardstudio_model::model::{PcbPreview, PcbSurface};
        use boardstudio_web_runtime::{
            case_preview::capture_native_preview,
            model_delivery::{DeliveredModel, ValidatedMesh},
        };

        let (_, identity, draft) = draft_case();
        let mut exact = (*draft).clone();
        exact.fidelity = CaseSceneFidelity::Exact;
        let mut other = exact.result.bodies[0].clone();
        other.id = "top-test".into();
        exact.result.bodies.push(other);
        let mut edited = exact.clone();
        edited.result.bodies[0].positions = edited.result.bodies[0].positions[..2]
            .iter()
            .chain([edited.result.bodies[0].positions[2] + 0.5].iter())
            .chain(edited.result.bodies[0].positions[3..].iter())
            .copied()
            .collect();

        let capture =
            capture_native_preview(&exact.snapshot, &identity.scope, 1, "pcb-test".into()).unwrap();
        let preview = Rc::new(NativePreviewSnapshot {
            content_fingerprint: capture.content_fingerprint,
            lease: capture.lease,
            owner: capture.owner,
            inputs: capture.inputs,
            path_assets: capture.path_assets,
            pcb: Rc::new(CaseSceneBase::new(
                PcbPreview {
                    revision: identity.revision,
                    thickness: 1.6,
                    contours: exact.contours.to_vec(),
                    surfaces: vec![PcbSurface {
                        layer: "F.SilkS".into(),
                        points: vec![Vec2 { x: 1., y: 2. }, Vec2 { x: 3., y: 4. }],
                        width: 0.2,
                        filled: false,
                        text: String::new(),
                        rotation: 0.,
                        text_size: 0.,
                    }],
                    holes: Vec::new(),
                    models: Vec::new(),
                    diagnostics: Vec::new(),
                },
                capture.contours,
                None,
            )),
        });
        let source = case_source(Rc::new(exact), Some(preview.clone()));
        let edited_source = case_source(Rc::new(edited), Some(preview.clone()));
        let rows = ModelDeliveryRows {
            delivered: vec![DeliveredModel {
                id: "model-test".into(),
                matrix: None,
                mesh: Rc::new(ValidatedMesh {
                    positions: Rc::from([0_f32; 9].as_slice()),
                    normals: Rc::from([0_f32; 9].as_slice()),
                    colors: None,
                    step_bounds: None,
                    vendor_step: None,
                }),
            }],
            ..ModelDeliveryRows::default()
        };
        let project = |source: &ViewportSource,
                       theme,
                       preview: &NativePreviewSnapshot,
                       rows: &ModelDeliveryRows| {
            let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
            let key = warm_scene_key(source, viewer, theme, "pcb", Some(rows), None, None);
            warm_projection(key, |key| {
                project_source(
                    source,
                    &identity,
                    SceneProjectionInput {
                        theme,
                        board_style: "pcb",
                        preview: Some(preview),
                        model_rows: Some(rows),
                        keycaps_preview: None,
                        warm_scene_key: key,
                        companion: None,
                    },
                )
            })
            .unwrap()
        };
        let first = project(&source, "dark", &preview, &rows);
        let second = project(&edited_source, "dark", &preview, &rows);
        assert_ne!(first.meshes.body_hashes[0], second.meshes.body_hashes[0]);
        assert_eq!(first.meshes.body_hashes[1], second.meshes.body_hashes[1]);
        let packet = first.meshes.base_scene.as_ref().unwrap();
        assert!(Rc::ptr_eq(
            packet,
            second.meshes.base_scene.as_ref().unwrap()
        ));
        assert_eq!(packet.preview().surfaces[0].layer, "F.SilkS");
        assert!(Rc::ptr_eq(
            &first.meshes.bodies[2].positions,
            &second.meshes.bodies[2].positions
        ));

        let light = project(&source, "light", &preview, &rows);
        assert!(Rc::ptr_eq(
            packet,
            light.meshes.base_scene.as_ref().unwrap()
        ));

        let mut new_preview = (*preview).clone();
        new_preview.content_fingerprint[0] ^= 1;
        let mut changed_pcb = preview.pcb.preview().clone();
        changed_pcb.surfaces[0].width += 0.1;
        new_preview.pcb = Rc::new(CaseSceneBase::new(
            changed_pcb,
            preview.pcb.contours().to_vec(),
            None,
        ));
        let new_preview = Rc::new(new_preview);
        let new_preview_source = if let ViewportSource::Case(case) = &source {
            case_source(
                case.scene.as_ref().unwrap().clone(),
                Some(new_preview.clone()),
            )
        } else {
            unreachable!()
        };
        let changed_preview = project(&new_preview_source, "dark", &new_preview, &rows);
        assert_eq!(
            changed_preview
                .meshes
                .base_scene
                .as_ref()
                .unwrap()
                .preview()
                .surfaces[0]
                .width,
            0.2 + 0.1
        );

        let mut new_rows = rows.clone();
        new_rows.delivered[0].mesh = Rc::new((*rows.delivered[0].mesh).clone());
        let changed_model = project(&source, "dark", &preview, &new_rows);
        assert!(Rc::ptr_eq(
            packet,
            changed_model.meshes.base_scene.as_ref().unwrap()
        ));

        assert!(WARM_BASE_SCENE.with(|slot| slot.borrow().upgrade().is_some()));
        crate::viewport_3d::clear_warm_projection_cache();
        assert!(WARM_BASE_SCENE.with(|slot| slot.borrow().upgrade().is_none()));
    }

    #[test]
    fn project_case_serializes_resolved_battery_and_invalidates_warm_key() {
        let (_runtime, identity, draft) = draft_case();
        let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
        let battery = boardstudio_model::model::MechanicalBattery {
            cable_width: Some(2.0),
            size: boardstudio_model::model::Vec3 {
                x: 30.0,
                y: 12.0,
                z: 3.0,
            },
            at: boardstudio_model::model::Vec2 { x: -34.0, y: 10.0 },
            cable_exit: boardstudio_model::model::Vec2 { x: -17.0, y: 10.0 },
            preset: Some("301230".into()),
        };
        let without_battery = Rc::new(CadScene {
            fidelity: CaseSceneFidelity::Exact,
            ..(*draft).clone()
        });
        let mut assembly =
            serde_json::from_value::<boardstudio_model::model::MechanicalAssembly>(json!({
                "revision": 1,
                "case": { "revision": 1, "bodies": [] },
                "stack": [{ "id": "battery", "z": -4.6, "thickness": 3.0 }],
                "suggestedMounts": [],
                "nominalPlateContours": [],
                "plateContours": [],
                "diagnostics": []
            }))
            .unwrap();
        assembly.battery = Some(battery.clone());
        let with_battery = Rc::new(CadScene {
            fidelity: CaseSceneFidelity::Exact,
            mechanical: Some(Rc::new(assembly)),
            ..(*draft).clone()
        });

        let source_without = case_source(without_battery, None);
        let source_with = case_source(with_battery, None);
        let key_without =
            warm_scene_key(&source_without, viewer, "dark", "pcb", None, None, None).unwrap();
        let key_with =
            warm_scene_key(&source_with, viewer, "dark", "pcb", None, None, None).unwrap();
        assert!(
            key_without != key_with,
            "adding a battery must invalidate the warm scene key"
        );

        let payload = project_source(
            &source_with,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: None,
                companion: None,
            },
        )
        .unwrap();
        assert_eq!(payload.input["battery"]["at"]["x"], -34.0);
        assert_eq!(payload.input["battery"]["size"]["z"], 3.0);
        assert_eq!(payload.input["battery"]["cableExit"]["x"], -17.0);
        assert!(
            payload
                .layers
                .iter()
                .any(|(id, label)| id == "battery" && label == "Battery"),
            "battery layer must be marked available in projected Case layers: {:?}",
            payload.layers
        );
        crate::viewport_3d::clear_warm_projection_cache();
    }

    #[test]
    fn two_half_case_projects_stable_companion_identity_and_retains_warm_base_across_scope_switches()
     {
        let (_runtime, identity, draft) = draft_case();
        let exact = Rc::new(CadScene {
            fidelity: CaseSceneFidelity::Exact,
            ..(*draft).clone()
        });
        let source = case_source(exact.clone(), None);
        let viewer = (&identity.scope, identity.snapshot_token, identity.revision);

        // Single-board projection stays unchanged when no companion is attached.
        let single_key = warm_scene_key(&source, viewer, "dark", "pcb", None, None, None).unwrap();
        let single = warm_projection(Some(single_key.clone()), |warm_scene_key| {
            project_source(
                &source,
                &identity,
                SceneProjectionInput {
                    theme: "dark",
                    board_style: "pcb",
                    preview: None,
                    model_rows: None,
                    keycaps_preview: None,
                    warm_scene_key,
                    companion: None,
                },
            )
        })
        .unwrap();
        assert!(single.meshes.halves.is_empty());
        assert!(single.input["halves"].is_null());
        assert_eq!(single.input["assemblyRoles"]["pcb"], "pcb");

        // Scope switch: instance_id None -> Some("left") -> Some("right") -> None
        // must keep base entries warm inside WARM_BASE_SCENE LRU without evicting.
        let mut left_scope = identity.scope.clone();
        left_scope.instance_id = Some("left".to_owned());
        let mut right_scope = identity.scope.clone();
        right_scope.instance_id = Some("right".to_owned());

        let left_identity = ViewerIdentity {
            scope: left_scope.clone(),
            ..identity.clone()
        };
        let left_payload = warm_projection(
            warm_scene_key(
                &source,
                (&left_scope, identity.snapshot_token, identity.revision),
                "dark",
                "pcb",
                None,
                None,
                None,
            ),
            |warm_scene_key| {
                project_source(
                    &source,
                    &left_identity,
                    SceneProjectionInput {
                        theme: "dark",
                        board_style: "pcb",
                        preview: None,
                        model_rows: None,
                        keycaps_preview: None,
                        warm_scene_key,
                        companion: None,
                    },
                )
            },
        )
        .unwrap();

        let right_identity = ViewerIdentity {
            scope: right_scope.clone(),
            ..identity.clone()
        };
        let _right_payload = warm_projection(
            warm_scene_key(
                &source,
                (&right_scope, identity.snapshot_token, identity.revision),
                "dark",
                "pcb",
                None,
                None,
                None,
            ),
            |warm_scene_key| {
                project_source(
                    &source,
                    &right_identity,
                    SceneProjectionInput {
                        theme: "dark",
                        board_style: "pcb",
                        preview: None,
                        model_rows: None,
                        keycaps_preview: None,
                        warm_scene_key,
                        companion: None,
                    },
                )
            },
        )
        .unwrap();

        // Projecting again directly (bypassing WARM_PROJECTION_CACHE) for `None` scope
        // still hits WARM_BASE_SCENE LRU and shares the exact same base mesh Rc buffers!
        let direct_recheck = project_source(
            &source,
            &identity,
            SceneProjectionInput {
                theme: "dark",
                board_style: "pcb",
                preview: None,
                model_rows: None,
                keycaps_preview: None,
                warm_scene_key: None,
                companion: None,
            },
        )
        .unwrap();
        assert!(Rc::ptr_eq(
            &single.meshes.bodies[2].positions,
            &direct_recheck.meshes.bodies[2].positions
        ));

        // Now project a two-half assembly (left primary + mirrored/translated right companion).
        let comp_identity = HalfSceneIdentity::rigid_pose(
            "right",
            right_scope.board_id.clone(),
            140.0,
            10.0,
            0.0,
            15.0,
        );
        let companion = CompanionHalfSource {
            identity: comp_identity.clone(),
            scope: right_scope.clone(),
            scene: Some(exact.clone()),
            preview: None,
            model_rows: None,
            keycaps_preview: None,
        };
        let two_half_key =
            warm_scene_key(&source, viewer, "dark", "pcb", None, None, Some(&companion)).unwrap();
        assert!(two_half_key != single_key);

        let two_half = warm_projection(Some(two_half_key), |warm_scene_key| {
            project_source(
                &source,
                &identity,
                SceneProjectionInput {
                    theme: "dark",
                    board_style: "pcb",
                    preview: None,
                    model_rows: None,
                    keycaps_preview: None,
                    warm_scene_key,
                    companion: Some(&companion),
                },
            )
        })
        .unwrap();
        assert_eq!(two_half.meshes.halves.len(), 1);
        let half = &two_half.meshes.halves[0];
        assert_eq!(half.half_id, "right");
        assert!(!half.mirrored);
        assert_eq!(half.transform, comp_identity.transform_f32());
        assert_eq!(half.meshes.bodies.len(), single.meshes.bodies.len());
        assert_eq!(half_object_id("right", "top-shell"), "half:right:top-shell");
        assert!(
            two_half.input["halves"]
                .as_array()
                .is_some_and(|h| h.len() == 1)
        );
        assert!(Rc::ptr_eq(
            &left_payload.meshes.bodies[2].positions,
            &two_half.meshes.bodies[2].positions
        ));

        drop(single_key);
        crate::viewport_3d::clear_warm_projection_cache();
        assert!(WARM_BASE_SCENE.with(|slot| slot.borrow().upgrade().is_none()));
    }
}
