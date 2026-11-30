//! `ceoloide/display_ssd1306`
//!
//! Ported from `display_ssd1306.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @ceoloide
use super::display_shared;
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::generators::util::join_numbers;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "DISP"), bool("reversible", false), bool("include_traces", true),
    num("gnd_trace_width", 0.25), num("signal_trace_width", 0.25), bool("invert_jumpers_position", false),
    bool("invert_labels_position", false), bool("include_silkscreen", true), bool("include_labels", true),
    bool("include_courtyard", true),
    str("display_3dmodel_filename", "${KIPRJMOD}/models/boardstudio/foostan/OLED-Module-with-Pins.step"),
    arr("display_3dmodel_xyz_scale", "[1,1,1]"), arr("display_3dmodel_xyz_rotation", "[]"), arr("display_3dmodel_xyz_offset", "[]"),
    net_defaults[("SDA", "SDA"), ("SCL", "SCL"), ("VCC", "VCC"), ("GND", "GND")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/display_ssd1306",
    display_name: "display ssd1306",
    kind: PartKind::Custom,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

const SILK: &str = "5.14 15.37 5.14 18.03; 5.14 15.37 -5.14 15.37; 5.14 18.03 -5.14 18.03; -5.14 15.37 -5.14 18.03";
const CRTYD: &str =
    "5.61 14.9 5.61 18.45; 5.61 18.45 -5.61 18.45; -5.61 18.45 -5.61 14.9; -5.61 14.9 5.61 14.9";
const FAB_F: &str = "-3.77 -11.14 -3.77 11.24; 1.75 -11.14 1.75 11.24; -3.77 -11.14 1.75 -11.14; -3.77 11.24 1.75 11.24";
const FAB_B: &str = "3.77 -11.14 3.77 11.24; -1.75 -11.14 -1.75 11.24; 3.77 -11.14 -1.75 -11.14; 3.77 11.24 -1.75 11.24";
const BODY_DWGS: &str = "-6.00 -19.70 -6.00 18.30; 6.00 -19.70 6.00 18.30; -6.00 -19.70 6.00 -19.70; -6.00 -17.45 6.00 -17.45; -6.00 18.30 6.00 18.30; -6.00 12.55 6.00 12.55";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (reversible, side) = (p.flag("reversible"), p.side());
    let dst_nets: Vec<NetRef> = ["SDA", "SCL", "VCC", "GND"]
        .iter()
        .map(|k| p.net(k).clone())
        .collect();
    let local_nets = vec![
        p.local_net("1")?,
        p.local_net("2")?,
        p.local_net("3")?,
        p.local_net("4")?,
    ];
    let dn = display_shared::display_jumper_nets(p, dst_nets, local_nets);

    // The model origin is its header; the footprint origin is the display center.
    let mrot = p.vec3("display_3dmodel_xyz_rotation")?.unwrap_or([
        0.0,
        0.0,
        if side == "B" { 180.0 } else { 0.0 },
    ]);
    let moff = p.vec3("display_3dmodel_xyz_offset")?.unwrap_or([
        0.0,
        if side == "B" { 16.7 } else { -16.7 },
        0.0,
    ]);
    let (rot, r90, r270) = (p.rotation(), 90.0 + p.rotation(), 270.0 + p.rotation());

    let mut w = SexprWriter::kicad7(8192, rot);
    w.fp_head("ceoloide:display_ssd1306", side_layer(side, "Cu"), p)
        .ref_prop(p, [0.0, 20.0], Some(rot), side_layer(side, "SilkS"))
        .atom("(attr exclude_from_pos_files exclude_from_bom)");

    let (jf, jb) = if !p.flag("invert_labels_position") {
        ("right", "left mirror")
    } else {
        ("left", "right mirror")
    };
    if side == "F" || reversible {
        w.draw("F.Fab", "0.15", FAB_F);
        if p.flag("include_silkscreen") {
            w.draw("F.SilkS", "0.12", SILK);
            if p.flag("include_labels") {
                for (i, x) in [-3.81, -1.27, 1.27, 3.81].into_iter().enumerate() {
                    w.text_ex(
                        "user",
                        &dn.dst_nets[i].name,
                        true,
                        ([x, 14.75 + dn.labels_offset], Some(r90)),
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
        w.draw("B.Fab", "0.15", FAB_B);
        if p.flag("include_silkscreen") {
            w.draw("B.SilkS", "0.12", SILK);
            if p.flag("include_labels") {
                for (i, x) in [3.81, 1.27, -1.27, -3.81].into_iter().enumerate() {
                    let ni = if reversible { i } else { 3 - i };
                    w.text(
                        "user",
                        &dn.dst_nets[ni].name,
                        [x, 14.75 + dn.labels_offset],
                        Some(r90),
                        "B.SilkS",
                        Some(jb),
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
            &[-3.81, -1.27, 1.27, 3.81],
            ys,
            "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
            (["14", "15", "16", "17"], ["10", "11", "12", "13"]),
            (
                [
                    &dn.jumpers_front_top[0],
                    &dn.jumpers_front_top[1],
                    &dn.jumpers_front_top[2],
                    &dn.jumpers_front_top[3],
                ],
                [
                    &dn.jumpers_front_bottom[0],
                    &dn.jumpers_front_bottom[1],
                    &dn.jumpers_front_bottom[2],
                    &dn.jumpers_front_bottom[3],
                ],
            ),
        );
        w.rot(r270);
        display_shared::emit_jumper_row_pair(
            &mut w,
            &[3.81, 1.27, -1.27, -3.81],
            ys,
            "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
            (["24", "25", "26", "27"], ["20", "21", "22", "23"]),
            (
                [
                    &dn.jumpers_back_top[0],
                    &dn.jumpers_back_top[1],
                    &dn.jumpers_back_top[2],
                    &dn.jumpers_back_top[3],
                ],
                [
                    &dn.jumpers_back_bottom[0],
                    &dn.jumpers_back_bottom[1],
                    &dn.jumpers_back_bottom[2],
                    &dn.jumpers_back_bottom[3],
                ],
            ),
        );
    }
    w.model_scale_str(
        p.text("display_3dmodel_filename"),
        moff,
        &join_numbers(p.list("display_3dmodel_xyz_scale")),
        mrot,
    )
    .rot(r270);
    for (i, x) in [-3.81, -1.27, 1.27, 3.81].into_iter().enumerate() {
        w.tht(
            ["1", "2", "3", "4"][i],
            "oval",
            [x, 16.7],
            [1.7, 1.7],
            Drill::Circle(1.0),
            Some(&dn.socket_nets[i]),
        );
    }
    w.draw("Dwgs.User", "0.15", BODY_DWGS).raw("\n  )\n");
    if p.flag("include_traces") && reversible {
        let y_end = if p.flag("invert_jumpers_position") {
            18.45
        } else {
            14.95
        };
        display_shared::emit_display_traces(
            &mut w,
            p,
            [-3.81, -1.27, 1.27, 3.81],
            y_end,
            [
                dn.socket_nets[0].index,
                dn.socket_nets[1].index,
                dn.socket_nets[2].index,
                dn.socket_nets[3].index,
            ],
            0,
            3,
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

/// Declarative top-face display window interface for 0.91" SSD1306 OLED modules.
/// Coordinates are in the Y-up BoardStudio document frame (header pads at y = -16.7).
pub fn top_interfaces(
    _parameters: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<boardstudio_contracts::TopInterface> {
    vec![boardstudio_contracts::TopInterface {
        id: "display-window".into(),
        label: "SSD1306 OLED display".into(),
        body: rect_ccw(-6.0, -18.3, 6.0, 19.7),
        aperture: Some(rect_ccw(-4.5, -11.5, 4.5, 11.5)),
        z_bottom: 0.0,
        height: 4.0,
        max_proud_mm: 0.5,
        recess: Some(boardstudio_contracts::RecessSpec {
            depth_mm: 1.5,
            ledge_width_mm: 1.0,
        }),
        face: boardstudio_contracts::TopInterfaceFace::Top,
    }]
}
