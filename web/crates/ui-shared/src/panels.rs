use crate::ui::{
    button::{Button, ButtonVariant},
    icons::ChevronDown,
    tabs::{Tabs, TabsList, TabsTrigger},
};
pub use boardstudio_web_ui_model::state::PanelSide;
use boardstudio_web_ui_model::{Workspace, state::CompactPanelState};
use dioxus::prelude::*;
pub use policy::{
    DEFAULT_PANEL_WIDTH, PanelMode, PanelSettings, PanelTabSlot, WorkspacePanelTabs,
    browse_parts_workspace, clamp_panel_width, default_panel_side, minimum_panel_width,
    should_close_panels_on_matrix_place, tree_selection_panel_update,
};
use policy::{
    MAX_PANEL_WIDTH, decode_settings, decode_sheet_height, encode_sheet_height,
    resolve_sheet_height, sheet_height_bounds,
};
use std::{cell::Cell, rc::Rc};

use crate::dom;

mod policy;

#[derive(Clone, Copy)]
pub struct RequestedWorkspacePanel(pub Signal<Option<Workspace>>);

pub fn is_compact_viewport() -> bool {
    dom::match_media("(width < 980px)")
}

/// Per-workspace remembered panel tab choice so switching workspaces restores
/// the user's last semantic tab instead of snapping back to slot 0.
#[derive(Clone, Default)]
pub struct PanelTabMemory(std::collections::HashMap<Workspace, PanelSide>);

impl PanelTabMemory {
    pub fn record(&mut self, workspace: Workspace, side: PanelSide) {
        self.0.insert(workspace, side);
    }

    pub fn resolve(&self, workspace: Workspace) -> PanelSide {
        self.0
            .get(&workspace)
            .copied()
            .unwrap_or_else(|| default_panel_side(workspace))
    }
}

/// Record the tab being left behind and apply the remembered/default tab for
/// the entered workspace, without overriding an explicit reveal.
///
/// The shell runs this synchronously during the workspace render (never in a
/// post-render effect) so the first paint already shows the right tab. Callers
/// must invoke it only on an actual workspace change: the writes below are
/// loop-free because nothing here re-triggers the caller's change guard.
pub fn apply_workspace_panel_defaults(
    previous: Workspace,
    workspace: Workspace,
    mut requested_workspace: Signal<Option<Workspace>>,
    mut memory: CopyValue<PanelTabMemory>,
    panels: CompactPanelState,
) {
    // Record the tab being left — including when entering Export, so returning
    // restores it instead of the workspace default. A collapsed panel records
    // nothing, preserving the last meaningful tab.
    if previous != Workspace::Export
        && let Some(side) = panels.peek()
    {
        memory.write().record(previous, side);
    }
    let requested = *requested_workspace.peek();
    if requested.is_some() {
        requested_workspace.set(None);
    }
    if requested == Some(workspace) {
        return;
    }
    if panels.peek().is_some() || workspace == Workspace::Keymap || workspace == Workspace::Case {
        panels.select(Some(memory.read().resolve(workspace)));
    }
}

/// Optional shell chrome for the mounted workspace panel.
#[derive(Clone)]
pub struct RightPanelChrome {
    pub header: fn(EventHandler<()>) -> Element,
    pub tabs: Element,
    pub footer: Element,
}

/// One set of panel dimensions for the whole workbench session.
#[derive(Clone, Copy)]
pub struct RightPanelDimensions {
    pub desktop: Signal<PanelSettings>,
    pub sheet_height: Signal<Option<f64>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct TabMotion {
    pointer: bool,
    enter: Option<(PanelSide, &'static str)>,
}

pub fn select_panel(state: CompactPanelState, side: Option<PanelSide>) {
    state.select(side);
}

#[component]
pub fn DockLayout(
    objects: Option<Element>,
    inspector: Option<Element>,
    #[props(default)] guide: Option<Element>,
    #[props(default)] warnings: Option<Element>,
    #[props(default)] panel_tabs: WorkspacePanelTabs,
    #[props(default)] id_prefix: Option<&'static str>,
    #[props(default)] panel_label: Option<&'static str>,
    children: Element,
) -> Element {
    let prefix = id_prefix.unwrap_or("workspace");
    let panel_aria_label = panel_label.unwrap_or("Workspace panel");
    let expand_id = format!("{prefix}-panel-expand");
    let collapse_id = format!("{prefix}-panel-collapse");
    let sheet_id = format!("{prefix}-panel-sheet");
    let state = use_context::<CompactPanelState>();
    let chrome = try_use_context::<RightPanelChrome>();
    let dimensions = try_use_context::<RightPanelDimensions>();
    let preference_warning =
        try_use_context::<boardstudio_web_ui_model::state::PreferenceStorageWarning>()
            .map(|warning| warning.0);
    let fallback_width = use_signal(PanelSettings::default_pinned);
    let fallback_height = use_signal(|| None);
    let mut dimensions = dimensions.unwrap_or(RightPanelDimensions {
        desktop: fallback_width,
        sheet_height: fallback_height,
    });
    let mut sheet_height = dimensions.sheet_height;
    let stored_sheet_height = use_hook(read_sheet_height);
    use_effect(move || {
        if sheet_height().is_none()
            && let Some(height) = stored_sheet_height
        {
            sheet_height.set(Some(height));
        }
    });
    let viewport = use_viewport_size();
    let (viewport_width, viewport_height) = viewport();
    let mut desk_size = use_signal(|| None);
    let mut desk_observer = use_signal(|| None::<dom::ResizeObserver>);
    let (desk_width, desk_height) = desk_size().unwrap_or((viewport_width, viewport_height));
    let narrow = viewport_width < 980.0;
    // Allow 660px for the enlarged panes plus the sheet's two 8px insets.
    let split = narrow && desk_width >= 676.0 && objects.is_some() && inspector.is_some();
    let mut last = use_signal(|| panel_tabs.default_side);
    let active = (state.active)();
    // Remember the last open tab for the expand button; the collapsed panel
    // keeps showing it so drafts stay mounted. `last` only feeds the hidden
    // panel and the expand target, so this post-render sync never flashes.
    use_effect(move || {
        if let Some(side) = (state.active)()
            && side != *last.peek()
        {
            last.set(side);
        }
    });
    let open = active.is_some();
    let mut preview = use_signal(|| None::<(bool, f64)>);
    use_effect(use_reactive((&narrow, &open), move |_| preview.set(None)));
    let visible_preview = preview()
        .filter(|(axis, _)| *axis == narrow)
        .map(|(_, size)| size);
    let (min, max, preferred) = if narrow {
        let (min, max) = sheet_height_bounds(desk_height - 24.0, viewport_height);
        (
            min,
            max,
            resolve_sheet_height(
                (dimensions.sheet_height)().or(stored_sheet_height),
                desk_height - 24.0,
                viewport_height,
            ),
        )
    } else {
        let min = minimum_panel_width();
        let max = MAX_PANEL_WIDTH.min((desk_width - 360.0).max(min));
        (
            min,
            max,
            (dimensions.desktop)().width.unwrap_or(DEFAULT_PANEL_WIDTH),
        )
    };
    let size = visible_preview.unwrap_or(preferred).clamp(min, max);
    let has_panel = objects.is_some() || inspector.is_some();
    let expand_id_for_collapse = expand_id.clone();
    let collapse = use_callback(move |()| {
        select_panel(state, None);
        let id = expand_id_for_collapse.clone();
        dom::request_frame(move || focus_element(&id));
    });
    let mut escape_guard = use_signal(|| None::<crate::DomEventListener>);
    use_effect(use_reactive(
        (&has_panel, &narrow, &open),
        move |(has_panel, narrow, open)| {
            // Bubble-phase listener respects child popovers, comboboxes, and draft reverts
            // that already consumed Escape via preventDefault().
            escape_guard.set(if has_panel && narrow && open {
                dom::on_escape_key(move || collapse.call(()))
            } else {
                None
            });
        },
    ));
    let guide_active = guide.is_some();
    let shown = match active.unwrap_or(*last.peek()) {
        PanelSide::Objects if objects.is_none() => PanelSide::Inspector,
        PanelSide::Inspector if inspector.is_none() => PanelSide::Objects,
        side => side,
    };
    let active_slot_index = panel_tabs.slot_index(shown);
    let slot_content = |side: PanelSide,
                        objects: &mut Option<Element>,
                        inspector: &mut Option<Element>| match side {
        PanelSide::Objects => objects.take(),
        PanelSide::Inspector => inspector.take(),
    };
    let objects_slot = objects;
    let inspector_slot = inspector;
    let first_tab = panel_tabs.tabs[0];
    let second_tab = panel_tabs.tabs[1];
    let first_disabled = match first_tab.side {
        PanelSide::Objects => objects_slot.is_none(),
        PanelSide::Inspector => inspector_slot.is_none(),
    };
    let second_disabled = match second_tab.side {
        PanelSide::Objects => objects_slot.is_none(),
        PanelSide::Inspector => inspector_slot.is_none(),
    };
    let mounted_sides = use_hook(|| Rc::new(Cell::new((false, false))));
    let mut visible_objects = None;
    let mut visible_inspector = None;
    let need_objects =
        objects_slot.is_some() && !guide_active && open && (split || shown == PanelSide::Objects);
    let need_inspector = inspector_slot.is_some()
        && !guide_active
        && open
        && (split || shown == PanelSide::Inspector);
    let (was_objects, was_inspector) = mounted_sides.get();
    let mount_objects = objects_slot.is_some() && (was_objects || need_objects);
    let mount_inspector = inspector_slot.is_some() && (was_inspector || need_inspector);
    mounted_sides.set((mount_objects, mount_inspector));
    if mount_objects {
        visible_objects = objects_slot;
    }
    if mount_inspector {
        visible_inspector = inspector_slot;
    }
    let ordered_columns = [
        (
            first_tab.side,
            slot_content(first_tab.side, &mut visible_objects, &mut visible_inspector),
        ),
        (
            second_tab.side,
            slot_content(
                second_tab.side,
                &mut visible_objects,
                &mut visible_inspector,
            ),
        ),
    ];
    let single_panel = first_disabled || second_disabled;
    let collapse_id_for_expand = collapse_id.clone();
    let pending_pointer = use_hook(|| Rc::new(Cell::new(false)));
    let tab_motion = use_hook(|| Rc::new(Cell::new(TabMotion::default())));
    let armed_from_tabs = use_hook(|| Rc::new(Cell::new(None::<PanelSide>)));
    let last_rendered =
        use_hook(|| Rc::new(Cell::new((panel_tabs.default_side, panel_tabs, false))));
    let (prev_side, prev_tabs, prev_open) = last_rendered.get();
    if panel_tabs != prev_tabs
        || open != prev_open
        || split
        || (shown != prev_side && armed_from_tabs.take() != Some(shown))
    {
        tab_motion.set(TabMotion::default());
    } else {
        armed_from_tabs.set(None);
    }
    last_rendered.set((shown, panel_tabs, open));
    let motion = tab_motion.get();
    rsx! {
        div { class: "dock-desk", "data-narrow": narrow, "data-has-panel": has_panel,
            style: "--workspace-panel-size: {size}px",
            onmounted: move |event| {
                if let Some(element) = dom::mounted_element(&event.data()) {
                    desk_observer.set(dom::observe_size(&element, move |width, height| {
                        // A Library visit hides the editor while leaving the workspace mounted.
                        if width > 0.0 && height > 0.0 && *desk_size.peek() != Some((width, height)) {
                            desk_size.set(Some((width, height)));
                        }
                    }));
                }
            },
            {children}
            if has_panel {
                if !open {
                    Button {
                        id: "{expand_id}", class: "workspace-panel-expand", variant: ButtonVariant::Secondary,
                        aria_label: "Expand {panel_aria_label}", aria_controls: "{sheet_id}", aria_expanded: false,
                        onclick: move |_| {
                            select_panel(state, Some(last()));
                            let id = collapse_id_for_expand.clone();
                            dom::request_frame(move || focus_element(&id));
                        },
                        ChevronDown { class: if narrow { "rotate-180" } else { "rotate-90" } }
                    }
                }
                div { class: "workspace-panel-track", "data-open": open,
                    if open {
                        PanelResizeHandle {
                            key: "{narrow}", edge: if narrow { ResizeEdge::Top } else { ResizeEdge::Left },
                            controls: "{sheet_id}", label: "Resize {panel_aria_label}", size, min, max,
                            on_preview: move |next: Option<f64>| preview.set(next.map(|size| (narrow, size))),
                            on_commit: move |next| {
                                if narrow {
                                    dimensions.sheet_height.set(Some(next));
                                    write_sheet_height(next, preference_warning);
                                } else {
                                    dimensions.desktop.with_mut(|settings| settings.width = Some(next));
                                }
                            },
                        }
                    }
                    aside {
                        class: "workspace-right-panel", id: "{sheet_id}",
                        "data-state": if open { "open" } else { "closed" },
                        role: if narrow { "dialog" } else { "complementary" },
                        aria_label: "{panel_aria_label}", aria_modal: narrow.then_some("false"),
                        hidden: !open, inert: (!open).then_some(""),
                        if let Some(chrome) = &chrome {
                            {(chrome.header)(collapse)}
                            {chrome.tabs.clone()}
                        } else {
                            header { class: "workspace-panel-header",
                                Button { id: "{collapse_id}", variant: ButtonVariant::Ghost,
                                    aria_label: "Collapse {panel_aria_label}", onclick: move |_| collapse.call(()), ChevronDown { class: if narrow { "" } else { "-rotate-90" } } }
                            }
                        }
                        Tabs { value: Some(shown.tab_value().to_owned()), horizontal: true, class: "workspace-panel-body",
                            on_value_change: {
                                let pending_pointer = pending_pointer.clone();
                                let tab_motion = tab_motion.clone();
                                let armed_from_tabs = armed_from_tabs.clone();
                                let last_rendered = last_rendered.clone();
                                move |value: String| {
                                    let next_side = if value == "objects" {
                                        PanelSide::Objects
                                    } else {
                                        PanelSide::Inspector
                                    };
                                    let (prev_side, prev_tabs, _) = last_rendered.get();
                                    let prev_idx = prev_tabs.slot_index(prev_side);
                                    let next_idx = prev_tabs.slot_index(next_side);
                                    // Default to immediate (keyboard/programmatic); a bubbling pointer
                                    // click on `.workspace-panel-switcher` upgrades to Spatial motion
                                    // in the same event tick via `MouseEvent.detail > 0`.
                                    pending_pointer.set(!split && prev_idx != next_idx);
                                    tab_motion.set(TabMotion {
                                        pointer: false,
                                        enter: (!split && prev_idx != next_idx).then(|| {
                                            let dir = if next_idx > prev_idx { "forward" } else { "backward" };
                                            (next_side, dir)
                                        }),
                                    });
                                    armed_from_tabs.set(Some(next_side));
                                    select_panel(state, Some(next_side));
                                }
                            },
                            div {
                                class: "workspace-panel-switcher",
                                "data-active-index": "{active_slot_index}",
                                "data-tab-pointer": motion.pointer.then_some("true"),
                                hidden: split || guide_active || single_panel,
                                onclick: {
                                    let pending_pointer = pending_pointer.clone();
                                    let tab_motion = tab_motion.clone();
                                    move |event: MouseEvent| {
                                        let switched = pending_pointer.replace(false);
                                        if switched && crate::dom::mouse_click_from_pointer(&event) {
                                            let mut next = tab_motion.get();
                                            next.pointer = true;
                                            tab_motion.set(next);
                                        } else {
                                            tab_motion.set(TabMotion::default());
                                        }
                                    }
                                },
                                onkeydown: {
                                    let pending_pointer = pending_pointer.clone();
                                    let tab_motion = tab_motion.clone();
                                    move |_| {
                                        pending_pointer.set(false);
                                        tab_motion.set(TabMotion::default());
                                    }
                                },
                                TabsList { aria_label: "Panel section",
                                    span { class: "workspace-seg-indicator", "aria-hidden": "true" }
                                    for (index, slot, disabled) in [
                                        (0usize, first_tab, first_disabled),
                                        (1usize, second_tab, second_disabled),
                                    ] {
                                        TabsTrigger { id: "{prefix}-{slot.side.tab_value()}-tab", value: slot.side.tab_value(), index, disabled,
                                            aria_controls: "{prefix}-{slot.side.tab_value()}-content", "{slot.label}" }
                                    }
                                    span { class: "workspace-seg-active-labels", "aria-hidden": "true",
                                        span { "{first_tab.label}" }
                                        span { "{second_tab.label}" }
                                    }
                                }
                            }
                            div { class: "workspace-panel-columns", "data-split": split, hidden: guide_active, inert: guide_active.then_some(""),
                                // TabContent unmounts its child. These wrappers retain local workspace drafts.
                                for (side, content) in ordered_columns {
                                    div { key: "{side.tab_value()}", class: "workspace-panel-column",
                                        id: "{prefix}-{side.tab_value()}-content",
                                        role: (!split).then_some("tabpanel"),
                                        aria_labelledby: (!split).then_some(format!("{prefix}-{}-tab", side.tab_value())),
                                        tabindex: (!split).then_some(0),
                                        "data-panel-enter": (motion.pointer && !split && shown == side)
                                            .then(|| motion.enter.and_then(|(target, dir)| (target == side).then_some(dir)))
                                            .flatten(),
                                        hidden: !split && shown != side,
                                        inert: (!split && shown != side).then_some(""),
                                        {content}
                                    }
                                }
                            }
                        if let Some(guide) = guide {
                            div { class: "workspace-panel-guide", {guide} }
                        }
                    }
                    {warnings}
                    if let Some(chrome) = &chrome {
                        {chrome.footer.clone()}
                    }
                }
            }
            }
        }
    }
}

pub fn use_panel_settings(side: PanelSide, storage_warning: Signal<bool>) -> Signal<PanelSettings> {
    let settings = use_signal(|| read_settings(side, storage_warning));
    let last_persisted = use_hook(|| Rc::new(Cell::new(*settings.peek())));
    use_effect(move || {
        let current = settings();
        write_settings_if_changed(side, &last_persisted, current, storage_warning);
    });
    settings
}

fn write_settings_if_changed(
    side: PanelSide,
    last_persisted: &Cell<PanelSettings>,
    next: PanelSettings,
    storage_warning: Signal<bool>,
) {
    if last_persisted.get() != next {
        last_persisted.set(next);
        write_settings(side, next, storage_warning);
    }
}

fn panel_storage_key(side: PanelSide) -> String {
    format!("boardstudio:v2:panel:{}", side.storage_side())
}

fn read_settings(side: PanelSide, storage_warning: Signal<bool>) -> PanelSettings {
    let stored = read_preference(storage_warning, &panel_storage_key(side));
    let Some(value) =
        stored.and_then(|value| serde_json::from_str::<serde_json::Value>(&value).ok())
    else {
        return PanelSettings::default_pinned();
    };
    let mode = value.get("mode").and_then(serde_json::Value::as_str);
    let width = value.get("width").and_then(serde_json::Value::as_f64);
    decode_settings(mode, width)
}

fn write_settings(side: PanelSide, value: PanelSettings, storage_warning: Signal<bool>) {
    let Ok(json) = serde_json::to_string(&serde_json::json!({
        "mode": value.mode.as_str(),
        "width": value.width,
    })) else {
        return;
    };
    write_preference(storage_warning, &panel_storage_key(side), &json);
}

const SHEET_HEIGHT_STORAGE_KEY: &str = "boardstudio:v2:panel:sheet-height";

fn read_sheet_height() -> Option<f64> {
    decode_sheet_height(dom::storage_get(SHEET_HEIGHT_STORAGE_KEY).as_deref())
}

fn write_sheet_height(height: f64, storage_warning: Option<Signal<bool>>) {
    if let Some(encoded) = encode_sheet_height(height)
        && dom::storage_set_checked(SHEET_HEIGHT_STORAGE_KEY, &encoded).is_err()
        && let Some(mut warning) = storage_warning
    {
        warning.set(true);
    }
}

fn read_preference(mut storage_warning: Signal<bool>, key: &str) -> Option<String> {
    match dom::storage_get_checked(key) {
        Ok(value) => value,
        Err(_) => {
            storage_warning.set(true);
            None
        }
    }
}

fn write_preference(mut storage_warning: Signal<bool>, key: &str, value: &str) {
    if dom::storage_set_checked(key, value).is_err() {
        storage_warning.set(true);
    }
}

/// Appearance is saved under `boardstudio:v2:appearance`.
pub fn read_appearance_preference(storage_warning: Signal<bool>) -> &'static str {
    let stored = read_preference(storage_warning, "boardstudio:v2:appearance");
    match stored.as_deref() {
        Some("light") => "light",
        Some("dark") => "dark",
        _ => "system",
    }
}

pub fn write_appearance_preference(storage_warning: Signal<bool>, preference: &'static str) {
    write_preference(storage_warning, "boardstudio:v2:appearance", preference);
}

#[must_use]
pub fn normalize_workbench_theme(theme: &str) -> &'static str {
    match theme {
        "shadcn" => "shadcn",
        "aubergine" => "aubergine",
        _ => "original",
    }
}

pub fn read_workbench_theme_preference(storage_warning: Signal<bool>) -> &'static str {
    read_preference(storage_warning, "boardstudio:v2:workbench-theme")
        .as_deref()
        .map_or("original", normalize_workbench_theme)
}

pub fn write_workbench_theme_preference(storage_warning: Signal<bool>, preference: &'static str) {
    write_preference(
        storage_warning,
        "boardstudio:v2:workbench-theme",
        preference,
    );
}

#[component]
pub fn ObjectsPanel(
    header_action: Option<Element>,
    #[props(default)] heading: Option<&'static str>,
    #[props(default)] aria_label: Option<&'static str>,
    children: Element,
) -> Element {
    let title = heading.unwrap_or("Objects");
    let aria = aria_label.unwrap_or(title);
    rsx! {
        section { id: "m1-objects-panel", class: "dock-pane", aria_label: aria,
            header { class: "dock-heading",
                h2 { "{title}" }
            }
            {header_action}
            div { id: "m1-objects-panel-content", class: "dock-body", {children} }
        }
    }
}

#[component]
pub fn InspectorPanel(
    #[props(default)] heading: Option<&'static str>,
    #[props(default)] aria_label: Option<&'static str>,
    children: Element,
) -> Element {
    let title = heading.unwrap_or("Inspect");
    let aria = aria_label.unwrap_or("Inspector");
    rsx! {
        section { id: "m1-inspector-panel", class: "dock-pane", aria_label: aria,
            header { class: "dock-heading", h2 { "{title}" } }
            div { id: "m1-inspector-panel-content", class: "dock-body dock-inspector", {children} }
        }
    }
}

fn focus_element(id: &str) {
    if let Some(element) = dom::get_element_by_id(id) {
        dom::focus(&element);
    }
}

fn use_viewport_size() -> Signal<(f64, f64)> {
    let read_size = || dom::viewport_size().unwrap_or((1280.0, 800.0));
    let mut size = use_signal(read_size);
    let _resize_guard = use_hook(|| {
        Rc::new(dom::listen_window("resize", false, move |_| {
            size.set(read_size());
        }))
    });
    size
}

#[cfg(test)]
mod tests {
    use super::*;

    type Fixture = (Rc<Cell<Option<CompactPanelState>>>, Rc<Cell<usize>>);

    fn panel_state(signals: Rc<Cell<Option<CompactPanelState>>>, initial: Option<PanelSide>) {
        let state = CompactPanelState {
            active: use_signal(|| initial),
        };
        signals.set(Some(state));
        use_context_provider(|| state);
    }

    fn mount_dom<P: Clone + 'static>(fixture: fn(P) -> Element, props: P) -> VirtualDom {
        let mut dom = VirtualDom::new_with_props(fixture, props);
        dom.rebuild_in_place();
        dom
    }

    fn panel_fixture((signals, dropped): Fixture) -> Element {
        panel_state(signals, Some(PanelSide::Objects));
        rsx! {
            DockLayout {
                objects: Some(rsx! { DraftOwner { dropped: dropped.clone() } }),
                inspector: Some(rsx! { DraftOwner { dropped } }),
                div { "Canvas" }
            }
        }
    }

    #[component]
    fn DraftOwner(dropped: Rc<Cell<usize>>) -> Element {
        use_drop(move || dropped.set(dropped.get() + 1));
        rsx! { input { value: "draft" } }
    }

    #[test]
    fn switching_and_collapsing_the_panel_preserve_both_pane_owners() {
        let signals = Rc::new(Cell::new(None));
        let dropped = Rc::new(Cell::new(0));
        let mut dom = mount_dom(panel_fixture, (signals.clone(), dropped.clone()));
        let state = signals.get().expect("panel fixture signals");
        for side in [Some(PanelSide::Inspector), None, Some(PanelSide::Objects)] {
            select_panel(state, side);
            dom.render_immediate_to_vec();
            assert_eq!(dropped.get(), 0, "pane replaced while showing {side:?}");
        }
        drop(dom);
        assert_eq!(dropped.get(), 2, "both draft owners had mounted");
    }

    #[test]
    fn switcher_renders_tabs_in_workspace_order_and_tracks_active_index() {
        use dioxus::core::{AttributeValue, Mutation};

        fn fixture(
            (signals, tabs): (Rc<Cell<Option<CompactPanelState>>>, WorkspacePanelTabs),
        ) -> Element {
            panel_state(signals, Some(tabs.default_side));
            rsx! {
                DockLayout {
                    panel_tabs: tabs,
                    objects: Some(rsx! { div {} }),
                    inspector: Some(rsx! { div {} }),
                    div { "Canvas" }
                }
            }
        }

        let has_index = |edits: &[Mutation], index: &str| {
            edits.iter().any(|edit| {
                matches!(edit, Mutation::SetAttribute {
                name: "data-active-index",
                value: AttributeValue::Text(value),
                ..
            } if value == index)
            })
        };

        for (tabs, expected_labels) in [
            (WorkspacePanelTabs::layout(), ["Inspect", "Board"]),
            (WorkspacePanelTabs::parts(), ["Catalog", "Customize"]),
        ] {
            let signals = Rc::new(Cell::new(None));
            let mut dom = VirtualDom::new_with_props(fixture, (signals.clone(), tabs));
            let edits = dom.rebuild_to_vec().edits;
            let labels: Vec<_> = edits
                .iter()
                .filter_map(|edit| match edit {
                    Mutation::SetText { value, .. } | Mutation::CreateTextNode { value, .. }
                        if expected_labels.contains(&value.as_str()) =>
                    {
                        Some(value.as_str())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(labels.get(..2), Some(expected_labels.as_slice()));
            // The aria-hidden layer paints a second copy inside the sliding pill.
            assert_eq!(labels.len(), 4);
            for label in expected_labels {
                assert!(labels[2..].contains(&label), "missing pill label {label}");
            }
            assert!(has_index(&edits, "0"));
            assert!(!edits.iter().any(|edit| matches!(
                edit,
                Mutation::SetAttribute {
                    name: "data-active",
                    ..
                }
            )));

            select_panel(
                signals.get().expect("panel fixture signals"),
                Some(tabs.tabs[1].side),
            );
            assert!(has_index(&dom.render_immediate_to_vec().edits, "1"));
        }
    }

    #[test]
    fn panel_tab_memory_restores_layout_after_a_pcb_visit() {
        let mut memory = PanelTabMemory::default();
        assert_eq!(memory.resolve(Workspace::Layout), PanelSide::Inspector);
        memory.record(Workspace::Layout, PanelSide::Objects);
        assert_eq!(memory.resolve(Workspace::Pcb), PanelSide::Inspector);
        memory.record(Workspace::Pcb, PanelSide::Inspector);
        assert_eq!(memory.resolve(Workspace::Layout), PanelSide::Objects);
    }

    type TransitionStash = Rc<
        Cell<
            Option<(
                CompactPanelState,
                Signal<Option<Workspace>>,
                CopyValue<PanelTabMemory>,
            )>,
        >,
    >;

    fn transition_fixture(stash: TransitionStash) -> Element {
        stash.set(Some((
            CompactPanelState {
                active: use_signal(|| Some(PanelSide::Objects)),
            },
            use_signal(|| None::<Workspace>),
            use_hook(|| CopyValue::new(PanelTabMemory::default())),
        )));
        rsx! {}
    }

    fn transition_signals() -> (
        VirtualDom,
        CompactPanelState,
        Signal<Option<Workspace>>,
        CopyValue<PanelTabMemory>,
    ) {
        let stash: TransitionStash = Rc::new(Cell::new(None));
        let dom = mount_dom(transition_fixture, stash.clone());
        let (panels, requested, memory) = stash.take().expect("transition signals");
        (dom, panels, requested, memory)
    }

    #[test]
    fn export_round_trip_restores_the_previous_tab() {
        let (_dom, panels, requested, memory) = transition_signals();
        // Layout showing Board (Objects) -> Export records Layout's tab ...
        apply_workspace_panel_defaults(
            Workspace::Layout,
            Workspace::Export,
            requested,
            memory,
            panels,
        );
        assert_eq!(memory.read().resolve(Workspace::Layout), PanelSide::Objects);
        // ... and returning restores Board instead of the Inspect default.
        apply_workspace_panel_defaults(
            Workspace::Export,
            Workspace::Layout,
            requested,
            memory,
            panels,
        );
        assert_eq!(panels.peek(), Some(PanelSide::Objects));
    }

    #[test]
    fn workspace_switch_applies_remembered_or_default_tabs() {
        let (_dom, panels, requested, memory) = transition_signals();
        // A collapsed panel stays collapsed on a plain switch and records nothing.
        panels.select(None);
        apply_workspace_panel_defaults(
            Workspace::Layout,
            Workspace::Pcb,
            requested,
            memory,
            panels,
        );
        assert_eq!(panels.peek(), None);
        assert_eq!(
            memory.read().resolve(Workspace::Layout),
            PanelSide::Inspector
        );
        // An open panel records the previous tab and takes the remembered/default tab.
        panels.select(Some(PanelSide::Objects));
        apply_workspace_panel_defaults(
            Workspace::Layout,
            Workspace::Pcb,
            requested,
            memory,
            panels,
        );
        assert_eq!(memory.read().resolve(Workspace::Layout), PanelSide::Objects);
        assert_eq!(panels.peek(), Some(PanelSide::Inspector));
        // Keymap and Case force the panel open even from collapsed.
        panels.select(None);
        apply_workspace_panel_defaults(
            Workspace::Pcb,
            Workspace::Keymap,
            requested,
            memory,
            panels,
        );
        assert_eq!(panels.peek(), Some(PanelSide::Inspector));
    }

    #[test]
    fn inactive_tab_mounts_lazily_and_preserves_draft_after_visit() {
        let signals = Rc::new(Cell::new(None));
        let mounted = Rc::new(Cell::new(0));
        let dropped = Rc::new(Cell::new(0));

        #[component]
        fn LazyDraftOwner(mounted: Rc<Cell<usize>>, dropped: Rc<Cell<usize>>) -> Element {
            use_hook(|| mounted.set(mounted.get() + 1));
            use_drop(move || dropped.set(dropped.get() + 1));
            rsx! { input { value: "lazy-draft" } }
        }

        type LazyFixture = (
            Rc<Cell<Option<CompactPanelState>>>,
            Rc<Cell<usize>>,
            Rc<Cell<usize>>,
        );

        fn fixture((signals, mounted, dropped): LazyFixture) -> Element {
            panel_state(signals, Some(PanelSide::Objects));
            rsx! {
                DockLayout {
                    objects: Some(rsx! { div { "Objects" } }),
                    inspector: Some(rsx! { LazyDraftOwner { mounted, dropped } }),
                    div { "Canvas" }
                }
            }
        }

        let mut dom = mount_dom(fixture, (signals.clone(), mounted.clone(), dropped.clone()));
        assert_eq!(
            mounted.get(),
            0,
            "inactive tab must not mount on initial render"
        );
        assert_eq!(dropped.get(), 0);

        let state = signals.get().expect("panel fixture signals");
        select_panel(state, Some(PanelSide::Inspector));
        dom.render_immediate_to_vec();
        assert_eq!(mounted.get(), 1, "inspector should mount on first visit");
        assert_eq!(dropped.get(), 0);

        select_panel(state, Some(PanelSide::Objects));
        dom.render_immediate_to_vec();
        assert_eq!(mounted.get(), 1);
        assert_eq!(
            dropped.get(),
            0,
            "switching back must preserve mounted draft owner"
        );

        drop(dom);
        assert_eq!(dropped.get(), 1);
    }

    #[test]
    fn workbench_theme_preference_supports_original_shadcn_and_aubergine() {
        fn fixture(stash: Rc<Cell<Option<Signal<bool>>>>) -> Element {
            stash.set(Some(use_signal(|| false)));
            rsx! {}
        }
        let stash = Rc::new(Cell::new(None));
        let _dom = mount_dom(fixture, stash.clone());
        let warning = stash.get().expect("warning signal");

        assert_eq!(normalize_workbench_theme("unknown"), "original");
        for theme in ["aubergine", "shadcn", "original"] {
            assert_eq!(normalize_workbench_theme(theme), theme);
            write_workbench_theme_preference(warning, theme);
            assert_eq!(read_workbench_theme_preference(warning), theme);
        }
    }

    #[test]
    fn switcher_keeps_programmatic_changes_immediate_and_tracks_pointer_direction() {
        use dioxus::core::{AttributeValue, Mutation};

        fn fixture(signals: Rc<Cell<Option<CompactPanelState>>>) -> Element {
            panel_state(signals, Some(PanelSide::Inspector));
            rsx! {
                DockLayout {
                    panel_tabs: WorkspacePanelTabs::layout(),
                    objects: Some(rsx! { div { "Board" } }),
                    inspector: Some(rsx! { div { "Inspect" } }),
                    div { "Canvas" }
                }
            }
        }

        let signals = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new_with_props(fixture, signals.clone());
        let initial = dom.rebuild_to_vec().edits;
        assert!(!initial.iter().any(|edit| matches!(
            edit,
            Mutation::SetAttribute {
                name: "data-tab-pointer" | "data-panel-enter",
                value: AttributeValue::Text(_),
                ..
            }
        )));

        // Programmatic switch stays immediate (no pointer slide / handoff attributes).
        let state = signals.get().expect("panel fixture signals");
        select_panel(state, Some(PanelSide::Objects));
        let programmatic = dom.render_immediate_to_vec().edits;
        assert!(!programmatic.iter().any(|edit| matches!(
            edit,
            Mutation::SetAttribute {
                name: "data-tab-pointer" | "data-panel-enter",
                value: AttributeValue::Text(_),
                ..
            }
        )));
    }

    #[test]
    fn resize_delta_is_local_to_the_active_pointer_and_edge() {
        let drag = ResizeDrag {
            pointer_id: 7,
            start_position: 700.0,
            start_size: 300.0,
        };
        assert_eq!(
            drag.requested_size(7, 750.0, ResizeEdge::Right),
            Some(350.0)
        );
        assert_eq!(drag.requested_size(7, 750.0, ResizeEdge::Left), Some(250.0));
        assert_eq!(drag.requested_size(7, 650.0, ResizeEdge::Top), Some(350.0));
        assert_eq!(drag.requested_size(8, 750.0, ResizeEdge::Top), None);
        assert_eq!(drag.requested_size(7, f64::NAN, ResizeEdge::Top), None);
    }

    #[test]
    fn sheet_keyboard_resize_respects_axis_and_bounds() {
        let size = |key, step| ResizeEdge::Top.keyboard_size(key, step, 300.0, 224.0, 320.0);
        assert_eq!(size(Key::ArrowUp, 40.0), Some(320.0));
        assert_eq!(size(Key::ArrowDown, 20.0), Some(280.0));
        assert_eq!(size(Key::ArrowLeft, 20.0), None);
        assert_eq!(size(Key::Home, 20.0), Some(224.0));
        assert_eq!(size(Key::End, 20.0), Some(320.0));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ResizeEdge {
    Right,
    Left,
    Top,
}

impl ResizeEdge {
    fn coordinate(self, event: &PointerEvent) -> f64 {
        let point = event.client_coordinates();
        if self == Self::Top { point.y } else { point.x }
    }

    fn direction(self) -> f64 {
        if self == Self::Right { 1.0 } else { -1.0 }
    }

    fn keyboard_size(self, key: Key, step: f64, size: f64, min: f64, max: f64) -> Option<f64> {
        let delta = match (self, key) {
            (_, Key::Home) => return Some(min),
            (_, Key::End) => return Some(max),
            (Self::Top, Key::ArrowUp) => step,
            (Self::Top, Key::ArrowDown) => -step,
            (Self::Left | Self::Right, Key::ArrowRight) => step * self.direction(),
            (Self::Left | Self::Right, Key::ArrowLeft) => -step * self.direction(),
            _ => return None,
        };
        Some((size + delta).clamp(min, max))
    }
}

#[derive(Clone, Copy)]
struct ResizeDrag {
    pointer_id: i32,
    start_position: f64,
    start_size: f64,
}

impl ResizeDrag {
    fn requested_size(self, pointer_id: i32, position: f64, edge: ResizeEdge) -> Option<f64> {
        (self.pointer_id == pointer_id && position.is_finite())
            .then(|| self.start_size + (position - self.start_position) * edge.direction())
    }
}

#[component]
pub(crate) fn PanelResizeHandle(
    edge: ResizeEdge,
    label: String,
    size: f64,
    min: f64,
    max: f64,
    #[props(into, optional)] controls: Option<String>,
    on_preview: EventHandler<Option<f64>>,
    on_commit: EventHandler<f64>,
) -> Element {
    use dioxus::html::input_data::MouseButton;
    let mut drag = use_signal(|| None::<ResizeDrag>);
    let mut handle = use_signal(|| None::<dom::Element>);
    let mut preview = use_signal(|| None::<f64>);
    let mut finish = move |pointer_id, commit| {
        if drag
            .peek()
            .is_some_and(|active| active.pointer_id == pointer_id)
        {
            drag.set(None);
            if commit && let Some(size) = *preview.peek() {
                on_commit.call(size.clamp(min, max));
            }
            preview.set(None);
            on_preview.call(None);
            if let Some(element) = handle.peek().as_ref() {
                dom::release_pointer(element, pointer_id);
            }
        }
    };
    use_drop(move || {
        if let (Some(active), Some(element)) = (*drag.peek(), handle.peek().as_ref()) {
            dom::release_pointer(element, active.pointer_id);
        }
    });
    rsx! {
        div {
            "data-slot": "sidenav-resize",
            "data-edge": match edge { ResizeEdge::Top => "top", ResizeEdge::Left => "left", ResizeEdge::Right => "right" },
            "data-dragging": drag().is_some().then_some(""),
            class: "panel-resize-handle", role: "separator", aria_label: label, aria_controls: controls,
            aria_orientation: if edge == ResizeEdge::Top { "horizontal" } else { "vertical" },
            aria_valuemin: "{min}", aria_valuemax: "{max}", aria_valuenow: "{size}",
            tabindex: 0,
            onmounted: move |event| handle.set(dom::mounted_element(&event.data())),
            onkeydown: move |event: KeyboardEvent| {
                let step = if event.modifiers().shift() { 40.0 } else { 20.0 };
                let Some(next) = edge.keyboard_size(event.key(), step, size, min, max) else { return; };
                event.prevent_default();
                event.stop_propagation();
                on_commit.call(next);
            },
            onpointerdown: move |event: PointerEvent| {
                if event.trigger_button() != Some(MouseButton::Primary) || drag.peek().is_some() {
                    return;
                }
                let Some(target) = handle.peek().clone() else { return; };
                if dom::try_capture_pointer(&target, event.pointer_id()).is_err() {
                    return;
                }
                event.prevent_default();
                event.stop_propagation();
                dom::focus(&target);
                drag.set(Some(ResizeDrag {
                    pointer_id: event.pointer_id(),
                    start_position: edge.coordinate(&event),
                    start_size: size,
                }));
            },
            onpointermove: move |event: PointerEvent| {
                let requested = drag.peek().and_then(|active| {
                    active.requested_size(event.pointer_id(), edge.coordinate(&event), edge)
                });
                if let Some(requested) = requested {
                    event.stop_propagation();
                    let next = requested.clamp(min, max);
                    preview.set(Some(next));
                    on_preview.call(Some(next));
                }
            },
            onpointerup: move |event: PointerEvent| finish(event.pointer_id(), true),
            onpointercancel: move |event: PointerEvent| finish(event.pointer_id(), false),
            onlostpointercapture: move |event: PointerEvent| finish(event.pointer_id(), true),
        }
    }
}
