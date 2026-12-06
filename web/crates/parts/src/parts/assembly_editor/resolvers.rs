//! Edit resolvers for saving, board-placing, and matrix-applying an assembly.
use super::*;

/// The first `seed`, `seed-1`, `seed-2`, … identity not already taken.
pub(super) fn unique_seed(seed: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut id = seed.to_owned();
    let mut suffix = 0_u64;
    while taken(&id) {
        suffix += 1;
        id = format!("{seed}-{suffix}");
    }
    id
}

pub(super) fn assembly_save_resolver(
    draft: AssemblyDraft,
    definitions: Vec<PartDefinition>,
) -> EditResolver {
    EditResolver::new("parts-assembly-editor", move |accepted| {
        let document = &accepted.document;
        // ADR-0005: the save rebases onto the accepted document — session +
        // document via ScopedOwner, never token or revision.
        if !ScopedOwner::for_document(draft.session_epoch, &draft.document_id)
            .matches_document(accepted)
        {
            return Resolution::Retire("The assembly's project changed.".into());
        }
        let mut assembly = draft.value.clone();
        let existing = |id: &str| document.assemblies.iter().find(|item| item.id == id);
        if draft.base.is_none() {
            assembly.id = unique_seed(&assembly.id.clone(), |id| existing(id).is_some());
        } else if existing(&assembly.id).is_none() {
            return Resolution::Retire(
                "This saved assembly changed while the editor was open. Reopen it before saving."
                    .into(),
            );
        }
        if assembly.name.trim().is_empty() || assembly.members.is_empty() {
            return Resolution::Retire("Name the assembly and add at least one member".into());
        }
        if let Err(reason) = validate_members(&assembly, document, &draft.assets) {
            return Resolution::Retire(reason);
        }
        let definitions: Vec<_> = assembly
            .members
            .iter()
            .filter_map(|member| member.definition_id.as_deref())
            .filter(|id| {
                !document
                    .definitions
                    .iter()
                    .any(|definition| definition.id == *id)
            })
            .filter_map(|id| {
                definitions
                    .iter()
                    .find(|definition| definition.id == id)
                    .cloned()
            })
            .collect();
        if existing(&assembly.id) == Some(&assembly)
            && definitions.is_empty()
            && draft
                .assets
                .iter()
                .all(|asset| document.assets.contains(asset))
        {
            return Resolution::Unchanged;
        }
        Resolution::submit(
            vec![assembly.id.clone()],
            EditOperation::UpsertAssembly {
                assembly: Box::new(assembly),
                definitions,
                assets: draft.assets.clone(),
            },
        )
    })
}

pub(super) fn assembly_place_resolver(
    scope: Scope,
    definitions: Vec<PartDefinition>,
    parts: Vec<Part>,
    assets: Vec<Asset>,
    seed: String,
) -> EditResolver {
    EditResolver::new("parts-assembly-place", move |accepted| {
        let document = &accepted.document;
        // ADR-0005: session + document via ScopedOwner, never token or revision.
        if !ScopedOwner::for_document(scope.session_epoch, &scope.document_id)
            .matches_document(accepted)
        {
            return Resolution::Retire("The assembly's project changed.".into());
        }
        let placement_id = unique_seed(&seed, |candidate| {
            document
                .parts
                .iter()
                .any(|part| part.id.starts_with(&format!("{candidate}/")))
                || document.definitions.iter().any(|definition| {
                    definition
                        .id
                        .starts_with(&format!("{candidate}/definition/"))
                })
        });
        let prefix = format!("{seed}/");
        let remap = |id: &str| {
            id.strip_prefix(&prefix)
                .map(|tail| format!("{placement_id}/{tail}"))
                .unwrap_or_else(|| id.to_owned())
        };
        let mut definitions = definitions.clone();
        for definition in &mut definitions {
            definition.id = remap(&definition.id);
        }
        let mut parts = parts.clone();
        for part in &mut parts {
            part.id = remap(&part.id);
            part.definition_id = remap(&part.definition_id);
        }
        let mut targets: Vec<_> = parts.iter().map(|part| part.id.clone()).collect();
        targets.push(scope.board_id.clone());
        Resolution::submit(
            targets,
            EditOperation::PlaceAssembly {
                board_id: scope.board_id.clone(),
                placement_id,
                definitions,
                parts,
                assets: assets.clone(),
            },
        )
    })
}

pub(super) fn assembly_matrix_resolver(
    scope: Scope,
    matrix_id: String,
    assembly: AssemblyDefinition,
    prepared: Vec<PartDefinition>,
    seed: String,
) -> EditResolver {
    EditResolver::new(
        "parts-assembly-matrix-apply",
        move |accepted: &AcceptedSnapshot| {
            if accepted.document.id != scope.document_id {
                return Resolution::Retire("The assembly's project changed.".into());
            }
            let Some(matrix) = accepted.document.matrices.iter().find(|matrix| {
                matrix.id == matrix_id && matrix.board_id.as_deref() == Some(&scope.board_id)
            }) else {
                return Resolution::Retire("The selected matrix is no longer on this PCB.".into());
            };
            let nonce = unique_seed(&seed, |candidate| {
                accepted.document.definitions.iter().any(|definition| {
                    definition
                        .id
                        .starts_with(&format!("{matrix_id}/assembly-{candidate}/definition/"))
                })
            });
            // The prepared definitions are immutable recipe snapshots. Rebind each member
            // to its template, while letting the helper derive cells from the latest matrix.
            let mut recipe = assembly.clone();
            for (member, definition) in recipe.members.iter_mut().zip(&prepared) {
                member.definition_id = Some(definition.id.clone());
            }
            match matrix_with_assembly(matrix, &recipe, &prepared, &accepted.document, &nonce) {
                Ok((matrix, mut definitions)) => {
                    for (definition, template) in definitions.iter_mut().zip(&prepared) {
                        let id = definition.id.clone();
                        *definition = template.clone();
                        definition.id = id;
                    }
                    replacement_commit(
                        EditOperation::SetMatrix {
                            matrix,
                            definitions: Some(definitions),
                        },
                        vec![matrix_id.clone()],
                    )
                }
                Err(reason) => Resolution::Retire(reason),
            }
        },
    )
}
