//! Shared view toolbar helper for Keymap and Keycaps workspaces.
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_model::{AppStore, state::LayoutOwnerIdentity};
#[cfg(target_arch = "wasm32")]
use boardstudio_web_ui_shared::{
    design_view_toolbar::DesignViewToolbar,
    workbench_actions::{design_consumer_view_mode_handler, toggle_footprints},
};
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;

/// Shared Keymap/Keycaps view toolbar with contextual inspector jump buttons and 2D/3D toggle.
#[cfg(target_arch = "wasm32")]
pub fn design_toolbar(
    store: AppStore,
    owner: LayoutOwnerIdentity,
    assembly_3d: Signal<bool>,
    detail: &str,
    contextual_tools: Element,
) -> Element {
    let layers = store.layers;
    let on_view_mode = design_consumer_view_mode_handler(
        store.runtime(),
        store.workspace,
        owner.clone(),
        assembly_3d,
    );
    let on_toggle_footprints = toggle_footprints(layers);
    rsx! {
        DesignViewToolbar {
            contextual_tools: Some(contextual_tools),
            workspace: owner.workspace,
            detail: detail.to_owned(),
            assembly_3d: assembly_3d(),
            footprints_visible: (layers.footprints)() && !(layers.hidden)().contains("Footprints"),
            on_view_mode,
            on_toggle_footprints,
        }
    }
}
