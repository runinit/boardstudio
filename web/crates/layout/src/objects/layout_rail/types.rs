use super::super::TreeContext;
use super::super::layout_toolbar::GestureSnapInputs;
use crate::runtime::Runtime;
use boardstudio_model::model::{Matrix, MatrixScene, ProjectDoc, Vec2};
pub use boardstudio_web_layout_core::layout_rail_tool::{
    LayoutTransformTool, ToolActivation, activate_transform_tool,
};
use boardstudio_web_ui_shared::dom::SvgElement;
use dioxus::prelude::*;
use std::rc::Rc;

pub(in crate::objects) type SurfaceRef = Rc<std::cell::RefCell<Option<SvgElement>>>;

pub(super) const ANCHOR_ERR: &str = "The matrix is anchored to a key that is not laid out.";
pub(super) const GLYPH_ARROWS: &str = "M-5 0h10M-3 -2l-2 2 2 2M3 -2l2 2-2 2";
pub(super) const GLYPH_FOUR: &str = "M0 -3.2v6.4M-3.2 0h6.4M-1.4 -1.8 0 -3.2l1.4 1.4M-1.4 1.8 0 3.2l1.4 -1.4M-1.8 -1.4-3.2 0l1.4 1.4M1.8 -1.4 3.2 0l-1.4 1.4";
pub(super) const GLYPH_SPLAY: &str = "M-5 4A9 9 0 0 1 4 -5M1.5 -6.5 4 -5l-1.3 2.4M-5 4h2";
pub(super) const GLYPH_BEND: &str = "M-4 5C-4 0-1-4 4-4M1.5-6 4-4 1.5-2";
pub(super) const GLYPH_ROTATE: &str = "M4.5 -2A5 5 0 1 1 -2 -4.6M4.6 -5v3h-3";
pub(in crate::objects) const GLYPH_ANCHOR: &str =
    "M0-2.5V5M-3-.5h6M-4.5 2.2a4.5 4.5 0 0 0 9 0M0-5.6a1.5 1.5 0 1 0 .01 0";

#[derive(Clone)]
pub struct LayoutTransformRuntime(pub Rc<Runtime>);
impl PartialEq for LayoutTransformRuntime {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Delete action exposed on the floating `#handleRail`.
#[derive(Clone, PartialEq)]
pub struct RailDeleteAction {
    pub label: &'static str,
    pub enabled: bool,
    pub on_delete: EventHandler<()>,
}

/// What the rail draws over: a matrix selection with its evaluated scene, or one independent part.
#[derive(Clone, PartialEq)]
pub enum RailTarget {
    Matrix {
        matrix: Rc<Matrix>,
        projection: Rc<MatrixScene>,
        context: TreeContext,
    },
    Part {
        part_id: String,
        snap: GestureSnapInputs,
        on_focus_half: EventHandler<()>,
    },
}

#[derive(Clone)]
pub(super) struct Token(
    pub(super) LayoutTransformTool,
    pub(super) &'static str,
    pub(super) String,
    pub(super) f64,
    pub(super) bool,
);

pub(super) type StagePlane = Callback<(f64, f64), Option<(Vec2, f64)>>;
pub(super) type RailPlacement = (f64, f64, bool, f64);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RailShelfState {
    Closed,
    Hover,
    Pinned,
}

pub(super) fn context_column(context: &TreeContext) -> Option<u32> {
    match context {
        TreeContext::Column { column, .. } | TreeContext::Key { column, .. } => Some(*column),
        TreeContext::Component { column, .. } => *column,
        _ => None,
    }
}

pub(super) fn focus_pt(m: &Matrix, p: &MatrixScene) -> Vec2 {
    p.cells
        .iter()
        .find(|c| c.enabled)
        .or(p.cells.first())
        .map_or(m.origin, |c| c.pose.at)
}

pub(in crate::objects) fn part_courtyard_top(doc: &ProjectDoc, def_id: &str) -> f64 {
    doc.definitions
        .iter()
        .find(|d| d.id == def_id)
        .and_then(|d| d.courtyard.iter().map(|p| p.y).reduce(f64::max))
        .filter(|t| t.is_finite())
        .unwrap_or(0.0)
}

/// Top world `+y` extent of a part's courtyard after applying its rotation,
/// falling back to `9.0` mm for switches without an explicit courtyard.
pub fn part_world_top_offset(doc: &ProjectDoc, part: &boardstudio_model::model::Part) -> f64 {
    let def = doc.definitions.iter().find(|d| d.id == part.definition_id);
    let (sin, cos) = part.pose.rotation.to_radians().sin_cos();
    let mirrored = part.side == boardstudio_model::model::Side::Back;
    if let Some(top) = def
        .and_then(|d| {
            d.courtyard
                .iter()
                .map(|p| {
                    let x = if mirrored { -p.x } else { p.x };
                    x * sin + p.y * cos
                })
                .reduce(f64::max)
        })
        .filter(|y| y.is_finite() && *y > 0.0)
    {
        return top;
    }
    if def.is_some_and(|d| d.kind == boardstudio_model::model::PartKind::Switch) {
        9.0
    } else {
        part_courtyard_top(doc, &part.definition_id)
    }
}

/// Flip the live drag value readout below the rail when the clamped rail top
/// sits near the stage top edge so it never clips.
#[must_use]
pub(in crate::objects) const fn rail_value_below(rail_top: f64) -> bool {
    rail_top < 36.0
}

#[cfg(test)]
mod rail_value_tests {
    use super::rail_value_below;

    #[test]
    fn value_readout_flips_below_near_top_edge() {
        assert!(rail_value_below(8.0));
        assert!(rail_value_below(35.9));
        assert!(!rail_value_below(36.0));
        assert!(!rail_value_below(120.0));
    }
}
