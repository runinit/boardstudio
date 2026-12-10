use super::parts::add_part_placement;
use super::{require_board, validate_project_name};
use crate::*;

fn merge_assembly_assets(doc: &mut ProjectDoc, assets: &[Asset]) -> Result<(), String> {
    for asset in assets {
        match doc.assets.iter().find(|existing| existing.id == asset.id) {
            Some(existing) if existing != asset => {
                return Err(format!(
                    "The model asset identity '{}' conflicts with the accepted project.",
                    asset.id
                ));
            }
            Some(_) => {}
            None => doc.assets.push(asset.clone()),
        }
    }
    Ok(())
}

/// Mirrors the Parts editor's `asset_exists`: document assets resolve by identity,
/// while bundled catalogue entries and unresolved placeholders need no document row.
/// Core cannot name the web catalogue, so bundled identities match by their prefix.
fn assembly_asset_available(doc: &ProjectDoc, asset_id: &str) -> bool {
    doc.assets.iter().any(|asset| asset.id == asset_id)
        || asset_id.starts_with("bundled-model:")
        || asset_id.starts_with("unresolved-model:")
}

fn apply_set_wiring_mode(
    doc: &mut ProjectDoc,
    board_id: &str,
    mode: electrical::ElectricalMode,
) -> Result<Vec<String>, String> {
    require_board(doc, board_id)?;
    if doc
        .hardware
        .as_ref()
        .and_then(|hardware| {
            hardware
                .boards
                .iter()
                .find(|configuration| configuration.board_id == board_id)
        })
        .map_or(electrical::ElectricalMode::Matrix, |configuration| {
            configuration.mode
        })
        == mode
    {
        return Ok(Vec::new());
    }
    let hardware = doc.hardware.get_or_insert_with(Default::default);
    if let Some(configuration) = hardware
        .boards
        .iter_mut()
        .find(|configuration| configuration.board_id == board_id)
    {
        configuration.mode = mode;
    } else {
        hardware.boards.push(ElectricalBoardConfiguration {
            board_id: board_id.to_owned(),
            mode,
            ..Default::default()
        });
    }
    Ok(vec![board_id.to_owned()])
}

fn upsert_by_id<T: Clone>(items: &mut Vec<T>, item: &T, id: &str, id_of: impl Fn(&T) -> &str) {
    if let Some(current) = items.iter_mut().find(|existing| id_of(existing) == id) {
        current.clone_from(item);
    } else {
        items.push(item.clone());
    }
}

fn apply_set_constraint(
    doc: &mut ProjectDoc,
    constraint: &Constraint,
) -> Result<Vec<String>, String> {
    if let Some(reason) = crate::matrix::anchors::constraining_refusal(doc, constraint) {
        return Err(reason);
    }
    upsert_by_id(&mut doc.constraints, constraint, constraint.id(), |c| {
        c.id()
    });
    Ok(vec![constraint.id().into()])
}

fn apply_upsert_assembly(
    doc: &mut ProjectDoc,
    assembly: &AssemblyDefinition,
    definitions: &[PartDefinition],
    assets: &[Asset],
) -> Result<Vec<String>, String> {
    if assembly.id.trim().is_empty()
        || assembly.name.trim().is_empty()
        || assembly.members.is_empty()
    {
        return Err("Name the assembly and add at least one member".into());
    }
    let mut members = BTreeSet::new();
    if assembly
        .members
        .iter()
        .any(|member| member.id.trim().is_empty() || !members.insert(&member.id))
    {
        return Err("Assembly members must have unique, non-empty identities.".into());
    }
    merge_assembly_assets(doc, assets)?;
    for definition in definitions {
        if !doc
            .definitions
            .iter()
            .any(|existing| existing.id == definition.id)
        {
            doc.definitions.push(definition.clone());
        }
    }
    // Members without a definition are visual-only; every named definition
    // and model must resolve against the merged document, as in Parts.
    for member in &assembly.members {
        if let Some(definition_id) = &member.definition_id
            && !doc
                .definitions
                .iter()
                .any(|definition| &definition.id == definition_id)
        {
            return Err(format!("Missing component definition: {definition_id}"));
        }
        for model in &member.models {
            if !assembly_asset_available(doc, &model.asset_id) {
                return Err(format!(
                    "The model asset '{}' is not available in this project.",
                    model.asset_id
                ));
            }
        }
    }
    upsert_by_id(&mut doc.assemblies, assembly, &assembly.id, |a| &a.id);
    Ok(vec![assembly.id.clone()])
}

fn apply_place_assembly(
    doc: &mut ProjectDoc,
    board_id: &str,
    placement_id: &str,
    definitions: &[PartDefinition],
    parts: &[Part],
    assets: &[Asset],
) -> Result<Vec<String>, String> {
    require_board(doc, board_id)?;
    if placement_id.trim().is_empty() || parts.is_empty() {
        return Err("An assembly placement needs an identity and at least one part".into());
    }
    merge_assembly_assets(doc, assets)?;
    // Placement snapshots live under the placement identity; parts may still
    // name an existing definition when no snapshots are sent.
    let prefix = format!("{placement_id}/");
    for definition in definitions {
        if !definition.id.starts_with(&prefix) {
            return Err(format!(
                "Assembly definition '{}' is outside placement '{placement_id}'.",
                definition.id
            ));
        }
        if doc
            .definitions
            .iter()
            .any(|existing| existing.id == definition.id)
        {
            return Err(format!("Duplicate assembly definition {}", definition.id));
        }
        doc.definitions.push(definition.clone());
    }
    let mut placed_ids = BTreeSet::new();
    for part in parts {
        if !placed_ids.insert(&part.id) {
            return Err("Assembly parts must have unique identities.".into());
        }
        if !part.id.starts_with(&prefix) {
            return Err(format!(
                "Assembly part '{}' is outside placement '{placement_id}'.",
                part.id
            ));
        }
        if !doc
            .definitions
            .iter()
            .any(|definition| definition.id == part.definition_id)
        {
            return Err(format!("Unknown definition {}", part.definition_id));
        }
    }
    let mut changed = Vec::with_capacity(parts.len() + 1);
    for part in parts {
        if part.id.trim().is_empty() || part.reference.trim().is_empty() {
            return Err("Assembly parts need an identity and component reference".into());
        }
        if doc
            .parts
            .iter()
            .any(|existing| existing.reference == part.reference)
        {
            return Err(format!(
                "The component reference '{}' is already in use.",
                part.reference
            ));
        }
        let mut part = part.clone();
        part.properties.get_or_insert_with(Default::default).insert(
            "assemblyId".into(),
            serde_json::Value::String(placement_id.to_owned()),
        );
        changed.extend(add_part_placement(doc, &part, Some(board_id), None, None)?);
    }
    changed.push(board_id.to_owned());
    Ok(changed)
}

fn apply_replace_document(
    doc: &mut ProjectDoc,
    document: &ProjectDoc,
) -> Result<Vec<String>, String> {
    if document.format != "boardstudio/v2" {
        return Err("Unsupported document format".into());
    }
    document_format::require_current_version(document.format_version)?;
    if document
        .layouts
        .iter()
        .any(|layout| layout.mirror_link.is_some())
    {
        return Err("Layout mirror links are unsupported; use a mirrored pair".into());
    }
    let accepted = doc.clone();
    let mut changed = crate::preview::changed_ids(doc, document);
    let mut prepared = document.clone();
    // Replacements, like Open, discard legacy scripts without executing them.
    prepared.scripts.clear();
    layout::resolve(&mut prepared)?;
    generators::document_error(&prepared)?;
    // Decision 2: generator-parameter edits arrive as whole-document
    // replacements; the ones touching an auto-placed tab take ownership of it.
    for accepted_part in &accepted.parts {
        let Some(prepared_part) = prepared
            .parts
            .iter_mut()
            .find(|part| part.id == accepted_part.id)
        else {
            continue;
        };
        if accepted_part.generator_parameters != prepared_part.generator_parameters
            && crate::mechanical::gasket::shared::is_auto_placed_gasket_tab(accepted_part)
            && crate::mechanical::gasket::shared::is_auto_placed_gasket_tab(prepared_part)
        {
            super::promote_auto_gasket_tab(prepared_part);
        }
    }
    *doc = prepared;
    // A wholesale replacement can add or remove a physical member without the
    // typed pair operations. Reconcile ownership against the accepted state so
    // the replacement can never leave a dangling pair or lose the survivor's
    // visible geometry and construction.
    changed.extend(crate::mechanical::edit::reconcile_physical_topology(
        doc, &accepted,
    )?);
    changed.sort();
    changed.dedup();
    Ok(changed)
}

pub(super) fn try_apply(
    doc: &mut ProjectDoc,
    op: &EditOperation,
) -> Option<Result<Vec<String>, String>> {
    Some(match op {
        EditOperation::SetWiringMode { board_id, mode } => {
            apply_set_wiring_mode(doc, board_id, *mode)
        }
        EditOperation::SetConstraint { constraint } => apply_set_constraint(doc, constraint),
        EditOperation::RemoveConstraint { id } => {
            if !doc.constraints.iter().any(|item| item.id() == id) {
                Err(format!("Unknown constraint {id}"))
            } else {
                doc.constraints.retain(|item| item.id() != id);
                Ok(vec![id.to_owned()])
            }
        }
        EditOperation::UpsertAssembly {
            assembly,
            definitions,
            assets,
        } => apply_upsert_assembly(doc, assembly, definitions, assets),
        EditOperation::PlaceAssembly {
            board_id,
            placement_id,
            definitions,
            parts,
            assets,
        } => apply_place_assembly(doc, board_id, placement_id, definitions, parts, assets),
        EditOperation::RenameProject { name } => validate_project_name(name).map(|()| {
            doc.name.clone_from(name);
            vec![]
        }),
        EditOperation::ReplaceDocument { document: incoming } => {
            apply_replace_document(doc, incoming)
        }
        _ => return None,
    })
}
