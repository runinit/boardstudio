//! The board-outline (non-perimeter) section of the outline Inspector.
use super::super::overlays::OutlineDimension;
use super::super::state::{OutlineInspectorData, OutlineSession};
use super::return_to_board;
use super::vec2_fields::vec2_fields;
use crate::outline_settings::OutlineEdit;
use boardstudio_model::model::{
    Contour, CornerStyle, Operation, OutlineCleanupStyle, OutlineControlPoint, OutlineFeature,
    OutlineGapJoin, Side, Vec2, polygon_signed_area,
};
use boardstudio_web_layout_core::outline::{
    OutlineActionKind, OutlineDrawTool, OutlineVersionOwnership, PerimeterAnchor,
    attach_connection_point, connection_point_world, move_connection_point,
};
use boardstudio_web_ui_shared::inspector_fields::CheckboxField;
use boardstudio_web_ui_shared::inspector_primitives::{
    ChoiceRow, ChoiceStyle, ItemCard, PanelAccordion, PanelSection, StatusBadgeTone, SubSection,
};
use boardstudio_web_ui_shared::ui::alert::{Alert, AlertDescription, AlertVariant};
use boardstudio_web_ui_shared::ui::button::{Button, ButtonVariant};
use boardstudio_web_ui_shared::ui::callout::{Callout, CalloutVariant};
use boardstudio_web_ui_shared::ui::checkbox::CheckboxState;
use boardstudio_web_ui_shared::ui::field::FieldError;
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
    pub(super) point_attachment: Memo<Option<String>>,
}

pub(super) fn board_outline_inspector(view: BoardInspectorView) -> Element {
    let outline = &view.outline;
    let session = &outline.session;
    let versions = &outline.versions;
    let geometry = &outline.geometry;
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
    let show_advanced_cleanup = versions.has_generated || versions.active_version_id.is_some();
    let gap_repair = settings::outline_gap_repair(&view);
    let gap_count = outline.settings.gaps.len();
    rsx! {
        div {
            class: "grid min-w-0",
            PanelSection {
                title: "Board outline".to_owned(),
                aria_label: "Board outline".to_owned(),
                badge: session.board_name.clone(),
                badge_tone: StatusBadgeTone::Neutral,
                div { class: "flex items-center justify-between gap-2",
                    p { class: "od-hint m-0",
                        "{ownership_summary(active_ownership)} · {geometry.contours.len()} accepted contours"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        class: "flex-none",
                        onclick: {
                            let selected_context = session.selected_context;
                            let scope = session.scope.clone();
                            let board_id = session.board_id.clone();
                            move |_| return_to_board(selected_context, &scope, &board_id)
                        },
                        "Done"
                    }
                }
                OutlineContourPreview { contours: geometry.contours.clone() }
                div { class: "grid min-w-0 gap-2.5",
                    {versions::version_controls(&view, active_choice, active_ownership)}
                    {settings::outline_primary_settings(&view, active_ownership)}
                }
                div { class: "flex flex-wrap gap-1.5",
                    if geometry.perimeter.as_ref().is_some_and(|perimeter| perimeter.points.len() >= 3) {
                        Button {
                            variant: ButtonVariant::Secondary,
                            button_type: "button",
                            disabled: !enabled,
                            onclick: move |_| {
                                canvas_ui.write().selected_point = 0;
                                perimeter_open.set(true);
                            },
                            "Edit perimeter points"
                        }
                    }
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
                    Alert { variant: AlertVariant::Destructive, AlertDescription { "Outline change failed: {message}" } }
                }
            }
            if let Some(gap_repair) = gap_repair {
                PanelAccordion {
                    title: "Gap repair".to_owned(),
                    aria_label: "Gap repair".to_owned(),
                    badge: format!("{gap_count}"),
                    badge_tone: StatusBadgeTone::Warn,
                    default_open: false,
                    {gap_repair}
                }
            }
            PanelAccordion {
                title: "Manual geometry".to_owned(),
                aria_label: "Manual geometry".to_owned(),
                default_open: false,
                div { class: "grid min-w-0 gap-2.5",
                    {features::manual_features(session, versions, geometry)}
                    {connections::connection_controls(&view)}
                    {drawing::drawing_controls(&view)}
                }
            }
            if show_advanced_cleanup {
                PanelAccordion {
                    title: "Advanced cleanup and clearance".to_owned(),
                    aria_label: "Advanced cleanup and clearance".to_owned(),
                    default_open: false,
                    {settings::outline_cleanup_settings(&view, active_ownership)}
                }
            }
        }
    }
}

/// Shared compact SVG preview of accepted board outline contours.
#[component]
pub(crate) fn OutlineContourPreview(contours: Vec<Contour>) -> Element {
    let Some((view_box, paths)) = contour_preview(&contours) else {
        return rsx! {};
    };
    rsx! {
        svg {
            class: "block h-[150px] w-full rounded-md border border-border bg-canvas",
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
}

fn contour_preview(contours: &[Contour]) -> Option<(String, Vec<(String, bool)>)> {
    let mut bounds = boardstudio_web_ui_model::bounds::Bounds2::default();
    for point in contours.iter().flat_map(|contour| &contour.points) {
        bounds.include_point(*point);
    }
    let (min_x, max_x, min_y, max_y) = bounds.into_tuple()?;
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
