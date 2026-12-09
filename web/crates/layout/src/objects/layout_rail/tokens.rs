use super::types::{
    GLYPH_ANCHOR, GLYPH_ARROWS, GLYPH_BEND, GLYPH_FOUR, GLYPH_ROTATE, GLYPH_SPLAY,
    LayoutTransformTool as T,
};
use dioxus::prelude::*;

pub(in crate::objects) fn glyph(tool: T, quick: bool, deg: f64, stroke: &str) -> Element {
    let s = format!(
        "fill:none;stroke:{stroke};stroke-width:1.5px;stroke-linecap:round;stroke-linejoin:round;vector-effect:non-scaling-stroke"
    );
    match (tool, quick) {
        (T::Stagger | T::Offset, false) | (T::Spread, _) => {
            rsx! { g { transform: "rotate({deg})", path { d: "{GLYPH_ARROWS}", style: "{s}" } } }
        }
        (T::Stagger | T::Offset, true) | (T::Shift | T::Move, _) => {
            rsx! { g { transform: "scale(1.5)", path { d: "{GLYPH_FOUR}", style: "{s}" } } }
        }
        (T::Bend, _) => rsx! { path { d: "{GLYPH_BEND}", style: "{s}" } },
        (T::Splay, _) => rsx! { path { d: "{GLYPH_SPLAY}", style: "{s}" } },
        (T::Rotate, _) => rsx! { path { d: "{GLYPH_ROTATE}", style: "{s}" } },
        (T::Anchor, _) => rsx! { path { d: "{GLYPH_ANCHOR}", style: "{s}" } },
        (T::Origin, _) => rsx! {},
    }
}

