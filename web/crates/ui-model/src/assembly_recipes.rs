//! Pure saved-assembly recipe validation, definition snapshotting, and matrix application.
//!
//! Shared by `boardstudio-web-parts` and `boardstudio-web-layout` through `ui-model`
//! so Layout can apply saved-assembly recipes without depending on Parts.
use boardstudio_model::model::{
    AssemblyDefinition, AssemblyMember, AssemblyModelMode, Asset, Matrix, MatrixAssembly,
    MatrixCell, PartDefinition, PartKind, ProjectDoc, Side, Vec2,
};

/// Rebind one member to its template, shared by preview and validation.
pub fn apply_member_overrides(definition: &mut PartDefinition, member: &AssemblyMember) {
    if let (Some(generator), Some(parameters)) = (&mut definition.generator, &member.parameters) {
        generator.parameters.extend(parameters.clone());
    }
    if member.model_mode == Some(AssemblyModelMode::Custom)
        || (member.model_mode.is_none() && !member.models.is_empty())
    {
        definition.models = Some(member.models.clone());
    }
}

/// Applies the saved-assembly recipe to every cell while retaining matrix
/// geometry and enabled state, matching the pinned `matrixWithAssembly` helper.
/// Definitions receive operation-specific snapshot identities so Core can
/// commit recipe edits without changing already-placed part snapshots.
pub fn matrix_with_assembly(
    matrix: &Matrix,
    assembly: &AssemblyDefinition,
    catalogue_definitions: &[PartDefinition],
    document: &ProjectDoc,
    snapshot_nonce: &str,
) -> Result<(Matrix, Vec<PartDefinition>), String> {
    let Some(primary) = assembly.members.first() else {
        return Err("Name the assembly and add at least one member".into());
    };
    if primary.definition_id.is_none() {
        return Err(
            "The first assembly member must have a component definition to apply it to a matrix."
                .into(),
        );
    }
    if primary.pose.at.x != 0.0 || primary.pose.at.y != 0.0 || primary.side != Side::Front {
        return Err(
            "For matrix placement, keep the first member at the origin on the front".into(),
        );
    }
    validate_members(assembly, document, &[])?;
    let nonce = safe_identity(snapshot_nonce);
    let definitions = assembly
        .members
        .iter()
        .map(|member| {
            let mut definition = member_definition(member, document, catalogue_definitions, &[])?;
            definition.id = format!("{}/assembly-{nonce}/definition/{}", matrix.id, member.id);
            Ok(definition)
        })
        .collect::<Result<Vec<_>, String>>()?;

    let primary_rotation = primary.pose.rotation;
    let angle = -primary_rotation.to_radians();
    let (sin, cos) = angle.sin_cos();
    let assemblies = assembly
        .members
        .iter()
        .skip(1)
        .enumerate()
        .map(|(index, member)| MatrixAssembly {
            id: member.id.clone(),
            definition_id: definitions[index + 1].id.clone(),
            offset: Vec2 {
                x: member.pose.at.x * cos - member.pose.at.y * sin,
                y: member.pose.at.x * sin + member.pose.at.y * cos,
            },
            rotation: Some(member.pose.rotation - primary_rotation),
            side: Some(member.side.clone()),
        })
        .collect::<Vec<_>>();
    let mut cells = Vec::with_capacity((matrix.rows * matrix.columns) as usize);
    for row in 0..matrix.rows {
        for column in 0..matrix.columns {
            let previous = matrix
                .cells
                .iter()
                .find(|cell| cell.row == row && cell.column == column);
            cells.push(MatrixCell {
                shift: None,
                bend: None,
                deleted: false,
                row,
                column,
                enabled: previous.is_none_or(|cell| cell.enabled),
                definition_id: Some(definitions[0].id.clone()),
                variant: previous.and_then(|cell| cell.variant.clone()),
                offset: previous.and_then(|cell| cell.offset),
                rotation: Some(
                    previous.and_then(|cell| cell.rotation).unwrap_or(0.0) + primary_rotation,
                ),
                assemblies: assemblies.clone(),
                assemblies_local: Some(true),
            });
        }
    }
    let mut matrix = matrix.clone();
    matrix.definition_id = definitions[0].id.clone();
    matrix.cells = cells;
    Ok((matrix, definitions))
}

fn asset_exists(document: &ProjectDoc, assets: &[Asset], id: &str) -> bool {
    document
        .assets
        .iter()
        .chain(assets)
        .any(|asset| asset.id == id)
        || boardstudio_web_runtime::bundled_models::bundled_model(id).is_some()
        || id.starts_with("unresolved-model:")
}

pub fn validate_members(
    assembly: &AssemblyDefinition,
    document: &ProjectDoc,
    assets: &[Asset],
) -> Result<(), String> {
    let mut ids = std::collections::BTreeSet::new();
    for member in &assembly.members {
        if member.id.trim().is_empty() || !ids.insert(&member.id) {
            return Err("Assembly members must have unique, non-empty identities.".into());
        }
        if ![member.pose.at.x, member.pose.at.y, member.pose.rotation]
            .into_iter()
            .all(f64::is_finite)
        {
            return Err("Assembly member positions and angles must be finite.".into());
        }
        for model in &member.models {
            let scale = model.scale;
            let coordinates = [model.offset, model.rotation, scale];
            if !coordinates
                .into_iter()
                .flat_map(|point| [point.x, point.y, point.z])
                .all(f64::is_finite)
                || [scale.x, scale.y, scale.z]
                    .into_iter()
                    .any(|value| value <= 0.0)
            {
                return Err(
                    "Model positions and rotations must be finite, and model scales must be positive."
                        .into(),
                );
            }
            if !asset_exists(document, assets, &model.asset_id) {
                return Err(format!(
                    "The model asset '{}' is not available in this project.",
                    model.asset_id
                ));
            }
        }
    }
    Ok(())
}

pub fn member_definition(
    member: &AssemblyMember,
    document: &ProjectDoc,
    catalogue: &[PartDefinition],
    assets: &[Asset],
) -> Result<PartDefinition, String> {
    let mut definition = match member.definition_id.as_deref() {
        Some(id) => document
            .definitions
            .iter()
            .chain(catalogue)
            .find(|definition| definition.id == id)
            .cloned()
            .ok_or_else(|| format!("Missing component definition: {id}"))?,
        None => model_only_definition(member),
    };
    apply_member_overrides(&mut definition, member);
    for model in definition.models.as_deref().unwrap_or_default() {
        if !asset_exists(document, assets, &model.asset_id) {
            return Err(format!(
                "The model asset '{}' is not available in this project.",
                model.asset_id
            ));
        }
    }
    Ok(definition)
}

pub fn model_only_definition(member: &AssemblyMember) -> PartDefinition {
    PartDefinition {
        hardware_profile: None,
        input_profile: None,
        id: format!("assembly-model-only:{}", member.id),
        name: format!("{} model", member.id),
        kind: PartKind::Custom,
        keycap: None,
        envelope_source: None,
        kicad_source: None,
        terminals: Default::default(),
        matrix_terminals: None,
        envelope_notice: None,
        courtyard: Vec::new(),
        pads: Vec::new(),
        models: Some(member.models.clone()),
        generator: None,
        mechanical_profile: None,
        port_interfaces: vec![],
        mounting_tabs: vec![],
        top_interfaces: vec![],
    }
}

fn safe_identity(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
                character
            } else {
                '-'
            }
        })
        .collect()
}
