use super::*;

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

pub(in crate::viewport_3d::host) fn js_obj(
    fields: impl IntoIterator<Item = (&'static str, Value)>,
) -> Result<Value, String> {
    Ok(Value::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    ))
}

pub(in crate::viewport_3d::host) fn body_entry(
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

pub(in crate::viewport_3d::host) fn append_keycap_bodies_for_scope(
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

pub(in crate::viewport_3d::host) fn model_entries(
    bodies: &mut Vec<SceneMeshEntry>,
    layers: &mut Vec<(String, String)>,
    rows: Option<&ModelDeliveryRows>,
    layout_document: Option<&boardstudio_model::model::ProjectDoc>,
    socket_groups: Option<&std::collections::BTreeMap<String, String>>,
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
            // Socket hardware rides its ownership side (`pcb` or `mcu:<part_id>`
            // via `socket_model_explosion_groups`, including each socketed
            // part's source controllers); foreign rows keep no group and
            // ride the PCB as before. Shared mesh buffers across mirrored
            // halves keep per-instance groups: the host packs them per
            // entry, never per template.
            let explosion_group = socket_groups
                .and_then(|groups| groups.get(&model.id))
                .cloned();
            models.push(SceneMeshEntry {
                id: model.id.clone(),
                name: None,
                color: None,
                explosion_group,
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
