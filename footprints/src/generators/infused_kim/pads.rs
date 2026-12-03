//! `infused-kim/pads`: a row of surface-mount pads with optional labels.
//!
//! Ported from `pads.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::generators::util::{emit_courtyard_rect, side_label_justify};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "PAD"), bool("reverse", true), num("width", 1.25), num("height", 2.5),
    num("space", 2.0), bool("mirror", true), num("pads", 2.0),
    net_defaults[("net_1", "PAD_1"), ("net_2", "PAD_2"), ("net_3", "PAD_3"), ("net_4", "PAD_4"), ("net_5", "PAD_5"), ("net_6", "PAD_6")],
    strs[("label_1", ""), ("label_2", ""), ("label_3", ""), ("label_4", ""), ("label_5", ""), ("label_6", "")],
    bool("label_at_bottom", false),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/pads",
    display_name: "pads",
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

fn emit_pads_side(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    items: &[(&NetRef, &str)],
    layer: &str,
    rev: bool,
) {
    let (width, height, space, rot, bot) = (
        p.number("width"),
        p.number("height"),
        p.number("space"),
        p.rotation(),
        p.flag("label_at_bottom"),
    );
    let label_y = (height / 2.0 + 0.2) * if bot { 1.0 } else { -1.0 };
    let layers = if layer == "F" {
        "F.Cu F.Paste F.Mask"
    } else {
        "B.Cu B.Paste B.Mask"
    };
    let n = items.len();
    for idx in 0..n {
        let &(net, label) = &items[if rev { n - 1 - idx } else { idx }];
        let x = (width + space) * (idx as f64 - (n as f64 - 1.0) / 2.0);
        w.smd(
            &(idx + 1).to_string(),
            [x, 0.0],
            [width, height],
            layers,
            Some(net),
        );
        if !label.is_empty() {
            w.text_ex(
                "user",
                label,
                true,
                ([x, label_y], Some(90.0 + rot)),
                side_layer(layer, "SilkS"),
                crate::sexpr_writer::TextStyle {
                    font: [1.0, 1.0, 0.1],
                    justify: Some(side_label_justify(rot, bot, layer)),
                    unlocked: false,
                },
            );
        }
    }
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let count = p.number("pads").min(6.0);
    let mut items = Vec::new();
    let mut i = 0usize;
    while (i as f64) < count {
        items.push((
            p.net(&format!("net_{}", i + 1)),
            p.text(&format!("label_{}", i + 1)),
        ));
        i += 1;
    }
    let (side, reverse, mirror) = (p.side(), p.flag("reverse"), p.flag("mirror"));
    let mut w = SexprWriter::kicad5(2048, p.rotation());
    w.mod_head("pads", "6446BF3D", p, Some("smd"))
        .ref_text(p, [0.0, 2.2], None, "F.SilkS");
    if side == "F" || reverse {
        emit_pads_side(&mut w, p, &items, "F", false);
    }
    if side == "B" || reverse {
        emit_pads_side(&mut w, p, &items, "B", mirror);
    }
    if !items.is_empty() {
        let n = items.len() as f64;
        let total_w = n * p.number("width") + (n - 1.0) * p.number("space");
        let hx = total_w / 2.0 + 0.25;
        let hy = p.number("height") / 2.0 + 0.25;
        w.style(StrokeStyle::LayerStroke);
        emit_courtyard_rect(&mut w, side, reverse, [-hx, -hy, hx, hy]);
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}
