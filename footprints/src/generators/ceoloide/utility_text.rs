//! `ceoloide/utility_text`: board text, optionally mirrored onto both sides.
//!
//! Ported from `utility_text.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Authors: @infused-kim + @ceoloide & @dieseltravis improvements
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "TXT"),
    str("layer", "SilkS"),
    bool("reversible", false),
    num("thickness", 0.15),
    num("height", 1.0),
    num("width", 1.0),
    bool("mirrored", false),
    bool("knockout", false),
    bool("bold", false),
    bool("italic", false),
    str("align", ""),
    str("face", ""),
    str("text", ""),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/utility_text",
    display_name: "utility text",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim + @ceoloide & @dieseltravis improvements",
    },
    body: crate::registry::Body::Text(body),
};

fn emit_text_on(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    side: &str,
    align: &str,
    mirrored: bool,
) {
    let face = p.text("face");
    w.raw("\n  (gr_text")
        .quoted(p.text("text"))
        .raw(" ")
        .raw(&p.at())
        .raw(" (layer")
        .quoted(&format!("{side}.{}", p.text("layer")));
    if p.flag("knockout") {
        w.raw(" knockout");
    }
    w.raw(") (effects (font");
    if !face.is_empty() {
        w.raw(" (face").quoted(face).close();
    }
    w.raw(" (size")
        .pair(p.number("height"), p.number("width"))
        .raw(") (thickness")
        .num(p.number("thickness"))
        .close();
    if p.flag("bold") {
        w.raw(" (bold yes)");
    }
    if p.flag("italic") {
        w.raw(" (italic yes)");
    }
    w.close();
    if !align.is_empty() || mirrored {
        w.raw(" (justify ").raw(align);
        if mirrored {
            w.raw(" mirror");
        }
        w.close();
    }
    w.raw("))\n");
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let align = p.text("align");
    let mut w = SexprWriter::kicad7(512, 0.0);
    if p.flag("reversible") {
        emit_text_on(&mut w, p, "F", align, false);
        emit_text_on(&mut w, p, "B", align, true);
    } else {
        emit_text_on(&mut w, p, p.side(), align, p.flag("mirrored"));
    }
    Ok(w.finish())
}
