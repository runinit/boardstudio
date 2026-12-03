//! `infused-kim/point_debugger`: a crosshair marking the part's origin.
//!
//! Ported from `point_debugger.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
//!
//! The source labelled the crosshair with a point name that never existed and
//! printed `undefined`; the label is now an empty string.
use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::{CROSSHAIR, atom_or_string};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(side, str("designator", "P"), bool("enabled", true));

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/point_debugger",
    display_name: "point debugger",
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
    if !p.flag("enabled") {
        return Ok(String::new());
    }
    let mut w = SexprWriter::kicad5(512, p.rotation());
    w.mod_head("point_debugger", "64B42FA5", p, None)
        .text_ex(
            "reference",
            &atom_or_string(p.reference()),
            false,
            ([0.0, 2.0], None),
            "F.SilkS",
            crate::sexpr_writer::TextStyle {
                font: [1.0, 1.0, 0.15],
                justify: None,
                unlocked: false,
            },
        )
        .draw("Dwgs.User", "0.05", CROSSHAIR)
        .text_ex(
            "user",
            "",
            true,
            ([-0.3, -0.05], Some(p.rotation())),
            "Dwgs.User",
            crate::sexpr_writer::TextStyle {
                font: [0.0254, 0.0254, 0.001],
                justify: None,
                unlocked: false,
            },
        )
        .raw("\n  )\n");
    Ok(w.finish())
}
