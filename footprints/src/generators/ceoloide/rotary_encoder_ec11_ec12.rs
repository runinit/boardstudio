//! `ceoloide/rotary_encoder_ec11_ec12`
//!
//! Ported from `rotary_encoder_ec11_ec12.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::generators::util::emit_courtyard_rect;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "RE"), bool("reversible", false), bool("include_momentary_switch_pads", true),
    bool("include_plate_hole_marking", false), bool("include_silkscreen", true), bool("include_plated_mounting_holes", true),
    num("mounting_holes_position", 5.6), num("mounting_holes_height", 2.3), num("mounting_holes_width", 1.5),
    num("encoder_pads_position", 7.5), num("signal_hole_width", 1.0), num("signal_hole_height", 0.5),
    model_c("encoder", "", "[0,0,0]", "[0,0,0]", "[1,1,1]"),
    net_defaults[("S1", ""), ("S2", ""), ("A", "RE_A"), ("B", "GND"), ("C", "RE_C")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/rotary_encoder_ec11_ec12",
    display_name: "rotary encoder ec11 ec12",
    kind: PartKind::Encoder,
    matrix_terminals: Some(("S1", "S2")),
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (hw, hh) = (
        p.number("signal_hole_width"),
        p.number("signal_hole_height"),
    );
    if [hw, hh].iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err(GeneratorError::rejected(
            SPEC.source,
            Some("signal_hole_width"),
            "Encoder signal hole dimensions must be positive numbers",
        ));
    }
    for name in [
        "encoder_3dmodel_xyz_offset",
        "encoder_3dmodel_xyz_rotation",
        "encoder_3dmodel_xyz_scale",
    ] {
        p.vec3(name)?;
    }

    let (side, rot) = (p.side(), p.rotation());
    let text_sfx = if p.flag("include_silkscreen") {
        "SilkS"
    } else {
        "Fab"
    };
    // Equal dimensions emit a round drill for part-specific mounting patterns.
    let drill = if hw == hh {
        Drill::Circle(hw)
    } else {
        Drill::Oval(hw, hh)
    };
    let (pw, ph) = (hw + 0.6, hh + 0.6);

    let mut w = SexprWriter::kicad7(4096, rot);
    w.fp_head(
        "ceoloide:rotary_encoder_ec11_ec12",
        side_layer(side, "Cu"),
        p,
    )
    .raw("\n  (property \"Reference\"")
    .quoted(p.reference())
    .raw(" (at 0 -8.5)")
    .layer_tok(side_layer(side, text_sfx), true)
    .raw(" (effects (font (size 1 1) (thickness 0.15))")
    .raw(if side == "B" {
        " (justify mirror)))"
    } else {
        "))"
    });
    if p.flag("reversible") {
        let rev_side = if side == "B" { "F" } else { "B" };
        w.text(
            "user",
            p.reference(),
            [0.0, -8.5],
            None,
            side_layer(rev_side, text_sfx),
            (side == "F").then_some("mirror"),
        );
    }
    w.atom("(attr through_hole)");

    let enc_y = p.number("encoder_pads_position");
    for (name, x, net) in [("A", 2.5, "A"), ("B", 0.0, "B"), ("C", -2.5, "C")] {
        w.tht(name, "oval", [x, enc_y], [pw, ph], drill, Some(p.net(net)));
    }
    if p.flag("include_momentary_switch_pads") {
        for (name, x, net) in [("S1", -2.5, "S1"), ("S2", 2.5, "S2")] {
            w.tht(name, "oval", [x, -7.0], [pw, ph], drill, Some(p.net(net)));
        }
    }
    let (mp_x, mp_h, mp_w, mp_rot) = (
        p.number("mounting_holes_position"),
        p.number("mounting_holes_height"),
        p.number("mounting_holes_width"),
        rot - 90.0,
    );
    w.rot(mp_rot);
    if p.flag("include_plated_mounting_holes") {
        for (x, chamfer) in [
            (-mp_x, "top_right top_left"),
            (mp_x, "bottom_right bottom_left"),
        ] {
            w.raw("\n  (pad \"\" thru_hole roundrect").at([x, 0.0], Some(mp_rot))
                .raw(" (size").pair(mp_h + 0.3, mp_w + 0.3).raw(") (drill oval").pair(mp_h, mp_w)
                .raw(") (layers \"*.Cu\" \"*.Mask\") (roundrect_rratio 0) (chamfer_ratio 0.2) (chamfer ").raw(chamfer).raw("))");
        }
    } else {
        for x in [-mp_x, mp_x] {
            w.npth("oval", [x, 0.0], [mp_h, mp_w], Drill::Oval(mp_h, mp_w));
        }
    }
    if p.flag("include_plate_hole_marking") {
        w.rect([-5.9, -6.0, 5.9, 6.0], "Dwgs.User", 0.15, Some("none"));
    }
    let tab_excess = if p.flag("include_plated_mounting_holes") {
        0.3
    } else {
        0.0
    };
    let hx = 6.0_f64
        .max(mp_x.abs() + (mp_w + tab_excess) / 2.0)
        .max(2.5 + pw / 2.0)
        + 0.25;
    let tab_hy = 6.0_f64.max((mp_h + tab_excess) / 2.0);
    let mut top = (-tab_hy).min(enc_y - ph / 2.0);
    if p.flag("include_momentary_switch_pads") {
        top = top.min(-7.0 - ph / 2.0);
    }
    let bottom = tab_hy.max(enc_y + ph / 2.0);
    emit_courtyard_rect(
        &mut w,
        side,
        p.flag("reversible"),
        [-hx, top - 0.25, hx, bottom + 0.25],
    );
    w.model_p(
        p,
        "encoder",
        [0, 1, 2].map(|i| p.component("encoder_3dmodel_xyz_offset", i)),
        [0, 1, 2].map(|i| p.component("encoder_3dmodel_xyz_rotation", i)),
    )
    .raw("\n  )\n");
    Ok(w.finish())
}
