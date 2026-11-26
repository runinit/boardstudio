//! Shared 2D coordinates, camera controls, and findings trigger for workspace status footers.
use crate::canvas_surface::CameraActions;
use crate::findings_inspector::FindingNavigator;
use crate::ui::{
    badge::{Badge, BadgeVariant},
    button::{Button, ButtonVariant},
    toolbar::{Toolbar, ToolbarButton},
};
use boardstudio_application::ReadModel;
use boardstudio_model::model::Vec2;
use dioxus::prelude::*;

#[derive(Clone, Copy)]
pub struct StatusFooter {
    pub count: usize,
    pub part_position: Option<Vec2>,
}

#[component]
pub fn ZoomReadout(scale_ratio: f64, fallback_percent: f64) -> Element {
    let percent = boardstudio_web_ui_model::try_use_app_store().map_or(fallback_percent, |store| {
        store.camera.read().zoom * scale_ratio * 100.0
    });
    rsx! {
        span { class: "shell-zoom-label", "{percent:.0}%" }
    }
}

impl StatusFooter {
    pub fn controls(
        &self,
        selection_available: bool,
        zoom_percent: f64,
        zoom_scale_ratio: f64,
        model: &ReadModel,
        actions: CameraActions,
    ) -> Element {
        rsx! {
            CanvasStatusFooter {
                active_part_position: self.part_position,
                board_available: true,
                selection_available,
                zoom_percent,
                zoom_scale_ratio,
                findings_count: Some(self.count),
                on_fit_board: actions.fit_board,
                on_fit_selection: actions.fit_selection,
                on_zoom_out: actions.zoom_out,
                on_zoom_in: actions.zoom_in,
            }
            if let Some(guide) = model.snap_guide.as_ref() {
                span { class: "ml-auto max-w-[min(35vw,340px)] truncate", role: "status", "{guide.label}" }
            }
        }
    }

    pub fn summary(&self, zoom: f64) -> Element {
        rsx! {
            ZoomReadout { scale_ratio: 1.0, fallback_percent: zoom * 100.0 }
            FindingsButton { count: self.count }
        }
    }
}

#[component]
pub fn CanvasStatusFooter(
    active_part_position: Option<Vec2>,
    board_available: bool,
    selection_available: bool,
    zoom_percent: f64,
    #[props(default = 1.0)] zoom_scale_ratio: f64,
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
            ToolbarButton { index: 1usize, disabled: !selection_available, aria_label: "Fit selection", on_click: move |_| on_fit_selection.call(()), "Fit selection" }
            ToolbarButton { index: 2usize, aria_label: "Zoom out", on_click: move |_| on_zoom_out.call(()), "−" }
            ZoomReadout { scale_ratio: zoom_scale_ratio, fallback_percent: zoom_percent }
            ToolbarButton { index: 3usize, aria_label: "Zoom in", on_click: move |_| on_zoom_in.call(()), "+" }
        }
        if let Some(count) = findings_count { FindingsButton { count } }
    }
}

#[component]
pub fn FindingsButton(count: usize) -> Element {
    let findings = try_use_context::<FindingNavigator>();
    rsx! {
        Button { id: "m1-layout-findings-trigger", class: "ml-auto", variant: ButtonVariant::Ghost, aria_label: "Layout findings: {count}",
            button_type: "button",
            onkeydown: crate::keyboard::stop_space_pan,
            onclick: move |_| {
                if let Some(nav) = &findings {
                    nav.toggle_layout_findings();
                }
            },
            "Layout findings: " Badge { variant: BadgeVariant::Warning, "{count}" }
        }
    }
}
