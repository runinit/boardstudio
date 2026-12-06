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

type RecipeMembers = Vec<crate::parts_preview::PartsPreviewRecipeMember>;
type SourceState = (PreviewOwner, Result<PreviewContent, PreviewFailure>);
type SampleState = (
    PreviewOwner,
    Option<Result<Rc<crate::parts_preview::PartsPreviewSnapshot>, String>>,
);

/// 2D/3D/Split mode: dock-driven stage previews share the workspace dock's
/// mode while embedded inline previews keep their own local 2D/3D toggle.
#[derive(Clone, Copy)]
struct PreviewViewMode {
    dock: Option<PartsDockViewMode>,
    local_show_3d: Signal<bool>,
    set: Callback<PartsViewMode>,
}

impl PreviewViewMode {
    fn mode(self) -> PartsViewMode {
        effective_view_mode(self.dock.map(|mode| mode.0()), (self.local_show_3d)())
    }

    fn show_3d(self) -> bool {
        self.mode().shows_3d()
    }
}

fn use_preview_view_mode(start_in_3d: bool) -> PreviewViewMode {
    let dock = try_use_context::<PartsDockViewMode>();
    let mut local_show_3d = use_signal(|| start_in_3d);
    let set = use_callback(move |value: PartsViewMode| {
        if let Some(mode) = dock {
            let mut dock = mode.0;
            dock.set(value);
        } else {
            local_show_3d.set(value.shows_3d());
        }
    });
    PreviewViewMode {
        dock,
        local_show_3d,
        set,
    }
}

#[path = "preview/footprint.rs"]
mod footprint;
#[path = "preview/lifecycle.rs"]
mod lifecycle;
#[path = "preview/sources.rs"]
mod sources;
#[path = "preview/stage.rs"]
mod stage;
use footprint::{footprint_content, render_pad};
use lifecycle::{use_preview_lease, use_preview_mode_resets, use_published_stage_layers};
use sources::{load_single_preview, use_preview_sources};
use stage::{dock_stage, sample_content, view_controls};

/// The Parts slot supplies accepted immutable source identity; this component
/// owns only its transient generator request and visibility controls.
#[component]
pub fn PartsPreviewPanel(
    definition: Option<Rc<PartDefinition>>,
    recipe: RecipeMembers,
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
        preview_input,
    ));
    let preview_input = preview_input.read();
    let (input, recipe) = &*preview_input;
    let recipe = PtrRc(recipe.clone());
    let last_input = use_hook(|| Rc::new(RefCell::new(None::<PreviewInput>)));
    let generation_counter = use_hook(|| Rc::new(Cell::new(0_u64)));
    let current_owner = next_preview_owner(&last_input, &generation_counter, input.clone());
    let generation = current_owner.generation;
    let lease_slot = use_preview_lease(generation);
    let view_mode = use_preview_view_mode(start_in_3d);
    let dock_driven = view_mode.dock.is_some();
    use_preview_mode_resets(
        &input.definition_id,
        preview_activation(),
        generation,
        view_mode,
        &lease_slot,
    );
    let (source, sample_source) = use_preview_sources(
        &definition,
        &current_owner,
        &recipe,
        &recipe_error,
        recipe_pending,
        view_mode.show_3d(),
        &lease_slot,
    );
    let local_visibility = use_signal(Visibility::default);
    let stage_layers = try_use_context::<PartsStageViewLayers>();
    let visibility = stage_layers.map_or(local_visibility, |layers| layers.visibility);
    let matching = current_result(source.read().clone(), &current_owner);
    let published_layers = published_stage_layers(
        definition.as_deref(),
        view_mode.mode().shows_2d(),
        matching.as_ref(),
    );
    use_published_stage_layers(stage_layers, published_layers);

    let Some(definition) = definition else {
        lease_slot.invalidate();
        return rsx! {
            section { class: "relative order-2 flex flex-1 flex-col min-w-0 min-h-0 overflow-hidden rounded-xl bg-card shadow-sm", "aria-label": "Parts footprint preview",
                div { role: "status", Callout { "Select a component from the Parts catalogue to preview its footprint." } }
            }
        };
    };
    let stored_visibility = visibility.read().clone();
    let hidden = visible_hidden(&definition.id, &stored_visibility);
    let matching_sample = current_result(sample_source.read().clone(), &current_owner).flatten();

    // Dock-driven stage previews omit the redundant internal 2D/3D toggle;
    // the dock owns the switch.
    let view_controls = if dock_driven {
        rsx! {}
    } else {
        view_controls(view_mode, lease_slot.clone())
    };
    let sample_failed = matching_sample
        .as_ref()
        .is_none_or(|result| result.is_err());
    let mode = view_mode.mode();
    let sample_ready = matching_sample.as_ref().is_some_and(Result::is_ok);
    let content_3d = mode
        .shows_3d()
        .then(|| sample_content(recipe_pending, matching_sample, view_controls.clone()));
    let content_2d = mode.shows_2d().then(|| {
        footprint_content(
            &definition,
            recipe_pending,
            matching,
            hidden,
            visibility,
            dock_driven,
        )
    });
    let heading = preview_title
        .as_deref()
        .map(str::to_owned)
        .unwrap_or_else(|| placement_label(&definition).to_owned());
    if dock_driven {
        return dock_stage(
            &heading,
            header_action,
            footprint_dimensions(&definition, preset_cutout.as_deref()),
            mode,
            content_2d,
            content_3d,
            sample_ready,
        );
    }
    rsx! {
        section { class: "relative order-2 flex flex-1 flex-col min-w-0 min-h-0 overflow-hidden rounded-xl bg-card shadow-sm [section[aria-roledescription=carousel]_&]:order-none [section[aria-roledescription=carousel]_&]:min-h-[260px] [section[aria-roledescription=carousel]_&]:h-[320px] [section[aria-roledescription=carousel]_&]:p-3 [section[aria-roledescription=carousel]_&]:bg-canvas", "aria-label": "Parts footprint preview",
            h2 { class: "display-font flex-none min-h-[72px] m-0 pt-5 pr-[120px] pb-5 pl-4 text-[17px] font-normal [section[aria-roledescription=carousel]_&]:min-h-0 [section[aria-roledescription=carousel]_&]:p-0 [section[aria-roledescription=carousel]_&]:text-base", "{heading}" }
            if !mode.shows_3d() || recipe_pending || sample_failed {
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
