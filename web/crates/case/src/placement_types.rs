//! Hardware-placement review types shared by the scoped draft controller
//! (`case_viewport::placement_draft`) and the right-dock Hardware Placement
//! panel (`mechanical_settings::hardware_placement`).

use boardstudio_core_mechanical::mechanical::battery_fit::{
    BatteryBlockReason, BatteryFitResult, SandwichSpacerSuggestion,
};
use boardstudio_core_mechanical::mechanical::battery_height_map::{
    HeightMapResolution, HeightMapScaleSummary,
};
use boardstudio_core_mechanical::mechanical::keepouts::KeepoutKind;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    BATTERY_ITEM_ID, PlacementDraft, PlacementEvaluation, PlacementObstacle, PlacementObstacleKind,
};
use boardstudio_model::model::{
    EnclosureArchitecture, MechanicalBattery, UnknownObstacleReason, Vec2,
};
use boardstudio_web_ui_shared::inspector_primitives::StatusBadgeTone;
use std::collections::{BTreeMap, BTreeSet};

/// Split-keyboard half that owns a placement item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementHalf {
    Left,
    Right,
}

impl PlacementHalf {
    /// The half a scope label (`"Right half"`, `"Right"`, ...) names; any
    /// label without "right" is the left (or only) half.
    pub fn from_label(label: &str) -> Self {
        if label.to_ascii_lowercase().contains("right") {
            Self::Right
        } else {
            Self::Left
        }
    }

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

/// One attributed clearance obstacle of a draft item: red obstructions and
/// amber clearance shortfalls alike.
#[derive(Clone, Debug, PartialEq)]
pub struct PlacementBlockerRow {
    pub item_id: String,
    pub half: PlacementHalf,
    /// Draft position of the item.
    pub at: Vec2,
    pub blocker_id: String,
    pub kind: PlacementObstacleKind,
    /// Item kind and draft position, e.g. `Closure screw at 12.0, 4.5`.
    pub location: String,
    /// Obstacle label, e.g. `USB-C opening`.
    pub label: String,
    /// Same sign convention as `LiveInterference::deficit_mm`: overlap depth
    /// when obstructed, remaining gap inside the required clearance otherwise.
    pub deficit_mm: f64,
    /// `true` for an amber clearance shortfall; `false` for a red obstruction.
    pub near: bool,
    /// Qualitative conflict (e.g. closure reach or stack layer) with no scalar depth.
    pub qualitative: bool,
    /// The item has a red obstruction, so Apply is blocked; amber-only items
    /// do not block.
    pub blocked: bool,
}

impl PlacementBlockerRow {
    pub fn summary(&self) -> String {
        format!("{} · {} · {}", self.half.label(), self.location, self.label)
    }

    pub fn detail(&self) -> String {
        let depth = self.deficit_mm.abs();
        if !self.blocked {
            return format!("Inside clearance · {depth:.1} mm gap");
        }
        if self.qualitative {
            let text = self.label.trim();
            return if text.is_empty() {
                "Blocked".to_owned()
            } else {
                text.to_owned()
            };
        }
        crate::case_live_preview::format_blocked_obstacle(
            self.kind,
            &self.blocker_id,
            None,
            self.deficit_mm,
        )
    }
}

/// Draft-versus-accepted item ids shown before Apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlacementDiffSummary {
    pub added: Vec<String>,
    pub moved: Vec<String>,
    pub kept: Vec<String>,
    pub removed: Vec<String>,
    /// Unchanged candidate items persisted on Apply (newly materialized
    /// unauthored closures, newly pinned discrete magnets, or newly pinned
    /// magnetic rails).
    pub materialized: Vec<String>,
}

impl PlacementDiffSummary {
    /// Classifies every item id, in draft order then removed base order. Any
    /// edit to an item (position, yaw, length, link state) counts as moved.
    pub fn between(base: &PlacementDraft, draft: &PlacementDraft) -> Self {
        let mut summary = Self::default();
        for candidate in &draft.candidates {
            let id = candidate.item.id().to_owned();
            match base.get(&id) {
                None => summary.added.push(id),
                Some(previous) if previous.item == candidate.item => summary.kept.push(id),
                Some(_) => summary.moved.push(id),
            }
        }
        summary.removed = base
            .candidates
            .iter()
            .map(|candidate| candidate.item.id())
            .filter(|id| draft.get(id).is_none())
            .map(str::to_owned)
            .collect();
        summary.materialized = draft.materialized_item_ids(base);
        summary
    }

    /// True when `id` is added, moved, or newly materialized by committing the draft.
    #[must_use]
    pub fn affects(&self, id: &str) -> bool {
        self.added.iter().any(|item| item == id)
            || self.moved.iter().any(|item| item == id)
            || self.materialized.iter().any(|item| item == id)
    }

    #[must_use]
    pub fn has_changes(&self) -> bool {
        !self.added.is_empty() || !self.moved.is_empty() || !self.removed.is_empty()
    }
}

/// Why an open placement draft no longer matches the accepted document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementStaleReason {
    /// Detailed cause, naming the external change.
    pub message: String,
    pub base_revision: u64,
    pub current_revision: u64,
    /// The construction (plate, case, PCB) or scope changed under the draft,
    /// rather than an external Undo/Redo replacing the accepted placement.
    pub construction_changed: bool,
}

impl PlacementStaleReason {
    /// The Hardware Placement panel's short explanation.
    pub fn summary(&self) -> &'static str {
        if self.construction_changed {
            "The case construction changed, so this draft's positions may no longer fit."
        } else {
            "The saved keyboard changed outside this draft, so these positions no longer match the case."
        }
    }
}

/// Shared battery fit and enclosure height summary for the inspector, callout, and toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatteryPlacementSummary {
    pub status_label: String,
    pub detail_lines: Vec<String>,
    pub tone: StatusBadgeTone,
    pub blocked: bool,
    pub incomplete: bool,
}

const ZERO_DELTA_EPS_MM: f64 = 0.005;
const EXTRA_PRECISION_THRESHOLD_MM: f64 = 0.05;

impl BatteryPlacementSummary {
    /// Projects battery placement fit, conflicts, and height change from the draft session.
    pub(crate) fn project(
        draft: &PlacementDraft,
        evaluations: &[PlacementEvaluation],
        accepted_height_mm: Option<f64>,
        part_references: &BTreeMap<String, String>,
        architecture: &EnclosureArchitecture,
        stale: Option<&PlacementStaleReason>,
    ) -> Option<Self> {
        draft.battery()?;
        if stale.is_some() {
            return Some(Self {
                status_label: "Reopen placement".to_owned(),
                detail_lines: vec![
                    "Checking fit requires reopening placement after external changes.".to_owned(),
                ],
                tone: StatusBadgeTone::Warn,
                blocked: false,
                incomplete: true,
            });
        }
        let Some(evaluation) = evaluations.iter().find(|e| e.item_id == BATTERY_ITEM_ID) else {
            return Some(Self::checking_fit());
        };
        let Some(fit) = evaluation.battery_fit.as_ref() else {
            return Some(Self::checking_fit());
        };

        if let Some(conflict) =
            project_battery_conflict(evaluation, fit, part_references, architecture)
        {
            return Some(conflict);
        }

        let Some(accepted) = accepted_height_mm.filter(|h| h.is_finite()) else {
            return Some(Self::checking_fit());
        };
        if !fit.enclosure_height_mm.is_finite() {
            return Some(Self::checking_fit());
        }

        let total = fit.enclosure_height_mm;
        let delta = total - accepted;
        let limiting_refs = sorted_limiting_refs(fit, part_references);
        let below_prefix = below_label(&limiting_refs);
        let all_refs = limiting_refs.join(", ");

        if delta.abs() < ZERO_DELTA_EPS_MM {
            if fit.recessed_in_wedge && !limiting_refs.is_empty() {
                let prefix = below_prefix.as_deref().unwrap_or("Fits");
                return Some(Self {
                    status_label: format!("{prefix} · fits in wedge · {total:.1} mm"),
                    detail_lines: vec![
                        format!("Recessed in underside wedge below {all_refs}."),
                        format!("Resulting case height: {total:.1} mm (unchanged)."),
                    ],
                    tone: StatusBadgeTone::Ready,
                    blocked: false,
                    incomplete: false,
                });
            }
            if fit.recessed_in_floor {
                let prefix = below_prefix.as_deref().unwrap_or("Fits");
                let mut detail_lines = vec![if all_refs.is_empty() {
                    "Recessed in flat bottom floor pocket.".to_owned()
                } else {
                    format!("Recessed in flat bottom floor pocket below {all_refs}.")
                }];
                if let Some(stock) = fit.pocket_floor_stock_mm.filter(|s| s.is_finite()) {
                    detail_lines.push(format!(
                        "Remaining solid pocket floor: {stock:.2} mm (flat outer bottom)."
                    ));
                }
                detail_lines.push(format!("Resulting case height: {total:.1} mm (unchanged)."));
                return Some(Self {
                    status_label: format!("{prefix} · fits in floor pocket · {total:.1} mm"),
                    detail_lines,
                    tone: StatusBadgeTone::Ready,
                    blocked: false,
                    incomplete: false,
                });
            }
            let mut detail_lines = Vec::new();
            if !all_refs.is_empty() {
                detail_lines.push(format!(
                    "Clears {all_refs} within existing {total:.1} mm case."
                ));
            } else {
                detail_lines.push(format!("Resulting case height: {total:.1} mm (unchanged)."));
            }
            return Some(Self {
                status_label: format!("Fits · {total:.1} mm case"),
                detail_lines,
                tone: StatusBadgeTone::Ready,
                blocked: false,
                incomplete: false,
            });
        }

        let two_decimals = delta.abs() < EXTRA_PRECISION_THRESHOLD_MM
            || format!("{total:.1}") == format!("{accepted:.1}");
        let delta_text = format_signed_mm(delta, two_decimals);
        let total_text = format_mm(total, two_decimals);
        let accepted_text = format_mm(accepted, two_decimals);
        let status_label = match below_prefix {
            Some(prefix) => format!("{prefix} · {delta_text} · {total_text} case"),
            None => format!("{delta_text} · {total_text} case"),
        };
        let mut detail_lines = Vec::new();
        if !all_refs.is_empty() {
            detail_lines.push(format!("Limited by {all_refs}."));
        }
        if fit.recessed_in_wedge {
            detail_lines.push("Partially recessed in underside wedge.".to_owned());
        } else if fit.recessed_in_floor {
            detail_lines.push("Partially recessed in flat bottom floor pocket.".to_owned());
            if let Some(stock) = fit.pocket_floor_stock_mm.filter(|s| s.is_finite()) {
                detail_lines.push(format!(
                    "Remaining solid pocket floor: {stock:.2} mm (flat outer bottom)."
                ));
            }
        }
        detail_lines.push(format!(
            "Resulting case height: {total_text} (was {accepted_text}, {delta_text})."
        ));
        let tone = if delta > 0.0 {
            StatusBadgeTone::Warn
        } else {
            StatusBadgeTone::Ready
        };
        Some(Self {
            status_label,
            detail_lines,
            tone,
            blocked: false,
            incomplete: false,
        })
    }

    fn checking_fit() -> Self {
        Self {
            status_label: "Checking fit".to_owned(),
            detail_lines: vec![
                "Battery fit evaluation is incomplete; wait or reopen placement before applying."
                    .to_owned(),
            ],
            tone: StatusBadgeTone::Warn,
            blocked: false,
            incomplete: true,
        }
    }
}

fn format_mm(value: f64, two_decimals: bool) -> String {
    if two_decimals {
        format!("{value:.2} mm")
    } else {
        format!("{value:.1} mm")
    }
}

fn format_signed_mm(value: f64, two_decimals: bool) -> String {
    if two_decimals {
        format!("{value:+.2} mm")
    } else {
        format!("{value:+.1} mm")
    }
}

fn sorted_limiting_refs(
    fit: &BatteryFitResult,
    part_references: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut refs: Vec<String> = fit
        .limiting_obstacles
        .iter()
        .map(|obstacle| {
            part_references
                .get(&obstacle.owner_id)
                .cloned()
                .unwrap_or_else(|| obstacle.owner_id.clone())
        })
        .collect();
    refs.sort();
    refs.dedup();
    refs
}

fn below_label(limiting_refs: &[String]) -> Option<String> {
    match limiting_refs {
        [] => None,
        [one] => Some(format!("Below {one}")),
        [first, second] => Some(format!("Below {first}, {second}")),
        [first, rest @ ..] => Some(format!("Below {first} +{} more", rest.len())),
    }
}

fn sandwich_layer_info<'a>(
    architecture: &'a EnclosureArchitecture,
    layer_id: &str,
) -> Option<(&'a str, f64)> {
    let EnclosureArchitecture::Sandwich { layers } = architecture else {
        return None;
    };
    layers
        .iter()
        .find(|layer| layer.id == layer_id)
        .map(|layer| {
            let name = if layer.name.trim().is_empty() {
                layer.id.as_str()
            } else {
                layer.name.as_str()
            };
            (name, layer.thickness)
        })
}

fn format_spacer_suggestion(
    architecture: &EnclosureArchitecture,
    suggestion: &SandwichSpacerSuggestion,
) -> String {
    let add = boardstudio_core_mechanical::mechanical::battery_fit::round_up_tenth_mm(
        suggestion.additional_mm,
    );
    let add_str = format!("{add:.1}");
    if let Some((name, current)) = sandwich_layer_info(architecture, &suggestion.layer_id) {
        let new_mm = current + add;
        let one_dec = format!("{new_mm:.1}");
        let displayed_one_dec = one_dec.parse::<f64>().unwrap_or(f64::NEG_INFINITY);
        let new_two_decimals =
            one_dec == format!("{current:.1}") || displayed_one_dec + 1e-9 < new_mm;
        let new_str = if new_two_decimals {
            let two_dec = format!("{new_mm:.2}");
            let displayed_two_dec = two_dec.parse::<f64>().unwrap_or(f64::NEG_INFINITY);
            if displayed_two_dec + 1e-9 < new_mm {
                let ceil_hundredth = (new_mm * 100.0 - 1e-9).ceil() / 100.0;
                format!("{ceil_hundredth:.2}")
            } else {
                two_dec
            }
        } else {
            one_dec
        };
        format!("Increase spacer '{name}' by +{add_str} mm (to {new_str} mm)")
    } else {
        format!("Increase spacer '{}' by +{add_str} mm", suggestion.layer_id)
    }
}

fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Format millimetre values with enough decimal places to distinguish
/// `required_mm` from `limit_mm` (`1..=6` decimals).
pub(crate) fn format_mm_with_violation_precision(
    value: f64,
    required_mm: f64,
    limit_mm: f64,
) -> String {
    boardstudio_core_mechanical::mechanical::battery_fit::format_mm_for_violation(
        value,
        required_mm,
        limit_mm,
    )
}

fn push_unique(lines: &mut Vec<String>, line: String) {
    if !line.is_empty() && !lines.iter().any(|existing| existing == &line) {
        lines.push(line);
    }
}

fn obstacle_headline(
    obstacle: &PlacementObstacle,
    part_references: &BTreeMap<String, String>,
) -> String {
    let part_ref = part_references
        .get(obstacle.blocker_id.trim())
        .map(String::as_str);
    match obstacle.kind {
        PlacementObstacleKind::SiblingMount => {
            let name = part_ref.unwrap_or_else(|| obstacle.blocker_id.trim());
            if name.is_empty() {
                "Mount blocks cell · move battery".to_owned()
            } else {
                format!("Mount {name} blocks cell · move battery")
            }
        }
        PlacementObstacleKind::PortOpening => "Cable corridor blocked".to_owned(),
        PlacementObstacleKind::Component | PlacementObstacleKind::Controller => {
            let name = part_ref
                .map(str::to_owned)
                .unwrap_or_else(|| capitalize_first(&obstacle.label));
            if name.is_empty() {
                "Component intersects cell".to_owned()
            } else {
                format!("{name} intersects cell")
            }
        }
        PlacementObstacleKind::Switch
        | PlacementObstacleKind::HotswapSocket
        | PlacementObstacleKind::Stabilizer
        | PlacementObstacleKind::PlateCutout
        | PlacementObstacleKind::KeycapEnvelope => {
            let name = part_ref
                .map(str::to_owned)
                .unwrap_or_else(|| capitalize_first(&obstacle.label));
            format!("{name} intersects cell")
        }
        PlacementObstacleKind::CaseExterior
        | PlacementObstacleKind::CutoutHole
        | PlacementObstacleKind::CaseWall
        | PlacementObstacleKind::Pcb => crate::case_live_preview::format_obstacle_summary(obstacle),
        PlacementObstacleKind::SiblingGasket
        | PlacementObstacleKind::SiblingMagneticRail
        | PlacementObstacleKind::StepLip
        | PlacementObstacleKind::MagneticFit
        | PlacementObstacleKind::Battery => {
            format!(
                "{} blocks cell · move battery",
                capitalize_first(&obstacle.label)
            )
        }
    }
}

fn project_battery_conflict(
    evaluation: &PlacementEvaluation,
    fit: &BatteryFitResult,
    part_references: &BTreeMap<String, String>,
    architecture: &EnclosureArchitecture,
) -> Option<BatteryPlacementSummary> {
    let mut headlines: Vec<String> = Vec::new();
    let mut detail_lines: Vec<String> = Vec::new();
    let mut covered_blockers: BTreeSet<String> = BTreeSet::new();

    for finding in &fit.findings {
        match &finding.reason {
            BatteryBlockReason::SandwichLayer(layer_id) => {
                covered_blockers.insert(format!("sandwich-layer:{layer_id}"));
                let layer_name = sandwich_layer_info(architecture, layer_id)
                    .map(|(name, _)| name)
                    .unwrap_or(layer_id.as_str());
                let headline = if finding.suggestion.is_some() {
                    format!("{layer_name} intersects cell · review spacer")
                } else {
                    format!("{layer_name} intersects cell · adjust stack")
                };
                push_unique(&mut headlines, headline);
                push_unique(
                    &mut detail_lines,
                    format!("Solid layer '{layer_name}' intersects the battery cell."),
                );
                if let Some(suggestion) = &finding.suggestion {
                    push_unique(
                        &mut detail_lines,
                        format_spacer_suggestion(architecture, suggestion),
                    );
                }
            }
            BatteryBlockReason::SandwichOccupiedLayer(layer_id) => {
                covered_blockers.insert(format!("sandwich-layer:{layer_id}"));
                let layer_name = sandwich_layer_info(architecture, layer_id)
                    .map(|(name, _)| name)
                    .unwrap_or(layer_id.as_str());
                let headline = if finding.suggestion.is_some() {
                    format!("{layer_name} intersects PCB/components · review spacer")
                } else {
                    format!("{layer_name} intersects PCB/components · adjust stack")
                };
                push_unique(&mut headlines, headline);
                push_unique(
                    &mut detail_lines,
                    format!("Solid layer '{layer_name}' intersects the PCB or component stack."),
                );
                if let Some(suggestion) = &finding.suggestion {
                    push_unique(
                        &mut detail_lines,
                        format_spacer_suggestion(architecture, suggestion),
                    );
                }
            }
            BatteryBlockReason::BelowBottom => {
                covered_blockers.insert("sandwich-bottom".to_owned());
                let headline = if finding.suggestion.is_some() {
                    "Cell extends below bottom · review spacer".to_owned()
                } else {
                    "Cell extends below bottom · adjust stack".to_owned()
                };
                push_unique(&mut headlines, headline);
                push_unique(
                    &mut detail_lines,
                    "Battery extends below the current sandwich bottom.".to_owned(),
                );
                if let Some(suggestion) = &finding.suggestion {
                    push_unique(
                        &mut detail_lines,
                        format_spacer_suggestion(architecture, suggestion),
                    );
                }
            }
            BatteryBlockReason::MountOverlap(mount_id) => {
                covered_blockers.insert(mount_id.clone());
                let name = part_references
                    .get(mount_id)
                    .map(String::as_str)
                    .unwrap_or(mount_id.as_str());
                let headline = if name.is_empty() {
                    "Mount blocks cell · move battery".to_owned()
                } else {
                    format!("Mount {name} blocks cell · move battery")
                };
                push_unique(&mut headlines, headline);
                push_unique(
                    &mut detail_lines,
                    if name.is_empty() {
                        "Mount overlaps battery or cable corridor.".to_owned()
                    } else {
                        format!("Mount {name} overlaps battery or cable corridor.")
                    },
                );
            }
            BatteryBlockReason::UnknownObstacle {
                owner_id,
                kind,
                reason,
            } => {
                let normalized_id = if owner_id.is_empty() {
                    match kind {
                        KeepoutKind::PortAccessCorridor => "port",
                        _ => "keepout",
                    }
                } else {
                    owner_id.as_str()
                };
                covered_blockers.insert(normalized_id.to_owned());
                let part_ref = part_references.get(normalized_id).map(String::as_str);
                let target = part_ref.unwrap_or(normalized_id);
                let detail = match reason {
                    UnknownObstacleReason::MissingGeometry => {
                        format!(
                            "{target} has no 3D underside height; assign a profile or move battery."
                        )
                    }
                    UnknownObstacleReason::AmbiguousPurpose => {
                        format!(
                            "{target} underside purpose is ambiguous; characterize it or move battery."
                        )
                    }
                    UnknownObstacleReason::UnverifiedAccess => {
                        format!(
                            "{target} module access is unverified; qualify module or move battery."
                        )
                    }
                };
                push_unique(
                    &mut headlines,
                    format!("{target} uncharacterized · move battery"),
                );
                push_unique(&mut detail_lines, detail);
            }
            BatteryBlockReason::ExceedsMaxHeight {
                limit_mm,
                required_mm,
                limiting_half,
            } => {
                covered_blockers.insert("max-height".to_owned());
                let excess = (required_mm - limit_mm).max(0.0);
                let excess_txt =
                    format_mm_with_violation_precision(excess, *required_mm, *limit_mm);
                let req_txt =
                    format_mm_with_violation_precision(*required_mm, *required_mm, *limit_mm);
                let lim_txt =
                    format_mm_with_violation_precision(*limit_mm, *required_mm, *limit_mm);
                let headline = format!("Exceeds limit by {excess_txt} mm · needs {req_txt} mm");
                push_unique(&mut headlines, headline);
                let detail = match limiting_half {
                    Some(half) => {
                        format!(
                            "{half} requires {req_txt} mm (limit {lim_txt} mm). Move the battery or raise the maximum height limit in Exterior profile."
                        )
                    }
                    None => {
                        format!(
                            "Enclosure requires {req_txt} mm (limit {lim_txt} mm). Move the battery or raise the maximum height limit in Exterior profile."
                        )
                    }
                };
                push_unique(&mut detail_lines, detail);
            }
            BatteryBlockReason::ObstacleIntersection(hit) => {
                let normalized_id = if hit.owner_id.is_empty() {
                    match hit.kind {
                        KeepoutKind::PortAccessCorridor => "port",
                        _ => "keepout",
                    }
                } else {
                    hit.owner_id.as_str()
                };
                covered_blockers.insert(normalized_id.to_owned());
                let part_ref = part_references.get(normalized_id).map(String::as_str);
                let eval_label = evaluation
                    .obstacles
                    .iter()
                    .find(|o| !o.near && o.blocker_id == normalized_id)
                    .map(|o| o.label.as_str());
                let headline = if hit.kind == KeepoutKind::PortAccessCorridor {
                    "Cable corridor blocked".to_owned()
                } else if let Some(reference) = part_ref {
                    format!("{reference} intersects cell")
                } else {
                    let kind_label = match hit.kind {
                        KeepoutKind::ComponentBody
                        | KeepoutKind::ModuleVolume
                        | KeepoutKind::ExistingHardware => eval_label
                            .filter(|l| *l != "component")
                            .map(capitalize_first)
                            .unwrap_or_else(|| "Component".to_owned()),
                        KeepoutKind::HotswapSocket => "Hotswap socket".to_owned(),
                        KeepoutKind::SwitchCutout
                        | KeepoutKind::SwitchHousing
                        | KeepoutKind::SwitchPin => "Switch".to_owned(),
                        KeepoutKind::Stabilizer => "Stabilizer".to_owned(),
                        KeepoutKind::KeycapEnvelope => "Keycap".to_owned(),
                        KeepoutKind::BatteryAndCable => "Battery".to_owned(),
                        KeepoutKind::PortAccessCorridor => "Port corridor".to_owned(),
                    };
                    format!("{kind_label} intersects cell")
                };
                push_unique(&mut headlines, headline);
                let detail_target = part_ref.or(eval_label).unwrap_or(hit.owner_id.as_str());
                push_unique(
                    &mut detail_lines,
                    format!(
                        "{detail_target} intersects cell ({:.1}..{:.1} mm).",
                        hit.z_range.0, hit.z_range.1
                    ),
                );
            }
            BatteryBlockReason::PocketFloor {
                stock_mm,
                required_mm,
            } => {
                covered_blockers.insert("pocket-floor".to_owned());
                push_unique(&mut headlines, "Pocket floor too thin".to_owned());
                let detail = if stock_mm.is_finite() {
                    format!(
                        "Remaining pocket floor is {stock_mm:.2} mm (needs {required_mm:.1} mm)."
                    )
                } else {
                    format!("Pocket floor falls below {required_mm:.1} mm minimum.")
                };
                push_unique(&mut detail_lines, detail);
            }
            BatteryBlockReason::WeightOverlap {
                weight_id,
                exposed,
                fastener_overlap,
                remaining_web_mm,
                required_mm,
            } => {
                covered_blockers.insert(format!("weight:{weight_id}"));
                let (headline, detail) = if *fastener_overlap {
                    (
                        format!("Weight bay {weight_id} fasteners hit pocket · move battery"),
                        format!(
                            "Exposed weight bay '{weight_id}' fastener bores intersect the recessed battery pocket."
                        ),
                    )
                } else if *exposed && remaining_web_mm.is_finite() {
                    (
                        format!("Weight bay {weight_id} web too thin · move battery"),
                        format!(
                            "Floor pocket leaves only {remaining_web_mm:.2} mm web above exposed weight bay '{weight_id}' (needs {required_mm:.1} mm)."
                        ),
                    )
                } else {
                    (
                        format!("Weight bay {weight_id} overlaps pocket · move battery"),
                        format!("Recessed battery pocket overlaps weight bay '{weight_id}'."),
                    )
                };
                push_unique(&mut headlines, headline);
                push_unique(&mut detail_lines, detail);
            }
            BatteryBlockReason::BadgeOverlap {
                badge_id,
                remaining_web_mm,
                required_mm,
            } => {
                covered_blockers.insert(format!("badge:{badge_id}"));
                let (headline, detail) = if remaining_web_mm.is_finite() && *remaining_web_mm <= 0.0
                {
                    (
                        format!("Bottom badge {badge_id} breaks into pocket · move battery"),
                        format!(
                            "Floor pocket breaks through bottom badge '{badge_id}' (needs {required_mm:.1} mm solid web)."
                        ),
                    )
                } else if remaining_web_mm.is_finite() {
                    (
                        format!("Bottom badge {badge_id} web too thin · move battery"),
                        format!(
                            "Floor pocket leaves only {remaining_web_mm:.2} mm web above bottom badge '{badge_id}' (needs {required_mm:.1} mm)."
                        ),
                    )
                } else {
                    (
                        format!("Bottom badge {badge_id} overlaps pocket · move battery"),
                        format!("Recessed battery pocket overlaps bottom badge '{badge_id}'."),
                    )
                };
                push_unique(&mut headlines, headline);
                push_unique(&mut detail_lines, detail);
            }
            BatteryBlockReason::ClosureReach(message) => {
                covered_blockers.insert("closure-reach".to_owned());
                push_unique(&mut headlines, "Closure screws cannot reach".to_owned());
                push_unique(&mut detail_lines, message.clone());
            }
            BatteryBlockReason::Containment => {
                covered_blockers.insert("case-wall".to_owned());
                push_unique(
                    &mut headlines,
                    "Battery outside board · move battery".to_owned(),
                );
                push_unique(
                    &mut detail_lines,
                    "Battery body extends outside the board outline.".to_owned(),
                );
            }
            BatteryBlockReason::ExitContainment => {
                covered_blockers.insert("case-wall".to_owned());
                push_unique(
                    &mut headlines,
                    "Cable exit outside board · move battery".to_owned(),
                );
                push_unique(
                    &mut detail_lines,
                    "Battery cable exit lies outside the board outline.".to_owned(),
                );
            }
            BatteryBlockReason::CableContainment => {
                covered_blockers.insert("case-wall".to_owned());
                push_unique(&mut headlines, "Cable corridor blocked".to_owned());
                push_unique(
                    &mut detail_lines,
                    "Battery cable corridor extends outside the allowed cavity.".to_owned(),
                );
            }
            BatteryBlockReason::PocketContainment => {
                covered_blockers.insert("case-wall".to_owned());
                push_unique(
                    &mut headlines,
                    "CNC pocket outside cavity · move battery".to_owned(),
                );
                push_unique(
                    &mut detail_lines,
                    "Recessed CNC battery pocket extends outside the allowed cavity.".to_owned(),
                );
            }
            BatteryBlockReason::InvalidDimensions => {
                covered_blockers.insert("battery-dimensions".to_owned());
                push_unique(&mut headlines, "Invalid battery dimensions".to_owned());
                push_unique(
                    &mut detail_lines,
                    "Battery dimensions, coordinates, and angle must be finite and positive."
                        .to_owned(),
                );
            }
            BatteryBlockReason::InvalidDatums => {
                covered_blockers.insert("datums".to_owned());
                push_unique(&mut headlines, "Invalid enclosure stack datums".to_owned());
                push_unique(
                    &mut detail_lines,
                    "Enclosure stack datums are invalid for battery placement.".to_owned(),
                );
            }
        }
    }

    for obstacle in evaluation.obstacles.iter().filter(|o| !o.near) {
        if covered_blockers.contains(&obstacle.blocker_id) {
            continue;
        }
        let headline = obstacle_headline(obstacle, part_references);
        push_unique(&mut headlines, headline);
        push_unique(
            &mut detail_lines,
            crate::case_live_preview::format_obstacle_summary(obstacle),
        );
    }

    let status_label = headlines.into_iter().next()?;
    Some(BatteryPlacementSummary {
        status_label,
        detail_lines,
        tone: StatusBadgeTone::Blocked,
        blocked: true,
        incomplete: false,
    })
}

/// Transform `battery.cable_exit` (stored in board XY) into the battery's
/// local rotated coordinate frame so translated/rotated poses share a canonical
/// local exit direction.
pub(crate) fn battery_local_exit(battery: &MechanicalBattery) -> Vec2 {
    let (x_axis, y_axis) =
        boardstudio_core_mechanical::mechanical::battery_local_frame(battery.angle_deg);
    let rel = Vec2 {
        x: battery.cable_exit.x - battery.at.x,
        y: battery.cable_exit.y - battery.at.y,
    };
    Vec2 {
        x: rel.x * x_axis.x + rel.y * x_axis.y,
        y: rel.x * y_axis.x + rel.y * y_axis.y,
    }
}

/// Format a battery local cable-exit direction for UI comparison.
pub(crate) fn format_local_exit_label(local_exit: Vec2) -> String {
    let len = local_exit.x.hypot(local_exit.y);
    if !len.is_finite() || len <= 1e-6 {
        return "(0.00, 0.00)".to_owned();
    }
    let ux = local_exit.x / len;
    let uy = local_exit.y / len;
    if (ux - 1.0).abs() <= 1e-3 && uy.abs() <= 1e-3 {
        "+X edge".to_owned()
    } else if (ux + 1.0).abs() <= 1e-3 && uy.abs() <= 1e-3 {
        "-X edge".to_owned()
    } else if (uy - 1.0).abs() <= 1e-3 && ux.abs() <= 1e-3 {
        "+Y edge".to_owned()
    } else if (uy + 1.0).abs() <= 1e-3 && ux.abs() <= 1e-3 {
        "-Y edge".to_owned()
    } else {
        format!("({:.2}, {:.2})", local_exit.x, local_exit.y)
    }
}

pub(crate) fn same_local_exit(a: Vec2, b: Vec2) -> bool {
    (a.x - b.x).abs() <= 1e-4 && (a.y - b.y).abs() <= 1e-4
}

/// Non-destructive candidate evaluation preview produced by explicit search
/// before accepting into the placement draft.
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryPlacementCandidatePreview {
    pub battery: MechanicalBattery,
    pub fit: BatteryFitResult,
    pub enclosure_height_mm: f64,
    pub accepted_height_mm: Option<f64>,
    pub current_height_mm: Option<f64>,
    pub height_saving_mm: Option<f64>,
    pub from_blocked: bool,
    pub from_angle_deg: f64,
    pub to_angle_deg: f64,
    pub angle_changed: bool,
    pub from_exit_label: String,
    pub to_exit_label: String,
    pub exit_changed: bool,
    pub min_clearance_mm: f64,
    pub displacement_mm: f64,
    pub evaluated_count: usize,
}

/// Review state for explicit battery placement search (`Find thinner placement` / `Find a fit`).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BatteryProposalState {
    #[default]
    Idle,
    Candidate(BatteryPlacementCandidatePreview),
    NoImprovement {
        reason: String,
    },
    NoFeasibleFit {
        reason: String,
    },
}

/// View projection for [`crate::battery_height_map_overlay::BatteryHeightMapLegend`].
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryHeightMapLegendView {
    pub enabled: bool,
    pub resolution: HeightMapResolution,
    pub completed: usize,
    pub total: usize,
    pub complete: bool,
    pub paused_for_drag: bool,
    pub degraded_notice: Option<String>,
    pub summary: Option<HeightMapScaleSummary>,
    pub low_growth_count: usize,
    pub medium_growth_count: usize,
    pub high_growth_count: usize,
    pub accepted_height_mm: Option<f64>,
}
