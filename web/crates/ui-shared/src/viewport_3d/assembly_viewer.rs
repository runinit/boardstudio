//! Shared 3D assembly viewer & focused finding marker mounted by Layout 3D,
//! Keycaps 3D, and Keymap 3D over `<Viewport3D />`.

mod banners;
mod scene;
mod signals;

pub use banners::FocusedFindingMarker;
#[cfg(test)]
pub(super) use scene::RetainedCanonicalScene;
pub(super) use scene::warm_canonical;
pub use signals::AssemblyClientPick;

use crate::case_display::CaseDisplay;
use crate::ui::alert::{Alert, AlertDescription, AlertVariant};
use crate::viewport_3d::{
    ProceduralLayoutSnapshot, Viewport3D, Viewport3dControlBridge,
    camera::CameraMorphTween,
    sources::{use_keycaps_cad_preview, use_layout_preview_source},
};
use boardstudio_web_runtime::runtime::Runtime;
use boardstudio_web_ui_model::{
    finding_navigation::{FocusedFinding, KeycapsFitState},
    selection::SelectionAdapter,
    state::ResolvedAppearance,
};
use dioxus::prelude::*;
use scene::{
    AssemblySceneInputs, LivePreviewCache, ResolvedAssemblyScene, resolve_assembly_scene,
    resolve_focus_request, selection_highlight_ids,
};
use signals::{
    AssemblyDisplayContext, AssemblySignalContext, handle_assembly_signal, handle_display_change,
};
use std::{cell::RefCell, rc::Rc};

#[component]
pub fn AssemblyViewer3d(
    #[props(default)] keycaps_fit: Option<KeycapsFitState>,
    #[props(default)] focused_finding: Option<FocusedFinding>,
    #[props(default)] on_mounted_module_pick: Option<EventHandler<String>>,
    #[props(default)] on_pick_at_client: Option<EventHandler<AssemblyClientPick>>,
    #[props(default)] on_empty_click: Option<EventHandler<()>>,
    #[props(default)] overlay: Option<Element>,
    #[props(default)] bridge: Option<Viewport3dControlBridge>,
    #[props(default)] morph_tween: Option<CameraMorphTween>,
    #[props(default)] on_morph_settled: Option<EventHandler<u64>>,
    #[props(default)] on_first_frame: Option<EventHandler<u64>>,
) -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let store = boardstudio_web_ui_model::try_use_app_store();
    if let Some(store) = store {
        let _ = store.selection.read();
        let _ = store.display_preview.read();
    }
    let selection = use_context::<SelectionAdapter>();
    let theme = use_context::<ResolvedAppearance>().0;

    let model = runtime.model();
    let live_display_preview = model.display_preview.as_ref();
    let (canonical_preview, has_request) = use_layout_preview_source(
        runtime.clone(),
        morph_tween.is_some() || live_display_preview.is_some(),
    );
    let procedural_cache = use_hook(|| Rc::new(RefCell::new(None::<Rc<ProceduralLayoutSnapshot>>)));
    let retained_canonical = use_hook(warm_canonical);
    let live_cache = use_hook(|| Rc::new(RefCell::new(None::<LivePreviewCache>)));
    let current = runtime.scope().zip(model.accepted.as_ref());
    let keycaps_input = keycaps_fit
        .as_ref()
        .and_then(KeycapsFitState::current_preview_input)
        .filter(|input| {
            current.as_ref().is_some_and(|(scope, accepted)| {
                input.scope == *scope
                    && input.token == accepted.token
                    && input.revision == accepted.document.revision
            })
        });
    let keycaps = use_keycaps_cad_preview(runtime.clone(), keycaps_input.clone());
    let preview_error = runtime.layout_preview_error();
    let display = use_signal(CaseDisplay::default);

    let ResolvedAssemblyScene {
        preview,
        model_rows,
        keycaps_preview,
        live_preview,
        procedural_fallback,
        source,
        retained,
    } = resolve_assembly_scene(AssemblySceneInputs {
        runtime: &runtime,
        store,
        current,
        canonical_preview,
        live_display_preview,
        preview_error: preview_error.as_deref(),
        keycaps_fit: keycaps_fit.as_ref(),
        keycaps_input: keycaps_input.as_ref(),
        keycaps: &keycaps,
        procedural_cache: &procedural_cache,
        retained_canonical: &retained_canonical,
        live_cache: &live_cache,
    });
    let rendered_keycaps_generation = keycaps_preview.as_ref().map(|preview| preview.generation);

    let signal_ctx = AssemblySignalContext {
        runtime: runtime.clone(),
        store,
        selection,
        preview: preview.clone(),
        procedural_fallback: procedural_fallback.clone(),
        source: source.clone(),
        keycaps_preview: keycaps_preview.clone(),
        rendered_keycaps_generation,
        retained,
        on_mounted_module_pick,
        on_pick_at_client,
        on_empty_click,
    };
    let on_signal = move |event| handle_assembly_signal(&signal_ctx, event);
    let mut display_ctx = AssemblyDisplayContext {
        runtime: runtime.clone(),
        preview: preview.clone(),
        procedural_fallback,
        source: source.clone(),
        retained,
        display,
    };
    let on_display_change = move |event| handle_display_change(&mut display_ctx, event);

    let keycap_status = banners::keycap_status(
        keycaps_fit
            .as_ref()
            .and_then(|fit| fit.preview_blocker_message()),
        keycaps.pending,
        keycaps.error.clone(),
        keycaps.retry,
    );
    // Report canonical preview failures alongside the procedural placeholder.
    let error_banner = preview_error.as_ref().map(|error| {
        rsx! {
            Alert { class: "m-0 px-3 py-2", variant: AlertVariant::Destructive,
                AlertDescription { "3D preview unavailable: {error}" }
            }
        }
    });
    let Some(source) = source else {
        return banners::render_empty_assembly_state(
            error_banner,
            keycap_status,
            runtime.layout_preview_pending(),
            has_request,
        );
    };

    let focus_request =
        resolve_focus_request(&runtime, preview.as_deref(), focused_finding.as_ref());
    // Highlight selected parts through the renderer's transient `selectedIds`
    // without yanking the camera (unlike `focus_objects`). The saved `CaseDisplay`
    // is never touched, so layer toggles and color picks cannot persist it.
    let selected_ids = selection_highlight_ids(&runtime.model().selected_part_ids);

    // One template for the procedural and canonical sources: the upgrade only
    // changes props, so the same `MountedCanvas` (and WebGL2 context) keeps its
    // camera via `keepCamera` instead of remounting and snapping to `fit()`.
    rsx! {
        div { class: "viewport-3d-host",
            div { class: "viewport-3d-banners",
                {error_banner}
                {keycap_status}
            }
            Viewport3D {
                source,
                keycaps_preview,
                model_rows,
                selected_layer: String::new(),
                live_preview,
                display: display(),
                selected_ids,
                resolved_theme: theme,
                on_signal,
                on_display_change,
                focus_request,
                // Every caller drives the 3D controls from its unified stage toolbar.
                hide_inline_toolbar: true,
                bridge,
                overlay,
                morph_tween,
                on_morph_settled,
                on_first_frame,
            }
        }
    }
}
