//! Attached-component choices and the catalogue admission policy for assembly edits.

use super::{MatrixTransformField, MatrixTransformValue};
use boardstudio_model::model::PartDefinition;
use boardstudio_web_catalogue::catalogue::is_assembly_snapshot;

/// Produce the choices for one attached-component selector while preserving
/// only its own assembly snapshot from the accepted document.
pub fn attachment_component_choices(
    definitions: &[PartDefinition],
    current_id: &str,
) -> Vec<(String, String)> {
    definitions
        .iter()
        .filter(|definition| {
            definition
                .generator
                .as_ref()
                .is_none_or(|generator| generator.source != "infused-kim/nice_nano_pretty")
                && (definition.id == current_id || !is_assembly_snapshot(definition))
        })
        .map(|definition| (definition.id.clone(), definition.name.clone()))
        .collect()
}

/// Whether an assembly edit may proceed with the accepted document's available definitions.
/// This policy is shared by the Inspector controller and native owner-level regressions.
pub fn component_edit_admitted_by_catalogue(
    catalog_built_for: Option<bool>,
    reversible: bool,
    field: MatrixTransformField,
    baseline: &MatrixTransformValue,
    value: &MatrixTransformValue,
    document_definition_ids: &[String],
) -> bool {
    if !matches!(
        field,
        MatrixTransformField::KeyAssembly | MatrixTransformField::KeyAttached
    ) || catalog_built_for == Some(reversible)
    {
        return true;
    }
    let requires_catalogue = match (field, baseline, value) {
        (
            MatrixTransformField::KeyAssembly,
            MatrixTransformValue::Text(current),
            MatrixTransformValue::Text(next),
        ) => current != next && !document_definition_ids.iter().any(|id| id == next),
        (
            MatrixTransformField::KeyAttached,
            MatrixTransformValue::Attached(current),
            MatrixTransformValue::Attached(next),
        ) => next.iter().any(|(assembly_id, definition_id)| {
            current
                .iter()
                .find(|(current_id, _)| current_id == assembly_id)
                .is_none_or(|(_, current_definition)| current_definition != definition_id)
                && !document_definition_ids.iter().any(|id| id == definition_id)
        }),
        _ => false,
    };
    !requires_catalogue
}

/// Whether another user-triggered attempt can start a failed catalogue load for this construction.
pub fn catalogue_retry_due(
    requested: Option<bool>,
    loading: bool,
    catalog_built_for: Option<bool>,
    reversible: bool,
) -> bool {
    !loading && catalog_built_for != Some(reversible) && requested == Some(reversible)
}
