//! Right-dock Hardware Placement review panel.
//!
//! [`HardwarePlacementPanel`] is stateless: it renders a [`HardwarePlacementView`] projected from
//! the scoped placement draft and reports every intent through callback props, so the single
//! draft owner (the scoped draft controller) stays the only writer.
use boardstudio_core_mechanical::mechanical::change::MechanicalMountCollection;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    PlacementDraft, PlacementEvaluation, PlacementItem,
};
use boardstudio_model::model::Vec2;
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::inspector_fields::NumericField;
use boardstudio_web_ui_shared::inspector_primitives::{FindingCard, PanelSection, SubSection};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonSize, ButtonVariant},
    callout::Callout,
};
use dioxus::prelude::*;
use std::rc::Rc;

pub(crate) const POSITION_X_ID: &str = "placement-position-x";
pub(crate) const SUGGEST_ID: &str = "placement-suggest-locations";
pub(crate) const KEYBOARD_HINT: &str = "Arrow keys: 0.1 mm · Shift+Arrow: 1 mm";
const FINE_STEP_MM: f64 = 0.1;
const COARSE_STEP_MM: f64 = 1.0;
const MOVE_EPSILON_MM: f64 = 1e-6;

/// Split-keyboard half that owns a placement item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementHalf {
    Left,
    Right,
}

impl PlacementHalf {
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left half",
            Self::Right => "Right half",
        }
    }

    /// `data-half` attribute value.
    pub fn attr(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// One obstructed (red) or short-of-clearance (amber) draft item.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementBlockerRow {
    pub item_id: String,
    pub half: PlacementHalf,
    /// Item kind and draft position, e.g. `Closure screw at 12.0, 4.5`.
    pub location: String,
    /// Worst obstacle label, e.g. `USB-C opening`.
    pub obstacle: String,
    pub deficit_mm: f64,
    /// A red obstruction; amber-only rows do not block Apply.
    pub blocked: bool,
}

impl PlacementBlockerRow {
    pub fn summary(&self) -> String {
        format!(
            "{} · {} · {}",
            self.half.label(),
            self.location,
            self.obstacle
        )
    }

    fn detail(&self) -> String {
        // Same sign convention as `LiveInterference::deficit_mm`: overlap depth when blocked,
        // remaining gap inside the required clearance otherwise.
        let depth = self.deficit_mm.abs();
        if self.blocked {
            format!("Overlaps by {depth:.1} mm")
        } else {
            format!("Inside clearance · {depth:.1} mm gap")
        }
    }
}

fn item_kind(item: &PlacementItem) -> &'static str {
    match item {
        PlacementItem::Mount {
            collection: MechanicalMountCollection::Closure,
            ..
        } => "Closure screw",
        PlacementItem::Mount { .. } => "Suspension mount",
        PlacementItem::GasketSupport { .. } => "Gasket support",
        PlacementItem::MagneticRail { .. } => "Magnetic rail",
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
                location: format!("{} at {:.1}, {:.1}", item_kind(item), at.x, at.y),
                obstacle: worst.label.clone(),
                deficit_mm: worst.deficit_mm,
                blocked: !evaluation.is_clear(),
            })
        })
        .collect()
}

/// Draft-versus-accepted change counts shown before Apply.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlacementDiffSummary {
    pub added: usize,
    pub moved: usize,
    pub kept: usize,
    pub removed: usize,
}

impl PlacementDiffSummary {
    pub fn between(base: &PlacementDraft, draft: &PlacementDraft) -> Self {
        let mut summary = Self::default();
        for candidate in &draft.candidates {
            match base.get(candidate.item.id()) {
                None => summary.added += 1,
                Some(previous) => {
                    let (a, b) = (previous.item.at(), candidate.item.at());
                    if (a.x - b.x).hypot(a.y - b.y) > MOVE_EPSILON_MM {
                        summary.moved += 1;
                    } else {
                        summary.kept += 1;
                    }
                }
            }
        }
        summary.removed = base
            .candidates
            .iter()
            .filter(|candidate| draft.get(candidate.item.id()).is_none())
            .count();
        summary
    }

    pub fn is_empty(&self) -> bool {
        self.added == 0 && self.moved == 0 && self.removed == 0
    }
}

/// Why the open draft no longer matches the accepted document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementStaleReason {
    /// An Undo/Redo outside the draft replaced the accepted placement.
    ExternalUndo,
    /// The construction (plate, case, PCB) changed under the draft.
    ConstructionChanged,
}

impl PlacementStaleReason {
    pub fn message(self) -> &'static str {
        match self {
            Self::ExternalUndo => {
                "The saved keyboard changed outside this draft, so these positions no longer match the case."
            }
            Self::ConstructionChanged => {
                "The case construction changed, so this draft's positions may no longer fit."
            }
        }
    }
}

/// The draft item under edit, with its draft position.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementSelection {
    pub item_id: String,
    pub at: Vec2,
    pub pinned: bool,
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
    pub diff: PlacementDiffSummary,
    pub stale: Option<PlacementStaleReason>,
}

impl HardwarePlacementView {
    pub fn can_apply(&self) -> bool {
        self.stale.is_none() && !self.blockers.iter().any(|row| row.blocked)
    }
}

fn testid(value: &'static str) -> Vec<Attribute> {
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
    on_suggest: EventHandler<()>,
    on_apply: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let selected_id = view
        .selected
        .as_ref()
        .map(|selected| selected.item_id.clone());
    let blocked = view.blockers.iter().filter(|row| row.blocked).count();
    let can_apply = view.can_apply();
    let diff = view.diff;
    let diff_text = format!(
        "{} added · {} moved · {} kept",
        diff.added, diff.moved, diff.kept
    );
    let removed_text = format!(" · {} removed", diff.removed);
    let stale_text = view.stale.map(|reason| {
        format!(
            "{} Suggest locations again to rebuild it.",
            reason.message()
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
            PanelSection {
                title: "Hardware placement".to_owned(),
                badge: (blocked > 0).then(|| blocked.to_string()),
                if view.blockers.is_empty() {
                    Callout { "All hardware clears the case." }
                } else {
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
                        p { class: "m-0 text-xs text-muted-foreground", "{KEYBOARD_HINT}" }
                    }
                }
                p { "data-testid": "placement-diff-summary", class: "m-0 text-xs text-muted-foreground",
                    "aria-live": "polite",
                    "{diff_text}"
                    if diff.removed > 0 { "{removed_text}" }
                }
                div { class: "flex min-w-0 flex-wrap items-center gap-1.5",
                    Button { variant: ButtonVariant::Secondary, size: ButtonSize::Sm,
                        id: SUGGEST_ID,
                        attributes: testid("placement-suggest-locations"),
                        onclick: move |_| on_suggest.call(()),
                        "Suggest locations"
                    }
                    Button { variant: ButtonVariant::Default, size: ButtonSize::Sm,
                        disabled: !can_apply,
                        attributes: testid("placement-apply"),
                        onclick: move |_| on_apply.call(()),
                        "Apply"
                    }
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm,
                        attributes: testid("placement-cancel"),
                        onclick: move |_| on_cancel.call(()),
                        "Cancel"
                    }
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
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        PlacementCandidate, PlacementObstacle, PlacementObstacleKind,
    };
    use boardstudio_model::model::{Mount, MountKind};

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
                collection: MechanicalMountCollection::Closure,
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
                marker_pose: MarkerPose {
                    at: Vec2 { x: 0.0, y: 0.0 },
                    z: 0.0,
                },
            }],
            mirrored: None,
        }
    }

    #[test]
    fn diff_counts_added_moved_kept_and_removed_items() {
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
                added: 1,
                moved: 1,
                kept: 1,
                removed: 1
            }
        );
        assert!(!diff.is_empty());
        assert!(PlacementDiffSummary::between(&base, &base).is_empty());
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

    #[test]
    fn apply_requires_a_fresh_unblocked_draft() {
        let row = PlacementBlockerRow {
            item_id: "a".into(),
            half: PlacementHalf::Left,
            location: "Closure screw at 0.0, 0.0".into(),
            obstacle: "Switch".into(),
            deficit_mm: 0.2,
            blocked: false,
        };
        let mut view = HardwarePlacementView {
            blockers: Rc::from([row.clone()]),
            ..Default::default()
        };
        assert!(view.can_apply());
        view.stale = Some(PlacementStaleReason::ExternalUndo);
        assert!(!view.can_apply());
        view.stale = None;
        view.blockers = Rc::from([PlacementBlockerRow {
            blocked: true,
            ..row
        }]);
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
                location: "Closure screw at 1.0, 2.0".into(),
                obstacle: "USB-C opening".into(),
                deficit_mm: 0.4,
                blocked: true,
            }]),
            selected: Some(PlacementSelection {
                item_id: "m1".into(),
                at: Vec2 { x: 1.0, y: 2.0 },
                pinned: true,
            }),
            diff: PlacementDiffSummary {
                added: 1,
                moved: 2,
                kept: 3,
                removed: 0,
            },
            stale: Some(PlacementStaleReason::ConstructionChanged),
        };
        rsx! {
            HardwarePlacementPanel {
                view,
                on_select: |_| {},
                on_set_position: |_| {},
                on_nudge: |_| {},
                on_toggle_pin: |_| {},
                on_suggest: |_| {},
                on_apply: |_| {},
                on_cancel: |_| {},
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
        assert!(rendered("Suggest locations"));
        assert_eq!(attribute_values(&edits, "data-item-id"), ["m1"]);
        let test_ids = attribute_values(&edits, "data-testid");
        for id in [
            "placement-nudge-left",
            "placement-nudge-right",
            "placement-nudge-up",
            "placement-nudge-down",
            "placement-toggle-pin",
            "placement-suggest-locations",
            "placement-apply",
            "placement-cancel",
        ] {
            assert!(test_ids.iter().any(|value| value == id), "missing {id}");
        }
    }
}
