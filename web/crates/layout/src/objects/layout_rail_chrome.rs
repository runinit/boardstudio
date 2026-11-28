//! The value popup and commit toast chrome shared by the rail overlays: view-only SVG panels.
use crate::matrix_transform_operation::handle_rail;
use boardstudio_web_ui_model::transform_feedback::FeedbackState;
use dioxus::prelude::*;

/// estimated screen-px width of one chrome text line.
pub(super) fn feedback_line_width(text: &str, size_px: f64) -> f64 {
    text.chars().count() as f64 * size_px * 0.58
}

/// Compact single-line value pill for resolved content, or `None` without
/// a position. `top_left` is world; `px` is world units per screen px.
pub(super) fn feedback_popup_panel(
    popup: &boardstudio_web_ui_model::transform_feedback::ValuePopup,
    follow: Option<(f64, f64)>,
    rail: Option<(f64, f64, f64, f64)>,
    px: f64,
) -> Option<Element> {
    let pad_x = 10.0;
    let gap = 7.0;
    let panel_h = 26.0;
    let name_w = feedback_line_width(&popup.name, 11.0);
    let value_w = feedback_line_width(&popup.value, 12.5);
    let delta_w = popup
        .delta
        .as_deref()
        .map_or(0.0, |delta| gap + feedback_line_width(delta, 11.5));
    let panel_w = pad_x * 2.0 + name_w + gap + value_w + delta_w;
    // A following drag anchors its own top-left; a hover or focus sits cleanly
    // above the rail (`scale(px, -px)` draws downward from `panel_y`, so add
    // `panel_h` to place the pill's bottom edge above `y + h`).
    let top_left: Option<(f64, f64)> = follow.or_else(|| {
        rail.map(|(x, y, w, h)| {
            (
                x + w / 2.0 - panel_w * px / 2.0,
                y + h + (panel_h + 8.0) * px,
            )
        })
    });
    let (panel_x, panel_y) = top_left?;
    let name = popup.name.clone();
    let value = popup.value.clone();
    let delta = popup.delta.clone();
    let value_x = pad_x + name_w + gap;
    let delta_x = value_x + value_w + gap;
    Some(rsx! {
        g {
            "data-feedback-popup": "true", class: "fill-foreground",
            transform: "translate({panel_x} {panel_y}) scale({px} {-px})",
            style: "pointer-events:none",
            "aria-hidden": "true",
            {chrome_panel_rect(panel_w, panel_h, "0 2px 6px rgb(24 35 49 / 16%)")}
            text {
                x: "{pad_x}",
                y: "16.5",
                style: "font-size:11px;fill:var(--muted-foreground)",
                "{name}"
            }
            text {
                x: "{value_x}",
                y: "17",
                style: "font-size:12.5px;fill:inherit;font-family:var(--theme-font-sans);font-variant-numeric:tabular-nums;font-weight:600",
                "{value}"
            }
            if let Some(delta) = delta {
                text {
                    x: "{delta_x}",
                    y: "16.5",
                    style: "font-size:11.5px;fill:var(--primary)",
                    "{delta}"
                }
            }
        }
    })
}

/// the value popup (when `show_popup`) docked above `rail` or following the drag
/// at `follow`, then the commit toast at the top centre of the canvas `view` (x, y, width).
/// Both are view-only: `pointer-events: none`, no tabindex, no document write.
pub(super) fn feedback_chrome(
    state: &FeedbackState,
    show_popup: bool,
    follow: Option<(f64, f64)>,
    rail: Option<&handle_rail::WorldRailLayout>,
    px: f64,
    (view_x, view_y, view_width): (f64, f64, f64),
) -> Element {
    let popup = state
        .popup
        .as_ref()
        .filter(|_| show_popup)
        .and_then(|popup| {
            feedback_popup_panel(
                popup,
                follow,
                rail.map(|layout| (layout.rail.x, layout.rail.y, layout.rail.w, layout.rail.h)),
                px,
            )
        });
    let toast = state
        .toast
        .as_ref()
        .map(|toast| feedback_toast_panel(toast, view_x, view_y, view_width, px));
    rsx! {
        {popup}
        {toast}
    }
}

/// The shared card rect for one view-only chrome panel, drawn in the caller's y-down px
/// group. The popup and toast share fill, border and corner; only the drop shadow differs.
pub(super) fn chrome_panel_rect(width_px: f64, height_px: f64, shadow: &str) -> Element {
    rsx! {
        rect {
            x: "0",
            y: "0",
            width: "{width_px}",
            height: "{height_px}",
            rx: "8",
            style: "fill:var(--card);stroke:var(--border-strong);stroke-width:1px;vector-effect:non-scaling-stroke;filter:drop-shadow({shadow})",
        }
    }
}

/// the commit toast panel at the top centre of the canvas view.
/// The value renders bold, the rest plain, inside one `role="status"` group
/// that never takes focus.
pub(super) fn feedback_toast_panel(
    toast: &boardstudio_web_ui_model::transform_feedback::CommitToast,
    view_x: f64,
    view_y: f64,
    view_width: f64,
    px: f64,
) -> Element {
    let width_px = feedback_line_width(&toast.text(), 12.5) + 24.0;
    let panel_x = view_x + view_width / 2.0 - width_px * px / 2.0;
    let panel_y = -view_y - 8.0 * px;
    let value = toast.value.clone();
    let rest = format!(" ({}) · 1 Undo step", toast.delta);
    rsx! {
        g {
            "data-feedback-toast": "true", class: "fill-foreground",
            role: "status",
            transform: "translate({panel_x} {panel_y}) scale({px} {-px})",
            style: "pointer-events:none",
            {chrome_panel_rect(width_px, 33.5, "0 6px 18px rgb(24 35 49 / 18%)")}
            text {
                x: "12",
                y: "20.5",
                style: "font-size:12.5px",
                tspan { style: "font-weight:700", "{value}" }
                tspan { "{rest}" }
            }
        }
    }
}

/// the rect plus left-aligned text rows of one view-only chrome
/// panel, drawn in a y-down px group the caller positions. Rows carry
/// (text, size px, fill, mono-600). Static panels only: reduced motion drops
/// travel, and there is no travel to drop.
pub(super) fn feedback_panel_contents(
    width_px: f64,
    rows: Vec<(String, f64, &'static str, bool)>,
) -> Element {
    let pad = 8.0;
    let height_px: f64 = rows.iter().map(|(_, size, _, _)| size * 1.4).sum::<f64>() + pad * 2.0;
    let mut baseline = pad;
    let placed: Vec<(String, f64, &'static str, String, f64)> = rows
        .into_iter()
        .map(|(text, size, fill, mono)| {
            baseline += size;
            let y = baseline;
            baseline += size * 0.4;
            let style = if mono {
                "font-family:var(--theme-font-sans);font-variant-numeric:tabular-nums;font-weight:600"
                    .to_owned()
            } else {
                String::new()
            };
            (text, size, fill, style, y)
        })
        .collect();
    rsx! {
        {chrome_panel_rect(width_px, height_px, "0 2px 4px rgb(24 35 49 / 12%)")}
        for (text, size, fill, style, y) in placed {
            text {
                x: "{pad}",
                y: "{y}",
                style: "font-size:{size}px;fill:{fill};{style}",
                "{text}"
            }
        }
    }
}

/// Left/top CSS coordinates, shelf direction, and maximum shelf width. Missing
/// placement keeps the entire rail hidden and inert.
pub(super) fn compute_handle_rail_placement(
    anchor: Option<(f64, f64)>,
    (width, height): (f64, f64),
    dock_clearance: f64,
    (base_width, rail_height): (f64, f64),
    shelf_width: f64,
) -> Option<(f64, f64, bool, f64)> {
    const MARGIN: f64 = 8.0;
    let (x, y) = anchor?;
    let max_top = height - dock_clearance - rail_height;
    if !(0.0..=width).contains(&x)
        || !(0.0..=height).contains(&y)
        || width < base_width + 2.0 * MARGIN
        || max_top < MARGIN
    {
        return None;
    }
    let right = (x - MARGIN).clamp(MARGIN, width - MARGIN - base_width);
    let left = (x + MARGIN).clamp(MARGIN + base_width, width - MARGIN);
    let right_room = width - MARGIN - right - base_width;
    let left_room = left - MARGIN - base_width;
    let opens_left = right_room < shelf_width && left_room > right_room;
    let top = (y - rail_height - MARGIN).clamp(MARGIN, max_top);
    let (edge, room) = if opens_left {
        (left, left_room)
    } else {
        (right, right_room)
    };
    Some((edge, top, opens_left, room))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_rail_stays_inside_stage_and_above_dock() {
        let place = |anchor| {
            compute_handle_rail_placement(anchor, (500.0, 300.0), 64.0, (70.0, 24.0), 90.0)
        };
        assert_eq!(
            place(Some((140.0, 80.0))),
            Some((132.0, 48.0, false, 290.0))
        );
        let (edge, top, opens_left, room) = place(Some((490.0, 298.0))).expect("visible anchor");
        assert!(opens_left);
        assert!(edge <= 492.0);
        assert!(room >= 90.0);
        assert_eq!(top + 24.0, 300.0 - 64.0);
        assert_eq!(place(Some((20.0, 0.0))).map(|(_, y, _, _)| y), Some(8.0));
        for anchor in [
            None,
            Some((-0.5, 20.0)),
            Some((500.5, 20.0)),
            Some((20.0, 300.5)),
        ] {
            assert!(place(anchor).is_none(), "{anchor:?}");
        }
    }
}
