//! 2D PCB overlay for the reviewed Case mounting-hole preview.
use crate::pcb_wiring::{MountPreviewSlot, use_mount_preview_slot};
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_core_mechanical_base::mechanical::clearance::PcbMountHoleStatus;
use dioxus::prelude::*;

/// Solid rings for holes already in place, dashed rings for holes Apply adds
/// or re-drills, crosses for stale holes Apply removes, and dotted envelope
/// rings for Case-only outboard closures. Drawn only while the preview still
/// describes this scope's accepted snapshot.
#[component]
pub(super) fn PcbMountHoleOverlay(scope: Scope, token: SnapshotToken) -> Element {
    let MountPreviewSlot(slot) = use_mount_preview_slot();
    let Some(preview) = slot().filter(|preview| preview.is_current(&scope, token)) else {
        return rsx! {};
    };
    let review = preview.review;
    rsx! {
        g { "data-layer": "Case.MountPreview", class: "pointer-events-none", "aria-hidden": "true",
            for (index, hole) in review.holes.iter().enumerate() {
                circle {
                    key: "mount-preview-{index}",
                    cx: "{hole.at.x}",
                    cy: "{hole.at.y}",
                    r: "{hole.drill_diameter / 2.0}",
                    "data-status": match hole.status {
                        PcbMountHoleStatus::Present => "present",
                        PcbMountHoleStatus::DrillMismatch => "drill-mismatch",
                        PcbMountHoleStatus::Missing => "missing",
                    },
                    class: if hole.status == PcbMountHoleStatus::Present {
                        "fill-none stroke-primary stroke-[0.25]"
                    } else {
                        "fill-none stroke-warning stroke-[0.3] [stroke-dasharray:0.8_0.5]"
                    },
                }
            }
            for (index, at) in review.stale.iter().enumerate() {
                path {
                    key: "mount-stale-{index}",
                    d: "M {at.x - 1.0} {at.y - 1.0} L {at.x + 1.0} {at.y + 1.0} M {at.x - 1.0} {at.y + 1.0} L {at.x + 1.0} {at.y - 1.0}",
                    "data-status": "stale",
                    class: "fill-none stroke-destructive stroke-[0.3]",
                }
            }
            for closure in review.case_only_closures() {
                circle {
                    key: "mount-case-only-{closure.mount_id}",
                    cx: "{closure.at.x}",
                    cy: "{closure.at.y}",
                    r: "{closure.envelope_diameter / 2.0}",
                    "data-status": "case-only",
                    class: "fill-none stroke-muted-foreground stroke-[0.25] [stroke-dasharray:0.3_0.4]",
                }
            }
        }
    }
}
