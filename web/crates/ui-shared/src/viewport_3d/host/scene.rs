use super::*;
use crate::viewport_3d::geometry::{
    board_packet, enabled_board_reference, keycap_style, layout_module_bodies,
    procedural_layout_bodies, reference_packet, transformed_module_mesh, transformed_module_points,
};
use boardstudio_web_host::renderer_host::{SceneMeshBuffers, SceneMeshEntry};
use serde_json::{Value, json};

pub(super) fn project_source(
    source: &ViewportSource,
    identity: ViewerIdentity,
    theme: &str,
    preview: Option<&NativePreviewSnapshot>,
    model_rows: Option<&ModelDeliveryRows>,
    keycaps_preview: Option<&KeycapsCadPreview>,
) -> Result<RendererSceneProjection, String> {
    let mut bodies: Vec<SceneMeshEntry> = Vec::new();
    let mut layers = vec![("pcb".to_owned(), "PCB".to_owned())];
    let mut stack = &[][..];
    let mut module_bodies = Vec::new();
    let mut layout_document = None;
    let mut reference = None;
    let mut selected_layer = "";
    let (thickness, contours, pcb) = match source {
        ViewportSource::Case(case) => {
            if let Some(scene) = &case.scene {
                let captured = boardstudio_web_host::cad_jobs::captured_case_inputs_cached(
                    &scene.snapshot,
                    &scene.scope,
                )
                .map_err(|error| format!("Case scene projection failed: {error:?}"))?;
                let document = &captured.0;
                let board = document
                    .boards
                    .iter()
                    .find(|board| board.id == scene.scope.board_id)
                    .ok_or("Case board is unavailable in the selected scene")?;
                if let Some(assembly) = scene.mechanical.as_ref() {
                    stack = &assembly.stack;
                }
                for body in &scene.result.bodies {
                    bodies.push(body_entry(body, None));
                    if !layers.iter().any(|(id, _)| id == &body.id) {
                        layers.push((body.id.clone(), body.name.clone()));
                    }
                }
                if let Some(preview) = preview {
                    reference = preview.board_reference.as_ref();
                    (
                        preview.preview.thickness,
                        &preview.contours,
                        Some(&preview.preview),
                    )
                } else {
                    (board.thickness, &scene.contours, None)
                }
            } else if let Some(preview) = &case.preview {
                reference = preview.board_reference.as_ref();
                (
                    preview.preview.thickness,
                    &preview.contours,
                    Some(&preview.preview),
                )
            } else {
                return Err("3D preview source is unavailable.".into());
            }
        }
        ViewportSource::Layout(preview) => {
            reference = preview
                .board_reference
                .as_ref()
                .filter(|reference| reference.enabled);
            selected_layer = "pcb";
            module_bodies = layout_module_bodies(
                &preview.module_scenes,
                &preview.document,
                &identity.scope.board_id,
                preview.preview.thickness,
            );
            layers.extend(module_bodies.iter().map(|body| {
                (
                    body["id"].as_str().unwrap_or_default().to_owned(),
                    body["name"].as_str().unwrap_or_default().to_owned(),
                )
            }));
            layout_document = Some(preview.document.as_ref());
            (
                preview.preview.thickness,
                &preview.contours,
                Some(&preview.preview),
            )
        }
        ViewportSource::ProceduralLayout(procedural) => {
            selected_layer = "pcb";
            // Same board-local -> world placement the canonical preview captures.
            reference = enabled_board_reference(&procedural.document, &identity.scope.board_id);
            bodies.extend(procedural_layout_bodies(
                &procedural.document,
                &procedural.scene,
                &identity.scope.board_id,
                procedural.thickness,
            ));
            module_bodies = layout_module_bodies(
                &procedural.scene.module_scenes,
                &procedural.document,
                &identity.scope.board_id,
                procedural.thickness,
            );
            layers.extend(module_bodies.iter().map(|body| {
                (
                    body["id"].as_str().unwrap_or_default().to_owned(),
                    body["name"].as_str().unwrap_or_default().to_owned(),
                )
            }));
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
        append_keycap_bodies(&mut bodies, &mut layers, keycaps_preview, &identity)?;
    }
    let input = json!({
        "revision": identity.renderer_sequence,
        "kind": "assembly",
        "theme": theme,
        "view": "assembled",
        "keepCamera": true,
        "selectedLayer": selected_layer,
        "hidden": [],
        "board": board_packet(identity.renderer_sequence, thickness, contours, pcb),
        "reference": reference.map(reference_packet),
        "mechanicalStack": stack,
        "moduleBodies": module_bodies
    });
    let warm_scene_key = warm_scene_key(
        source,
        identity.revision,
        theme,
        model_rows,
        keycaps_preview,
    );
    Ok(RendererSceneProjection {
        identity,
        payload: Rc::new(ProjectedScenePayload {
            warm_scene_key,
            input,
            meshes: SceneMeshBuffers { bodies, models },
            layers,
        }),
    })
}

/// Deterministic value-based cache key identifying the exact uploaded 3D scene
/// for warm WebGL2 host reuse across 2D <-> 3D toggles. Returns `None` for
/// interactive Case/Parts sources so they always submit fresh scenes.
pub(super) fn warm_scene_key(
    source: &ViewportSource,
    revision: u64,
    theme: &str,
    model_rows: Option<&ModelDeliveryRows>,
    keycaps_preview: Option<&KeycapsCadPreview>,
) -> Option<String> {
    use std::fmt::Write as _;

    match source {
        ViewportSource::Layout(preview) => {
            let mut key = format!(
                "layout:{}:{}:{}:{}:{}:{}:{}:{}:{}:{theme}",
                preview.owner.scope.session_epoch.0,
                preview.owner.scope.document_id,
                preview.owner.scope.scope_epoch,
                preview.owner.scope.board_id,
                preview.owner.scope.instance_id.as_deref().unwrap_or(""),
                preview.owner.snapshot_token.0,
                preview.owner.source_generation,
                preview.document.revision,
                keycaps_preview.map_or(0, |k| k.generation),
            );
            if let Some(rows) = model_rows {
                let _ = write!(&mut key, ":m{}", rows.delivered.len());
                for model in &rows.delivered {
                    let _ = write!(&mut key, ",{}={}", model.id, model.mesh.positions.len());
                }
            }
            Some(key)
        }
        ViewportSource::ProceduralLayout(procedural) => Some(format!(
            "procedural:{}:{}:{}:{}:{}:{}:{}:{theme}",
            procedural.scope.session_epoch.0,
            procedural.scope.document_id,
            procedural.scope.scope_epoch,
            procedural.scope.board_id,
            procedural.scope.instance_id.as_deref().unwrap_or(""),
            procedural.snapshot_token.0,
            revision,
        )),
        ViewportSource::Case(_) | ViewportSource::Parts(_, _) => None,
    }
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
) -> SceneMeshEntry {
    SceneMeshEntry {
        id: body.id.clone(),
        name: Some(body.name.clone()),
        color: color.map(str::to_owned),
        positions: Rc::from(body.positions.as_slice()),
        normals: Rc::from(body.normals.as_slice()),
        colors: None,
        lines: None,
    }
}

fn append_keycap_bodies(
    bodies: &mut Vec<SceneMeshEntry>,
    layers: &mut Vec<(String, String)>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    identity: &ViewerIdentity,
) -> Result<(), String> {
    if let Some(keycaps) = keycaps_preview {
        if keycaps.scope != identity.scope
            || keycaps.token != identity.snapshot_token
            || keycaps.revision != identity.revision
        {
            return Err("Keycap preview does not match the current viewer source".into());
        }
        for body in &keycaps.bodies {
            let (color, label) = keycap_style(&body.id, &keycaps.specs)
                .ok_or("Keycap preview body does not match its accepted specification")?;
            bodies.push(body_entry(body, Some(color)));
            layers.push((body.id.clone(), label));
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
                positions: Rc::from(positions),
                normals: Rc::from(normals),
                colors: mesh.colors.clone(),
                lines: lines.map(|lines| Rc::from(transformed_module_points(lines, &matrix))),
            });
        } else {
            models.push(SceneMeshEntry {
                id: model.id.clone(),
                name: None,
                color: None,
                positions: mesh.positions.clone(),
                normals: mesh.normals.clone(),
                colors: mesh.colors.clone(),
                lines: lines.map(Rc::from),
            });
        }
    }
    models
}
