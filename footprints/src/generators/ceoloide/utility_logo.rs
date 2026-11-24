//! `ceoloide/utility_logo`: a silkscreen logo polygon, optionally on both sides.
//!
//! Ported from `utility_ergogen_logo.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @dieseltravis + @ceoloide improvements
//!
//! The source was named `utility_ergogen_logo`; the plan renames it so that no
//! persisted identifier contains `ergogen`.
use crate::Result;
use crate::context::RenderContext;
use crate::number::js_to_fixed;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "LOGO"),
    str("layer", "SilkS"),
    bool("reversible", false),
    num("scale", 1.0)
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/utility_logo",
    display_name: "utility logo",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@dieseltravis + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

const POINTS: &str = "2.501231 0 2.501231 2.501231 0 2.501231 -2.50123 2.501231 -2.50123 1.013088 -1.738355 1.013088 -0.021885 1.009917 1.694584 1.006746 1.697905 0.662827 1.701225 0.318907 1.52891 0.490867 1.356594 0.662827 -0.19088 0.662827 -1.738355 0.662827 -1.738355 0.837957 -1.738355 1.013088 -2.50123 1.013088 -2.50123 0.150074 -1.394101 0.150074 -0.637478 0.150074 0.119144 0.150074 0.293895 -0.025012 0.468646 -0.200098 -0.287976 -0.200098 -1.044599 -0.200098 -1.21935 -0.025012 -1.394101 0.150074 -2.50123 0.150074 -2.50123 0 -2.50123 -1.063023 -1.738355 -1.063023 -1.738355 -0.887937 -1.738355 -0.71285 -0.190545 -0.71285 1.357266 -0.71285 1.525751 -0.544017 1.578342 -0.491483 1.624575 -0.445614 1.661679 -0.409133 1.686885 -0.384763 1.697422 -0.375226 1.697537 -0.375184 1.698399 -0.387158 1.699177 -0.420952 1.69984 -0.473372 1.700359 -0.541225 1.700701 -0.62132 1.700836 -0.710463 1.700837 -0.719103 1.700837 -1.063023 -0.018759 -1.063023 -1.738355 -1.063023 -2.50123 -1.063023 -2.50123 -2.50123 0 -2.50123 2.501231 -2.50123";

fn emit_polygon(w: &mut SexprWriter, side: &str, layer: &str, scale: f64, mirrored: bool) {
    let sx_dir = if mirrored { -1.0 } else { 1.0 };
    w.raw("\n  (fp_poly (pts");
    let mut it = POINTS.split_whitespace();
    while let (Some(xs), Some(ys)) = (it.next(), it.next()) {
        let (x, y) = (
            xs.parse::<f64>().unwrap_or(0.0),
            ys.parse::<f64>().unwrap_or(0.0),
        );
        w.raw(" (xy ")
            .raw(&js_to_fixed(x * scale * sx_dir, 6))
            .raw(" ")
            .raw(&js_to_fixed(y * scale, 6))
            .close();
    }
    w.raw(") (stroke (width 0.01) (type solid)) (fill solid) (layer")
        .quoted(&format!("{side}.{layer}"))
        .raw("))");
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (side, layer, scale, rot) = (p.side(), p.text("layer"), p.number("scale"), p.rotation());
    let mut w = SexprWriter::kicad7(2048, rot);
    w.fp_head("ceoloide:utility_logo", side_layer(side, "Cu"), p)
        .ref_prop(p, [scale * 4.572, 0.0], Some(rot), side_layer(side, "Fab"))
        .atom("(attr exclude_from_pos_files exclude_from_bom)");
    if p.flag("reversible") {
        emit_polygon(&mut w, "F", layer, scale, false);
        emit_polygon(&mut w, "B", layer, scale, true);
    } else {
        emit_polygon(&mut w, side, layer, scale, side == "B");
    }
    w.raw("\n)\n");
    Ok(w.finish())
}
