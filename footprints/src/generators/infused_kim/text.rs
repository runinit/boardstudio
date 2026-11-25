//! `infused-kim/text`: silkscreen text on the front, back or both sides.
//!
//! Ported from `text.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "TXT"),
    bool("reverse", false),
    str("text", "Awesomeness"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/text",
    display_name: "text",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim",
    },
    body: crate::registry::Body::Text(body),
};

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (side, reverse, text, at) = (p.side(), p.flag("reverse"), p.text("text"), p.at());
    let mut w = SexprWriter::kicad5(256, 0.0);
    if side == "F" || reverse {
        w.raw("\n  (gr_text")
            .quoted(text)
            .atom(&at)
            .raw(" (layer F.SilkS) (effects (font (size 1 1) (thickness 0.15))))\n");
    }
    if side == "B" || reverse {
        w.raw("\n  (gr_text").quoted(text).atom(&at).raw(
            " (layer B.SilkS) (effects (font (size 1 1) (thickness 0.15)) (justify mirror)))\n",
        );
    }
    Ok(w.finish())
}
