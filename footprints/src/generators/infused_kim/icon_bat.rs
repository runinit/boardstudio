//! `infused-kim/icon_bat`: a battery polarity icon on the silkscreen.
//!
//! Ported from `icon_bat.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "ICON"),
    bool("reverse", false),
    num("spacing", 1.0)
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/icon_bat",
    display_name: "icon bat",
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
    let (adjust, side, reverse, rot) = (
        p.number("spacing") / 2.0,
        p.side(),
        p.flag("reverse"),
        p.rotation(),
    );
    let mut w = SexprWriter::kicad5(1024, rot);
    w.mod_head("icon_bat", "64461058", p, Some("virtual"));

    if side == "F" || reverse {
        w.ref_text(p, [0.0, 3.0], Some(rot), "F.SilkS")
            .circle(
                [-0.55 - adjust, 0.0],
                [-0.05 - adjust, 0.0],
                "F.SilkS",
                0.1,
                None,
            )
            .line([-0.55 - adjust, -0.3, -0.55 - adjust, 0.3], "F.SilkS", 0.1)
            .line([-0.85 - adjust, 0.0, -0.25 - adjust, 0.0], "F.SilkS", 0.1)
            .circle(
                [0.55 + adjust, 0.0],
                [1.05 + adjust, 0.0],
                "F.SilkS",
                0.1,
                None,
            )
            .line([0.25 + adjust, 0.0, 0.85 + adjust, 0.0], "F.SilkS", 0.1);
    }
    if side == "B" || reverse {
        let layer = side_layer("B", "SilkS");
        w.circle(
            [-0.55 - adjust, 0.0],
            [-1.05 - adjust, 0.0],
            layer,
            0.1,
            None,
        )
        .line([-0.25 - adjust, 0.0, -0.85 - adjust, 0.0], layer, 0.1)
        .circle([0.55 + adjust, 0.0], [0.05 + adjust, 0.0], layer, 0.1, None)
        .line([0.55 + adjust, -0.3, 0.55 + adjust, 0.3], layer, 0.1)
        .line([0.85 + adjust, 0.0, 0.25 + adjust, 0.0], layer, 0.1);
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}
