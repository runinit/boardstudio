//! Owner-tagged footprint and isolated 3D sample resources plus their source-backed loaders.
use super::*;

/// The owner-tagged 2D footprint and isolated 3D sample resources. Every result is tagged with the `PreviewOwner` it was requested for, so a
/// superseded generation never renders; the 3D sample replaces the lease only
/// while the preview shows 3D.
pub(super) fn use_preview_sources(
    definition: &Option<Rc<PartDefinition>>,
    current_owner: &PreviewOwner,
    recipe: &PtrRc<RecipeMembers>,
    recipe_error: &Option<String>,
    recipe_pending: bool,
    show_3d: bool,
    lease_slot: &Rc<crate::parts_preview::PartsPreviewLeaseSlot>,
) -> (Resource<SourceState>, Resource<SampleState>) {
    let runtime = use_context::<Rc<crate::runtime::Runtime>>();
    let PreviewOwner { input, generation } = current_owner;
    let footprint = use_resource(use_reactive(
        (
            definition,
            input,
            generation,
            recipe,
            recipe_error,
            &recipe_pending,
        ),
        |(definition, input, generation, recipe, recipe_error, recipe_pending)| async move {
            let result = if recipe_pending {
                Err(PreviewFailure::Unsupported)
            } else if let Some(error) = recipe_error {
                Err(PreviewFailure::Failed(error))
            } else {
                match definition {
                    Some(_) if !recipe.is_empty() => load_recipe_preview(&recipe).await,
                    _ => Err(PreviewFailure::Unsupported),
                }
            };
            (PreviewOwner { input, generation }, result)
        },
    ));
    let sample = use_resource(use_reactive(
        (
            definition,
            input,
            generation,
            &input.scope,
            &show_3d,
            recipe,
            recipe_error,
            &recipe_pending,
        ),
        {
            let lease_slot = lease_slot.clone();
            move |(
                definition,
                input,
                generation,
                scope,
                show_3d,
                recipe,
                recipe_error,
                recipe_pending,
            )| {
                let runtime = runtime.clone();
                let lease_slot = lease_slot.clone();
                let recipe_error = recipe_error.clone();
                async move {
                    if !show_3d || recipe_pending {
                        return (PreviewOwner { input, generation }, None);
                    }
                    if let Some(error) = recipe_error {
                        return (PreviewOwner { input, generation }, Some(Err(error)));
                    }
                    let result = async {
                        let scope = scope.ok_or_else(|| {
                            "Open a project before preparing the Parts sample.".to_owned()
                        })?;
                        let _definition = definition.ok_or_else(|| {
                            "Select a component before preparing the Parts sample.".to_owned()
                        })?;
                        let accepted = runtime
                            .model()
                            .accepted
                            .ok_or_else(|| "No accepted project is available.".to_owned())?;
                        if accepted.token != input.snapshot_token
                            || runtime.scope().as_ref() != Some(&scope)
                            || accepted.document.id != scope.document_id
                        {
                            return Err(
                                "The accepted Parts selection changed before preview.".into()
                            );
                        }
                        let request_token = format!(
                            "parts-sample-{}-{}-{}",
                            accepted.token.0, accepted.document.revision, generation
                        );
                        let capture = crate::parts_preview::PartsPreviewCapture::capture(
                            &accepted,
                            &scope,
                            generation,
                            request_token,
                            &recipe,
                        )?;
                        lease_slot.replace(capture.lease.clone());
                        runtime
                            .prepare_parts_library_preview(capture)
                            .await
                            .map(Rc::new)
                    }
                    .await;
                    (PreviewOwner { input, generation }, Some(result))
                }
            }
        },
    ));
    (footprint, sample)
}

async fn load_recipe_preview(
    recipe: &[crate::parts_preview::PartsPreviewRecipeMember],
) -> Result<PreviewContent, PreviewFailure> {
    let mut members = Vec::with_capacity(recipe.len());
    let mut layers = Vec::new();
    for (index, source) in recipe.iter().enumerate() {
        let content = load_single_preview(&source.definition, &source.side).await?;
        let mut member = content.members.into_iter().next().ok_or_else(|| {
            PreviewFailure::Failed("The footprint preview returned no member.".into())
        })?;
        member.at = source.at;
        member.rotation = source.rotation;
        member.side = source.side.clone();
        for mut layer in content.layers {
            if layer.id == "part:0" {
                layer.id = format!("part:{index}");
                layer.label = preferred_label(&source.definition).to_owned();
            }
            if !layers
                .iter()
                .any(|existing: &PreviewLayer| existing.id == layer.id)
            {
                layers.push(layer);
            }
        }
        members.push(member);
    }
    let view_box = recipe_view_box(&members).unwrap_or_else(|| "0 0 0 0".into());
    Ok(PreviewContent {
        members,
        layers,
        view_box,
    })
}

pub(super) async fn load_single_preview(
    definition: &PartDefinition,
    part_side: &Side,
) -> Result<PreviewContent, PreviewFailure> {
    if definition.kicad_source.is_some() {
        return source_backed_preview(definition, part_side);
    }

    let generator = definition
        .generator
        .as_ref()
        .ok_or(PreviewFailure::Unsupported)?;
    let defaults = footprint_graphics::generator_preview_defaults(&generator.source)
        .await
        .map_err(PreviewFailure::Failed)?
        .ok_or(PreviewFailure::Unsupported)?;
    let defaults = (
        defaults.keycap_width,
        defaults.keycap_height,
        defaults.include_keycap,
    );
    let keycap = keycap_size(definition, defaults);
    let include_keycap = include_keycap(definition, defaults);
    // React draws the library envelope separately from generator graphics.
    let drawings =
        footprint_graphics::generator_drawings((*definition).clone(), None, keycap.map(|_| false))
            .await
            .map_err(PreviewFailure::Failed)?
            .ok_or(PreviewFailure::Unsupported)?;
    let outline = if let Some(size) = keycap.filter(|_| include_keycap) {
        Some(PreviewOutline {
            label: "Keycap",
            points: footprint_graphics::rectangle_points(size),
        })
    } else if keycap.is_none() && !definition.courtyard.is_empty() {
        Some(PreviewOutline {
            label: "Courtyard",
            points: definition.courtyard.clone(),
        })
    } else {
        None
    };
    let layers = preview_layers(definition, &drawings, outline.as_ref(), part_side);
    let member = PreviewGeometry {
        definition: definition.clone(),
        drawings,
        outline: outline.clone(),
        at: Vec2 { x: 0.0, y: 0.0 },
        rotation: 0.0,
        side: Side::Front,
    };
    let view_box =
        recipe_view_box(std::slice::from_ref(&member)).unwrap_or_else(|| "0 0 0 0".into());
    Ok(PreviewContent {
        members: vec![member],
        layers,
        view_box,
    })
}

fn source_backed_preview(
    definition: &PartDefinition,
    part_side: &Side,
) -> Result<PreviewContent, PreviewFailure> {
    let drawings = Rc::new(Vec::new());
    let outline = (!definition.courtyard.is_empty()).then(|| PreviewOutline {
        label: "Courtyard",
        points: definition.courtyard.clone(),
    });
    let layers = preview_layers(definition, &drawings, outline.as_ref(), part_side);
    let member = PreviewGeometry {
        definition: definition.clone(),
        drawings,
        outline: outline.clone(),
        at: Vec2 { x: 0.0, y: 0.0 },
        rotation: 0.0,
        side: Side::Front,
    };
    let view_box =
        recipe_view_box(std::slice::from_ref(&member)).unwrap_or_else(|| "0 0 0 0".into());
    Ok(PreviewContent {
        members: vec![member],
        layers,
        view_box,
    })
}
