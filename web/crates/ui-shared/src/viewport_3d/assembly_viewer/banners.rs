use crate::keyboard::stop_space_pan;
use crate::svg_points::polygon_points;
use crate::ui::{
    alert::{Alert, AlertDescription, AlertVariant},
    button::{Button, ButtonVariant},
    callout::{Callout, CalloutVariant},
    spinner::Spinner,
};
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::FindingMarker;
use boardstudio_web_ui_model::{
    Workspace,
    finding_navigation::{FocusedFinding, is_current_finding},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[component]
pub fn FocusedFindingMarker(
    workspace: Workspace,
    scope: Option<Scope>,
    token: Option<SnapshotToken>,
    revision: Option<u64>,
    active_board_id: String,
    finding: Option<FocusedFinding>,
    markers: Rc<[FindingMarker]>,
) -> Element {
    let marker = finding.as_ref().and_then(|f| {
        is_current_finding(
            f,
            workspace,
            scope.as_ref(),
            token,
            revision,
            &active_board_id,
        )
        .then(|| {
            markers
                .iter()
                .find(|m| m.finding_id == f.finding_id && m.board_id == f.scope.board_id)
        })
        .flatten()
    });
    if let Some(marker) = marker {
        rsx! {
            g { class: "wb-outline-finding is-focused", "data-finding-id": "{marker.finding_id}",
                for (i, c) in marker.contours.iter().enumerate() {
                    polygon { key: "focused-finding-contour-{i}", points: polygon_points(&c.points) }
                }
            }
        }
    } else {
        rsx! {}
    }
}

pub(super) fn keycap_status(
    blocker: Option<String>,
    pending: bool,
    error: Option<String>,
    on_retry: EventHandler,
) -> Element {
    rsx! {
        if let Some(blocker) = blocker {
            div { role: "status", class: "m-0 px-3 py-2", Callout { variant: CalloutVariant::Warning, "{blocker}" } }
        } else if pending {
            div { role: "status", class: "m-0 px-3 py-2",
                Callout { variant: CalloutVariant::Info, Spinner {} "Generating keycap CAD…" }
            }
        }
        if let Some(error) = error {
            Alert { class: "m-0 px-3 py-2", variant: AlertVariant::Destructive,
                AlertDescription { "Keycap preview failed: {error}" }
            }
            Button {
                variant: ButtonVariant::Secondary,
                button_type: "button",
                onkeydown: stop_space_pan,
                onclick: move |_| on_retry.call(()),
                "Retry keycaps"
            }
        }
    }
}

pub(super) fn render_empty_assembly_state(
    error_banner: Option<Element>,
    keycap_status: Element,
    preview_pending: bool,
    has_request: bool,
) -> Element {
    rsx! {
        div { class: "viewport-3d-host",
            div { class: "viewport-3d-banners",
                if let Some(banner) = error_banner {
                    {banner}
                } else {
                    div { role: "status", class: "m-0 px-3 py-2",
                        Callout { variant: CalloutVariant::Info,
                            if preview_pending || has_request { Spinner {} }
                            if has_request {
                                "Preparing canonical board preview…"
                            } else {
                                "Open a project and select a board to view its assembly."
                            }
                        }
                    }
                }
                {keycap_status}
            }
        }
    }
}
