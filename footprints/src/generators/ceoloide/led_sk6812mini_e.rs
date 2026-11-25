//! `ceoloide/led_sk6812mini-e`
//!
//! Ported from `led_sk6812mini-e.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "LED"),
    bool("reversible", false),
    bool("reverse_mount", true),
    bool("include_traces_vias", true),
    num("signal_trace_width", 0.25),
    num("gnd_trace_width", 0.25),
    num("vcc_trace_width", 0.25),
    num("via_size", 0.8),
    num("via_drill", 0.4),
    bool("include_courtyard", true),
    bool("include_keepout", false),
    model_c(
        "led",
        "${KIPRJMOD}/models/boardstudio/keebio/SK6812MINI-E v1.step",
        "[0,0,0]",
        "[]",
        "[1,1,1]"
    ),
    net("P1", "VCC"),
    net("P2"),
    net("P3", "GND"),
    net("P4"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/led_sk6812mini-e",
    display_name: "led sk6812mini e",
    kind: PartKind::Passive,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

const DWGS: &str = "-1.6 -1.4 1.6 -1.4; -1.6 1.4 1.6 1.4; -1.6 -1.4 -1.6 1.4; 1.6 -1.4 1.6 1.4; -1.6 -1.05 -2.94 -1.05; -2.94 -1.05 -2.94 -0.37; -2.94 -0.37 -1.6 -0.37; -1.6 0.35 -2.94 0.35; -2.94 1.03 -1.6 1.03; -2.94 0.35 -2.94 1.03; 1.6 1.03 2.94 1.03; 2.94 0.35 1.6 0.35; 2.94 1.03 2.94 0.35; 1.6 -0.37 2.94 -0.37; 2.94 -1.05 1.6 -1.05; 2.94 -0.37 2.94 -1.05";
const MARKS_REV: &str = "-0.8 -1.4 -0.8 1.4; 0.8 -1.4 0.8 1.4; -1 -1.4 -1 1.4; 1 -1.4 1 1.4";
const CRTYD: &str = "P 1.6 -1.05 2.94 -1.05 2.94 -0.37 1.6 -0.37 1.6 0.35 2.94 0.35 2.94 1.03 1.6 1.03 1.6 1.4 -1.6 1.4 -1.6 1.03 -2.94 1.03 -2.94 0.35 -1.6 0.35 -1.6 -0.37 -2.94 -0.37 -2.94 -1.05 -1.6 -1.05 -1.6 -1.4 1.6 -1.4";
const TRACES: &str = "T 0 0: 3.4 -0.7 4.06 -0.105916; 4.06 -0.105916 4.06 0.7; 2.7 -0.7 3.4 -0.7; V 4.06 0.7|B 0 0: 2.7 0.7 4.06 0.7|B 1 1: 4.95 -0.7 2.7 -0.7; V 4.95 -0.7|T 1 1: 2.7 0.7 3.481 1.485; 3.481 1.485 4.529 1.485; 4.95 1.06 4.95 -0.7; 4.529 1.485 4.95 1.06|B 2 2: -3.4 -0.7 -4.06 -0.105916; -4.06 -0.105916 -4.06 0.7; -2.7 -0.7 -3.4 -0.7; V -4.06 0.7|T 2 2: -2.7 0.7 -4.06 0.7|T 1 3: -4.95 -0.7 -2.7 -0.7; V -4.95 -0.7|B 1 3: -2.7 0.7 -3.481 1.485; -3.481 1.485 -4.529 1.485; -4.95 1.06 -4.95 -0.7; -4.529 1.485 -4.95 1.06";

fn emit_side_pads(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    silk_y: f64,
    layer_s: &str,
    layers_pad: &str,
    raw_x: bool,
    p_order: [(&str, f64, f64); 4],
) {
    w.line([-3.8, silk_y, -2.2, silk_y], layer_s, 0.12).line(
        [-3.8, 0.0, -3.8, silk_y],
        layer_s,
        0.12,
    );
    for (pname, x, y) in p_order {
        let net = Some(p.net(pname));
        if raw_x {
            w.pad_raw_x(
                &pname[1..],
                "smd",
                "rect",
                (if x < 0.0 { "-2.70" } else { "2.70" }, y),
                [1.4, 1.0],
                (layers_pad, None, net),
            );
        } else {
            w.smd(&pname[1..], [x, y], [1.4, 1.0], layers_pad, net);
        }
    }
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    // Default orientation follows the mounting variant; an explicit rotation wins.
    let mrot = p.vec3("led_3dmodel_xyz_rotation")?.unwrap_or([
        if p.flag("reverse_mount") { -90.0 } else { 90.0 },
        0.0,
        180.0,
    ]);
    for name in ["led_3dmodel_xyz_offset", "led_3dmodel_xyz_scale"] {
        p.vec3(name)?;
    }

    let (side, reversible, reverse_mount, rot) = (
        p.side(),
        p.flag("reversible"),
        p.flag("reverse_mount"),
        p.rotation(),
    );
    let fp_name = format!(
        "ceoloide:led_SK6812mini-e ({}{})",
        if reverse_mount {
            "per-key"
        } else {
            "underglow"
        },
        if reversible {
            ", reversible"
        } else {
            "single-side"
        }
    );
    let mut w = SexprWriter::kicad7(8192, rot);
    w.fp_head(&fp_name, side_layer(side, "Cu"), p)
        .ref_prop(p, [-4.75, 0.0], Some(90.0 + rot), side_layer(side, "SilkS"))
        .atom("(attr smd)")
        .draw("Dwgs.User", "0.12", DWGS);

    if side == "F" || reversible {
        if reverse_mount {
            w.draw("Dwgs.User", "0.12", MARKS_REV);
            emit_side_pads(
                &mut w,
                p,
                1.6,
                "F.SilkS",
                "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
                false,
                [
                    ("P4", -2.7, -0.7),
                    ("P3", -2.7, 0.7),
                    ("P1", 2.7, -0.7),
                    ("P2", 2.7, 0.7),
                ],
            );
        } else {
            w.line([-1.6, -0.7, -0.8, -1.4], "Dwgs.User", 0.12);
            emit_side_pads(
                &mut w,
                p,
                -1.6,
                "F.SilkS",
                "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
                true,
                [
                    ("P4", -2.7, 0.7),
                    ("P3", -2.7, -0.7),
                    ("P1", 2.7, 0.7),
                    ("P2", 2.7, -0.7),
                ],
            );
        }
        if p.flag("include_courtyard") {
            w.style(StrokeStyle::StrokeLayer)
                .draw("B.CrtYd", "0.1", CRTYD)
                .style(StrokeStyle::LayerStroke);
        }
    }
    if side == "B" || reversible {
        if reverse_mount {
            emit_side_pads(
                &mut w,
                p,
                -1.6,
                "B.SilkS",
                "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
                true,
                [
                    ("P2", 2.7, -0.7),
                    ("P1", 2.7, 0.7),
                    ("P3", -2.7, -0.7),
                    ("P4", -2.7, 0.7),
                ],
            );
            w.draw("Dwgs.User", "0.12", MARKS_REV);
        } else {
            w.line([-1.6, -0.7, -0.8, -1.4], "Dwgs.User", 0.12);
            emit_side_pads(
                &mut w,
                p,
                1.6,
                "B.SilkS",
                "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
                true,
                [
                    ("P2", 2.7, 0.7),
                    ("P1", 2.7, -0.7),
                    ("P3", -2.7, 0.7),
                    ("P4", -2.7, -0.7),
                ],
            );
        }
        if p.flag("include_courtyard") {
            w.style(StrokeStyle::StrokeLayer)
                .draw("B.CrtYd", "0.1", CRTYD)
                .style(StrokeStyle::LayerStroke);
        }
    }
    w.model_p(
        p,
        "led",
        [0, 1, 2].map(|i| p.component("led_3dmodel_xyz_offset", i)),
        mrot,
    )
    .rect([-1.8, -1.55, 1.8, 1.55], "Edge.Cuts", 0.12, Some("none"))
    .raw("\n  )\n");

    if p.flag("include_keepout") {
        w.raw("\n  (zone (net 0) (net_name \"\") (layers \"F&B.Cu\") (hatch edge 0.3) (connect_pads (clearance 0)) (min_thickness 0.25) (filled_areas_thickness no) (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy ")
            .raw(&p.eaxy(-2.0, -1.85)).raw(") (xy ").raw(&p.eaxy(2.0, -1.85))
            .raw(") (xy ").raw(&p.eaxy(2.0, 1.85)).raw(") (xy ").raw(&p.eaxy(-2.0, 1.85)).raw("))))");
    }
    if reversible && p.flag("include_traces_vias") {
        let (top, bot) = if reverse_mount {
            ("F.Cu", "B.Cu")
        } else {
            ("B.Cu", "F.Cu")
        };
        let widths = [
            p.number("vcc_trace_width"),
            p.number("signal_trace_width"),
            p.number("gnd_trace_width"),
        ];
        let nets = [
            p.net("P1").index,
            p.net("P2").index,
            p.net("P3").index,
            p.net("P4").index,
        ];
        let vz = [p.number("via_size"), p.number("via_drill")];
        for leg in TRACES.split('|') {
            let Some((hdr, body)) = leg.split_once(':') else {
                continue;
            };
            let h: Vec<&str> = hdr.split_whitespace().collect();
            let (layer, width, net) = (
                if h[0] == "T" { top } else { bot },
                widths[h[1].parse::<usize>().unwrap_or(0)],
                nets[h[2].parse::<usize>().unwrap_or(0)],
            );
            for step in body.split(';') {
                let t: Vec<&str> = step.split_whitespace().collect();
                let pf = |i: usize| t[i].parse::<f64>().unwrap_or(0.0);
                if t.len() == 3 && t[0] == "V" {
                    w.via(p, [pf(1), pf(2)], vz, None, net);
                } else if t.len() == 4 {
                    w.seg(p, [pf(0), pf(1)], [pf(2), pf(3)], width, (layer, None), net);
                }
            }
        }
    }
    Ok(w.finish())
}
