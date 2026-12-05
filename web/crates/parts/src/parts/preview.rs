//! Read-only, source-backed 2D preview for the selected Parts definition.
use super::pan_zoom::PartsPanZoomSvg;
use super::state::{
    GeneratorPreviewDraft, GeneratorPreviewStatus, PartsPreviewActivation,
    PartsSelectionGeneration, placement_label,
};
use crate::footprint_graphics::Shape;
use crate::presentation::{
    ResolvedAppearance,
    footprint_graphics::{self, GraphicElement},
};
use crate::preview_logic::*;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::{Pad, PartDefinition, Side, Vec2};
use boardstudio_web_catalogue::catalogue::preferred_label;
use boardstudio_web_ui_model::PtrRc;
use boardstudio_web_ui_shared::canvas_layers::{LayerPanel, LayerToggleButton};
use boardstudio_web_ui_shared::svg_points::polygon_points;
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    callout::{Callout, CalloutVariant},
    spinner::Spinner,
    toggle_group::{ToggleGroup, ToggleItem},
};
use boardstudio_web_ui_shared::viewport_3d::ViewportSource;
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

#[derive(Clone, Debug)]
enum PreviewFailure {
    Unsupported,
    Failed(String),
}

#[derive(Clone, Debug)]
struct PreviewContent {
    members: Vec<PreviewGeometry>,
    layers: Vec<PreviewLayer>,
    view_box: String,
}

/// The Parts slot supplies accepted immutable source identity; this component
/// owns only its transient generator request and visibility controls.
#[component]
pub fn PartsPreviewPanel(
    definition: Option<Rc<PartDefinition>>,
    recipe: Vec<crate::parts_preview::PartsPreviewRecipeMember>,
    recipe_error: Option<String>,
    recipe_pending: bool,
    recipe_identity: String,
    preview_title: Option<String>,
    scope: Option<Scope>,
    snapshot_token: SnapshotToken,
    generator_draft: Option<GeneratorPreviewDraft>,
    #[props(default = false)] start_in_3d: bool,
    #[props(default)] header_action: Option<Element>,
    #[props(default)] preset_cutout: Option<String>,
) -> Element {
    let runtime = use_context::<Rc<crate::runtime::Runtime>>();
    let selection_generation = use_context::<PartsSelectionGeneration>().0;
    let preview_activation = use_context::<PartsPreviewActivation>().0;
    let use_fallback_recipe = recipe.is_empty() && recipe_error.is_none() && !recipe_pending;
    let definition_key = definition.clone().map(PtrRc);
    let preview_input = use_memo(use_reactive(
        (
            &scope,
            &snapshot_token,
            &definition_key,
            &recipe_identity,
            &recipe,
            &selection_generation(),
            &use_fallback_recipe,
        ),
        |(
            scope,
            snapshot_token,
            definition,
            recipe_identity,
            recipe,
            selection_generation,
            use_fallback_recipe,
        )| {
            let definition = definition.as_deref();
            let recipe = if use_fallback_recipe {
                definition
                    .map(
                        |definition| crate::parts_preview::PartsPreviewRecipeMember {
                            id: "switch".into(),
                            definition: definition.clone(),
                            assets: Vec::new(),
                            at: Vec2 { x: 0.0, y: 0.0 },
                            rotation: 0.0,
                            side: Side::Front,
                            generator_parameters: Default::default(),
                        },
                    )
                    .into_iter()
                    .collect()
            } else {
                recipe
            };
            let input = PreviewInput {
                scope,
                snapshot_token,
                definition_id: definition
                    .map_or_else(String::new, |definition| definition.id.clone()),
                definition_json: definition
                    .and_then(|definition| serde_json::to_string(definition).ok())
                    .unwrap_or_default(),
                recipe_identity: format!(
                    "{}:{}",
                    recipe_identity,
                    serde_json::to_string(&recipe).unwrap_or_default()
                ),
                selection_generation,
            };
            (input, Rc::new(recipe))
        },
    ));
    let preview_input = preview_input.read();
    let (input, recipe) = &*preview_input;
    let recipe = PtrRc(recipe.clone());
    let last_input = use_hook(|| Rc::new(RefCell::new(None::<PreviewInput>)));
    let generation_counter = use_hook(|| Rc::new(Cell::new(0_u64)));
    let current_owner = next_preview_owner(&last_input, &generation_counter, input.clone());
    let generation = current_owner.generation;
    let lease_slot = use_hook(|| Rc::new(crate::parts_preview::PartsPreviewLeaseSlot::default()));
    lease_slot.select_generation(generation);
    use_drop({
        let lease_slot = lease_slot.clone();
        move || lease_slot.invalidate()
    });
    // Dock-driven stage previews share the workspace dock's 2D/3D/Split mode
    // while embedded inline previews keep their own local 2D/3D toggle.
    let dock_view_mode = try_use_context::<PartsDockViewMode>();
    let dock_driven = dock_view_mode.is_some();
    let mut local_show_3d = use_signal(|| start_in_3d);
    let view_mode =
        move || effective_view_mode(dock_view_mode.map(|mode| mode.0()), local_show_3d());
    let show_3d = move || view_mode().shows_3d();
    let show_2d = move || view_mode().shows_2d();
    let set_view_mode = use_callback(move |value: PartsViewMode| {
        if let Some(mode) = dock_view_mode {
            let mut dock = mode.0;
            dock.set(value);
        } else {
            local_show_3d.set(value.shows_3d());
        }
    });
    let previous_activation = use_hook(|| Rc::new(RefCell::new(None::<(String, u64, u64)>)));
    use_effect(use_reactive(
        (&input.definition_id, &preview_activation(), &generation),
        {
            let previous_activation = previous_activation.clone();
            let lease_slot = lease_slot.clone();
            move |(definition_id, activation_generation, generation)| {
                let activation = (definition_id.clone(), activation_generation, generation);
                let mut previous = previous_activation.borrow_mut();
                if let Some((previous_definition, previous_activation, previous_generation)) =
                    previous.replace(activation)
                {
                    if should_reset_preview_mode(
                        Some((previous_definition.as_str(), previous_activation)),
                        (definition_id.as_str(), activation_generation),
                    ) {
                        set_view_mode.call(PartsViewMode::Footprint2D);
                    }
                    if previous_generation != generation {
                        lease_slot.invalidate_generation(previous_generation);
                    }
                }
            }
        },
    ));
    // Retire the 3D lease whenever the preview leaves 3D, however the switch
    // was initiated (dock-owned or local toggle). `invalidate` is idempotent.
    let was_3d = use_hook(|| Rc::new(Cell::new(show_3d())));
    use_effect(use_reactive(&show_3d(), {
        let lease_slot = lease_slot.clone();
        let was_3d = was_3d.clone();
        move |now_3d| {
            if was_3d.replace(now_3d) && !now_3d {
                lease_slot.invalidate();
            }
        }
    }));
    let source = use_resource(use_reactive(
        (
            &definition,
            input,
            &generation,
            &recipe,
            &recipe_error,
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
                    None => Err(PreviewFailure::Unsupported),
                    _ => Err(PreviewFailure::Unsupported),
                }
            };
            (PreviewOwner { input, generation }, result)
        },
    ));
    let sample_source = use_resource(use_reactive(
        (
            &definition,
            input,
            &generation,
            &scope,
            &show_3d(),
            &recipe,
            &recipe_error,
            &recipe_pending,
        ),
        {
            let runtime = runtime.clone();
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
                    if !show_3d {
                        return (PreviewOwner { input, generation }, None);
                    }
                    if recipe_pending {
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
    let local_visibility = use_signal(Visibility::default);
    let stage_layers = try_use_context::<PartsStageViewLayers>();
    let visibility = stage_layers.map_or(local_visibility, |layers| layers.visibility);
    let matching = source
        .read()
        .clone()
        .filter(|(owner, _)| owner_is_current(owner, &current_owner))
        .map(|(_, result)| result);
    let published_layers = match (&definition, show_2d(), &matching) {
        (Some(def), true, Some(Ok(content))) => StageLayersSnapshot {
            definition_id: def.id.clone(),
            layers: content.layers.clone(),
        },
        _ => StageLayersSnapshot::default(),
    };
    use_effect(use_reactive((&published_layers,), move |(published,)| {
        let Some(mut target) = stage_layers.map(|layers| layers.layers) else {
            return;
        };
        if *target.peek() != published {
            target.set(published);
        }
    }));
    use_drop(move || {
        let Some(mut target) = stage_layers.map(|layers| layers.layers) else {
            return;
        };
        if target
            .try_peek()
            .is_ok_and(|cur| !cur.layers.is_empty() || !cur.definition_id.is_empty())
        {
            let _ = target
                .try_write()
                .map(|mut cur| *cur = StageLayersSnapshot::default());
        }
    });

    let Some(definition) = definition else {
        lease_slot.invalidate();
        return rsx! {
            section { class: "relative order-2 flex flex-1 flex-col min-w-0 min-h-0 overflow-hidden rounded-xl bg-card shadow-sm", "aria-label": "Parts footprint preview",
                div { role: "status", Callout { "Select a component from the Parts catalogue to preview its footprint." } }
            }
        };
    };
    let definition_id = definition.id.clone();
    let stored_visibility = visibility.read().clone();
    let hidden = visible_hidden(&definition_id, &stored_visibility);
    let sample_state = sample_source.read().clone();
    let matching_sample = sample_state
        .filter(|(owner, _)| owner_is_current(owner, &current_owner))
        .and_then(|(_, result)| result);

    let toggle_layer = move |layer_id: String| {
        toggle_layer_in(visibility, &definition_id, &layer_id);
    };

    // Dock-driven stage previews omit the redundant internal 2D/3D toggle;
    // the dock owns the switch.
    let view_controls = if dock_driven {
        rsx! {}
    } else {
        rsx! {
        ToggleGroup {
            aria_label: "Part preview view", horizontal: true,
            pressed: Some([usize::from(show_3d())].into_iter().collect()),
            on_pressed_change: move |next: std::collections::HashSet<usize>| {
                if next.contains(&0) {
                    set_view_mode.call(PartsViewMode::Footprint2D);
                    lease_slot.invalidate();
                } else if next.contains(&1) { set_view_mode.call(PartsViewMode::Model3D); }
            },
            ToggleItem { index: 0usize, aria_label: "2D footprint", class: "max-[960px]:min-h-11 max-[960px]:min-w-11 [@media(pointer:coarse)]:min-h-control-touch [@media(pointer:coarse)]:min-w-control-touch",
                svg { class: "fill-none stroke-current stroke-[1.5]", view_box: "0 0 20 20", "aria-hidden": "true",
                    rect { x: "4", y: "4", width: "12", height: "12", rx: "2" }
                    path { d: "M1 7h3M1 13h3M16 7h3M16 13h3M7 1v3M13 1v3M7 16v3M13 16v3" }
                }
                "2D"
            }
            ToggleItem { index: 1usize, aria_label: "3D model", class: "max-[960px]:min-h-11 max-[960px]:min-w-11 [@media(pointer:coarse)]:min-h-control-touch [@media(pointer:coarse)]:min-w-control-touch",
                svg { class: "fill-none stroke-current stroke-[1.5]", view_box: "0 0 20 20", "aria-hidden": "true",
                    path { d: "m10 2 7 4v8l-7 4-7-4V6ZM3 6l7 4 7-4M10 10v8" }
                }
                "3D"
            }
        }
        }
    };
    let sample_failed = matching_sample
        .as_ref()
        .is_none_or(|result| result.is_err());
    let mode = view_mode();
    let sample_ready = matching_sample.as_ref().is_some_and(Result::is_ok);
    let content_3d = mode.shows_3d().then(|| {
        rsx! {
            if recipe_pending {
                div { class: "parts-pane-message", role: "status", Spinner {} p { "Preparing assembly footprint preview…" } }
            } else { match matching_sample {
                None => rsx! { div { class: "parts-pane-message", role: "status", Spinner {} p { "Preparing isolated 3D sample…" } } },
                Some(Err(error)) => rsx! {
                    div { class: "parts-pane-message", role: "status",
                        strong { "3D preview unavailable" }
                        p { "{error}" }
                    }
                },
                Some(Ok(preview)) => rsx! { PartsSampleViewer { preview, view_controls: view_controls.clone() } },
            }}
        }
    });
    let svg_bg_class = if dock_driven {
        "block w-full h-full min-h-[200px] bg-transparent touch-none"
    } else {
        "block w-full h-full min-h-[250px] bg-canvas touch-none max-[760px]:h-[54svh] max-[760px]:min-h-[270px] [section[aria-roledescription=carousel]_&]:static [section[aria-roledescription=carousel]_&]:flex-1 [section[aria-roledescription=carousel]_&]:min-h-0 [section[aria-roledescription=carousel]_&]:h-[180px]"
    };
    let content_2d = mode.shows_2d().then(|| {
        rsx! {
            if recipe_pending {
                div { class: "parts-pane-message", role: "status", Spinner {} p { "Preparing assembly footprint preview…" } }
            } else { match matching {
                None => rsx! {
                    div { class: "parts-pane-message", role: "status", Spinner {} p { "Preparing {definition.name} footprint preview…" } }
                },
                Some(Err(PreviewFailure::Unsupported)) => rsx! {
                    div { class: "parts-pane-message", role: "status",
                        strong { "Footprint preview unavailable" }
                        p { "A source-backed Parts preview is not available for this definition yet." }
                    }
                },
                Some(Err(PreviewFailure::Failed(error))) => rsx! {
                    div { class: "parts-pane-message", role: "status",
                        Alert { variant: AlertVariant::Destructive, "Footprint preview failed: {error}" }
                    }
                },
                Some(Ok(content)) => rsx! {
                if let Some(notice) = definition.envelope_notice.as_deref().filter(|notice| !notice.is_empty()) {
                    div { role: "status", Callout { variant: CalloutVariant::Warning, "{notice}" } }
                }
                PartsPanZoomSvg {
                    class: svg_bg_class.to_owned(),
                    view_box: content.view_box.clone(),
                    aria_label: format!("{} footprint preview", definition.name),
                    g { transform: "scale(1,-1)",
                        for (part_index, member) in content.members.iter().enumerate() {
                            { let part_hidden = hidden.contains(&format!("part:{part_index}"));
                              let transform = format!("translate({} {}) rotate({})", member.at.x, member.at.y, member.rotation);
                              rsx! {
                                g { transform: "{transform}",
                                    if !part_hidden {
                                        if let Some(outline) = &member.outline
                                            && !hidden.contains(&format!("outline:{}", outline.label)) {
                                            if outline.label == "Keycap" {
                                                if let Some((x, y, width, height)) =
                                                    footprint_graphics::points_rect(&outline.points)
                                                {
                                                    g { class: "pointer-events-none [&_rect]:fill-geometry-body [&_rect]:[fill-opacity:0.75] [&_rect]:stroke-geometry-outline [&_rect]:stroke-[0.22]", "data-layer": "Keycap",
                                                        rect { x: "{x}", y: "{y}", width: "{width}", height: "{height}", rx: "0.9" }
                                                    }
                                                }
                                            } else {
                                                polygon { class: "fill-geometry-fill stroke-geometry-board stroke-[0.3]", "data-layer": "{outline.label}", points: polygon_points(&outline.points) }
                                            }
                                        }
                                        for pad in &member.definition.pads {
                                            { let pad_copper = copper_id(pad, &member.definition, &member.side);
                                              let pad_visible = !hidden.contains(&pad_copper);
                                              rsx! {
                                                if pad_visible {
                                                    { render_pad(
                                                        pad,
                                                        pad_copper.trim_start_matches("copper:"),
                                                        hidden.contains("drills"),
                                                        hidden.contains("pad-labels"),
                                                    ) }
                                                }
                                              }
                                            }
                                        }
                                        for (index, graphic) in member.drawings.iter().enumerate() {
                                            { let graphic_hidden = hidden.contains(&format!("graphics:{}", graphic.layer));
                                              rsx! { GraphicElement { key: "{part_index}-{index}", graphic: graphic.clone(), hidden: graphic_hidden } }
                                            }
                                        }
                                    }
                                }
                              }
                            }
                        }
                    }
                }
                if !dock_driven {
                    PartsPreviewLayers { layers: content.layers, hidden, on_toggle: toggle_layer }
                }
                },
            }}
        }
    });
    let heading = preview_title
        .as_deref()
        .map(str::to_owned)
        .unwrap_or_else(|| placement_label(&definition).to_owned());
    if dock_driven {
        let dims = footprint_dimensions(&definition, preset_cutout.as_deref());
        let has_dims =
            dims.cutout.is_some() || dims.courtyard.is_some() || dims.plate_gap.is_some();
        let grid_pattern_id = format!("parts-drafting-grid-{}", dioxus::core::current_scope_id().0);
        return rsx! {
            section { class: "parts-preview", "aria-label": "Parts footprint preview",
                div { class: "parts-preview-flow",
                    header { class: "parts-stage-header",
                        h2 { "{heading}" }
                        if let Some(action) = header_action {
                            {action}
                        }
                    }
                    div { class: "parts-preview-panes", "data-mode": mode.data_mode(),
                        if let Some(content_2d) = content_2d {
                            section { class: "parts-preview-pane", "aria-label": "Footprint",
                                h3 { class: "parts-pane-label", "Footprint" }
                                if has_dims {
                                    div { class: "parts-pane-dims", "aria-label": "Footprint dimensions",
                                        if let Some(cutout) = &dims.cutout {
                                            span { class: "dim-cut",
                                                b { "Cutout " }
                                                span { class: "parts-units", "{cutout}" }
                                            }
                                        }
                                        if let Some(courtyard) = &dims.courtyard {
                                            span { class: "dim-court",
                                                b { "Courtyard " }
                                                span { class: "parts-units", "{courtyard}" }
                                            }
                                        }
                                        if let Some(gap) = &dims.plate_gap {
                                            span { class: "dim-clear",
                                                b { "Plate gap " }
                                                span { class: "parts-units", "{gap}" }
                                            }
                                        }
                                    }
                                }
                                div { class: "parts-pane-drawing",
                                    svg {
                                        class: "parts-drafting-grid",
                                        width: "100%",
                                        height: "100%",
                                        "aria-hidden": "true",
                                        defs {
                                            pattern {
                                                id: "{grid_pattern_id}",
                                                width: "20",
                                                height: "20",
                                                pattern_units: "userSpaceOnUse",
                                                circle { cx: "1", cy: "1", r: "1" }
                                            }
                                        }
                                        rect { width: "100%", height: "100%", fill: "url(#{grid_pattern_id})" }
                                    }
                                    div { id: "stage-2d", class: "parts-pane-surface", "data-stage-mode": "2d",
                                        {content_2d}
                                    }
                                }
                            }
                        }
                        if let Some(content_3d) = content_3d {
                            section { class: "parts-preview-pane parts-model-pane", "aria-label": "3D model",
                                h3 { class: "parts-pane-label", "3D model" }
                                div { class: "parts-pane-drawing",
                                    div { id: "stage-3d", class: "parts-pane-surface", "data-stage-mode": "3d",
                                        {content_3d}
                                    }
                                }
                                if sample_ready {
                                    footer { class: "parts-pane-footer", "Drag or use arrow keys to orbit" }
                                }
                            }
                        }
                    }
                }
            }
        };
    }
    rsx! {
        section { class: "relative order-2 flex flex-1 flex-col min-w-0 min-h-0 overflow-hidden rounded-xl bg-card shadow-sm [section[aria-roledescription=carousel]_&]:order-none [section[aria-roledescription=carousel]_&]:min-h-[260px] [section[aria-roledescription=carousel]_&]:h-[320px] [section[aria-roledescription=carousel]_&]:p-3 [section[aria-roledescription=carousel]_&]:bg-canvas", "aria-label": "Parts footprint preview",
            h2 { class: "display-font flex-none min-h-[72px] m-0 pt-5 pr-[120px] pb-5 pl-4 text-[17px] font-normal [section[aria-roledescription=carousel]_&]:min-h-0 [section[aria-roledescription=carousel]_&]:p-0 [section[aria-roledescription=carousel]_&]:text-base", "{heading}" }
            if !show_3d() || recipe_pending || sample_failed {
                div { class: "absolute right-3 top-3 z-10 [section[aria-roledescription=carousel]_&]:static [section[aria-roledescription=carousel]_&]:my-2 [section[aria-roledescription=carousel]_&]:self-start", {view_controls.clone()} }
            }
            if let Some(draft) = generator_draft.as_ref() {
                match &draft.status {
                    GeneratorPreviewStatus::Pending => rsx! { div { role: "status", Spinner {} "Generating the current generator preview…" } },
                    GeneratorPreviewStatus::Ready => rsx! { div { role: "status", Callout { "Unapplied generator preview" } } },
                    GeneratorPreviewStatus::Failed(error) => rsx! { Alert { variant: AlertVariant::Destructive, "Generator preview failed; showing the accepted footprint: {error}" } },
                }
            }
            if let Some(content_3d) = content_3d {
                {content_3d}
            } else if let Some(content_2d) = content_2d {
                {content_2d}
            }
        }
    }
}

#[component]
fn PartsSampleViewer(
    preview: Rc<crate::parts_preview::PartsPreviewSnapshot>,
    #[props(default = rsx! {})] view_controls: Element,
) -> Element {
    let runtime = use_context::<Rc<crate::runtime::Runtime>>();
    let theme = use_context::<ResolvedAppearance>().0;
    let mut display = use_signal(boardstudio_web_ui_shared::case_display::CaseDisplay::default);
    let is_current: Rc<dyn Fn(&boardstudio_web_ui_shared::viewport_3d::ViewerIdentity) -> bool> = {
        let runtime = runtime.clone();
        let preview = preview.clone();
        Rc::new(move |identity| {
            runtime.parts_preview_snapshot_is_current(&preview)
                && boardstudio_web_ui_model::owner::owner_is_current(
                    &preview.owner.scope,
                    preview.owner.snapshot_token,
                    &identity.scope,
                    identity.snapshot_token,
                )
        })
    };
    let on_signal = {
        let runtime = runtime.clone();
        let is_current = is_current.clone();
        move |event: boardstudio_web_ui_shared::viewport_3d::ScopedViewerSignal| {
            if !event.is_current() || !is_current(&event.identity) {
                return;
            }
            if let boardstudio_web_ui_shared::viewport_3d::ViewerSignalKind::Failed(message) =
                event.kind
            {
                runtime.report(message);
            }
        }
    };
    let on_display_change =
        move |event: boardstudio_web_ui_shared::viewport_3d::ScopedDisplayChange| {
            if event.is_current() && is_current(&event.identity) {
                display.set(event.display);
            }
        };
    // Dock-driven stage previews omit the redundant internal toggle: the dock
    // owns the 2D | 3D switch, so no toolbar leading controls are passed.
    let dock_driven = try_use_context::<PartsDockViewMode>().is_some();
    rsx! {
        section { class: "flex min-h-0 min-w-0 flex-1 flex-col", "aria-label": "3D footprint model preview",
            if preview.preview.models.is_empty() {
                div { role: "status", Callout { "No 3D model is linked to this definition." } }
            }
            if let Some(rows) = preview.model_rows.as_ref() {
                for failure in &rows.failures {
                    Alert { variant: AlertVariant::Destructive, "{failure.reference}: {failure.reason}" }
                }
            }
            boardstudio_web_ui_shared::viewport_3d::Viewport3D {
                source: ViewportSource::Parts(preview.clone(), (!dock_driven).then_some(view_controls)),
                display: display(),
                resolved_theme: theme().to_owned(),
                on_signal,
                on_display_change,
                hide_inline_toolbar: dock_driven,
                connect_stage_bridge: dock_driven,
            }
        }
    }
}

/// The carousel uses the same compiled source geometry as the full Parts preview.
#[component]
pub(super) fn ControllerFootprintThumbnail(definition: Rc<PartDefinition>) -> Element {
    let source = use_resource(use_reactive((&definition,), |(definition,)| async move {
        let preview = load_single_preview(&definition, &Side::Front).await;
        (definition, preview)
    }));
    let matching = source
        .read()
        .clone()
        .filter(|(owner, _)| owner == &definition);
    rsx! {
        div { class: "grid place-items-center w-[168px] h-[132px] p-2 rounded-lg bg-canvas text-muted-foreground text-xs [&_svg]:block [&_svg]:w-full [&_svg]:h-full",
            match matching {
                None => rsx! { span { "Loading footprint…" } },
                Some((_, Err(_))) => rsx! { span { "Footprint preview unavailable" } },
                Some((_, Ok(content))) => rsx! {
                    svg { class: "size-full", view_box: "{content.view_box}", preserve_aspect_ratio: "xMidYMid meet",
                        role: "img", "aria-label": "{definition.name} footprint",
                        g { transform: "scale(1,-1)",
                            for member in &content.members {
                                if let Some(outline) = &member.outline {
                                    polygon { class: "fill-geometry-fill stroke-geometry-board stroke-[0.3]", points: polygon_points(&outline.points) }
                                }
                                for pad in &member.definition.pads { {render_pad(pad, "F.Cu", false, true)} }
                                for graphic in member.drawings.iter().filter(|graphic| !matches!(graphic.shape, Shape::Text(..))) {
                                    GraphicElement { graphic: graphic.clone(), hidden: false }
                                }
                            }
                        }
                    }
                },
            }
        }
    }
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

async fn load_single_preview(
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

/// 2D pad SVG shared with the footprint graphics renderer: delegates to
/// [`footprint_graphics::render_pad_svg`] with the Parts 2D style (copper fill
/// `fill-geometry-part stroke-none`, [`footprint_graphics::pad_drill_class`]
/// drill holes with `is-mechanical` for non-plated holes, `require_positive_drill`
/// and pad number labels) so the preview and the custom-definition editor agree.
fn render_pad(pad: &Pad, copper_layer: &str, hide_drill: bool, hide_number: bool) -> Element {
    footprint_graphics::render_pad_svg(
        pad,
        footprint_graphics::PadRenderStyle {
            show_copper: true,
            show_drill: !hide_drill,
            show_number: !hide_number,
            copper_layer: Some(copper_layer),
            drill_layer: Some("Drills"),
            rect_class: Some("fill-geometry-part stroke-none"),
            drill_class: footprint_graphics::pad_drill_class(pad),
            require_positive_drill: true,
        },
    )
}

#[component]
fn PartsPreviewLayers(
    layers: Vec<PreviewLayer>,
    hidden: BTreeSet<String>,
    on_toggle: EventHandler<String>,
) -> Element {
    let mut groups = Vec::<(&'static str, Vec<PreviewLayer>)>::new();
    for layer in layers {
        if let Some((_, entries)) = groups.iter_mut().find(|(group, _)| *group == layer.group) {
            entries.push(layer);
        } else {
            groups.push((layer.group, vec![layer]));
        }
    }
    rsx! {
        LayerPanel {
            trigger_label: "Preview layers",
            trigger_id: "m1-parts-preview-layers-trigger",
            list_id: "m1-parts-preview-layers-list",
            for (group_name, group_layers) in groups {
                div { key: "{group_name}", class: "grid gap-0.5 [&:not(:first-child)]:mt-1 [&:not(:first-child)]:pt-1 [&:not(:first-child)]:border-t [&:not(:first-child)]:border-border", role: "group", "aria-label": "{group_name}",
                    div { class: "pt-[9px] px-1.5 pb-1 text-muted-foreground font-semibold", "{group_name}" }
                    for layer in group_layers {
                        { let id = layer.id.clone();
                          let visible = !hidden.contains(&id);
                          let action = if visible { "Hide" } else { "Show" };
                          rsx! {
                              LayerToggleButton {
                                  key: "{layer.id}",
                                  label: layer.label.clone(),
                                  swatch: layer.label.clone(),
                                  aria_label: format!("{action} {}", layer.label),
                                  visible,
                                  on_toggle: move |_| on_toggle.call(id.clone()),
                              }
                          }
                        }
                    }
                }
            }
        }
    }
}
