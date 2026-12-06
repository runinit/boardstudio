//! Synchronous field-edit resolution and `MatrixTransformFields` projection.

use crate::matrix_setup_operation::next_matrix_id;
use crate::matrix_transform_operation::{
    MatrixTransformField as Field, MatrixTransformFields, MatrixTransformValue as Value,
    build_operation, key_half_exception, key_half_exception_omitted, set_cells_enabled,
};
use crate::objects::{
    TreeContext,
    matrix_preset::{missing_definitions, switch_choices},
};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_model::model::{
    EditOperation, Follow, Matrix, MatrixAnchor, MatrixSplayAffect, PartDefinition, Vec2,
    convert_offset_available,
};
use boardstudio_web_catalogue::bundled::reversible_layout;
use boardstudio_web_layout_core::mirror_links::matrix_is_linked;
use boardstudio_web_layout_core::{matrix_by_id, scene_by_id, scene_cell_in};
use std::collections::HashSet;

pub(super) fn resolver(f: impl Fn(&AcceptedSnapshot) -> Resolution + 'static) -> EditResolver {
    EditResolver::new("layout-matrix-transform", f)
}

pub(super) struct EditSpec {
    pub matrix_id: String,
    pub board_id: String,
    pub context: TreeContext,
    pub cells: Vec<(u32, u32)>,
    pub field: Field,
    pub value: Value,
    pub affect: MatrixSplayAffect,
    pub catalogue: Vec<PartDefinition>,
}

/// Resolve one field edit against the accepted document when the edit runs.
pub(super) fn edit_resolver(spec: EditSpec) -> EditResolver {
    let EditSpec {
        matrix_id,
        board_id,
        context,
        cells,
        field,
        value,
        affect,
        catalogue,
    } = spec;
    resolver(move |accepted| {
        let doc = &accepted.document;
        let Some(matrix) = matrix_by_id(doc, &matrix_id) else {
            return Resolution::Retire("The selected matrix no longer exists.".into());
        };
        if let (Field::KeyEnabled, Value::Bool(en), TreeContext::Key { .. }) =
            (field, &value, &context)
        {
            if scene_by_id(&accepted.scene.matrix_scenes, &matrix_id).is_none()
                || cells
                    .iter()
                    .any(|&(r, c)| r >= matrix.rows || c >= matrix.columns)
            {
                return Resolution::Retire("A selected key no longer exists.".into());
            }
            return match set_cells_enabled(matrix, &cells, *en) {
                EditOperation::SetMatrix { matrix: n, .. } if n == *matrix => Resolution::Unchanged,
                op => Resolution::submit(vec![matrix.id.clone()], op),
            };
        }
        if let (Field::KeyAddAnchoredMatrix, TreeContext::Key { row, column, .. }) =
            (field, &context)
        {
            if *row >= matrix.rows || *column >= matrix.columns {
                return Resolution::Retire("The selected key no longer exists.".into());
            }
            let id = next_matrix_id(
                &doc.matrices,
                &doc.definitions,
                &doc.parts,
                "anchored",
                reversible_layout(doc),
            );
            let anchor = MatrixAnchor {
                matrix_id: matrix_id.clone(),
                row: *row,
                column: *column,
                follow: Follow::default(),
                aggregate: None,
            };
            let op = EditOperation::AddAnchoredMatrix {
                id: id.clone(),
                anchor,
            };
            return Resolution::submit(vec![matrix_id.clone(), id], op);
        }
        let Some(fields) = transform_fields(accepted, &board_id, &context, matrix, &[]) else {
            return Resolution::Retire("The selected row, column or key no longer exists.".into());
        };
        let op = match build_operation(matrix, &fields, field, value.clone(), affect.clone()) {
            Ok(op) => op,
            Err(msg) => return Resolution::Retire(msg),
        };
        let wanted: Vec<&str> = match &value {
            Value::Text(id) if field == Field::KeyAssembly => vec![id.as_str()],
            Value::Attached(list) if field == Field::KeyAttached => {
                list.iter().map(|(_, id)| id.as_str()).collect()
            }
            _ => Vec::new(),
        };
        // An assembly or attachment the document lacks arrives with its catalogue definition.
        let missing = missing_definitions(doc, &catalogue, &wanted);
        if wanted
            .iter()
            .any(|id| !doc.definitions.iter().chain(&missing).any(|d| d.id == *id))
        {
            return Resolution::Retire(
                "The component catalogue is not ready yet. Try this change again when it finishes loading."
                    .into(),
            );
        }
        let op = match op {
            EditOperation::SetMatrix { matrix, .. } if !missing.is_empty() => {
                EditOperation::SetMatrix {
                    matrix,
                    definitions: Some(missing),
                }
            }
            other => other,
        };
        Resolution::submit(vec![matrix.id.clone()], op)
    })
}

/// The field projection of the selected matrix, row, column or key.
pub(super) fn transform_fields(
    snapshot: &AcceptedSnapshot,
    board_id: &str,
    context: &TreeContext,
    matrix: &Matrix,
    catalogue: &[PartDefinition],
) -> Option<MatrixTransformFields> {
    let (z, doc) = (Vec2::default(), &snapshot.document);
    let scene = || scene_by_id(&snapshot.scene.matrix_scenes, &matrix.id);
    use MatrixTransformFields as F;
    Some(match context {
        TreeContext::Matrix { .. } => F::Matrix {
            origin: matrix.origin,
            rotation: matrix.rotation.unwrap_or(0.0),
            mirror: matrix.mirror,
            mirror_y_locked: matrix_is_linked(&doc.layouts, board_id, &matrix.id),
            rotation_followed: matrix.anchor.as_ref().is_none_or(|a| a.follow.rotation),
            anchor: matrix.anchor.clone(),
        },
        TreeContext::Row { row, .. } => {
            let r = matrix.row_layout.get(*row as usize);
            F::Row {
                row: *row,
                offset: r.map_or(z, |r| r.offset),
                shift: r.map_or(z, |r| r.shift),
                bend: r.map_or(0.0, |r| r.bend),
                padding: r.and_then(|r| r.padding),
                pitch: matrix.pitch.y,
            }
        }
        TreeContext::Column { column, .. } => {
            let b = scene()?.columns.iter().find(|b| b.column == *column)?;
            let r = matrix.column_layout.get(*column as usize);
            F::Column {
                column: *column,
                offset: r.map_or(z, |r| r.offset),
                stagger: r.map_or(0.0, |r| r.stagger),
                spread: r.and_then(|r| r.spread),
                pitch: matrix.pitch.x,
                splay_angle: b.splay_angle,
                rotation: b.rotation,
                splay_origin: b.splay_origin,
                custom_origin: b.custom_origin,
                convert: convert_offset_available(matrix, *column),
            }
        }
        TreeContext::Key { row, column, .. } => {
            let member = scene_cell_in(scene()?, *row, *column)
                .and_then(|c| c.member_id.clone())
                .or_else(|| {
                    key_half_exception_omitted(doc, &matrix.id, *row, *column).map(|e| e.mirror_id)
                });
            let cell = matrix
                .cells
                .iter()
                .find(|c| c.row == *row && c.column == *column);
            let def_id = cell
                .and_then(|c| c.definition_id.clone())
                .unwrap_or_else(|| matrix.definition_id.clone());
            let mut seen = HashSet::new();
            let component_choices: Vec<_> = doc
                .definitions
                .iter()
                .chain(catalogue)
                .filter(|d| seen.insert(d.id.clone()))
                .cloned()
                .collect();
            let assemblies = cell
                .map(|c| {
                    c.assemblies
                        .iter()
                        .map(|a| (a.id.clone(), a.definition_id.clone()))
                        .collect()
                })
                .unwrap_or_default();
            F::Key {
                row: *row,
                column: *column,
                enabled: cell.is_none_or(|c| c.enabled),
                choices: switch_choices(doc, catalogue, &def_id),
                definition_id: def_id,
                assemblies,
                component_choices,
                mirror_target: doc
                    .layouts
                    .iter()
                    .any(|l| l.matrix_ids.contains(&matrix.id) && l.mirror_link.is_some()),
                assemblies_local: cell.and_then(|c| c.assemblies_local).unwrap_or(false),
                offset: cell.and_then(|c| c.offset).unwrap_or(z),
                rotation: cell.and_then(|c| c.rotation).unwrap_or(0.0),
                shift: cell.and_then(|c| c.shift).unwrap_or(z),
                bend: cell.and_then(|c| c.bend).unwrap_or(0.0),
                half_exception: member.as_deref().and_then(|m| key_half_exception(doc, m)),
            }
        }
        _ => return None,
    })
}
