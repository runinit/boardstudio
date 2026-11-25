//! Shared 2D coordinates, grid status and camera actions.
use boardstudio_web_ui_shared::ui::{
    badge::{Badge, BadgeVariant},
    button::{Button, ButtonVariant},
    toolbar::{Toolbar, ToolbarButton},
};
use dioxus::prelude::*;

#[component]
pub(in crate::presentation) fn CanvasStatusFooter(
    active_part_position: Option<boardstudio_core::model::Vec2>,
    board_available: bool,
    selection_available: bool,
    zoom_percent: f64,
    findings_count: Option<usize>,
    on_fit_board: EventHandler<()>,
    on_fit_selection: EventHandler<()>,
    on_zoom_out: EventHandler<()>,
    on_zoom_in: EventHandler<()>,
) -> Element {
    let (x, y) = active_part_position.map_or((0.0, 0.0), |p| (p.x, p.y));
    rsx! {
        div { class: "shell-coordinates", aria_label: "Selected part coordinates",
            span { "mm" } span { "X " b { "{x:.2}" } } span { "Y " b { "{y:.2}" } }
        }
        Toolbar { class: "shell-camera-toolbar", aria_label: "Canvas view controls",
            ToolbarButton { index: 0usize, disabled: !board_available, aria_label: "Fit board", on_click: move |_| on_fit_board.call(()), "Fit board" }
            ToolbarButton { index: 1usize, disabled: !selection_available, on_click: move |_| on_fit_selection.call(()), "Fit selection" }
            ToolbarButton { index: 2usize, aria_label: "Zoom out", on_click: move |_| on_zoom_out.call(()), "−" }
            span { class: "shell-zoom-label", "{zoom_percent:.0}%" }
            ToolbarButton { index: 3usize, aria_label: "Zoom in", on_click: move |_| on_zoom_in.call(()), "+" }
        }
        if let Some(count) = findings_count { FindingsButton { count } }
    }
}

#[component]
pub(super) fn FindingsButton(count: usize) -> Element {
    let findings = try_use_context::<super::FindingNavigator>();
    rsx! {
        Button { id: "m1-layout-findings-trigger", class: "ml-auto", variant: ButtonVariant::Ghost, aria_label: "Layout findings: {count}",
            button_type: "button",
            onkeydown: boardstudio_web_ui_shared::keyboard::stop_space_pan,
            onclick: move |_| {
                if let Some(findings) = findings.as_ref() {
                    findings.toggle_layout_findings();
                }
            },
            "Layout findings: " Badge { variant: BadgeVariant::Warning, "{count}" }
        }
    }
}
