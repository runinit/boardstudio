//! Shared view toolbar helper for Keymap and Keycaps workspaces.
use boardstudio_web_ui_model::{AppStore, state::LayoutOwnerIdentity};
use boardstudio_web_ui_shared::{
    design_view_toolbar::DesignViewToolbar,
    workbench_actions::{design_consumer_view_mode_handler, toggle_footprints},
};
use dioxus::prelude::*;

/// Shared Keymap/Keycaps view toolbar with contextual inspector jump buttons.
/// Returns the toolbar element plus the guarded 2D/3D view mode handler for `CanvasBottomDock`.
pub fn design_toolbar(
    store: AppStore,
    owner: LayoutOwnerIdentity,
    assembly_3d: Signal<bool>,
    detail: &str,
    contextual_tools: Element,
) -> (Element, EventHandler<bool>) {
    let layers = store.layers;
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        owner.clone(),
        assembly_3d,
    );
    let on_toggle_footprints = toggle_footprints(layers);
    let slug = owner.workspace.as_str().to_ascii_lowercase();
    let element = rsx! {
        div { class: "flex min-w-0 flex-1 flex-nowrap items-center gap-2 whitespace-nowrap", "data-workspace-toolbar": "{slug}",
            DesignViewToolbar {
                contextual_tools: Some(contextual_tools),
                workspace: owner.workspace,
                detail: detail.to_owned(),
                assembly_3d: assembly_3d(),
                footprints_visible: (layers.footprints)() && !(layers.hidden)().contains("Footprints"),
                on_toggle_footprints,
            }
        }
    };
    (element, on_view_mode)
}
