//! `infused-kim/nice_view`
//!
//! Ported from `nice_view.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::generators::util::ModelDefaults;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "DISP"), bool("reverse", false), num("pcb_thickness", 1.6),
    net_defaults[("MOSI", "MOSI"), ("SCK", "SCK"), ("VCC", "VCC"), ("GND", "GND"), ("CS", "CS")],
    bool("show_labels", true), bool("jumpers_at_bottom", false), str("display_3dmodel_side", ""),
    model_i("display", "${KIPRJMOD}/models/boardstudio/infused-kim/Nice_View.step"),
    model_i("header", "${KIPRJMOD}/models/boardstudio/infused-kim/PinHeader_2.54mm_1x-5.step"),
    model_i("socket", "${KIPRJMOD}/models/boardstudio/kicad/PinSocket_1x05_P2.54mm_Vertical.step"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/nice_view",
    display_name: "nice view",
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

const FRONT_ART: &str = "@F.Fab 0.15; -6.5 -18 6.5 -18; 6.5 18 -6.5 18; -7 17.5 -7 -17.5; 7 17.5 7 -17.5; @F.SilkS 0.12; -6.41 15.37 -6.41 18.03; 6.41 18.03 -6.41 18.03; @F.CrtYd 0.15; 6.88 14.9 6.88 18.45; 6.88 18.45 -6.82 18.45; -6.82 18.45 -6.82 14.9; -6.82 14.9 6.88 14.9; @F.SilkS 0.12; 6.41 15.37 6.41 18.03; 6.41 15.37 -6.41 15.37; @F.Fab 0.15; K -6.5 17.5 -7 17.5 -90; K 6.5 17.5 6.5 18 -90; K 6.5 -17.5 6.5 -18 90; K -6.5 -17.5 -6.5 -18 -90";
const BACK_ART: &str = "@B.SilkS 0.12; 6.41 15.37 6.41 18.03; 6.41 15.37 -6.41 15.37; 6.41 18.03 -6.41 18.03; @B.CrtYd 0.15; 6.88 14.9 6.88 18.45; 6.88 18.45 -6.82 18.45; -6.82 18.45 -6.82 14.9; -6.82 14.9 6.88 14.9; @B.SilkS 0.12; -6.41 15.37 -6.41 18.03; @B.Fab 0.15; -6.5 18 6.5 18; 7 -17.5 7 17.5; 6.5 -18 -6.5 -18; -7 -17.5 -7 17.5; K -6.5 -17.5 -7 -17.5 90; K 6.5 -17.5 6.5 -18 90; K 6.5 17.5 6.5 18 -90; K -6.5 17.5 -6.5 18 90";
const DWGS_BOX: &str =
    "5.4 13.4 5.4 -11.9; -5.4 13.4 -5.4 -11.9; 5.4 -11.9 -5.4 -11.9; -5.4 13.4 5.4 13.4";

fn emit_jumper_box(w: &mut SexprWriter, layer: &str, yt: f64, yb: f64, rev: bool) {
    let segs: &[[f64; 4]] = if !rev {
        &[
            [5.93, yt, 5.93, yb],
            [-5.93, yb, -5.93, yt],
            [-5.93, yt, -4.23, yt],
            [-4.23, yb, -5.93, yb],
            [-4.23, yt, -4.23, yb],
            [-3.39, yb, -3.39, yt],
            [-3.39, yt, -1.69, yt],
            [-1.69, yb, -3.39, yb],
            [-1.69, yt, -1.69, yb],
            [3.39, yt, 3.39, yb],
            [3.39, yb, 1.69, yb],
            [1.69, yb, 1.69, yt],
            [1.69, yt, 3.39, yt],
            [5.93, yb, 4.23, yb],
            [4.23, yb, 4.23, yt],
            [4.23, yt, 5.93, yt],
        ]
    } else {
        &[
            [-5.93, yt, -5.93, yb],
            [-5.93, yb, -4.23, yb],
            [-4.23, yt, -5.93, yt],
            [-4.23, yb, -4.23, yt],
            [-3.39, yb, -1.69, yb],
            [-1.69, yt, -3.39, yt],
            [4.23, yb, 5.93, yb],
            [5.93, yb, 5.93, yt],
            [3.39, yt, 1.69, yt],
            [-1.69, yb, -1.69, yt],
            [-3.39, yt, -3.39, yb],
            [1.69, yt, 1.69, yb],
            [1.69, yb, 3.39, yb],
            [3.39, yb, 3.39, yt],
            [5.93, yt, 4.23, yt],
            [4.23, yt, 4.23, yb],
        ]
    };
    for &s in segs {
        w.line(s, layer, 0.15);
    }
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (reverse, side, rot) = (p.flag("reverse"), p.side(), p.rotation());
    let dst_nets: Vec<NetRef> = ["MOSI", "SCK", "VCC", "GND", "CS"]
        .iter()
        .map(|k| p.net(k).clone())
        .collect();
    let local_nets = vec![
        p.local_net("1")?,
        p.local_net("2")?,
        p.net("VCC").clone(),
        p.local_net("4")?,
        p.local_net("5")?,
    ];
    let socket_nets: Vec<NetRef> = if reverse {
        local_nets.clone()
    } else if side == "B" {
        dst_nets.iter().rev().cloned().collect()
    } else {
        dst_nets.clone()
    };

    let (mut jo, mut lo, mut lv) = (0.0, 0.0, 0.0);
    let (mut ft, mut fb, mut bt) = (dst_nets.clone(), local_nets.clone(), dst_nets.clone());
    let mut bb: Vec<NetRef> = local_nets.iter().rev().cloned().collect();
    if p.flag("jumpers_at_bottom") {
        (jo, lo, lv) = (5.7, 8.8, 4.85);
        (ft, fb, bt, bb) = (
            local_nets.clone(),
            dst_nets.clone(),
            local_nets.iter().rev().cloned().collect(),
            dst_nets.clone(),
        );
    }
    let mut w = SexprWriter::kicad5(8192, rot);
    w.mod_head("nice!view", "6448AF5B", p, Some("virtual"))
        .ref_text(p, [0.0, 20.0], Some(rot), side_layer(side, "SilkS"));

    if side == "F" || reverse {
        w.draw("F.Fab", "0.15", FRONT_ART).text_ex(
            "user",
            "%R",
            false,
            ([0.0, 20.0], Some(rot)),
            "F.Fab",
            crate::sexpr_writer::TextStyle {
                font: [1.0, 1.0, 0.15],
                justify: None,
                unlocked: false,
            },
        );
    }
    if side == "B" || reverse {
        w.draw("B.SilkS", "0.12", BACK_ART);
    }
    if reverse {
        let (yt, yb, pt, pb) = (12.9 + jo, 14.9 + jo, 13.45 + jo, 14.35 + jo);
        emit_jumper_box(&mut w, "F.Fab", yt, yb, false);
        w.rot(90.0 + rot);
        for (y, nets, row) in [
            (pt, &ft, ["14", "15", "16", "17"]),
            (pb, &fb, ["10", "11", "12", "13"]),
        ] {
            for (i, &x) in [-5.08, -2.54, 2.54, 5.08].iter().enumerate() {
                w.smd(
                    row[i],
                    [x, y],
                    [0.6, 1.2],
                    "F.Cu F.Mask",
                    Some(&nets[[0, 1, 3, 4][i]]),
                );
            }
        }
        emit_jumper_box(&mut w, "B.Fab", yt, yb, true);
        w.rot(270.0 + rot);
        for (y, nets, row) in [
            (pt, &bt, ["24", "25", "26", "27"]),
            (pb, &bb, ["20", "21", "22", "23"]),
        ] {
            for (i, &x) in [5.08, 2.54, -2.54, -5.08].iter().enumerate() {
                w.smd(
                    row[i],
                    [x, y],
                    [0.6, 1.2],
                    "B.Cu B.Mask",
                    Some(&nets[[0, 1, 3, 4][i]]),
                );
            }
        }
        if p.flag("show_labels") {
            let (yl, yv) = (12.5 + lo, 14.4 + lv);
            for (txt, x, y) in [
                ("DA", -5.08, yl),
                ("CS", 5.12, yl),
                ("GND", 2.62, yl),
                ("VCC", 0.15, yv),
                ("CL", -2.48, yl),
            ] {
                w.text_ex(
                    "user",
                    txt,
                    false,
                    ([x, y], Some(rot)),
                    "F.SilkS",
                    crate::sexpr_writer::TextStyle {
                        font: [1.0, 0.7, 0.1],
                        justify: None,
                        unlocked: false,
                    },
                );
            }
            for (txt, x, y) in [
                ("CS", -4.98, yl),
                ("VCC", 0.15, yv),
                ("DA", 5.22, yl),
                ("CL", 2.72, yl),
                ("GND", -2.38, yl),
            ] {
                w.text_ex(
                    "user",
                    txt,
                    false,
                    ([x, y], Some(rot)),
                    "B.SilkS",
                    crate::sexpr_writer::TextStyle {
                        font: [1.0, 0.7, 0.1],
                        justify: Some("mirror"),
                        unlocked: false,
                    },
                );
            }
        }
    }
    let pcb_t = p.number("pcb_thickness");
    w.model_inf(
        p,
        "display",
        "display_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, 0.0],
            offset_f: [-7.0, -18.0, 10.3],
            rotation_b: [0.0, 180.0, 0.0],
            offset_b: [7.0, -18.0, -pcb_t - 10.3],
        },
    )?
    .model_inf(
        p,
        "header",
        "display_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, -90.0],
            offset_f: [0.0124, -16.732, 6.5],
            rotation_b: [180.0, 0.0, -90.0],
            offset_b: [-0.0124, -16.732, -pcb_t - 6.5],
        },
    )?
    .model_inf(
        p,
        "socket",
        "display_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, -90.0],
            offset_f: [-5.08, -16.7, 0.0],
            rotation_b: [180.0, 0.0, -90.0],
            offset_b: [5.08, -16.7, -pcb_t],
        },
    )?
    .rot(270.0 + rot);
    for (i, x) in [-5.08, -2.54, 0.0, 2.54, 5.08].into_iter().enumerate() {
        w.tht(
            ["1", "2", "3", "4", "5"][i],
            if i == 4 { "circle" } else { "oval" },
            [x, 16.7],
            [1.7, 1.7],
            Drill::Circle(1.0),
            Some(&socket_nets[i]),
        );
    }
    w.draw("Dwgs.User", "0.15", DWGS_BOX).raw("\n  )\n");
    Ok(w.finish())
}
