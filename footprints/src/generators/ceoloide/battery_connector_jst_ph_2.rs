//! `ceoloide/battery_connector_jst_ph_2`
//!
//! Ported from `battery_connector_jst_ph_2.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "JST"), bool("reversible", false), bool("include_traces", true),
    num("trace_width", 0.25), bool("include_silkscreen", true), bool("include_fabrication", true), bool("include_courtyard", true),
    model_c("battery_connector", "${KIPRJMOD}/models/boardstudio/kicad/JST_PH_S2B-PH-K_1x02_P2.00mm_Horizontal.step", "[]", "[]", "[1,1,1]"),
    net_defaults[("BAT_P", "BAT_P"), ("BAT_N", "GND")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/battery_connector_jst_ph_2",
    display_name: "battery connector jst ph 2",
    kind: PartKind::Connector,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

const FAB_F: &str = "-2.95 -1.35 -2.95 6.25; -2.95 6.25 2.95 6.25; -2.25 -1.35 -2.95 -1.35; -2.25 0.25 -2.25 -1.35; 2.25 -1.35 2.25 0.25; 2.25 0.25 -2.25 0.25; 2.95 -1.35 2.25 -1.35; 2.95 6.25 2.95 -1.35";
const FAB_B: &str = "-2.95 -1.35 -2.25 -1.35; -2.95 6.25 -2.95 -1.35; -2.25 -1.35 -2.25 0.25; -2.25 0.25 2.25 0.25; 2.25 -1.35 2.95 -1.35; 2.25 0.25 2.25 -1.35; 2.95 -1.35 2.95 6.25; 2.95 6.25 -2.95 6.25";
const CRTYD: &str =
    "-3.45 -1.85 -3.45 10.5; -3.45 10.5 3.45 10.5; 3.45 -1.85 -3.45 -1.85; 3.45 10.5 3.45 -1.85";
const SILK_F_POL: &str = "-1.5 7.40 -0.5 7.40; 1.5 7.40 0.5 7.40; 1 6.90 1 7.90";
const SILK_B_POL: &str = "1.5 7.40 0.5 7.40; -1.5 7.40 -0.5 7.40; -1 6.90 -1 7.90";
const SILK_CORNERS: &str = "-2.06 -1.46 -3.06 -1.46; -3.06 -1.46 -3.06 -0.46; 2.14 -1.46 3.06 -1.46; 3.06 -1.46 3.06 -0.46; -2.14 6.36 -3.06 6.36; -3.06 6.36 -3.06 5.36; 2.14 6.36 3.06 6.36; 3.06 6.36 3.06 5.36";
const TRI_CUT: [[f64; 2]; 5] = [
    [0.6, 0.4],
    [-0.6, 0.4],
    [-0.6, 0.2],
    [0.0, -0.4],
    [0.6, 0.2],
];
const TRI_CON: [[f64; 2]; 5] = [[0.6, 0.0], [-0.6, 0.0], [-0.6, 1.0], [0.0, 0.4], [0.6, 1.0]];

fn emit_custom_pad(
    w: &mut SexprWriter,
    name: &str,
    at: ([f64; 2], f64),
    sz: [f64; 2],
    layers: &str,
    pts: &[[f64; 2]],
    net_cfg: (&NetRef, bool),
) {
    w.raw("\n  (pad")
        .quoted(name)
        .atom("smd custom")
        .at(at.0, Some(at.1))
        .raw(" (size")
        .pair(sz[0], sz[1])
        .raw(") (layers ")
        .raw(layers)
        .close();
    if net_cfg.1 {
        w.net(net_cfg.0);
    }
    w.raw(" (clearance 0.1) (zone_connect 0) (options (clearance outline) (anchor rect)) (primitives (gr_poly (pts");
    for &[px, py] in pts {
        w.raw(" (xy").pair(px, py).close();
    }
    w.raw(") (width 0) (fill yes)))");
    if !net_cfg.1 {
        w.net(net_cfg.0);
    }
    w.close();
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let local_nets = [p.local_net("1")?, p.local_net("2")?];
    let (side, reversible, rot) = (p.side(), p.flag("reversible"), p.rotation());
    let back = side == "B";
    p.vec3("battery_connector_3dmodel_xyz_scale")?;
    let moff = p.vec3("battery_connector_3dmodel_xyz_offset")?.unwrap_or([
        if back { 1.0 } else { -1.0 },
        0.0,
        0.0,
    ]);
    let mrot = p
        .vec3("battery_connector_3dmodel_xyz_rotation")?
        .unwrap_or([0.0, 0.0, if back { 180.0 } else { 0.0 }]);

    let mut w = SexprWriter::kicad7(8192, rot);
    w.fp_head(
        "ceoloide:battery_connector_jst_ph_2",
        side_layer(side, "Cu"),
        p,
    )
    .ref_prop(p, [0.0, 4.8], Some(rot), side_layer(side, "SilkS"))
    .style(StrokeStyle::StrokeLayer);

    for (active, fab, pol, suffix) in [
        (side == "F" || reversible, FAB_F, SILK_F_POL, "F"),
        (side == "B" || reversible, FAB_B, SILK_B_POL, "B"),
    ] {
        if active {
            if p.flag("include_fabrication") {
                w.draw(side_layer(suffix, "Fab"), "0.1", fab);
            }
            if p.flag("include_courtyard") {
                w.draw(side_layer(suffix, "CrtYd"), "0.05", CRTYD);
            }
            if p.flag("include_silkscreen") {
                let layer = side_layer(suffix, "SilkS");
                w.draw(layer, "0.1", pol).draw(layer, "0.12", SILK_CORNERS);
            }
        }
    }

    if reversible {
        let r180 = 180.0 + rot;
        w.tht(
            "11",
            "oval",
            [-1.0, 0.0],
            [1.2, 1.75],
            Drill::Circle(0.75),
            Some(&local_nets[0]),
        )
        .tht(
            "12",
            "oval",
            [1.0, 0.0],
            [1.2, 1.75],
            Drill::Circle(0.75),
            Some(&local_nets[1]),
        );
        let (fl, bl) = (
            "\"F.Cu\" \"F.Mask\" \"F.Paste\"",
            "\"B.Cu\" \"B.Mask\" \"B.Paste\"",
        );
        for (nm, x, lay, net) in [
            ("21", -1.0, fl, &local_nets[0]),
            ("31", -1.0, bl, &local_nets[0]),
            ("22", 1.0, fl, &local_nets[1]),
            ("32", 1.0, bl, &local_nets[1]),
        ] {
            emit_custom_pad(
                &mut w,
                nm,
                ([x, 1.8], r180),
                [0.1, 0.1],
                lay,
                &TRI_CUT,
                (net, false),
            );
        }
        let (bat_p, bat_n) = (p.net("BAT_P"), p.net("BAT_N"));
        for (nm, x, lay, net) in [
            ("1", -1.0, fl, bat_p),
            ("1", 1.0, bl, bat_p),
            ("2", -1.0, bl, bat_n),
            ("2", 1.0, fl, bat_n),
        ] {
            emit_custom_pad(
                &mut w,
                nm,
                ([x, 2.816], r180),
                [1.2, 0.5],
                lay,
                &TRI_CON,
                (net, true),
            );
        }
    } else {
        let sx = if side == "F" { -1.0 } else { 1.0 };
        w.raw("\n  (pad \"1\" thru_hole roundrect").at([sx, 0.0], Some(rot))
            .raw(" (size 1.2 1.75) (drill 0.75) (layers \"*.Cu\" \"*.Mask\") (roundrect_rratio 0.20)").net(p.net("BAT_N")).close()
            .tht("2", "oval", [-sx, 0.0], [1.2, 1.75], Drill::Circle(0.75), Some(p.net("BAT_P")));
    }

    w.model_p(p, "battery_connector", moff, mrot).raw("\n  )\n");
    if reversible && p.flag("include_traces") {
        let tw = p.number("trace_width");
        for (x, net) in [(-1.0, local_nets[0].index), (1.0, local_nets[1].index)] {
            w.seg(p, [x, 1.8], [x, 0.0], tw, ("F.Cu", None), net).seg(
                p,
                [x, 1.8],
                [x, 0.0],
                tw,
                ("B.Cu", None),
                net,
            );
        }
    }
    Ok(w.finish())
}
