//! `infused-kim/mounting_hole`: a plated mounting hole, round or oval.
//!
//! Ported from `mounting_hole.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "H"),
    num("outline", 0.8),
    num("drill", 2.2),
    num("drill_y", 0.0)
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/mounting_hole",
    display_name: "mounting hole",
    kind: PartKind::Custom,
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
    let drill = p.number("drill");
    let drill_y = if p.number("drill_y") == 0.0 {
        drill
    } else {
        p.number("drill_y")
    };
    let pad = p.number("outline") * 2.0;
    let (sx, sy) = (drill + pad, drill_y + pad);
    let (cx, cy) = (sx / 2.0 + 0.25, sy / 2.0 + 0.25);

    let mut w = SexprWriter::kicad5(1024, 180.0);
    w.mod_head("mounting_hole", "64B5A986", p, None)
        .ref_text(p, [0.0, 3.0], None, "F.SilkS");
    if sx == sy {
        w.tht(
            "",
            "circle",
            [0.0, 0.0],
            [sx, sy],
            Drill::Circle(drill),
            None,
        )
        .circle([0.0, 0.0], [-cx, 0.0], "F.CrtYd", 0.05, None)
        .circle([0.0, 0.0], [-cx, 0.0], "B.CrtYd", 0.05, None);
    } else {
        w.tht(
            "",
            "oval",
            [0.0, 0.0],
            [sx, sy],
            Drill::Oval(drill, drill_y),
            None,
        );
        for (layer, segs) in [
            (
                "F.CrtYd",
                [
                    [cx, -cy, cx, cy],
                    [-cx, -cy, -cx, cy],
                    [-cx, cy, cx, cy],
                    [-cx, -cy, cx, -cy],
                ],
            ),
            (
                "B.CrtYd",
                [
                    [-cx, cy, cx, cy],
                    [-cx, cy, -cx, -cy],
                    [-cx, -cy, cx, -cy],
                    [cx, cy, cx, -cy],
                ],
            ),
        ] {
            for s in segs {
                w.line(s, layer, 0.05);
            }
        }
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}
