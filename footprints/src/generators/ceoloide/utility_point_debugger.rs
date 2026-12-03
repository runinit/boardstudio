//! `ceoloide/utility_point_debugger`: a crosshair marking the part's origin.
//!
//! Ported from `utility_point_debugger.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @infused-kim + @ceoloide improvements
//!
//! The source labelled the crosshair with a point name that never existed and
//! printed "undefined"; the label is now empty.
use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::CROSSHAIR;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(side, str("designator", "P"), bool("enabled", true));

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/utility_point_debugger",
    display_name: "utility point debugger",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

fn body(p: &RenderContext<'_>) -> Result<String> {
    if !p.flag("enabled") {
        return Ok(String::new());
    }
    let mut w = SexprWriter::kicad7(1024, p.rotation());
    w.fp_head("ceoloide:utility_point_debugger", "F.Cu", p)
        .raw("\n  (property \"Reference\"")
        .quoted(p.reference())
        .raw(" (at 0 2) (layer \"Dwgs.User\") (effects (font (size 1 1) (thickness 0.15))))")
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
        .raw("\n)\n");
    Ok(w.finish())
}
