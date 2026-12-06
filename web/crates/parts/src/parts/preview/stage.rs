//! Preview chrome: the local 2D/3D toggle, the 3D sample pane body, and the dock-driven stage panes.
use super::*;

/// The embedded preview's own 2D/3D toggle; switching to 2D retires the 3D lease.
pub(super) fn view_controls(
    view_mode: PreviewViewMode,
    lease_slot: Rc<crate::parts_preview::PartsPreviewLeaseSlot>,
) -> Element {
    rsx! {
        ToggleGroup {
            aria_label: "Part preview view", horizontal: true,
            pressed: Some([usize::from(view_mode.show_3d())].into_iter().collect()),
            on_pressed_change: move |next: std::collections::HashSet<usize>| {
                if next.contains(&0) {
                    view_mode.set.call(PartsViewMode::Footprint2D);
                    lease_slot.invalidate();
                } else if next.contains(&1) { view_mode.set.call(PartsViewMode::Model3D); }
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
}

/// The 3D pane body: preparation/failure status or the isolated sample viewer.
pub(super) fn sample_content(
    recipe_pending: bool,
    matching_sample: Option<Result<Rc<crate::parts_preview::PartsPreviewSnapshot>, String>>,
    view_controls: &Element,
) -> Element {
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
}

/// Dock-driven stage layout: heading row, then the Footprint and 3D model panes the dock mode shows.
pub(super) fn dock_stage(
    heading: &str,
    header_action: Option<Element>,
    dims: FootprintDimensions,
    mode: PartsViewMode,
    content_2d: Option<Element>,
    content_3d: Option<Element>,
    sample_ready: bool,
) -> Element {
    let has_dims = dims.cutout.is_some() || dims.courtyard.is_some() || dims.plate_gap.is_some();
    let grid_pattern_id = format!("parts-drafting-grid-{}", dioxus::core::current_scope_id().0);
    rsx! {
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
    }
}
