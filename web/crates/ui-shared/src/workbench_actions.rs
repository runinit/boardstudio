//! Shared project-scoped navigation actions, design-canvas key selection,
//! inspector quick-jump toolbar, and DOM focus helpers.
use crate::panels::{PanelSettings, pin_inspector_on_desktop};
use crate::runtime::Runtime;
use crate::ui::toolbar::{Toolbar, ToolbarButton};
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_web_ui_model::{
    AppStore, Workspace, finding_navigation,
    selection::{
        self, SelectionAdapter, active_board_scope_matches, clear_selection, current_layout_owner,
    },
    state::{CompactPanelState, LayerVisibility, LayoutOwnerIdentity},
    tree::{self, TreeNudgeRequest, TreeSelectRequest},
};
use dioxus::prelude::*;
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::HtmlElement;

/// Stable project-scoped action callbacks provided via Dioxus context to every workspace.
#[derive(Clone, Copy)]
pub struct WorkbenchActions {
    pub select_tree: EventHandler<TreeSelectRequest>,
    pub navigate: EventHandler<(Scope, String, Option<String>)>,
    pub nudge_tree: EventHandler<TreeNudgeRequest>,
    pub browse_parts: EventHandler<()>,
    pub select_module: EventHandler<String>,
}

/// Shared design-canvas key selection for the Keymap and Keycaps surfaces:
/// both admit a click only while their workspace, scope and generation own
/// the live selection, clear on an empty id, and open the Inspector for a
/// key that still exists after the selection lands.
pub fn design_key_select_handler(
    store: AppStore,
    adapter: SelectionAdapter,
    scope: Scope,
    expected_workspace: Workspace,
    require_snapshot_before_clear: bool,
    is_current: impl Fn(&ReadModel, &Scope) -> bool + Clone + 'static,
    key_exists: impl Fn(&ReadModel, &Scope, &str) -> bool + Clone + 'static,
) -> EventHandler<String> {
    let runtime = store.runtime();
    let workspace = store.workspace;
    let CompactPanelState {
        objects_open,
        inspector_open: inspect_open,
    } = store.panels;
    use_callback(move |key_id: String| {
        let (mut objects_open, mut inspect_open) = (objects_open, inspect_open);
        if workspace() != expected_workspace || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let model = runtime.model();
        if !is_current(&model, &scope) {
            return;
        }
        if key_id.is_empty() {
            if !require_snapshot_before_clear || model.accepted.is_some() {
                clear_selection(&runtime, &adapter);
            }
            return;
        }
        if !key_exists(&model, &scope, &key_id) {
            return;
        }
        let Some(context) = tree::context_for_part(&model, &key_id) else {
            return;
        };
        if !selection::context_is_current(&model, &scope, &context) {
            return;
        }
        let Some(selected_ids) = selection::submit_canvas_selection(
            &runtime,
            &adapter,
            &scope,
            context.clone(),
            SelectionMode::Replace,
            Vec::new(),
        ) else {
            return;
        };
        if selected_ids.is_empty() || runtime.scope().as_ref() != Some(&scope) {
            return;
        }
        let current = runtime.model();
        if !is_current(&current, &scope)
            || !selection::context_is_current(&current, &scope, &context)
            || !key_exists(&current, &scope, &key_id)
        {
            return;
        }
        objects_open.set(false);
        inspect_open.set(true);
    })
}

pub fn toggle_footprints(layers: LayerVisibility) -> EventHandler<()> {
    let mut footprints = layers.footprints;
    use_callback(move |()| footprints.set(!footprints()))
}

/// 2D/3D view mode toggle handler for non-Layout design workspaces (Keymap, Keycaps).
pub fn design_consumer_view_mode_handler(
    runtime: Rc<Runtime>,
    workspace: Signal<Workspace>,
    owner: LayoutOwnerIdentity,
    mut assembly_3d: Signal<bool>,
) -> EventHandler<bool> {
    use_callback(move |next_3d| {
        if owner.workspace != Workspace::Layout
            && current_layout_owner(&runtime, workspace) == owner
            && owner.workspace == workspace()
            && owner.scope.as_ref().is_some_and(|s| {
                active_board_scope_matches(&runtime.model(), s)
                    && runtime.scope().as_ref() == Some(s)
            })
        {
            assembly_3d.set(next_3d);
        }
    })
}

pub fn focus_first_inspector_control_on_next_frame(
    alive: Rc<Cell<bool>>,
    owner: finding_navigation::NavigationOwner,
    current_owner: impl Fn() -> finding_navigation::LiveNavigationOwner + 'static,
) {
    let Some(window) = web_sys::window() else {
        return;
    };
    finding_navigation::queue_owner_focus(
        alive,
        owner,
        current_owner,
        || {
            if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                if let Some(body) = doc
                    .query_selector("#m1-inspector-panel-content > div")
                    .ok()
                    .flatten()
                    .and_then(|e| e.dyn_into::<HtmlElement>().ok())
                {
                    body.set_scroll_top(0);
                }
                if let Some(el) = doc
                    .query_selector("#m1-inspector-panel-content :is(button, input):not(:disabled)")
                    .ok()
                    .flatten()
                    .and_then(|e| e.dyn_into::<HtmlElement>().ok())
                {
                    let _ = el.focus();
                }
            }
        },
        move |task| {
            let cb = Closure::once_into_js(task);
            let _ = window.request_animation_frame(cb.unchecked_ref());
        },
    );
}

pub fn focus_layout_finding_return_destination() -> bool {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return false;
    };
    for selector in [
        "#m1-inspector-panel-content .layout-inspector-tabs [role='tab'][aria-selected='true']",
        "#m1-inspector-panel-content [aria-label='Board Inspector'] :is(input, select, button):not(:disabled)",
        "#m1-inspector-panel-content [aria-label='Board outline'] :is(input, select, button):not(:disabled)",
    ] {
        if let Some(element) = document
            .query_selector(selector)
            .ok()
            .flatten()
            .and_then(|element| element.dyn_into::<HtmlElement>().ok())
        {
            let _ = element.focus();
            return true;
        }
    }
    if let Some(element) = document
        .query_selector(
            "#m1-inspector-panel-content > div, #m1-inspector-panel-content [aria-label='Board Inspector'], #m1-inspector-panel-content [aria-label='Board outline']",
        )
        .ok()
        .flatten()
        .and_then(|element| element.dyn_into::<HtmlElement>().ok())
    {
        let _ = element.set_attribute("tabindex", "-1");
        let _ = element.focus();
        return true;
    }
    false
}

/// Shared toolbar jump buttons for Keymap and Keycaps inspector sections.
#[component]
pub fn InspectorActions(
    label: String,
    workspace: Signal<Workspace>,
    mut inspect_open: Signal<bool>,
    inspector_settings: Signal<PanelSettings>,
    actions: Vec<(&'static str, &'static str, bool)>,
    disabled: bool,
) -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    rsx! {
        Toolbar { aria_label: label, class: "max-w-full flex-wrap justify-center",
            for (index, (name, selector, activate)) in actions.into_iter().enumerate() {
                ToolbarButton { index, disabled, aria_label: name, on_click: move |_| {
                    let (ws, sc) = (workspace(), store.scope.peek().clone());
                    pin_inspector_on_desktop(inspector_settings);
                    inspect_open.set(true);
                    spawn(async move {
                        gloo_timers::future::TimeoutFuture::new(0).await;
                        if workspace() != ws || *store.scope.peek() != sc { return; }
                        let Some(el) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.query_selector(selector).ok().flatten()) else { return; };
                        let mut anc = el.parent_element();
                        let mut triggers = Vec::new();
                        while let Some(p) = anc {
                            if p.tag_name().eq_ignore_ascii_case("details") { let _ = p.set_attribute("open", ""); }
                            if p.get_attribute("data-slot").as_deref() == Some("collapsible-content")
                                && let Some(o) = p.parent_element()
                                && let Ok(Some(t)) = o.query_selector(":scope > [data-slot='collapsible-trigger'][aria-expanded='false']")
                                && let Ok(t) = t.dyn_into::<web_sys::HtmlElement>() { triggers.push(t); }
                            anc = p.parent_element();
                        }
                        for t in triggers.into_iter().rev() {
                            if workspace() != ws || *store.scope.peek() != sc || !el.is_connected() { return; }
                            t.click();
                            gloo_timers::future::TimeoutFuture::new(0).await;
                        }
                        if workspace() == ws && *store.scope.peek() == sc && el.is_connected()
                            && let Ok(el) = el.dyn_into::<web_sys::HtmlElement>()
                        {
                            if activate { el.click(); }
                            let _ = el.focus();
                        }
                    });
                }, "{name}" }
            }
        }
    }
}
