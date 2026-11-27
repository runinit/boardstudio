//! `ceoloide/diode_tht_sod123`
//!
//! Ported from `diode_tht_sod123.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Authors: @ergogen + (@infused-kim, @ceoloide, @achamian, @im-AMS improvements)
use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::generators::util::emit_courtyard_rect;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "D"), bool("reversible", false), bool("include_traces_vias", false),
    num("trace_distance", 1.2), num("trace_width", 0.25), num("via_size", 0.6), num("via_drill", 0.3),
    bool("include_tht", false), bool("include_thru_hole_smd_pads", false),
    model_c("diode", "${KIPRJMOD}/models/boardstudio/infused-kim/Diode_1N4148W.step", "[0,0,0.7]", "[-90,0,0]", "[1,1,1]"),
    nets["from", "to"], bool("use_vishay_1n4148w_land_pattern", false),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/diode_tht_sod123",
    display_name: "diode tht sod123",
    kind: PartKind::Passive,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@ergogen + (@infused-kim, @ceoloide, @achamian, @im-AMS improvements)",
    },
    body: crate::registry::Body::Text(body),
};

const SILK: &str = "0.25 0 0.75 0; 0.25 0.4 -0.35 0; 0.25 -0.4 0.25 0.4; -0.35 0 0.25 -0.4; -0.35 0 -0.35 0.55; -0.35 0 -0.35 -0.55; -0.75 0 -0.35 0";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let use_vishay = p.flag("use_vishay_1n4148w_land_pattern");
    if use_vishay
        && (!(p.side() == "F" || p.side() == "B")
            || p.flag("reversible")
            || p.flag("include_tht")
            || p.flag("include_thru_hole_smd_pads")
            || p.flag("include_traces_vias"))
    {
        return Err(GeneratorError::rejected(
            SPEC.source,
            Some("use_vishay_1n4148w_land_pattern"),
            "diode_tht_sod123: use_vishay_1n4148w_land_pattern requires side F or B, reversible: false, include_tht: false, include_thru_hole_smd_pads: false, and include_traces_vias: false",
        ));
    }
    if p.flag("include_thru_hole_smd_pads") && !p.flag("reversible") {
        return Err(GeneratorError::rejected(
            SPEC.source,
            Some("include_thru_hole_smd_pads"),
            "diode_tht_sod123: include_thru_hole_smd_pads requires reversible: true",
        ));
    }

    let (side, reversible, hole_pads, rot) = (
        p.side(),
        p.flag("reversible"),
        p.flag("include_thru_hole_smd_pads"),
        p.rotation(),
    );
    let (ref_side, to_net, from_net) = (
        if reversible { "F" } else { side },
        p.net("to"),
        p.net("from"),
    );
    let mut w = SexprWriter::kicad7(4096, rot);
    w.fp_head("ceoloide:diode_tht_sod123", side_layer(ref_side, "Cu"), p)
        .ref_prop(p, [0.0, 0.0], Some(rot), side_layer(ref_side, "SilkS"));

    let courtyard = if p.flag("include_tht") {
        [-5.02, -1.21, 5.02, 1.21]
    } else {
        [-2.35, -1.05, 2.35, 1.05]
    };
    emit_courtyard_rect(&mut w, side, reversible, courtyard);

    let (px, pw, ph) = if use_vishay {
        (1.675, 0.85, 0.85)
    } else {
        (1.65, 0.9, 1.2)
    };
    for (active, silk, layers) in [
        (
            side == "F" || reversible,
            "F.SilkS",
            "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
        ),
        (
            side == "B" || reversible,
            "B.SilkS",
            "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
        ),
    ] {
        if active {
            w.draw(silk, "0.1", SILK);
            if !hole_pads {
                w.smd("1", [-px, 0.0], [pw, ph], layers, Some(to_net)).smd(
                    "2",
                    [px, 0.0],
                    [pw, ph],
                    layers,
                    Some(from_net),
                );
            }
        }
    }
    if p.flag("include_tht") {
        w.tht(
            "1",
            "rect",
            [-3.81, 0.0],
            [1.778, 1.778],
            Drill::Circle(0.9906),
            Some(to_net),
        )
        .tht(
            "2",
            "circle",
            [3.81, 0.0],
            [1.905, 1.905],
            Drill::Circle(0.9906),
            Some(from_net),
        );
    }
    if reversible && hole_pads {
        const L: &str = "\"*.Cu\" \"*.Paste\" \"*.Mask\"";
        w.raw("\n  (property \"Description\" \"Thru-hole SMD pads, *NOT* via-in-pad (do not plug or tent).\" (at 0 0 0) (unlocked yes) (layer \"F.Fab\") (hide yes) (effects (font (size 1.27 1.27))))")
            .tht_at("1", "rect", ([-1.65, 0.0], Some(rot)), [0.9, 1.2], Drill::Circle(0.3), (L, Some(to_net)))
            .tht_at("2", "rect", ([1.65, 0.0], Some(rot)), [0.9, 1.2], Drill::Circle(0.3), (L, Some(from_net)));
    }
    if !p.text("diode_3dmodel_filename").is_empty() {
        for name in [
            "diode_3dmodel_xyz_offset",
            "diode_3dmodel_xyz_scale",
            "diode_3dmodel_xyz_rotation",
        ] {
            p.vec3(name)?;
        }
        w.model_p(
            p,
            "diode",
            [0, 1, 2].map(|i| p.component("diode_3dmodel_xyz_offset", i)),
            [0, 1, 2].map(|i| p.component("diode_3dmodel_xyz_rotation", i)),
        );
    }
    w.raw("\n  )\n");

    if reversible && p.flag("include_traces_vias") {
        let tw = p.number("trace_width");
        if p.flag("include_tht") {
            for (a, b, net) in [
                ([3.81, 0.0], [1.65, 0.0], from_net.index),
                ([-1.65, 0.0], [-3.81, 0.0], to_net.index),
            ] {
                w.seg(p, a, b, tw, ("F.Cu", None), net)
                    .seg(p, a, b, tw, ("B.Cu", None), net);
            }
        } else if !hole_pads {
            let vz = [p.number("via_size"), p.number("via_drill")];
            let td = p.number("trace_distance");
            for (x0, x1, net) in [
                (1.65, 1.65 + td, from_net.index),
                (-1.65, -1.65 - td, to_net.index),
            ] {
                w.seg(p, [x0, 0.0], [x1, 0.0], tw, ("F.Cu", None), net)
                    .via(p, [x1, 0.0], vz, None, net)
                    .seg(p, [x1, 0.0], [x0, 0.0], tw, ("B.Cu", None), net);
            }
        }
    }
    Ok(w.finish())
}
