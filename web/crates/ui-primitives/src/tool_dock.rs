//! Unified edge-docked floating toolbar (`ToolDock`) shared by every editing
//! workspace (Layout, PCB, Keymap, Keycaps, Case, Parts).
//!
//! Users can drag the grip handle to snap the dock to the bottom, left, top, or
//! right edge of the stage viewport, or press Enter/Space on the grip to cycle
//! edges. Side edges rotate the dock ±90° while counter-rotating flyout menus
//! so they stay upright and open toward the canvas.
use crate::keyboard::stop_space_pan;
use crate::ui::dropdown_menu::{
    DropdownMenu, DropdownMenuContent, DropdownMenuItemView, DropdownMenuTrigger,
};
use crate::ui::popover::{Popover, PopoverContent, PopoverTrigger};
use dioxus::prelude::*;
#[cfg(target_arch = "wasm32")]
use std::{cell::RefCell, rc::Rc};

mod icons;
pub use icons::DockIcon;

#[cfg(target_arch = "wasm32")]
const DOCK_EDGE_STORAGE_KEY: &str = "boardstudio:tool-dock-edge";

/// Resting edge for the floating workspace tool dock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockEdge {
    #[default]
    Bottom,
    Left,
    Top,
    Right,
}

impl DockEdge {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Top => "top",
            Self::Right => "right",
        }
    }

    #[must_use]
    pub fn from_storage(value: &str) -> Self {
        match value {
            "left" => Self::Left,
            "top" => Self::Top,
            "right" => Self::Right,
            _ => Self::Bottom,
        }
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Bottom => Self::Left,
            Self::Left => Self::Top,
            Self::Top => Self::Right,
            Self::Right => Self::Bottom,
        }
    }

    /// Pick the nearest stage edge for a dock centered at `(cx, cy)` inside a
    /// viewport of `(vp_w, vp_h)`.
    #[must_use]
    pub fn nearest(cx: f64, cy: f64, vp_w: f64, vp_h: f64) -> Self {
        let candidates = [
            (Self::Bottom, (vp_h - cy).max(0.0)),
            (Self::Left, cx.max(0.0)),
            (Self::Top, cy.max(0.0)),
            (Self::Right, (vp_w - cx).max(0.0)),
        ];
        let mut best = Self::Bottom;
        let mut best_dist = f64::INFINITY;
        for (edge, dist) in candidates {
            if dist < best_dist {
                best = edge;
                best_dist = dist;
            }
        }
        best
    }
}

fn load_dock_edge() -> DockEdge {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten())
            && let Ok(Some(value)) = storage.get_item(DOCK_EDGE_STORAGE_KEY)
        {
            return DockEdge::from_storage(&value);
        }
    }
    DockEdge::Bottom
}

fn save_dock_edge(edge: DockEdge) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item(DOCK_EDGE_STORAGE_KEY, edge.as_str());
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = edge;
}

/// Shared context provided by [`ToolDock`] so nested [`DockMenu`] slots
/// coordinate single-open flyout behavior and close cleanly on selection.
#[derive(Clone, Copy)]
pub struct ToolDockContext {
    pub open_menu: Signal<Option<&'static str>>,
    pub edge: Signal<DockEdge>,
}

impl ToolDockContext {
    fn set_menu_open(&mut self, id: &'static str, open: bool) {
        if open {
            self.open_menu.set(Some(id));
        } else if *self.open_menu.peek() == Some(id) {
            self.close_menu();
        }
    }

    pub fn close_menu(&mut self) {
        if self.open_menu.peek().is_some() {
            self.open_menu.set(None);
        }
    }

    pub fn set_edge(&mut self, edge: DockEdge) {
        self.edge.set(edge);
        save_dock_edge(edge);
    }

    pub fn cycle_edge(&mut self) {
        let next = self.edge.peek().next();
        self.set_edge(next);
    }
}

/// Vertical `1px × 20px` divider between tool dock groups.
#[component]
pub fn DockDivider() -> Element {
    rsx! { span { class: "dock-div", "aria-hidden": "true" } }
}

/// Direct action or toggle button inside a [`ToolDock`].
#[component]
pub fn DockButton(
    label: String,
    icon: DockIcon,
    #[props(default)] pressed: Option<bool>,
    #[props(default)] disabled: bool,
    #[props(default)] destructive: bool,
    #[props(default)] primary: bool,
    #[props(default)] title: Option<String>,
    #[props(default)] class: Option<String>,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    let mut classes = vec!["dock-btn"];
    if destructive {
        classes.push("dock-delete");
    }
    if primary {
        classes.push("dock-primary");
    }
    let class_str = match class {
        Some(extra) if !extra.is_empty() => format!("{} {extra}", classes.join(" ")),
        _ => classes.join(" "),
    };
    let tooltip = title.unwrap_or_else(|| label.clone());
    rsx! {
        button {
            r#type: "button",
            class: "{class_str}",
            aria_label: "{label}",
            title: "{tooltip}",
            aria_pressed: pressed,
            disabled: disabled,
            onkeydown: stop_space_pan,
            onclick: move |evt| {
                if let Some(mut ctx) = try_use_context::<ToolDockContext>() {
                    ctx.close_menu();
                }
                onclick.call(evt);
            },
            {icon.render()}
            span { class: "dock-label", "{label}" }
        }
    }
}

/// Flyout menu slot inside a [`ToolDock`].
#[component]
pub fn DockMenu(
    id: &'static str,
    label: String,
    #[props(default)] aria_label: Option<String>,
    icon: DockIcon,
    #[props(default)] icon_only: bool,
    children: Element,
) -> Element {
    let mut ctx = use_context::<ToolDockContext>();
    let is_open = (ctx.open_menu)() == Some(id);
    let menu_aria = aria_label.unwrap_or_else(|| label.clone());

    rsx! {
        DropdownMenu { class: "dock-select", open: Some(is_open),
            on_open_change: move |open| ctx.set_menu_open(id, open),
            DropdownMenuTrigger {
                class: if icon_only { "dock-menu-btn dock-menu-icon-only" } else { "dock-menu-btn" },
                "data-dock-menu": id,
                aria_label: "{menu_aria}",
                title: "{label}",
                {dock_menu_label(icon, &label, icon_only)}
            }
            DropdownMenuContent {
                class: "dock-flyout",
                "data-dock-flyout": id,
                aria_label: "{menu_aria}",
                {children}
            }
        }
    }
}

/// Dock flyout for a form or other interactive content.
#[component]
pub fn DockPopover(
    id: &'static str,
    label: &'static str,
    icon: DockIcon,
    children: Element,
) -> Element {
    let mut ctx = use_context::<ToolDockContext>();
    rsx! {
        Popover { class: "dock-select", is_modal: false, open: Some((ctx.open_menu)() == Some(id)),
            on_open_change: move |open| ctx.set_menu_open(id, open),
            PopoverTrigger { class: "dock-menu-btn", "data-dock-menu": id, aria_label: label, title: label,
                {dock_menu_label(icon, label, false)}
            }
            PopoverContent { class: "dock-flyout dock-form", "data-dock-flyout": id,
                {children}
            }
        }
    }
}

fn dock_menu_label(icon: DockIcon, label: &str, icon_only: bool) -> Element {
    rsx! {
        {icon.render()}
        if !icon_only {
            span { class: "dock-label", "{label}" }
        }
        svg {
            class: "dock-caret",
            view_box: "0 0 5 5",
            "aria-hidden": "true",
            path { d: "M5 0V5H0Z", fill: "currentColor" }
        }
    }
}

/// Menu item inside a [`DockMenu`] flyout.
#[component]
pub fn DockMenuItem(
    label: String,
    #[props(default)] checked: Option<bool>,
    #[props(default)] icon: Option<DockIcon>,
    #[props(default)] swatch_style: Option<String>,
    #[props(default)] keep_open: bool,
    #[props(default)] disabled: bool,
    #[props(default)] title: Option<&'static str>,
    onclick: EventHandler<()>,
) -> Element {
    let role = match (checked, keep_open) {
        (Some(_), true) => "menuitemcheckbox",
        (Some(_), false) => "menuitemradio",
        (None, _) => "menuitem",
    };
    rsx! {
        DropdownMenuItemView {
            role: role,
            aria_checked: checked.map(|v| if v { "true" } else { "false" }),
            disabled: disabled,
            title,
            keep_open,
            on_activate: onclick,
            if let Some(icon) = icon {
                {icon.render()}
            }
            if let Some(style) = swatch_style {
                span { class: "tool-swatch", "aria-hidden": "true", style: "{style}" }
            }
            span { class: "grow", "{label}" }
            if checked == Some(true) {
                span { class: "dock-check",
                    {DockIcon::Check.render()}
                }
            }
        }
    }
}

/// Floating edge-docked toolbar shared by every workspace.
#[component]
pub fn ToolDock(
    #[props(default = "Workspace tools")] aria_label: &'static str,
    #[props(default)] compact_labels: bool,
    children: Element,
) -> Element {
    let open_menu = use_signal(|| None::<&'static str>);
    let edge = use_signal(load_dock_edge);
    let mut ctx = use_context_provider(|| ToolDockContext { open_menu, edge });

    // Floating position while a grip drag is in flight; cleared on drop when
    // the pointer snaps the dock to its nearest stage edge.
    // Natively the grip only cycles edges, so these are never mutated there.
    #[allow(unused_mut)]
    let mut drag_pos = use_signal(|| None::<(f64, f64)>);
    // Grab offset (pointer minus dock origin) plus dock size captured at
    // pointer-down, so the dock never jumps when a drag starts.
    #[cfg(target_arch = "wasm32")]
    let mut drag_frame = use_signal(|| None::<(f64, f64, f64, f64)>);
    // Set once the pointer travels past a small threshold; a real drag must
    // not also cycle the edge on the click that follows pointer-up.
    #[allow(unused_mut)]
    let mut dragged = use_signal(|| false);

    #[cfg(target_arch = "wasm32")]
    let dock_element: Rc<RefCell<Option<crate::dom::Element>>> =
        use_hook(|| Rc::new(RefCell::new(None)));
    #[cfg(target_arch = "wasm32")]
    let dock_element_mounted = dock_element.clone();
    #[cfg(target_arch = "wasm32")]
    let drag_listeners: Rc<
        RefCell<Option<(crate::DomEventListener, crate::DomEventListener)>>,
    > = use_hook(|| Rc::new(RefCell::new(None)));
    #[cfg(target_arch = "wasm32")]
    {
        let drag_listeners = drag_listeners.clone();
        use_drop(move || {
            drag_listeners.borrow_mut().take();
        });
    }

    let current_edge = (ctx.edge)();
    let is_open = (ctx.open_menu)().is_some();
    let drag_position = drag_pos();
    let style =
        drag_position.map(|(x, y)| format!("--dock-drag-x: {x:.1}px; --dock-drag-y: {y:.1}px;"));

    rsx! {
        div {
            class: if is_open { "tool-dock is-open" } else { "tool-dock" },
            "data-edge": current_edge.as_str(),
            "data-compact-labels": compact_labels.then_some(""),
            "data-dock-dragging": drag_position.map(|_| ""),
            role: "group",
            aria_label: aria_label,
            style,
            onmounted: move |data| {
                #[cfg(target_arch = "wasm32")]
                if let Some(element) = crate::dom::mounted_element(&data) {
                    *dock_element_mounted.borrow_mut() = Some(element);
                }
                #[cfg(not(target_arch = "wasm32"))]
                let _ = data;
            },
            onkeydown: move |evt| {
                if evt.key() == Key::Escape && (ctx.open_menu)().is_some() {
                    evt.prevent_default();
                    evt.stop_propagation();
                    ctx.close_menu();
                }
            },
            div { class: "tool-dock-card",
                button {
                    r#type: "button",
                    class: "dock-grip",
                    "data-dock-grip": "",
                    aria_label: "Move toolbar",
                    title: "Drag to dock · Enter cycles edge",
                    onkeydown: move |evt| {
                        if evt.key() == Key::Enter || evt.key() == Key::Character(" ".into()) {
                            evt.prevent_default();
                            ctx.close_menu();
                            ctx.cycle_edge();
                            return;
                        }
                        stop_space_pan(evt);
                    },
                    onpointerdown: move |evt| {
                        evt.stop_propagation();
                        #[cfg(target_arch = "wasm32")]
                        {
                            use wasm_bindgen::JsCast;
                            evt.prevent_default();
                            ctx.close_menu();
                            let point = evt.client_coordinates();
                            let point = (point.x, point.y);
                            let rect = dock_element
                                .borrow()
                                .as_ref()
                                .and_then(crate::dom::client_rect);
                            let (origin_x, origin_y, width, height) =
                                rect.unwrap_or((point.0 - 120.0, point.1 - 20.0, 240.0, 40.0));
                            drag_frame.set(Some((
                                point.0 - origin_x,
                                point.1 - origin_y,
                                width,
                                height,
                            )));
                            drag_pos.set(Some((origin_x, origin_y)));
                            dragged.set(false);
                            let drag_listeners = drag_listeners.clone();
                            let drag_listeners_up = drag_listeners.clone();
                            let on_move = crate::dom::listen_window(
                                "pointermove",
                                false,
                                move |raw: web_sys::Event| {
                                    let pointer: &web_sys::PointerEvent =
                                        raw.unchecked_ref();
                                    let (off_x, off_y, _, _) =
                                        (*drag_frame.peek()).unwrap_or((0.0, 0.0, 0.0, 0.0));
                                    let x = pointer.client_x() as f64 - off_x;
                                    let y = pointer.client_y() as f64 - off_y;
                                    if let Some((start_x, start_y)) = *drag_pos.peek()
                                        && (x - start_x).abs() + (y - start_y).abs() > 4.0
                                    {
                                        dragged.set(true);
                                    }
                                    drag_pos.set(Some((x, y)));
                                },
                            );
                            let on_up = crate::dom::listen_window(
                                "pointerup",
                                false,
                                move |raw: web_sys::Event| {
                                    drag_listeners_up.borrow_mut().take();
                                    let pointer: &web_sys::PointerEvent =
                                        raw.unchecked_ref();
                                    let (_, _, width, height) =
                                        (*drag_frame.peek()).unwrap_or((0.0, 0.0, 240.0, 40.0));
                                    let (left, top) = (*drag_pos.peek()).unwrap_or((
                                        pointer.client_x() as f64,
                                        pointer.client_y() as f64,
                                    ));
                                    let (view_w, view_h) = web_sys::window()
                                        .and_then(|window| {
                                            window
                                                .inner_width()
                                                .ok()
                                                .zip(window.inner_height().ok())
                                        })
                                        .map_or((1024.0, 768.0), |(w, h)| {
                                            (
                                                w.as_f64().unwrap_or(1024.0),
                                                h.as_f64().unwrap_or(768.0),
                                            )
                                        });
                                    ctx.set_edge(DockEdge::nearest(
                                        left + width / 2.0,
                                        top + height / 2.0,
                                        view_w,
                                        view_h,
                                    ));
                                    drag_pos.set(None);
                                    drag_frame.set(None);
                                },
                            );
                            match on_move.zip(on_up) {
                                Some(listeners) => {
                                    *drag_listeners.borrow_mut() = Some(listeners);
                                }
                                None => {
                                    drag_pos.set(None);
                                    drag_frame.set(None);
                                }
                            }
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        let _ = evt;
                    },
                    onclick: move |evt| {
                        evt.stop_propagation();
                        // A real grip drag ends in a pointer click on the grip;
                        // swallow exactly that click so it does not also cycle
                        // the edge. Keyboard clicks always cycle.
                        let was_drag = dragged();
                        dragged.set(false);
                        if was_drag && crate::dom::mouse_click_from_pointer(&evt) {
                            return;
                        }
                        ctx.close_menu();
                        ctx.cycle_edge();
                    },
                    svg {
                        class: "dock-grip-icon",
                        view_box: "0 0 24 24",
                        "aria-hidden": "true",
                        circle { cx: "9", cy: "6", r: "1.3", fill: "currentColor", stroke: "none" }
                        circle { cx: "15", cy: "6", r: "1.3", fill: "currentColor", stroke: "none" }
                        circle { cx: "9", cy: "12", r: "1.3", fill: "currentColor", stroke: "none" }
                        circle { cx: "15", cy: "12", r: "1.3", fill: "currentColor", stroke: "none" }
                        circle { cx: "9", cy: "18", r: "1.3", fill: "currentColor", stroke: "none" }
                        circle { cx: "15", cy: "18", r: "1.3", fill: "currentColor", stroke: "none" }
                    }
                }
                DockDivider {}
                {children}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_edge_cycle_and_storage_roundtrip() {
        assert_eq!(DockEdge::Bottom.next(), DockEdge::Left);
        assert_eq!(DockEdge::Left.next(), DockEdge::Top);
        assert_eq!(DockEdge::Top.next(), DockEdge::Right);
        assert_eq!(DockEdge::Right.next(), DockEdge::Bottom);
        for edge in [
            DockEdge::Bottom,
            DockEdge::Left,
            DockEdge::Top,
            DockEdge::Right,
        ] {
            assert_eq!(DockEdge::from_storage(edge.as_str()), edge);
        }
        assert_eq!(DockEdge::from_storage("unknown"), DockEdge::Bottom);
    }

    #[test]
    fn dock_edge_nearest_picks_closest_stage_side() {
        assert_eq!(
            DockEdge::nearest(500.0, 580.0, 1000.0, 600.0),
            DockEdge::Bottom
        );
        assert_eq!(
            DockEdge::nearest(30.0, 300.0, 1000.0, 600.0),
            DockEdge::Left
        );
        assert_eq!(DockEdge::nearest(500.0, 20.0, 1000.0, 600.0), DockEdge::Top);
        assert_eq!(
            DockEdge::nearest(970.0, 300.0, 1000.0, 600.0),
            DockEdge::Right
        );
    }
}
