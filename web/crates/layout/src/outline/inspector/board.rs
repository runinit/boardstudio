//! The board-outline (non-perimeter) section of the outline Inspector.
use super::super::OutlineActionKind;
use super::vec2_fields::vec2_fields;
use super::*;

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
