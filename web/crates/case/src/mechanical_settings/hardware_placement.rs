//! Right-dock Hardware Placement review panel.
//!
//! [`HardwarePlacementPanel`] is stateless: it renders a [`HardwarePlacementView`] projected from
//! the scoped placement draft and reports every intent through callback props, so the single
//! draft owner (the scoped draft controller) stays the only writer.
use super::super::battery_section::BatterySectionCard;
use crate::battery_height_map_overlay::BatteryHeightMapLegend;
use crate::placement_types::{
    BatteryHeightMapLegendView, BatteryPlacementSummary, BatteryProposalState, PlacementBlockerRow,
    PlacementDiffSummary, PlacementHalf, PlacementStaleReason,
};
use boardstudio_core_mechanical::mechanical::change::MountCollection;
use boardstudio_core_mechanical::mechanical::live_interference::battery_section::BatteryVerticalSection;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    BATTERY_ITEM_ID, PlacementDraft, PlacementEvaluation, PlacementGeometry, PlacementItem,
};
use boardstudio_core_mechanical::mechanical::rules::{
    GASKET_SUPPORT_LENGTH_STEP_MM, MIN_GASKET_SUPPORT_LENGTH_MM,
};
use boardstudio_model::model::{MAX_COORDINATE_MM, Vec2};
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::inspector_fields::NumericField;
use boardstudio_web_ui_shared::inspector_primitives::{
    FindingCard, PanelSection, StatusBadgeTone, SubSection,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    badge::{Badge, BadgeSize, BadgeVariant},
    button::{Button, ButtonSize, ButtonVariant},
    callout::{Callout, CalloutVariant},
    icons,
};
use dioxus::prelude::*;
use std::rc::Rc;

pub(crate) const POSITION_X_ID: &str = "placement-position-x";
pub(crate) const SUGGEST_ID: &str = "placement-suggest-locations";
pub(crate) const RAIL_LENGTH_ID: &str = "placement-rail-length";
pub(crate) const GASKET_LENGTH_ID: &str = "placement-gasket-length";
pub(crate) const ERROR_BANNER_ID: &str = "placement-error-banner";
pub(crate) const KEYBOARD_HINT: &str = "Arrow keys: 0.1 mm · Shift+Arrow: 1 mm";
const FINE_STEP_MM: f64 = 0.1;
const COARSE_STEP_MM: f64 = 1.0;

/// Display kind of a draft item. A closure mount evaluated as a magnet pocket (the
/// discrete `Magnets` closure) reads as a magnet pocket rather than a screw.
pub(crate) fn item_kind(
    item: &PlacementItem,
    evaluation: Option<&PlacementEvaluation>,
) -> &'static str {
    match item {
        PlacementItem::Mount {
            collection: MountCollection::Closure,
            ..
        } if evaluation.is_some_and(|evaluation| {
            matches!(
                evaluation.geometry,
                Some(PlacementGeometry::MagnetPocket(_))
            )
        }) =>
        {
            "Magnet pocket"
        }
        PlacementItem::Mount {
            collection: MountCollection::Closure,
            ..
        } => "Closure screw",
        PlacementItem::Mount { .. } => "Suspension mount",
        PlacementItem::GasketSupport { .. } => "Gasket support",
        PlacementItem::MagneticRail { .. } => "Magnetic rail",
        PlacementItem::Battery { .. } => "Battery",
    }
}

/// Blocker rows for every draft item with at least one obstacle, in draft order.
pub fn placement_blocker_rows(
    draft: &PlacementDraft,
    evaluations: &[PlacementEvaluation],
    half_of: impl Fn(&PlacementItem) -> PlacementHalf,
) -> Vec<PlacementBlockerRow> {
    draft
        .candidates
        .iter()
        .filter_map(|candidate| {
            let item = &candidate.item;
            let evaluation = evaluations
                .iter()
                .find(|evaluation| evaluation.item_id == item.id())?;
            let worst = evaluation.obstacles.first()?;
            let at = item.at();
            Some(PlacementBlockerRow {
                item_id: item.id().to_owned(),
                half: half_of(item),
                at,
                kind: worst.kind,
                blocker_id: worst.blocker_id.clone(),
                location: format!(
                    "{} at {:.1}, {:.1}",
                    item_kind(item, Some(evaluation)),
                    at.x,
                    at.y
                ),
                label: worst.label.clone(),
                deficit_mm: worst.deficit_mm,
                near: worst.near,
                qualitative: worst.qualitative,
                blocked: !evaluation.is_clear(),
            })
        })
        .collect()
}

/// The draft item under edit, with its draft position.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementSelection {
    pub item_id: String,
    pub at: Vec2,
    pub pinned: bool,
    /// Length controls when the selection is a magnetic rail.
    pub rail: Option<PlacementRailSelection>,
    /// Cut-length and link controls when the selection is a gasket support.
    pub gasket: Option<PlacementGasketSelection>,
}

/// A selected gasket support's draft cut length, step/min rules, and link status.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementGasketSelection {
    pub pcb_tab: bool,
    pub length_mm: f64,
    pub min_mm: f64,
    pub step_mm: f64,
    pub unlinked: bool,
    pub has_pair: bool,
    pub length_error: Option<String>,
}

impl PlacementGasketSelection {
    pub fn for_item(
        item: &PlacementItem,
        pcb_tab: bool,
        length_error: Option<String>,
    ) -> Option<Self> {
        let PlacementItem::GasketSupport { support } = item else {
            return None;
        };
        Some(Self {
            pcb_tab,
            length_mm: support.length,
            min_mm: MIN_GASKET_SUPPORT_LENGTH_MM,
            step_mm: GASKET_SUPPORT_LENGTH_STEP_MM,
            unlinked: support.unlinked,
            has_pair: support.pair_id.is_some(),
            length_error,
        })
    }
}

/// A selected magnetic rail's draft length and the bounds its run allows.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementRailSelection {
    pub length_mm: f64,
    pub min_mm: Option<f64>,
    pub max_mm: Option<f64>,
    pub length_error: Option<String>,
}

impl PlacementRailSelection {
    /// Rail controls for `item`, reading `(min_mm, max_mm, current_mm)` from the
    /// controller's `rail_length_bounds` tuple.
    pub fn for_item(
        item: &PlacementItem,
        bounds: Option<(f64, f64, f64)>,
        length_error: Option<String>,
    ) -> Option<Self> {
        let PlacementItem::MagneticRail { rail } = item else {
            return None;
        };
        let (min_mm, max_mm) = bounds
            .map(|(min, max, _)| (Some(min), Some(max)))
            .unwrap_or((None, None));
        Some(Self {
            length_mm: rail.length,
            min_mm,
            max_mm,
            length_error,
        })
    }
}

/// Screen-space nudge direction; the controller maps it to model axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementNudgeDirection {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementNudge {
    pub direction: PlacementNudgeDirection,
    pub step_mm: f64,
}

/// Arrow keys nudge 0.1 mm; Shift+Arrow nudges 1 mm.
pub fn nudge_for_key(key: &Key, shift: bool) -> Option<PlacementNudge> {
    let direction = match key {
        Key::ArrowLeft => PlacementNudgeDirection::Left,
        Key::ArrowRight => PlacementNudgeDirection::Right,
        Key::ArrowUp => PlacementNudgeDirection::Up,
        Key::ArrowDown => PlacementNudgeDirection::Down,
        _ => return None,
    };
    let step_mm = if shift { COARSE_STEP_MM } else { FINE_STEP_MM };
    Some(PlacementNudge { direction, step_mm })
}

/// Everything [`HardwarePlacementPanel`] renders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HardwarePlacementView {
    pub blockers: Rc<[PlacementBlockerRow]>,
    pub selected: Option<PlacementSelection>,
    pub battery_summary: Option<BatteryPlacementSummary>,
    pub battery_proposal: BatteryProposalState,
    pub battery_height_map: Option<BatteryHeightMapLegendView>,
    pub battery_section: Option<BatteryVerticalSection>,
    pub battery_section_open: bool,
    pub diff: PlacementDiffSummary,
    pub stale: Option<PlacementStaleReason>,
    pub error: Option<String>,
    /// Authoritative commit eligibility block reason from
    /// [`PlacementDraftSession::commit_block_reason`], kept in sync with
    /// Apply-time validation across pair-syncable pin/remove/partner checks.
    pub block_reason: Option<String>,
}

impl HardwarePlacementView {
    /// Only red rows (or blocked/incomplete battery states or commit-level
    /// pair blockers) for items this draft affects block Apply: an obstruction
    /// already in the saved design (an always-pinned battery, say) must not
    /// hold up an unrelated edit. Its row and summary still show.
    pub fn can_apply(&self) -> bool {
        let battery_touched = self.diff.affects(BATTERY_ITEM_ID);
        self.stale.is_none()
            && self.block_reason.is_none()
            && !self
                .blockers
                .iter()
                .any(|row| row.blocked && self.diff.affects(&row.item_id))
            && !self
                .battery_summary
                .as_ref()
                .is_some_and(|summary| (summary.blocked || summary.incomplete) && battery_touched)
    }
}

#[component]
fn BatteryFitSummaryCard(summary: BatteryPlacementSummary) -> Element {
    rsx! {
        div {
            "data-testid": "battery-fit-summary",
            class: "min-w-0 rounded-xl focus-visible:outline-2 focus-visible:outline-ring",
            tabindex: "0",
            role: "region",
            "aria-label": "Battery fit summary",
            "aria-live": "polite",
            if summary.blocked {
                Alert { variant: AlertVariant::Destructive,
                    icons::TriangleAlert {}
                    div { class: "grid min-w-0 gap-1",
                        strong { "{summary.status_label}" }
                        for line in summary.detail_lines.iter() {
                            p { class: "m-0 text-xs", "{line}" }
                        }
                    }
                }
            } else {
                Callout {
                    variant: if summary.incomplete || summary.tone == StatusBadgeTone::Warn {
                        CalloutVariant::Warning
                    } else {
                        CalloutVariant::Info
                    },
                    span { class: "flex items-start gap-2 font-medium text-foreground",
                        if summary.incomplete {
                            icons::Loader { class: "mt-0.5 size-4 shrink-0" }
                        } else if summary.tone == StatusBadgeTone::Warn {
                            icons::TriangleAlert { class: "mt-0.5 size-4 shrink-0" }
                        } else {
                            icons::Check { class: "mt-0.5 size-4 shrink-0" }
                        }
                        span { "{summary.status_label}" }
                    }
                    for line in summary.detail_lines.iter() {
                        span { class: "mt-1 block text-xs text-muted-foreground", "{line}" }
                    }
                }
            }
        }
    }
}

#[component]
fn BatteryProposalCard(
    state: BatteryProposalState,
    on_accept: EventHandler<()>,
    on_dismiss: EventHandler<()>,
) -> Element {
    match state {
        BatteryProposalState::Idle => rsx! {},
        BatteryProposalState::NoImprovement { reason } => rsx! {
            div { "data-testid": "battery-proposal-card", class: "min-w-0",
                Callout { variant: CalloutVariant::Info,
                    div { class: "grid min-w-0 gap-1.5",
                        strong { "No thinner placement found" }
                        p { class: "m-0 text-xs text-muted-foreground", "{reason}" }
                        div { class: "flex flex-wrap items-center gap-1.5",
                            Button {
                                variant: ButtonVariant::Ghost,
                                size: ButtonSize::Sm,
                                attributes: testid("battery-proposal-dismiss"),
                                onclick: move |_| on_dismiss.call(()),
                                "Dismiss"
                            }
                        }
                    }
                }
            }
        },
        BatteryProposalState::NoFeasibleFit { reason } => rsx! {
            div { "data-testid": "battery-proposal-card", class: "min-w-0",
                Alert { variant: AlertVariant::Destructive,
                    icons::TriangleAlert {}
                    div { class: "grid min-w-0 gap-1.5",
                        strong { "No feasible fit found" }
                        p { class: "m-0 text-xs", "{reason}" }
                        div { class: "flex flex-wrap items-center gap-1.5",
                            Button {
                                variant: ButtonVariant::Ghost,
                                size: ButtonSize::Sm,
                                attributes: testid("battery-proposal-dismiss"),
                                onclick: move |_| on_dismiss.call(()),
                                "Dismiss"
                            }
                        }
                    }
                }
            }
        },
        BatteryProposalState::Candidate(preview) => {
            use boardstudio_core_mechanical::mechanical::battery_fit::{
                format_excess_mm, format_mm_for_violation,
            };
            let (badge_label, badge_variant, headline) = if preview.from_blocked {
                (
                    "Feasible fit",
                    BadgeVariant::Success,
                    format!("Fits · {:.1} mm case", preview.enclosure_height_mm),
                )
            } else {
                let saving = preview.height_saving_mm.unwrap_or(0.0);
                let saving_text = format_excess_mm(saving);
                let height_text = match preview.current_height_mm {
                    Some(cur) if cur.is_finite() => format_mm_for_violation(
                        preview.enclosure_height_mm,
                        cur,
                        preview.enclosure_height_mm,
                    ),
                    _ => format!("{:.1}", preview.enclosure_height_mm),
                };
                (
                    "Thinner pose",
                    BadgeVariant::Info,
                    format!("Save {saving_text} mm · {height_text} mm case"),
                )
            };
            let angle_line = if preview.angle_changed {
                format!(
                    "Rotation: {:.0}° → {:.0}°",
                    preview.from_angle_deg, preview.to_angle_deg
                )
            } else {
                format!("Rotation unchanged ({:.0}°)", preview.to_angle_deg)
            };
            let exit_line = if preview.exit_changed {
                format!(
                    "Cable exit: {} → {}",
                    preview.from_exit_label, preview.to_exit_label
                )
            } else {
                format!("Cable exit unchanged ({})", preview.to_exit_label)
            };
            rsx! {
                div {
                    "data-testid": "battery-proposal-card",
                    class: "grid min-w-0 gap-1.5 rounded-lg border border-border-strong bg-card p-2.5 text-xs",
                    role: "region",
                    "aria-label": "Proposed battery placement",
                    div { class: "flex min-w-0 flex-wrap items-center justify-between gap-1.5",
                        strong { class: "text-foreground", "{headline}" }
                        Badge { variant: badge_variant, size: BadgeSize::Sm,
                            "{badge_label}"
                        }
                    }
                    p { class: "m-0 text-[0.72rem] text-muted-foreground",
                        "Best evaluated placement across {preview.evaluated_count} candidates."
                    }
                    p { class: "m-0 text-[0.72rem] text-foreground", "{angle_line} · {exit_line}" }
                    p { class: "m-0 text-[0.72rem] text-muted-foreground",
                        "Clearance {preview.min_clearance_mm:.1} mm · move {preview.displacement_mm:.1} mm"
                    }
                    div { class: "flex flex-wrap items-center gap-1.5 pt-0.5",
                        Button {
                            variant: ButtonVariant::Default,
                            size: ButtonSize::Sm,
                            attributes: testid("battery-proposal-accept"),
                            onclick: move |_| on_accept.call(()),
                            "Accept into draft"
                        }
                        Button {
                            variant: ButtonVariant::Ghost,
                            size: ButtonSize::Sm,
                            attributes: testid("battery-proposal-dismiss"),
                            onclick: move |_| on_dismiss.call(()),
                            "Dismiss"
                        }
                    }
                }
            }
        }
    }
}

pub(crate) fn testid(value: &'static str) -> Vec<Attribute> {
    vec![Attribute::new("data-testid", value, None, false)]
}

fn focus_by_id(id: &'static str) {
    dom::request_frame(move || {
        if let Some(element) = dom::get_element_by_id(id) {
            dom::focus(&element);
        }
    });
}

const NUDGES: [(PlacementNudgeDirection, &str, &str, &str); 4] = [
    (
        PlacementNudgeDirection::Left,
        "placement-nudge-left",
        "←",
        "Nudge left 0.1 mm",
    ),
    (
        PlacementNudgeDirection::Up,
        "placement-nudge-up",
        "↑",
        "Nudge up 0.1 mm",
    ),
    (
        PlacementNudgeDirection::Down,
        "placement-nudge-down",
        "↓",
        "Nudge down 0.1 mm",
    ),
    (
        PlacementNudgeDirection::Right,
        "placement-nudge-right",
        "→",
        "Nudge right 0.1 mm",
    ),
];

/// Right-dock review of a hardware placement draft.
///
/// Row clicks call `on_select` (which also selects the 3D hardware) and move focus to the X
/// position field; Arrow / Shift+Arrow on a row or the nudge pad call `on_nudge`.
#[component]
pub fn HardwarePlacementPanel(
    view: HardwarePlacementView,
    on_select: EventHandler<String>,
    on_set_position: EventHandler<(String, Vec2)>,
    on_nudge: EventHandler<PlacementNudge>,
    on_toggle_pin: EventHandler<String>,
    #[props(default)] on_set_rail_length: EventHandler<(String, f64)>,
    #[props(default)] on_fill_rail_run: EventHandler<String>,
    #[props(default)] on_remove_rail: EventHandler<String>,
    #[props(default)] on_set_gasket_length: EventHandler<(String, f64)>,
    #[props(default)] on_unlink_gasket: EventHandler<String>,
    #[props(default)] on_accept_battery_proposal: EventHandler<()>,
    #[props(default)] on_dismiss_battery_proposal: EventHandler<()>,
    #[props(default)] on_toggle_battery_section: EventHandler<bool>,
) -> Element {
    let selected_id = view
        .selected
        .as_ref()
        .map(|selected| selected.item_id.clone());
    let blocked = view.blockers.iter().filter(|row| row.blocked).count();
    let diff = view.diff.clone();
    let diff_text = format!(
        "{} added · {} moved · {} kept",
        diff.added.len(),
        diff.moved.len(),
        diff.kept.len()
    );
    let removed_text = format!(" · {} removed", diff.removed.len());
    let stale_text = view.stale.as_ref().map(|reason| {
        format!(
            "{} Suggest locations again to rebuild it.",
            reason.summary()
        )
    });
    let on_arrow = move |event: KeyboardEvent| {
        if let Some(nudge) = nudge_for_key(&event.key(), event.modifiers().shift()) {
            event.prevent_default();
            on_nudge.call(nudge);
        }
    };
    rsx! {
        div { "data-testid": "hardware-placement-panel", class: "grid min-w-0 gap-2.5",
            if let Some(stale_text) = stale_text {
                div { "data-testid": "placement-stale-banner", class: "min-w-0",
                    Alert { variant: AlertVariant::Destructive,
                        div { class: "grid min-w-0 gap-1.5",
                            strong { "Draft is out of date" }
                            p { class: "m-0", "{stale_text}" }
                            Button { variant: ButtonVariant::Secondary, size: ButtonSize::Sm,
                                onclick: move |_| focus_by_id(SUGGEST_ID),
                                "Review suggestions"
                            }
                        }
                    }
                }
            }
            if let Some(error) = view.error.as_deref() {
                div { "data-testid": "{ERROR_BANNER_ID}", class: "min-w-0",
                    Alert { variant: AlertVariant::Destructive, "{error}" }
                }
            }
            PanelSection {
                title: "Hardware placement".to_owned(),
                badge: (blocked > 0).then(|| blocked.to_string()),
                if let Some(summary) = view.battery_summary.clone() {
                    BatteryFitSummaryCard { summary }
                }
                BatteryProposalCard {
                    state: view.battery_proposal.clone(),
                    on_accept: on_accept_battery_proposal,
                    on_dismiss: on_dismiss_battery_proposal,
                }
                if let Some(legend) = view.battery_height_map.clone() {
                    BatteryHeightMapLegend { legend }
                }
                if view.stale.is_none()
                    && let Some(section) = view.battery_section.clone()
                    && (selected_id.as_deref() == Some(BATTERY_ITEM_ID)
                        || view.diff.affects(BATTERY_ITEM_ID)
                        || view.battery_section_open
                        || view
                            .battery_summary
                            .as_ref()
                            .is_some_and(|summary| summary.blocked || summary.incomplete))
                {
                    BatterySectionCard {
                        section,
                        open: view.battery_section_open,
                        on_open_change: on_toggle_battery_section,
                    }
                }
                if view.blockers.is_empty()
                    && !view
                        .battery_summary
                        .as_ref()
                        .is_some_and(|summary| summary.blocked || summary.incomplete)
                {
                    Callout { "All hardware clears the case." }
                } else if !view.blockers.is_empty() {
                    ul { class: "m-0 grid min-w-0 list-none gap-1.5 p-0", "aria-label": "Placement blockers",
                        for row in view.blockers.iter().cloned() {
                            {
                                let selected = selected_id.as_deref() == Some(row.item_id.as_str());
                                let id = row.item_id.clone();
                                let key_id = row.item_id.clone();
                                rsx! {
                                    li {
                                        key: "{row.item_id}",
                                        "data-testid": "placement-blocker-row",
                                        "data-item-id": "{row.item_id}",
                                        "data-half": row.half.attr(),
                                        class: "min-w-0 cursor-pointer",
                                        tabindex: "0",
                                        "aria-current": selected.then_some("true"),
                                        onclick: move |_| {
                                            on_select.call(id.clone());
                                            focus_by_id(POSITION_X_ID);
                                        },
                                        onkeydown: move |event: KeyboardEvent| match event.key() {
                                            Key::Enter => {
                                                event.prevent_default();
                                                on_select.call(key_id.clone());
                                                focus_by_id(POSITION_X_ID);
                                            }
                                            _ if selected => on_arrow(event),
                                            _ => {}
                                        },
                                        FindingCard {
                                            title: row.summary(),
                                            message: row.detail(),
                                            is_error: row.blocked,
                                            selected,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(selection) = view.selected.clone() {
                    SubSection { title: "Position".to_owned(),
                        div { class: "od-field-row",
                            NumericField {
                                label: "X".to_owned(),
                                unit: "mm",
                                id: POSITION_X_ID,
                                value: selection.at.x,
                                step: FINE_STEP_MM,
                                precision: 2,
                                draft_owner: format!("placement:{}:x", selection.item_id),
                                on_commit: {
                                    let selection = selection.clone();
                                    move |x| on_set_position.call((selection.item_id.clone(), Vec2 { x, y: selection.at.y }))
                                },
                            }
                            NumericField {
                                label: "Y".to_owned(),
                                unit: "mm",
                                value: selection.at.y,
                                step: FINE_STEP_MM,
                                precision: 2,
                                draft_owner: format!("placement:{}:y", selection.item_id),
                                on_commit: {
                                    let selection = selection.clone();
                                    move |y| on_set_position.call((selection.item_id.clone(), Vec2 { x: selection.at.x, y }))
                                },
                            }
                        }
                        div { class: "flex min-w-0 flex-wrap items-center gap-1.5",
                            role: "group",
                            "aria-label": "Nudge 0.1 mm",
                            onkeydown: on_arrow,
                            for (direction, test_id, glyph, label) in NUDGES {
                                Button { key: "{test_id}", variant: ButtonVariant::Outline, size: ButtonSize::Sm,
                                    aria_label: label,
                                    attributes: testid(test_id),
                                    onclick: move |_| on_nudge.call(PlacementNudge { direction, step_mm: FINE_STEP_MM }),
                                    "{glyph}"
                                }
                            }
                            // The battery cell always stays where the draft puts it.
                            if selection.item_id != BATTERY_ITEM_ID {
                                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm,
                                    id: "placement-toggle-pin",
                                    attributes: testid("placement-toggle-pin"),
                                    onclick: {
                                        let id = selection.item_id.clone();
                                        move |_| on_toggle_pin.call(id.clone())
                                    },
                                    if selection.pinned { "Unpin" } else { "Pin" }
                                }
                            }
                        }
                        p { class: "m-0 text-xs text-muted-foreground", "{KEYBOARD_HINT}" }
                    }
                    if let Some(gasket) = selection.gasket {
                        SubSection { title: "Gasket".to_owned(),
                            if gasket.pcb_tab {
                                p { class: "m-0 text-xs text-muted-foreground", "The PCB tab footprint sets this contact length to {gasket.length_mm:.2} mm." }
                            } else {
                                div { "data-testid": "{GASKET_LENGTH_ID}", class: "min-w-0",
                                    NumericField {
                                        label: "Cut length".to_owned(),
                                        unit: "mm",
                                        value: gasket.length_mm,
                                        min: Some(gasket.min_mm),
                                        max: Some(MAX_COORDINATE_MM),
                                        step: Some(gasket.step_mm),
                                        precision: 2,
                                        id: GASKET_LENGTH_ID,
                                        draft_owner: format!("placement:{}:length", selection.item_id),
                                        error: gasket.length_error.clone(),
                                        description: Some("Use 10 mm increments with a 20 mm minimum cut length.".to_owned()),
                                        on_commit: {
                                            let id = selection.item_id.clone();
                                            move |length| on_set_gasket_length.call((id.clone(), length))
                                        },
                                    }
                                }
                                p { class: "m-0 text-xs text-muted-foreground",
                                    if gasket.unlinked {
                                        "This gasket is unlinked from its pair."
                                    } else if gasket.has_pair {
                                        "Linked to its mirrored pair; matching supports resize together."
                                    } else {
                                        "Per-support cut length."
                                    }
                                }
                            }
                            if gasket.has_pair && !gasket.unlinked {
                                Button { variant: ButtonVariant::Secondary, size: ButtonSize::Sm,
                                    attributes: testid("placement-gasket-unlink"),
                                    onclick: {
                                        let id = selection.item_id.clone();
                                        move |_| on_unlink_gasket.call(id.clone())
                                    },
                                    "Unlink from pair"
                                }
                            }
                        }
                    }
                    if let Some(rail) = selection.rail {
                        SubSection { title: "Rail".to_owned(),
                            div { "data-testid": "{RAIL_LENGTH_ID}", class: "min-w-0",
                            NumericField {
                                label: "Length".to_owned(),
                                unit: "mm",
                                value: rail.length_mm,
                                min: rail.min_mm,
                                max: rail.max_mm,
                                step: FINE_STEP_MM,
                                precision: 2,
                                id: RAIL_LENGTH_ID,
                                draft_owner: format!("placement:{}:length", selection.item_id),
                                error: rail.length_error.clone(),
                                on_commit: {
                                    let id = selection.item_id.clone();
                                    move |length| on_set_rail_length.call((id.clone(), length))
                                },
                            }
                            }
                            div { class: "flex min-w-0 flex-wrap items-center gap-1.5",
                                Button { variant: ButtonVariant::Outline, size: ButtonSize::Sm,
                                    attributes: testid("placement-rail-fill-run"),
                                    onclick: {
                                        let id = selection.item_id.clone();
                                        move |_| on_fill_rail_run.call(id.clone())
                                    },
                                    "Fill run"
                                }
                                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm,
                                    attributes: testid("placement-rail-remove"),
                                    onclick: {
                                        let id = selection.item_id.clone();
                                        move |_| on_remove_rail.call(id.clone())
                                    },
                                    "Remove"
                                }
                            }
                        }
                    }
                }
                p { "data-testid": "placement-diff-summary", class: "m-0 text-xs text-muted-foreground",
                    "aria-live": "polite",
                    "{diff_text}"
                    if !diff.removed.is_empty() { "{removed_text}" }
                }
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::cad_presentation::test_support::{attribute_values, contains_rendered_text};
    use boardstudio_core_mechanical::mechanical::live_interference::MarkerPose;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::MagnetPocketGeometry;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        PlacementCandidate, PlacementObstacle, PlacementObstacleKind,
    };
    use boardstudio_model::model::{
        GasketPlacement, MagneticRailEndCap, MagneticRailProfile, Mount, MountKind,
        ResolvedMagneticRail,
    };

    fn rail(id: &str, x: f64, length: f64) -> PlacementCandidate {
        PlacementCandidate {
            item: PlacementItem::MagneticRail {
                rail: ResolvedMagneticRail {
                    id: id.into(),
                    region_id: "region:0".into(),
                    outline_key: "outer:0".into(),
                    anchor: 0.5,
                    at: Vec2 { x, y: 0.0 },
                    channel_center: Vec2 { x, y: 2.5 },
                    tangent: Vec2 { x: 1.0, y: 0.0 },
                    normal: Vec2 { x: 0.0, y: 1.0 },
                    length,
                    channel_width: 3.2,
                    pocket_depth: 2.1,
                    land_width: 5.2,
                    lower_z_band: (-0.4, 1.7),
                    upper_z_band: (1.7, 3.8),
                    profile: MagneticRailProfile::Bar {
                        end_cap: MagneticRailEndCap::Auto,
                    },
                    disc_centers: Vec::new(),
                    placement: Some(GasketPlacement::User),
                    pair_id: None,
                    mirror_axis: None,
                    unlinked: false,
                    fit_error: None,
                },
            },
            pinned: false,
        }
    }

    fn mount(id: &str, x: f64, y: f64) -> PlacementCandidate {
        PlacementCandidate {
            item: PlacementItem::Mount {
                mount: Mount {
                    id: id.into(),
                    at: Vec2 { x, y },
                    kind: MountKind::Hole,
                    hole_diameter: 2.2,
                    boss_diameter: None,
                    height: None,
                },
                collection: MountCollection::Closure,
            },
            pinned: false,
        }
    }

    fn draft(candidates: Vec<PlacementCandidate>) -> PlacementDraft {
        PlacementDraft::from_candidates(candidates)
    }

    fn evaluation(id: &str, label: &str, near: bool) -> PlacementEvaluation {
        PlacementEvaluation {
            item_id: id.into(),
            geometry: None,
            obstacles: vec![PlacementObstacle {
                blocker_id: "usb".into(),
                kind: PlacementObstacleKind::PortOpening,
                label: label.into(),
                deficit_mm: 0.42,
                near,
                qualitative: false,
                marker_pose: MarkerPose {
                    at: Vec2 { x: 0.0, y: 0.0 },
                    z: 0.0,
                },
            }],
            mirrored: None,
            battery_fit: None,
        }
    }

    #[test]
    fn diff_names_added_moved_kept_and_removed_items() {
        let base = draft(vec![
            mount("a", 0.0, 0.0),
            mount("b", 1.0, 1.0),
            mount("gone", 5.0, 5.0),
        ]);
        let next = draft(vec![
            mount("a", 0.0, 0.0),
            mount("b", 1.1, 1.0),
            mount("new", 2.0, 2.0),
        ]);
        let diff = PlacementDiffSummary::between(&base, &next);
        assert_eq!(
            diff,
            PlacementDiffSummary {
                added: vec!["new".into()],
                moved: vec!["b".into()],
                kept: vec!["a".into()],
                removed: vec!["gone".into()],
                materialized: Vec::new(),
            }
        );
        assert!(diff.has_changes());
        assert!(!PlacementDiffSummary::between(&base, &base).has_changes());
    }

    #[test]
    fn blocker_rows_name_half_location_and_worst_obstacle() {
        let draft = draft(vec![mount("a", 12.0, 4.5), mount("clear", 0.0, 0.0)]);
        let evaluations = [
            evaluation("a", "USB-C opening", false),
            PlacementEvaluation {
                item_id: "clear".into(),
                geometry: None,
                obstacles: Vec::new(),
                mirrored: None,
                battery_fit: None,
            },
        ];
        let rows = placement_blocker_rows(&draft, &evaluations, |_| PlacementHalf::Right);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].summary(),
            "Right half · Closure screw at 12.0, 4.5 · USB-C opening"
        );
        assert!(rows[0].blocked);
        let near = placement_blocker_rows(&draft, &[evaluation("a", "Switch", true)], |_| {
            PlacementHalf::Left
        });
        assert!(!near[0].blocked);
        assert_eq!(near[0].half.attr(), "left");
    }

    fn stale_reason(construction_changed: bool) -> PlacementStaleReason {
        PlacementStaleReason {
            message: "changed externally".into(),
            base_revision: 1,
            current_revision: 2,
            construction_changed,
        }
    }

    #[test]
    fn apply_requires_a_fresh_unblocked_draft() {
        let row = PlacementBlockerRow {
            item_id: "a".into(),
            half: PlacementHalf::Left,
            at: Vec2::default(),
            near: false,
            qualitative: false,
            kind: PlacementObstacleKind::Switch,
            blocker_id: "sw1".into(),
            location: "Closure screw at 0.0, 0.0".into(),
            label: "Switch".into(),
            deficit_mm: 0.2,
            blocked: false,
        };
        let mut view = HardwarePlacementView {
            blockers: Rc::from([row.clone()]),
            ..Default::default()
        };
        assert!(view.can_apply());
        view.stale = Some(stale_reason(false));
        assert!(!view.can_apply());
        view.stale = None;
        view.blockers = Rc::from([PlacementBlockerRow {
            blocked: true,
            ..row
        }]);
        // A red row the draft did not touch (pre-existing obstruction) still
        // shows but leaves Apply available for unrelated edits.
        view.diff.moved = vec!["b".into()];
        assert!(view.can_apply());
        view.diff.moved = vec!["a".into()];
        assert!(!view.can_apply());
        view.diff.moved.clear();
        view.diff.added = vec!["a".into()];
        assert!(!view.can_apply());
    }

    #[test]
    fn arrows_nudge_fine_and_shift_arrows_nudge_coarse() {
        assert_eq!(
            nudge_for_key(&Key::ArrowLeft, false),
            Some(PlacementNudge {
                direction: PlacementNudgeDirection::Left,
                step_mm: 0.1
            })
        );
        assert_eq!(
            nudge_for_key(&Key::ArrowUp, true).map(|nudge| nudge.step_mm),
            Some(1.0)
        );
        assert_eq!(nudge_for_key(&Key::Enter, false), None);
    }

    fn panel_host() -> Element {
        let view = HardwarePlacementView {
            blockers: Rc::from([PlacementBlockerRow {
                item_id: "m1".into(),
                half: PlacementHalf::Left,
                at: Vec2::default(),
                near: false,
                qualitative: false,
                kind: PlacementObstacleKind::PortOpening,
                blocker_id: "usb".into(),
                location: "Closure screw at 1.0, 2.0".into(),
                label: "USB-C opening".into(),
                deficit_mm: 0.4,
                blocked: true,
            }]),
            selected: Some(PlacementSelection {
                item_id: "m1".into(),
                at: Vec2 { x: 1.0, y: 2.0 },
                pinned: true,
                rail: None,
                gasket: None,
            }),
            battery_summary: None,
            diff: PlacementDiffSummary {
                added: vec!["a".into()],
                moved: vec!["b".into(), "c".into()],
                kept: vec!["d".into(), "e".into(), "f".into()],
                removed: Vec::new(),
                materialized: Vec::new(),
            },
            stale: Some(stale_reason(true)),
            error: None,
            block_reason: None,
            ..Default::default()
        };
        rsx! {
            HardwarePlacementPanel {
                view,
                on_select: |_| {},
                on_set_position: |_| {},
                on_nudge: |_| {},
                on_toggle_pin: |_| {},
            }
        }
    }

    #[test]
    fn panel_renders_rows_controls_diff_and_stale_banner() {
        let mut dom = VirtualDom::new(panel_host);
        let edits = dom.rebuild_to_vec().edits;
        let rendered = |text| contains_rendered_text(&dom, text);
        assert!(rendered(
            "Left half · Closure screw at 1.0, 2.0 · USB-C opening"
        ));
        assert!(rendered("Unpin"));
        assert!(rendered(KEYBOARD_HINT));
        assert!(rendered("1 added · 2 moved · 3 kept"));
        assert!(rendered("Draft is out of date"));
        assert!(rendered("Review suggestions"));
        assert_eq!(attribute_values(&edits, "data-item-id"), ["m1"]);
        let test_ids = attribute_values(&edits, "data-testid");
        for id in [SUGGEST_ID, "placement-apply", "placement-cancel"] {
            assert!(!test_ids.iter().any(|value| value == id), "duplicate {id}");
        }
        for id in [
            "placement-nudge-left",
            "placement-nudge-right",
            "placement-nudge-up",
            "placement-nudge-down",
            "placement-toggle-pin",
        ] {
            assert!(test_ids.iter().any(|value| value == id), "missing {id}");
        }
    }

    #[test]
    fn rail_and_magnet_pocket_rows_name_their_kind() {
        let draft = draft(vec![rail("r1", 42.0, 30.0), mount("m1", 3.0, 4.0)]);
        let mut pocket = evaluation("m1", "Switch", false);
        pocket.geometry = Some(PlacementGeometry::MagnetPocket(MagnetPocketGeometry {
            mount_id: "m1".into(),
            board_id: "board".into(),
            at: Vec2 { x: 3.0, y: 4.0 },
            pocket_radius: 1.6,
            land_radius: 3.0,
            lower_z_band: (0.0, 2.1),
            upper_z_band: (2.1, 4.2),
            land_z_band: None,
        }));
        let rows = placement_blocker_rows(
            &draft,
            &[evaluation("r1", "USB-C opening", false), pocket],
            |_| PlacementHalf::Left,
        );
        assert_eq!(
            rows[0].summary(),
            "Left half · Magnetic rail at 42.0, 0.0 · USB-C opening"
        );
        assert_eq!(rows[1].location, "Magnet pocket at 3.0, 4.0");
    }

    #[test]
    fn rail_length_edits_count_as_moved() {
        let base = draft(vec![rail("r1", 10.0, 30.0)]);
        let longer = draft(vec![rail("r1", 10.0, 36.0)]);
        assert_eq!(PlacementDiffSummary::between(&base, &longer).moved.len(), 1);
        assert_eq!(PlacementDiffSummary::between(&base, &base).kept.len(), 1);
    }

    #[test]
    fn rail_selection_bounds_use_min_and_max_from_controller_triple() {
        let item = rail("r1", 0.0, 30.0).item;
        let selection =
            PlacementRailSelection::for_item(&item, Some((15.0, 60.0, 30.0)), None).expect("rail");
        assert_eq!(
            (selection.length_mm, selection.min_mm, selection.max_mm),
            (30.0, Some(15.0), Some(60.0))
        );
        assert_eq!(
            PlacementRailSelection::for_item(&item, None, None).map(|rail| rail.min_mm),
            Some(None)
        );
        assert_eq!(
            PlacementRailSelection::for_item(&mount("m", 0.0, 0.0).item, None, None),
            None
        );
    }

    fn rail_panel_host() -> Element {
        let view = HardwarePlacementView {
            selected: Some(PlacementSelection {
                item_id: "r1".into(),
                at: Vec2 { x: 42.0, y: 0.0 },
                pinned: false,
                rail: Some(PlacementRailSelection {
                    length_mm: 30.0,
                    min_mm: Some(15.0),
                    max_mm: Some(60.0),
                    length_error: None,
                }),
                gasket: None,
            }),
            ..Default::default()
        };
        rsx! {
            HardwarePlacementPanel {
                view,
                on_select: |_| {},
                on_set_position: |_| {},
                on_nudge: |_| {},
                on_toggle_pin: |_| {},
            }
        }
    }

    #[test]
    fn rail_selection_renders_length_fill_run_remove_and_pin() {
        let mut dom = VirtualDom::new(rail_panel_host);
        let edits = dom.rebuild_to_vec().edits;
        assert!(contains_rendered_text(&dom, "Fill run"));
        assert!(contains_rendered_text(&dom, "Remove"));
        assert!(contains_rendered_text(&dom, "Pin"));
        let test_ids = attribute_values(&edits, "data-testid");
        for id in [
            "placement-rail-length",
            "placement-rail-fill-run",
            "placement-rail-remove",
            "placement-toggle-pin",
        ] {
            assert!(test_ids.iter().any(|value| value == id), "missing {id}");
        }
    }

    fn gasket_support(id: &str, length: f64, unlinked: bool) -> PlacementCandidate {
        PlacementCandidate {
            item: PlacementItem::GasketSupport {
                support: boardstudio_model::model::MechanicalGasketSupport {
                    id: id.into(),
                    region_id: "region:0".into(),
                    outline_key: "outer:0".into(),
                    anchor: 0.25,
                    at: Vec2 { x: 20.0, y: 0.0 },
                    tangent: Vec2 { x: 1.0, y: 0.0 },
                    normal: Vec2 { x: 0.0, y: 1.0 },
                    length,
                    width: 3.0,
                    z: 0.0,
                    thickness: 1.5,
                    placement: None,
                    fit_error: None,
                    pair_id: Some("g2".into()),
                    mirror_axis: Some(50.0),
                    unlinked,
                },
            },
            pinned: false,
        }
    }

    #[test]
    fn gasket_length_and_unlink_edits_count_as_moved() {
        let base = draft(vec![gasket_support("g1", 30.0, false)]);
        let resized = draft(vec![gasket_support("g1", 40.0, false)]);
        let unlinked = draft(vec![gasket_support("g1", 30.0, true)]);
        assert_eq!(
            PlacementDiffSummary::between(&base, &resized).moved.len(),
            1
        );
        assert_eq!(
            PlacementDiffSummary::between(&base, &unlinked).moved.len(),
            1
        );
        assert_eq!(PlacementDiffSummary::between(&base, &base).kept.len(), 1);
    }

    #[test]
    fn gasket_selection_renders_length_error_and_unlink_action() {
        fn gasket_panel_host() -> Element {
            let item = gasket_support("g1", 30.0, false).item;
            let view = HardwarePlacementView {
                selected: Some(PlacementSelection {
                    item_id: "g1".into(),
                    at: Vec2 { x: 20.0, y: 0.0 },
                    pinned: true,
                    rail: None,
                    gasket: PlacementGasketSelection::for_item(
                        &item,
                        false,
                        Some("Cut length must be at least 20 mm in 10 mm increments.".to_owned()),
                    ),
                }),
                ..Default::default()
            };
            rsx! {
                HardwarePlacementPanel {
                    view,
                    on_select: |_| {},
                    on_set_position: |_| {},
                    on_nudge: |_| {},
                    on_toggle_pin: |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new(gasket_panel_host);
        let edits = dom.rebuild_to_vec().edits;
        assert!(contains_rendered_text(&dom, "Cut length"));
        assert!(contains_rendered_text(
            &dom,
            "Cut length must be at least 20 mm in 10 mm increments."
        ));
        assert!(contains_rendered_text(&dom, "Unlink from pair"));
        let test_ids = attribute_values(&edits, "data-testid");
        assert!(
            test_ids
                .iter()
                .any(|value| value == "placement-gasket-length")
        );
        assert!(
            test_ids
                .iter()
                .any(|value| value == "placement-gasket-unlink")
        );
    }

    #[test]
    fn panel_renders_controller_error_alert_and_rail_length_error() {
        fn error_panel_host() -> Element {
            let view = HardwarePlacementView {
                selected: Some(PlacementSelection {
                    item_id: "r1".into(),
                    at: Vec2 { x: 42.0, y: 0.0 },
                    pinned: false,
                    rail: Some(PlacementRailSelection {
                        length_mm: 30.0,
                        min_mm: Some(15.0),
                        max_mm: Some(60.0),
                        length_error: Some("Rail length must be positive.".to_owned()),
                    }),
                    gasket: None,
                }),
                error: Some("Scope changed; reopen placement.".to_owned()),
                ..Default::default()
            };
            rsx! {
                HardwarePlacementPanel {
                    view,
                    on_select: |_| {},
                    on_set_position: |_| {},
                    on_nudge: |_| {},
                    on_toggle_pin: |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new(error_panel_host);
        let edits = dom.rebuild_to_vec().edits;
        assert!(contains_rendered_text(
            &dom,
            "Scope changed; reopen placement."
        ));
        assert!(contains_rendered_text(
            &dom,
            "Rail length must be positive."
        ));
        assert!(
            attribute_values(&edits, "data-testid")
                .iter()
                .any(|value| value == "placement-error-banner")
        );
    }

    #[test]
    fn blocker_row_detail_formats_magnetic_fit_and_case_exterior_without_overlap_copy() {
        let make_row = |kind, blocker_id: &str, blocked| PlacementBlockerRow {
            item_id: "item-1".into(),
            half: PlacementHalf::Left,
            at: Vec2::default(),
            near: false,
            qualitative: false,
            kind,
            blocker_id: blocker_id.into(),
            location: "Magnetic rail at 10.0, 0.0".into(),
            label: "obstacle".into(),
            deficit_mm: 1.5,
            blocked,
        };
        for (kind, blocker_id, blocked, expected_fragment) in [
            (
                PlacementObstacleKind::CaseExterior,
                "case-wall",
                true,
                "Outside case exterior by 1.5 mm",
            ),
            (
                PlacementObstacleKind::MagneticFit,
                "rail-length",
                true,
                "Short of minimum rail length by 1.5 mm",
            ),
            (
                PlacementObstacleKind::MagneticFit,
                "rail-run",
                true,
                "Extends past straight perimeter run",
            ),
            (
                PlacementObstacleKind::MagneticFit,
                "pocket-floor",
                true,
                "Breaks through pocket floor by 1.5 mm",
            ),
            (
                PlacementObstacleKind::MagneticFit,
                "pocket-roof",
                true,
                "Breaks through pocket roof by 1.5 mm",
            ),
            (
                PlacementObstacleKind::MagneticFit,
                "rail-discs",
                true,
                "Too short for magnetic disc spacing",
            ),
            (
                PlacementObstacleKind::PortOpening,
                "usb",
                true,
                "Overlaps by 1.5 mm",
            ),
            (
                PlacementObstacleKind::Switch,
                "sw1",
                false,
                "Inside clearance · 1.5 mm gap",
            ),
        ] {
            let detail = make_row(kind, blocker_id, blocked).detail();
            assert_eq!(detail, expected_fragment, "{kind:?}/{blocker_id}");
            if matches!(
                kind,
                PlacementObstacleKind::CaseExterior | PlacementObstacleKind::MagneticFit
            ) {
                assert!(!detail.contains("Overlaps"), "{detail}");
            }
        }
    }

    #[test]
    fn apply_withholds_blocked_or_incomplete_moved_battery_without_blocking_unrelated_edits() {
        let blocked_battery = BatteryPlacementSummary {
            status_label: "Mount M3 blocks cell · move battery".into(),
            detail_lines: vec!["Mount M3 overlaps battery or cable corridor.".into()],
            tone: StatusBadgeTone::Blocked,
            blocked: true,
            incomplete: false,
        };
        let checking_battery = BatteryPlacementSummary {
            status_label: "Checking fit".into(),
            detail_lines: vec!["Checking battery fit.".into()],
            tone: StatusBadgeTone::Warn,
            blocked: false,
            incomplete: true,
        };
        let fitting_battery = BatteryPlacementSummary {
            status_label: "Below SW9 · fits in wedge · 18.4 mm".into(),
            detail_lines: vec!["Recessed in underside wedge below SW9.".into()],
            tone: StatusBadgeTone::Ready,
            blocked: false,
            incomplete: false,
        };

        let cases = [
            // Pre-existing untouched blocked battery does not block unrelated mount edit.
            (
                Some(blocked_battery.clone()),
                vec!["m1"],
                vec![],
                None,
                true,
            ),
            // Moving or adding a blocked battery withholds Apply.
            (Some(blocked_battery), vec!["battery"], vec![], None, false),
            // Incomplete fit check on a moved/added battery withholds Apply.
            (
                Some(checking_battery.clone()),
                vec!["battery"],
                vec![],
                None,
                false,
            ),
            (
                Some(checking_battery.clone()),
                vec![],
                vec!["battery"],
                None,
                false,
            ),
            // Untouched incomplete battery does not block unrelated mount edit.
            (Some(checking_battery), vec!["m1"], vec![], None, true),
            // Valid moved battery allows Apply.
            (
                Some(fitting_battery.clone()),
                vec!["battery"],
                vec![],
                None,
                true,
            ),
            // Stale session always withholds Apply.
            (
                Some(fitting_battery),
                vec!["battery"],
                vec![],
                Some(stale_reason(true)),
                false,
            ),
        ];

        for (summary, moved, added, stale, expected) in cases {
            let view = HardwarePlacementView {
                battery_summary: summary,
                diff: PlacementDiffSummary {
                    moved: moved.into_iter().map(str::to_owned).collect(),
                    added: added.into_iter().map(str::to_owned).collect(),
                    ..Default::default()
                },
                stale,
                ..Default::default()
            };
            assert_eq!(view.can_apply(), expected);
        }
    }

    fn has_rendered_attr(dom: &VirtualDom, attr_name: &str, expected: &str) -> bool {
        use crate::cad_presentation::test_support::element_attr;
        use dioxus::core::{DynamicNode, TemplateNode, VNode};

        fn visit(
            dom: &VirtualDom,
            node: &VNode,
            roots: &[TemplateNode],
            attr_name: &str,
            expected: &str,
        ) -> bool {
            for root in roots {
                let matched = match root {
                    TemplateNode::Element {
                        attrs, children, ..
                    } => {
                        element_attr(node, attrs, attr_name).as_deref() == Some(expected)
                            || visit(dom, node, children, attr_name, expected)
                    }
                    TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                        DynamicNode::Component(child) => {
                            child.mounted_scope(*id, node, dom).is_some_and(|scope| {
                                let root = scope.root_node();
                                visit(dom, root, root.template.roots, attr_name, expected)
                            })
                        }
                        DynamicNode::Fragment(nodes) => nodes
                            .iter()
                            .any(|n| visit(dom, n, n.template.roots, attr_name, expected)),
                        _ => false,
                    },
                    TemplateNode::Text { .. } => false,
                };
                if matched {
                    return true;
                }
            }
            false
        }

        let root = dom.base_scope().root_node();
        visit(dom, root, root.template.roots, attr_name, expected)
    }

    #[test]
    fn panel_renders_battery_summary_states_with_details_and_keyboard_focus() {
        let cases = [
            (
                BatteryPlacementSummary {
                    status_label: "Bottom plate intersects cell · review spacer".into(),
                    detail_lines: vec![
                        "Solid layer 'Bottom plate' intersects the battery cell.".into(),
                        "Increase spacer 'Mid frame' by +2.0 mm (to 10.1 mm)".into(),
                    ],
                    tone: StatusBadgeTone::Blocked,
                    blocked: true,
                    incomplete: false,
                },
                false,
            ),
            (
                BatteryPlacementSummary {
                    status_label: "Below SW9 · +2.5 mm · 20.9 mm case".into(),
                    detail_lines: vec![
                        "Limited by SW9.".into(),
                        "Resulting case height: 20.9 mm (was 18.4 mm, +2.5 mm).".into(),
                    ],
                    tone: StatusBadgeTone::Warn,
                    blocked: false,
                    incomplete: false,
                },
                true,
            ),
            (
                BatteryPlacementSummary {
                    status_label: "Checking fit".into(),
                    detail_lines: vec!["Battery fit evaluation is incomplete.".into()],
                    tone: StatusBadgeTone::Warn,
                    blocked: false,
                    incomplete: true,
                },
                false,
            ),
            (
                BatteryPlacementSummary {
                    status_label: "Below SW9 · fits in wedge · 18.4 mm".into(),
                    detail_lines: vec!["Recessed in underside wedge below SW9.".into()],
                    tone: StatusBadgeTone::Ready,
                    blocked: false,
                    incomplete: false,
                },
                true,
            ),
        ];

        for (summary, expects_clear_callout) in cases {
            let expected_status = summary.status_label.clone();
            let expected_details = summary.detail_lines.clone();
            let expected_blocked = summary.blocked;
            let view = HardwarePlacementView {
                battery_summary: Some(summary),
                ..Default::default()
            };
            let mut dom = VirtualDom::new_with_props(
                |view: HardwarePlacementView| {
                    rsx! {
                        HardwarePlacementPanel {
                            view,
                            on_select: |_| {},
                            on_set_position: |_| {},
                            on_nudge: |_| {},
                            on_toggle_pin: |_| {},
                        }
                    }
                },
                view,
            );
            dom.rebuild_to_vec();
            assert!(
                contains_rendered_text(&dom, &expected_status),
                "missing status {expected_status:?}"
            );
            for detail in &expected_details {
                assert!(
                    contains_rendered_text(&dom, detail),
                    "missing detail {detail:?}"
                );
            }
            assert_eq!(
                contains_rendered_text(&dom, "All hardware clears the case."),
                expects_clear_callout
            );
            assert!(has_rendered_attr(
                &dom,
                "data-testid",
                "battery-fit-summary"
            ));
            assert!(has_rendered_attr(&dom, "tabindex", "0"));
            assert!(has_rendered_attr(&dom, "aria-live", "polite"));
            if expected_blocked {
                assert!(has_rendered_attr(&dom, "role", "alert"));
            }
        }
    }

    #[test]
    fn panel_renders_battery_proposal_legend_and_collapsible_section() {
        use crate::placement_types::{
            BatteryHeightMapLegendView, BatteryPlacementCandidatePreview,
        };
        use boardstudio_core_mechanical::mechanical::battery_fit::BatteryFitResult;
        use boardstudio_core_mechanical::mechanical::battery_height_map::{
            HeightMapResolution, HeightMapScaleSummary,
        };
        use boardstudio_core_mechanical::mechanical::datums::EnclosureDatums;
        use boardstudio_core_mechanical::mechanical::live_interference::battery_section::{
            BatteryVerticalSection, SectionCutLine,
        };
        use boardstudio_model::model::{MechanicalBattery, Vec3};

        let battery = MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 24.0,
                y: 12.0,
                z: 6.0,
            },
            at: Vec2 { x: 35.0, y: 25.0 },
            cable_exit: Vec2 { x: 49.0, y: 25.0 },
            angle_deg: 90.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: boardstudio_model::model::BatteryPlacement::Manual,
        };
        let preview = BatteryPlacementCandidatePreview {
            battery,
            fit: BatteryFitResult {
                datums: EnclosureDatums {
                    pcb_top: 0.0,
                    pcb_bottom: -1.6,
                    plate_bottom: 1.5,
                    plate_top: 3.0,
                    plate_foam_z: 0.0,
                    plate_foam_thickness: 1.5,
                    bottom_foam_z: -8.0,
                    bottom_foam_thickness: 0.0,
                    battery_z: -7.8,
                    battery_height: 6.0,
                    battery_recessed: false,
                    battery_sloped: false,
                    battery_gasket_clearance: 0.0,
                    floor_z: -8.0,
                    bottom_z: -10.0,
                    bottom_thickness: 2.0,
                    parting_seam_z: 3.0,
                    gasket_travel: 0.0,
                },
                underside_tilt: None,
                pose: None,
                physical_z_band: (-7.8, -1.8),
                collision_z_band: (-8.0, -1.6),
                envelope_polygon: vec![],
                keepout_polygon: vec![],
                battery_ceiling_z: -1.6,
                floor_z: -8.0,
                bottom_z: -10.0,
                deepest_bottom_z: -10.0,
                enclosure_top_z: 8.0,
                enclosure_height_mm: 18.0,
                recessed_in_wedge: false,
                recessed_in_floor: false,
                sloped: false,
                gasket_clearance_mm: 0.0,
                limiting_obstacles: vec![],
                findings: vec![],
                pocket_floor_stock_mm: None,
                resolved_underside_plane: None,
            },
            enclosure_height_mm: 18.0,
            accepted_height_mm: Some(20.0),
            current_height_mm: Some(20.5),
            height_saving_mm: Some(2.5),
            from_blocked: false,
            from_angle_deg: 0.0,
            to_angle_deg: 90.0,
            angle_changed: true,
            from_exit_label: "+X edge".to_owned(),
            to_exit_label: "+Y edge".to_owned(),
            exit_changed: true,
            min_clearance_mm: 4.0,
            displacement_mm: 12.0,
            evaluated_count: 18,
        };
        let section = BatteryVerticalSection {
            cut_line: SectionCutLine {
                origin: Vec2 { x: 35.0, y: 25.0 },
                direction: Vec2 { x: 1.0, y: 0.0 },
                start_s_mm: -15.0,
                end_s_mm: 15.0,
                target_label: Some("SW9".to_owned()),
            },
            is_schematic: false,
            schematic_reason: None,
            pcb_spans: vec![(-20.0, 20.0)],
            pcb_z_band: (-1.6, 0.0),
            battery_outline_sz: vec![],
            battery_z_band: (-7.8, -1.8),
            cable_spans_sz: vec![],
            clearance_gap_mm: Some(0.4),
            inner_floor_z: -8.0,
            accepted_floor_z: Some(-7.0),
            deepest_bottom_z: -10.0,
            outer_bottom_profile_sz: vec![(-20.0, -10.0), (20.0, -10.0)],
            pocket_floor_profile_sz: None,
            sandwich_layers: vec![],
            enclosure_top_z: 8.0,
            enclosure_height_mm: 18.0,
            accepted_enclosure_height_mm: Some(20.0),
            height_delta_mm: Some(-2.0),
            max_height_mm: None,
            obstacles: vec![],
            off_cut_obstacles: vec![],
            text_summary: vec![("Total height".to_owned(), "18.0 mm (-2.0 mm)".to_owned())],
        };
        let render = |open: bool| {
            let view = HardwarePlacementView {
                selected: Some(PlacementSelection {
                    item_id: "battery".into(),
                    at: Vec2 { x: 35.0, y: 25.0 },
                    pinned: true,
                    rail: None,
                    gasket: None,
                }),
                battery_proposal: BatteryProposalState::Candidate(preview.clone()),
                battery_height_map: Some(BatteryHeightMapLegendView {
                    enabled: true,
                    resolution: HeightMapResolution::Standard,
                    completed: 9,
                    total: 9,
                    complete: true,
                    paused_for_drag: false,
                    degraded_notice: None,
                    summary: Some(HeightMapScaleSummary {
                        min_height_mm: Some(18.0),
                        max_height_mm: Some(20.5),
                        ..Default::default()
                    }),
                    low_growth_count: 2,
                    medium_growth_count: 1,
                    high_growth_count: 0,
                    accepted_height_mm: Some(18.0),
                }),
                battery_section: Some(section.clone()),
                battery_section_open: open,
                ..Default::default()
            };
            let mut dom = VirtualDom::new_with_props(
                |view: HardwarePlacementView| {
                    rsx! {
                        HardwarePlacementPanel {
                            view,
                            on_select: |_| {},
                            on_set_position: |_| {},
                            on_nudge: |_| {},
                            on_toggle_pin: |_| {},
                        }
                    }
                },
                view,
            );
            dom.rebuild_to_vec();
            dom
        };

        let closed_dom = render(false);
        assert!(has_rendered_attr(
            &closed_dom,
            "data-testid",
            "battery-proposal-card"
        ));
        assert!(has_rendered_attr(
            &closed_dom,
            "data-testid",
            "battery-proposal-accept"
        ));
        assert!(has_rendered_attr(
            &closed_dom,
            "data-testid",
            "battery-proposal-dismiss"
        ));
        assert!(contains_rendered_text(
            &closed_dom,
            "Save 2.5 mm · 18.0 mm case"
        ));
        assert!(has_rendered_attr(
            &closed_dom,
            "data-testid",
            "battery-height-map-legend"
        ));
        assert!(has_rendered_attr(
            &closed_dom,
            "data-testid",
            "battery-section-toggle"
        ));
        assert!(!has_rendered_attr(
            &closed_dom,
            "data-testid",
            "battery-section-svg"
        ));

        let open_dom = render(true);
        assert!(has_rendered_attr(
            &open_dom,
            "data-testid",
            "battery-section-svg"
        ));
        assert!(has_rendered_attr(
            &open_dom,
            "data-testid",
            "battery-section-text"
        ));
        assert!(contains_rendered_text(&open_dom, "18.0 mm (-2.0 mm)"));
    }
}
