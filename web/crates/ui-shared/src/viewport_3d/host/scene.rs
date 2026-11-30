use super::*;
use crate::viewport_3d::geometry::{
    board_packet, enabled_board_reference, keycap_style, layout_module_bodies,
    procedural_layout_bodies_filtered, reference_packet, transformed_module_mesh,
    transformed_module_points,
};
use boardstudio_model::model::PcbModel;
use boardstudio_web_host::renderer_host::{SceneMeshBuffers, SceneMeshEntry};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Project `source` into a renderer payload. The payload is independent of the
/// renderer sequence (`stamp_scene` stamps `revision` and `board.revision` at
/// submit time), so a warm cached payload can be resubmitted under any identity.
#[allow(clippy::too_many_arguments)]
pub(super) fn project_source(
    source: &ViewportSource,
    identity: &ViewerIdentity,
    theme: &str,
    board_style: &'static str,
    preview: Option<&NativePreviewSnapshot>,
    model_rows: Option<&ModelDeliveryRows>,
    keycaps_preview: Option<&KeycapsCadPreview>,
    warm_scene_key: Option<String>,
) -> Result<ProjectedScenePayload, String> {
    let mut bodies: Vec<SceneMeshEntry> = Vec::new();
    let mut layers = vec![("pcb".to_owned(), "PCB".to_owned())];
    let mut stack = &[][..];
    let mut module_bodies = Vec::new();
    let mut layout_document = None;
    let mut layout_models = Vec::new();
    let mut reference = None;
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
                    if !layers.iter().any(|(id, _)| id == &body.id) {
                        let label = descriptor
                            .map(|d| d.label.clone())
                            .filter(|l| !l.is_empty())
                            .unwrap_or_else(|| {
                                if !body.name.is_empty() {
                                    body.name.clone()
                                } else {
                                    role.map_or_else(
                                        || body.id.clone(),
                                        |r| r.default_label().to_owned(),
                                    )
                                }
                            });
                        layers.push((body.id.clone(), label));
                    }
                }
                // Populate procedural component housings (switches, MCUs, diodes, keycaps)
                // on the Case PCB immediately; delivered STEP/CAD models replace them per part.
                let delivered_refs: BTreeSet<&str> = preview
                    .into_iter()
                    .flat_map(|p| {
                        let delivered_ids: BTreeSet<&str> = model_rows
                            .into_iter()
                            .flat_map(|rows| &rows.delivered)
                            .filter(|model| model.matrix.is_none())
                            .map(|model| model.id.as_str())
                            .collect();
                        p.preview
                            .models
                            .iter()
                            .filter(move |m| delivered_ids.contains(m.id.as_str()))
                            .map(|m| m.reference.as_str())
                    })
                    .collect();
                let delivered_parts: BTreeSet<&str> = document
                    .parts
                    .iter()
                    .filter(|part| delivered_refs.contains(part.reference.as_str()))
                    .map(|part| part.id.as_str())
                    .collect();
                let proc_top = if stack.is_empty() {
                    preview.map_or(board.thickness, |p| p.preview.thickness)
                } else {
                    0.0
                };
                bodies.extend(procedural_layout_bodies_filtered(
                    document,
                    Some(&captured.1.transforms),
                    false,
                    &scene.scope.board_id,
                    proc_top,
                    theme,
                    &delivered_parts,
                    &cad_keycap_parts(keycaps_preview),
                ));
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
        ViewportSource::Layout(preview, _) => {
            reference = preview
                .board_reference
                .as_ref()
                .filter(|reference| reference.enabled);
            // Placeholders are keyed by Part ID: a model delivered for one mirrored
            // half never hides the other half's placeholder.
            let delivered_parts = layout_delivered_parts(preview, model_rows);
            bodies.extend(procedural_layout_bodies_filtered(
                &preview.resolved_document,
                Some(&preview.transforms),
                false,
                &identity.scope.board_id,
                preview.preview.thickness,
                theme,
                &delivered_parts,
                &cad_keycap_parts(keycaps_preview),
            ));
            // Name each delivered model after its Part so renderer picks and
            // selection highlights address one half, not a shared reference.
            layout_models = preview
                .preview
                .models
                .iter()
                .map(|model| PcbModel {
                    reference: preview
                        .model_parts
                        .get(&model.id)
                        .map_or_else(|| model.reference.clone(), Clone::clone),
                    ..model.clone()
                })
                .collect();
            module_bodies = layout_module_bodies(
                &preview.module_scenes,
                &preview.resolved_document,
                &identity.scope.board_id,
                preview.preview.thickness,
            );
            layers.extend(module_bodies.iter().map(|body| {
                (
                    body["id"].as_str().unwrap_or_default().to_owned(),
                    body["name"].as_str().unwrap_or_default().to_owned(),
                )
            }));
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
            bodies.extend(procedural_layout_bodies_filtered(
                &procedural.document,
                Some(&procedural.scene.transforms),
                procedural.transient_preview,
                &identity.scope.board_id,
                procedural.thickness,
                theme,
                &BTreeSet::new(),
                &cad_keycap_parts(keycaps_preview),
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
        append_keycap_bodies(&mut bodies, &mut layers, keycaps_preview, identity)?;
    }
    let input = json!({
        "revision": 0,
        "kind": "assembly",
        "theme": theme,
        "boardStyle": board_style,
        "view": "assembled",
        "keepCamera": true,
        "selectedLayer": "",
        "hidden": [],
        "board": board_packet(
            0,
            thickness,
            contours,
            pcb,
            if matches!(source, ViewportSource::Layout(..)) {
                &layout_models
            } else {
                pcb.map_or(&[][..], |pcb| &pcb.models)
            },
        ),
        "reference": reference.map(reference_packet),
        "mechanicalStack": stack,
        "moduleBodies": module_bodies
    });
    Ok(ProjectedScenePayload {
        warm_scene_key,
        input,
        meshes: SceneMeshBuffers { bodies, models },
        layers,
        transient: matches!(source, ViewportSource::ProceduralLayout(procedural) if procedural.transient_preview),
    })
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
#[derive(Clone)]
pub(super) struct SameRc<T>(Weak<T>);

impl<T> PartialEq for SameRc<T> {
    fn eq(&self, other: &Self) -> bool {
        Weak::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone)]
pub(super) struct SameArc<T>(std::sync::Weak<T>);

impl<T> PartialEq for SameArc<T> {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Weak::ptr_eq(&self.0, &other.0)
    }
}

/// Every input `project_source` reads for a warm-cacheable source. Two equal
/// keys project identical payloads, so a cached payload can stand in for a
/// fresh projection.
#[derive(Clone, PartialEq)]
pub(super) struct WarmSceneKey {
    source: WarmSource,
    theme: String,
    board_style: &'static str,
    /// The generation and scope of the keycap bodies appended.
    keycaps: Option<(u64, Scope)>,
}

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
enum WarmSource {
    Case {
        scene: Option<SameRc<CadScene>>,
        preview: Option<SameRc<NativePreviewSnapshot>>,
        models: Vec<WarmModel>,
    },
    Layout {
        preview: SameRc<LayoutPreviewSnapshot>,
        models: Vec<WarmModel>,
    },
    Procedural {
        scope: Scope,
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
                scope: procedural.scope.clone(),
                token: procedural.snapshot_token,
                revision: procedural.revision,
                document: SameArc(std::sync::Arc::downgrade(&procedural.document)),
                scene: SameArc(std::sync::Arc::downgrade(&procedural.scene)),
            }
        }
        ViewportSource::Case(case) => {
            if case.scene.as_ref().is_some_and(|scene| !scene.exact) {
                return None;
            }
            let scene = case
                .scene
                .as_ref()
                .map(|scene| SameRc(Rc::downgrade(scene)));
            let preview = case
                .preview
                .as_ref()
                .filter(|preview| {
                    preview.owner.scope == *scope && preview.lease.matches(&preview.owner)
                })
                .map(|preview| SameRc(Rc::downgrade(preview)));
            if scene.is_none() && preview.is_none() {
                return None;
            }
            WarmSource::Case {
                scene,
                preview,
                models: warm_models(model_rows),
            }
        }
        ViewportSource::Parts(_, _) => return None,
    };
    let keycaps = match keycaps_preview {
        Some(keycaps) if keycaps.scope != *scope => return None,
        Some(keycaps) => Some((keycaps.generation, keycaps.scope.clone())),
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
        if keycaps.scope != identity.scope {
            return Err("Keycap preview does not match the current viewer source".into());
        }
        for body in &keycaps.bodies {
            let (color, label) = keycap_style(&body.id, &keycaps.specs)
                .ok_or("Keycap preview body does not match its accepted specification")?;
            bodies.push(body_entry(body, Some(color), None));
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
                explosion_group: None,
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
                explosion_group: None,
                positions: mesh.positions.clone(),
                normals: mesh.normals.clone(),
                colors: mesh.colors.clone(),
                lines: lines.map(Rc::from),
            });
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::model::{ExplosionGroup, PreparedCaseAssemblyIR, Vec2};
    use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadResult, resolved_mechanical_cached};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};

    #[test]
    fn current_local_draft_projects_with_explosion_group_until_exact_arrives() {
        let runtime = new_native_runtime();
        let document = TestDoc::new("draft-renderer")
            .board("board", &[])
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
            contours: snapshot.scene.board_contours[0].contours.clone(),
            snapshot,
            result: CadResult {
                revision,
                bodies: vec![CadBodyMesh {
                    id: body_id.clone(),
                    name: body.name.clone(),
                    positions: vec![0., 0., 1., 1., 0., 1., 0., 1., 1.],
                    normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.],
                }],
                ..CadResult::default()
            },
            prepared: PreparedCaseAssemblyIR {
                revision,
                bodies: Vec::new(),
            },
            physical_fingerprint: None,
            mechanical: Some(assembly),
            exact: false,
        });
        let source = ViewportSource::Case(CaseViewerSource {
            scene: Some(draft.clone()),
            preview: None,
            toolbar_extra: None,
            edit_labels: Vec::new(),
            edit_mode: None,
            handle_source: None,
            handles: Vec::new(),
            handle_preview: None,
            gesture_message: None,
            selected_reference: None,
        });
        assert!(source.is_current(&runtime));
        let payload =
            project_source(&source, &identity, "dark", "pcb", None, None, None, None).unwrap();
        let mesh = payload
            .meshes
            .bodies
            .iter()
            .find(|mesh| mesh.id == body_id)
            .unwrap();
        assert_eq!(mesh.explosion_group.as_deref(), Some("lower-gasket"));
        assert_eq!(payload.input["keepCamera"], true);

        let viewer = (&identity.scope, identity.snapshot_token, identity.revision);
        assert!(warm_scene_key(&source, viewer, "dark", "pcb", None, None).is_none());

        let exact = Rc::new(CadScene {
            exact: true,
            ..(*draft).clone()
        });
        runtime.set_cad_scene_test(Some(exact.clone()));
        assert!(!source.is_current(&runtime));
        let ViewportSource::Case(mut case) = source else {
            unreachable!()
        };
        case.scene = Some(exact);
        let source = ViewportSource::Case(case);
        let key = warm_scene_key(&source, viewer, "dark", "pcb", None, None);
        assert!(key.is_some());
        let first = warm_projection(key.clone(), |key| {
            project_source(&source, &identity, "dark", "pcb", None, None, None, key)
        })
        .unwrap();
        let warm = warm_projection(key, |_| panic!("exact Case remount reprojected")).unwrap();
        assert!(Rc::ptr_eq(&first, &warm));
        crate::viewport_3d::clear_warm_projection_cache();
    }
}
