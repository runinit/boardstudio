//! `ceoloide/display_nice_view`
//!
//! Ported from `display_nice_view.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @infused-kim + @ceoloide improvements
use super::display_shared;
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "DISP"), bool("reversible", false), bool("include_traces", true),
    num("gnd_trace_width", 0.25), num("signal_trace_width", 0.25), bool("invert_jumpers_position", false),
    bool("invert_labels_position", false), bool("include_silkscreen", true), bool("include_labels", true),
    bool("include_courtyard", true),
    model_c("niceview", "${KIPRJMOD}/models/boardstudio/infused-kim/Nice_View.step", "[]", "[]", "[1,1,1]"),
    model_c("pin_socket", "${KIPRJMOD}/models/boardstudio/kicad/PinSocket_1x05_P2.54mm_Vertical.step", "[]", "[]", "[1,1,1]"),
    model_c("pin_header", "${KIPRJMOD}/models/boardstudio/infused-kim/PinHeader_2.54mm_1x-5.step", "[]", "[]", "[1,1,1]"),
    net_defaults[("MOSI", "MOSI"), ("SCK", "SCK"), ("VCC", "VCC"), ("GND", "GND"), ("CS", "CS")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/display_nice_view",
    display_name: "display nice view",
    kind: PartKind::Custom,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

const SILK_F: &str = "-6.41 15.37 -6.41 18.03; 6.41 18.03 -6.41 18.03; 6.41 15.37 6.41 18.03; 6.41 15.37 -6.41 15.37";
const SILK_B: &str = "6.41 15.37 6.41 18.03; 6.41 15.37 -6.41 15.37; 6.41 18.03 -6.41 18.03; -6.41 15.37 -6.41 18.03";
const CRTYD: &str =
    "6.88 14.9 6.88 18.45; 6.88 18.45 -6.82 18.45; -6.82 18.45 -6.82 14.9; -6.82 14.9 6.88 14.9";
const BODY_DWGS: &str = "5.4 13.4 5.4 -11.9; -5.4 13.4 -5.4 -11.9; 5.4 -11.9 -5.4 -11.9; -5.4 13.4 5.4 13.4; -7 -18 7 -18; 7 18 -7 18; -7 18 -7 -18; 7 18 7 -18";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (reversible, side) = (p.flag("reversible"), p.side());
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
    let dn = display_shared::display_jumper_nets(p, dst_nets, local_nets);
    let label_vcc_off = if p.flag("invert_labels_position") {
        0.0
    } else {
        3.75
    };

    // Place the independently authored models on their shared five-pin row.
    let (socket_h, back) = (8.5, side == "B");
    for name in [
        "niceview_3dmodel_xyz_scale",
        "pin_socket_3dmodel_xyz_scale",
        "pin_header_3dmodel_xyz_scale",
    ] {
        p.vec3(name)?;
    }
    let disp_off = p.vec3("niceview_3dmodel_xyz_offset")?.unwrap_or(if back {
        [7.0, 18.0, socket_h + 1.8]
    } else {
        [-7.0, -18.0, socket_h + 1.8]
    });
    let disp_rot = p.vec3("niceview_3dmodel_xyz_rotation")?.unwrap_or([
        0.0,
        0.0,
        if back { 180.0 } else { 0.0 },
    ]);
    let hdr_off = p.vec3("pin_header_3dmodel_xyz_offset")?.unwrap_or(if back {
        [-0.0124, 16.732, socket_h - 2.0]
    } else {
        [0.0124, -16.732, socket_h - 2.0]
    });
    let hdr_rot = p.vec3("pin_header_3dmodel_xyz_rotation")?.unwrap_or([
        0.0,
        0.0,
        if back { 90.0 } else { -90.0 },
    ]);
    let sock_off = p.vec3("pin_socket_3dmodel_xyz_offset")?.unwrap_or(if back {
        [5.08, 16.7, 0.0]
    } else {
        [-5.08, -16.7, 0.0]
    });
    let sock_rot = p.vec3("pin_socket_3dmodel_xyz_rotation")?.unwrap_or([
        0.0,
        0.0,
        if back { 90.0 } else { -90.0 },
    ]);

    let (rot, r90, r270) = (p.rotation(), 90.0 + p.rotation(), 270.0 + p.rotation());
    let mut w = SexprWriter::kicad7(8192, rot);
    w.raw("\n(footprint")
        .quoted("ceoloide:display_nice_view")
        .layer_tok(side_layer(side, "Cu"), false)
        .atom(&p.at())
        .ref_prop(p, [0.0, 20.0], Some(rot), side_layer(side, "SilkS"))
        .atom("(attr exclude_from_pos_files exclude_from_bom)");

    let (jf, jb) = if !p.flag("invert_labels_position") {
        ("right", "left mirror")
    } else {
        ("left", "right mirror")
    };
    if side == "F" || reversible {
        if p.flag("include_silkscreen") {
            w.draw("F.SilkS", "0.12", SILK_F);
            if p.flag("include_labels") {
                for (i, (x, y)) in [
                    (-5.08, 14.75 + dn.labels_offset),
                    (-2.48, 14.75 + dn.labels_offset),
                    (0.15, 14.75 + label_vcc_off),
                    (2.62, 14.75 + dn.labels_offset),
                    (5.12, 14.75 + dn.labels_offset),
                ]
                .into_iter()
                .enumerate()
                {
                    w.text_ex(
                        "user",
                        &dn.dst_nets[i].name,
                        true,
                        ([x, y], Some(r90)),
                        "F.SilkS",
                        [1.0, 1.0, 0.15],
                        (Some(jf), true),
                    );
                }
            }
        }
        if p.flag("include_courtyard") {
            w.draw("F.CrtYd", "0.15", CRTYD);
        }
    }
    if side == "B" || reversible {
        if p.flag("include_silkscreen") {
            w.draw("B.SilkS", "0.12", SILK_B);
            if p.flag("include_labels") {
                for (i, (x, y)) in [
                    (5.22, 14.75 + dn.labels_offset),
                    (2.72, 14.75 + dn.labels_offset),
                    (0.15, 14.75 + label_vcc_off),
                    (-2.38, 14.75 + dn.labels_offset),
                    (-4.98, 14.75 + dn.labels_offset),
                ]
                .into_iter()
                .enumerate()
                {
                    let ni = if reversible { i } else { 4 - i };
                    w.text_ex(
                        "user",
                        &dn.dst_nets[ni].name,
                        true,
                        ([x, y], Some(r90)),
                        "B.SilkS",
                        [1.0, 1.0, 0.15],
                        (Some(jb), true),
                    );
                }
            }
        }
        if p.flag("include_courtyard") {
            w.draw("B.CrtYd", "0.15", CRTYD);
        }
    }
    if reversible {
        let ys = [14.05 + dn.jumpers_offset, 14.95 + dn.jumpers_offset];
        w.rot(r90);
        display_shared::emit_jumper_row_pair(
            &mut w,
            &[-5.08, -2.54, 2.54, 5.08],
            ys,
            "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
            (["14", "15", "16", "17"], ["10", "11", "12", "13"]),
            (
                [
                    &dn.jumpers_front_top[0],
                    &dn.jumpers_front_top[1],
                    &dn.jumpers_front_top[3],
                    &dn.jumpers_front_top[4],
                ],
                [
                    &dn.jumpers_front_bottom[0],
                    &dn.jumpers_front_bottom[1],
                    &dn.jumpers_front_bottom[3],
                    &dn.jumpers_front_bottom[4],
                ],
            ),
        );
        w.rot(r270);
        display_shared::emit_jumper_row_pair(
            &mut w,
            &[5.08, 2.54, -2.54, -5.08],
            ys,
            "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
            (["24", "25", "26", "27"], ["20", "21", "22", "23"]),
            (
                [
                    &dn.jumpers_back_top[0],
                    &dn.jumpers_back_top[1],
                    &dn.jumpers_back_top[3],
                    &dn.jumpers_back_top[4],
                ],
                [
                    &dn.jumpers_back_bottom[0],
                    &dn.jumpers_back_bottom[1],
                    &dn.jumpers_back_bottom[3],
                    &dn.jumpers_back_bottom[4],
                ],
            ),
        );
    }
    w.model_p(p, "niceview", disp_off, disp_rot)
        .model_p(p, "pin_socket", sock_off, sock_rot)
        .model_p(p, "pin_header", hdr_off, hdr_rot)
        .rot(r270);
    for (i, x) in [-5.08, -2.54, 0.0, 2.54, 5.08].into_iter().enumerate() {
        w.tht(
            ["1", "2", "3", "4", "5"][i],
            if i == 4 { "circle" } else { "oval" },
            [x, 16.7],
            [1.7, 1.7],
            Drill::Circle(1.0),
            Some(&dn.socket_nets[i]),
        );
    }
    w.style(StrokeStyle::LayerStrokeBare)
        .draw("Dwgs.User", "0.15", BODY_DWGS)
        .raw("\n  )\n");
    if p.flag("include_traces") && reversible {
        let y_end = if p.flag("invert_jumpers_position") {
            18.45
        } else {
            14.95
        };
        display_shared::emit_display_traces(
            &mut w,
            p,
            [-5.08, -2.54, 2.54, 5.08],
            y_end,
            [
                dn.socket_nets[0].index,
                dn.socket_nets[1].index,
                dn.socket_nets[3].index,
                dn.socket_nets[4].index,
            ],
            1,
            2,
        );
    }
    Ok(w.finish())
}

fn rect_ccw(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Vec<boardstudio_contracts::Vec2> {
    vec![
        boardstudio_contracts::Vec2 { x: min_x, y: min_y },
        boardstudio_contracts::Vec2 { x: max_x, y: min_y },
        boardstudio_contracts::Vec2 { x: max_x, y: max_y },
        boardstudio_contracts::Vec2 { x: min_x, y: max_y },
    ]
}

/// Declarative top-face display window interface for `nice!view` modules
/// (shared by `ceoloide/display_nice_view` and `infused-kim/nice_view`).
/// Coordinates are in the Y-up BoardStudio document frame (header pads at y = -16.7).
pub fn top_interfaces(
    _parameters: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<boardstudio_contracts::TopInterface> {
    vec![boardstudio_contracts::TopInterface {
        id: "display-window".into(),
        label: "nice!view display".into(),
        body: rect_ccw(-7.0, -18.0, 7.0, 18.0),
        aperture: Some(rect_ccw(-5.4, -13.4, 5.4, 11.9)),
        z_bottom: 0.0,
        height: 3.2,
        max_proud_mm: 0.5,
        recess: Some(boardstudio_contracts::RecessSpec {
            depth_mm: 1.5,
            ledge_width_mm: 1.0,
        }),
        face: boardstudio_contracts::TopInterfaceFace::Top,
    }]
}
