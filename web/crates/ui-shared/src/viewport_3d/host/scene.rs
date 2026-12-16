use super::*;
use crate::viewport_3d::assembly_projection::socket_model_explosion_groups;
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
    collections::{BTreeMap, BTreeSet, HashMap},
    hash::{DefaultHasher, Hash, Hasher},
};

mod case_projection;
mod entries;
mod warm_key;

#[cfg(test)]
mod tests;

/// Test-only Case source with default toolbar/handles state, shared by the
/// scene projection tests and the host viewport tests.
#[cfg(test)]
pub(super) fn case_source(
    scene: Option<Rc<CadScene>>,
    preview: Option<Rc<NativePreviewSnapshot>>,
) -> ViewportSource {
    ViewportSource::Case(CaseViewerSource {
        scene,
        is_parametric_overlay: false,
        preview,
        toolbar_extra: None,
        edit_labels: Vec::new(),
        edit_mode: None,
        exact_scene: None,
        handles: Vec::new(),
        handle_preview: None,
        gesture_message: None,
        selected_reference: None,
    })
}

use case_projection::{WarmBaseOwner, project_case};
pub(in crate::viewport_3d) use entries::delivered_board_parts;
pub(super) use entries::js_obj;
use entries::{append_keycap_bodies_for_scope, body_entry, model_entries};
use warm_key::cad_keycap_parts;
#[allow(unused_imports)]
pub(super) use warm_key::{
    WarmSceneKey, clear_procedural_inputs_cache, warm_models, warm_scene_key,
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
    let mut socket_groups = None;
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
            // Socket hardware rides its ownership side via the preview's
            // part mapping (mirrored halves already disambiguated there).
            socket_groups = Some(socket_model_explosion_groups(
                &preview.preview.models,
                &preview.model_parts,
            ));
            // Placeholders are keyed by Part ID: a model delivered for one mirrored
            // half never hides the other half's placeholder.
            let delivered_parts = delivered_board_parts(&preview.model_parts, model_rows);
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
    let models = model_entries(
        &mut bodies,
        &mut layers,
        model_rows,
        layout_document,
        socket_groups.as_ref(),
    );
    if !matches!(source, ViewportSource::Parts(..)) {
        append_keycap_bodies_for_scope(
            &mut bodies,
            &mut layers,
            &mut legends,
            keycaps_preview,
            &identity.scope,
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
