//! Canonical hardware-placement review types shared by the scoped draft
//! controller (`case_viewport::placement_draft`) and the right-dock Hardware
//! Placement panel (`mechanical_settings::hardware_placement`).
//!
//! Each type is the union of the two former copies, so both owners can adopt
//! it without the conversion glue between them.

// Adopted by Wave 3B-2, which deletes the per-owner duplicates.
#![allow(dead_code)]

use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
    PlacementDraft, PlacementObstacleKind,
};
use boardstudio_model::model::Vec2;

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
        summary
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
