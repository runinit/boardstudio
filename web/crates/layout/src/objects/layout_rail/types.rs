use crate::runtime::Runtime;
use boardstudio_model::model::ProjectDoc;
pub use boardstudio_web_layout_core::layout_rail_tool::{
    LayoutTransformTool, ToolActivation, activate_transform_tool,
};
use std::rc::Rc;

pub(in crate::objects) const GLYPH_ANCHOR: &str =
    "M0-2.5V5M-3-.5h6M-4.5 2.2a4.5 4.5 0 0 0 9 0M0-5.6a1.5 1.5 0 1 0 .01 0";

#[derive(Clone)]
pub struct LayoutTransformRuntime(pub Rc<Runtime>);
impl PartialEq for LayoutTransformRuntime {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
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
