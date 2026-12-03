//! The board-outline (non-perimeter) section of the outline Inspector.
use super::super::overlays::OutlineDimension;
use super::super::state::{OutlineInspectorData, OutlineSession};
use super::vec2_fields::vec2_fields;
use crate::outline_settings::OutlineEdit;
use boardstudio_model::model::{
    Contour, CornerStyle, Operation, OutlineControlPoint, OutlineFeature, Side, Vec2,
    polygon_signed_area,
};
use boardstudio_web_layout_core::outline::{
    OutlineActionKind, OutlineDrawTool, OutlineVersionOwnership, PerimeterAnchor,
    attach_connection_point, connection_point_world, move_connection_point,
};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertDescription, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
use boardstudio_web_ui_shared::ui::checkbox::{Checkbox, CheckboxState};
use boardstudio_web_ui_shared::ui::field::FieldError;
use boardstudio_web_ui_shared::ui::label::Label;
use boardstudio_web_ui_shared::ui::toggle_group::{ToggleGroup, ToggleItem};
use dioxus::prelude::*;

mod connections;
mod drawing;
mod features;
mod settings;
mod versions;

/// Build an `on_commit` closure that maps the committed value to one outline
/// settings edit directly through the outline session.
pub(super) fn commit_setting<T>(
    session: OutlineSession,
    edit: impl Fn(T) -> OutlineEdit,
) -> impl Fn(T) {
    move |value| session.update(edit(value))
}

/// Build an `on_commit` closure that rewrites one saved feature: the committed
/// value mutates a copy of `before`, then the before/after pair is submitted.
pub(super) fn commit_feature_edit(
    session: OutlineSession,
    before: OutlineFeature,
    version_id: Option<String>,
    mutate: impl Fn(&mut OutlineFeature, f64),
) -> impl Fn(f64) {
    move |value| {
        let mut after = before.clone();
        mutate(&mut after, value);
        session.dispatch(OutlineActionKind::SetFeature {
            version_id: version_id.clone(),
            before: before.clone(),
            after,
        });
    }
}

pub(super) struct BoardInspectorView {
    pub(super) outline: OutlineInspectorData,
    pub(super) draft_serial: Signal<u64>,
    pub(super) active_selection: Memo<Option<String>>,
    pub(super) corner_selection: Memo<Option<String>>,
    pub(super) point_attachment: Memo<Option<String>>,
}

pub(super) fn board_outline_inspector(view: BoardInspectorView) -> Element {
    let outline = &view.outline;
    let session = &outline.session;
    let versions = &outline.versions;
    let geometry = &outline.geometry;
    let contour_view = contour_preview(&geometry.contours);
    let mut perimeter_open = session.ui.editing_points;
    let mut canvas_ui = session.ui.canvas_ui;
    let enabled = session.enabled;
    let active_choice = versions
        .versions
        .iter()
        .find(|item| Some(&item.id) == versions.active_version_id.as_ref());
    let active_ownership =
        active_choice.map_or(OutlineVersionOwnership::Generated, |item| item.ownership);
    let copy_session = session.clone();
    let freeze_session = session.clone();
    let refine_session = session.clone();
    let delete_session = session.clone();
    let can_freeze = versions.has_linked_active_version();
    let can_refine = versions.has_generated && versions.active_version_id.is_none();
    let delete_version_id = versions.active_version_id.clone();
    rsx! {
        section { class: "border-b border-border px-4 py-3.5 [&>p]:my-2 [&>p]:text-muted-foreground", "aria-label": "Board outline",
        onkeydown: crate::objects::stop_space_pan,
            div { class: "flex items-center justify-between gap-2",
                h2 { class: "m-0 text-[16px]! font-semibold!", "Board outline" }
                span { class: "text-muted-foreground text-xs", "{session.board_name}" }
            }
            p { "{ownership_summary(active_ownership)}" }
            p { "{geometry.contours.len()} accepted contours" }
            if let Some((view_box, paths)) = contour_view {
                svg {
                    class: "my-3 block h-[150px] w-full border border-border bg-canvas",
                    role: "img",
                    "aria-label": "Accepted active board outline",
                    view_box: "{view_box}",
                    g { transform: "scale(1,-1)",
                        for (index, (points, hole)) in paths.iter().enumerate() {
                            polygon {
                                key: "outline-preview-{index}",
                                class: if *hole { "fill-canvas stroke-destructive stroke-[0.3] [stroke-dasharray:0.8_0.55]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
                                points: "{points}",
                            }
                        }
                    }
                }
            }
            div { class: "grid gap-3 mt-3 text-foreground",
                {versions::version_controls(&view, active_choice, active_ownership)}
                {settings::outline_settings(&view, active_ownership)}
            }
            if geometry.perimeter.as_ref().is_some_and(|perimeter| perimeter.points.len() >= 3) {
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled,
    onclick: move |_| {
                canvas_ui.write().selected_point = 0;
                perimeter_open.set(true);
            },

                    "Edit perimeter points"

                 }
            }
            section {
                class: "mt-4 grid gap-2 border-t border-border pt-3 [&_h3]:m-0 [&_h3]:text-xs [&>p]:m-0 [&>p]:text-xs [&>p]:text-muted-foreground",
                "aria-label": "Manual geometry",
                h3 { "Manual geometry" }
                {features::manual_features(session, versions, geometry)}
                {connections::connection_controls(&view)}
                {drawing::drawing_controls(&view)}
            }
            div { class: "mt-3 flex flex-wrap gap-2 [&_button]:min-h-9",
                Button {
                    variant: ButtonVariant::Secondary,
                    button_type: "button",
                    disabled: !session.enabled,
                    onclick: move |_| copy_session.dispatch(OutlineActionKind::Copy),
                    "Copy outline"
                }
                if can_freeze {
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        disabled: !session.enabled,
                        onclick: {
                            let version_id = versions.active_version_id.clone().unwrap_or_default();
                            move |_| freeze_session.dispatch(OutlineActionKind::Freeze { version_id: version_id.clone() })
                        },

                        "Freeze into an edited copy"

                    }
                }
                if can_refine {
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        disabled: !session.enabled,
                        onclick: move |_| refine_session.dispatch(OutlineActionKind::Refine),

                        "Refine outline"

                    }
                }
                if let Some(version_id) = delete_version_id {
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        disabled: !session.enabled,
                        onclick: move |_| delete_session.dispatch(OutlineActionKind::Delete { version_id: version_id.clone() }),
                        "Delete outline"
                    }
                }
            }
            if let Some(message) = session
                .feedback
                .as_ref()
                .and_then(|feedback| feedback.message.as_ref())
            {
                Alert { variant: AlertVariant::Destructive,AlertDescription {  "Outline change failed: {message}"  } }
            }
        }
    }
}

fn contour_preview(contours: &[Contour]) -> Option<(String, Vec<(String, bool)>)> {
    let mut points = contours.iter().flat_map(|contour| &contour.points);
    let first = points.next()?;
    let (min_x, max_x, min_y, max_y) = points.fold(
        (first.x, first.x, first.y, first.y),
        |(min_x, max_x, min_y, max_y), point| {
            (
                min_x.min(point.x),
                max_x.max(point.x),
                min_y.min(point.y),
                max_y.max(point.y),
            )
        },
    );
    let width = (max_x - min_x).max(1.0);
    let height = (max_y - min_y).max(1.0);
    let padding = width.max(height) * 0.08;
    let view_box = format!(
        "{} {} {} {}",
        min_x - padding,
        -(max_y + padding),
        width + padding * 2.0,
        height + padding * 2.0,
    );
    let paths = contours
        .iter()
        .map(|contour| {
            (
                boardstudio_web_ui_shared::svg_points::polygon_points(&contour.points),
                contour.hole,
            )
        })
        .collect();
    Some((view_box, paths))
}

/// The Inspector's one-line ownership summary for the selected outline.
fn ownership_summary(ownership: OutlineVersionOwnership) -> &'static str {
    match ownership {
        OutlineVersionOwnership::Generated => {
            "Generated follows your keycaps and included components."
        }
        OutlineVersionOwnership::Linked => {
            "Linked refinement: it follows the board's current components and its settings stay editable. Freeze makes a separate edited copy and keeps this link."
        }
        OutlineVersionOwnership::Edited => {
            "Edited outline: an authored, fixed copy. Its geometry stays put when components move."
        }
    }
}
