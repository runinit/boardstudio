//! `ceoloide/switch_mx`
//!
//! Ported from `switch_mx.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
use crate::Result;
use crate::context::RenderContext;
use crate::generators::switch_shared::{CORNER_MARKS, emit_keycap_rect, emit_switch_routes};
use crate::generators::util::emit_courtyard_rect;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, KeycapParameters, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "S"), num("pcb_thickness", 1.6), bool("reversible", false), bool("hotswap", true),
    bool("hotswap_pads_same_side", false), bool("include_traces_vias", true), num("trace_width", 0.2),
    num("via_size", 0.6), num("via_drill", 0.3), bool("locked_traces_vias", false), bool("include_plated_holes", false),
    bool("include_stabilizer_nets", false), bool("include_centerhole_net", false), bool("solder", false),
    num("outer_pad_width_front", 2.6), num("outer_pad_width_back", 2.6), num("outer_pad_height", 2.5),
    num("stabilizers_diameter", 1.9), bool("include_keycap", true), num("keycap_width", 18.0),
    num("keycap_height", 18.0), bool("include_corner_marks", false), bool("include_silkscreen", true),
    model_c("switch", "${KIPRJMOD}/models/boardstudio/kiswitch/SW_Cherry_MX_PCB.stp", "[]", "[]", "[1,1,1]"),
    model_c("hotswap", "${KIPRJMOD}/models/boardstudio/kiswitch/SW_Hotswap_Kailh_MX.stp", "[]", "[]", "[1,1,1]"),
    model_c("keycap", "", "[0,0,0]", "[0,0,0]", "[1,1,1]"),
    nets["from", "to"], net_defaults[("CENTERHOLE", "GND"), ("LEFTSTAB", "D1"), ("RIGHTSTAB", "D2")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/switch_mx",
    display_name: "switch mx",
    kind: PartKind::Switch,
    matrix_terminals: Some(("from", "to")),
    keycap_parameters: Some(KeycapParameters {
        width: "keycap_width",
        height: "keycap_height",
    }),
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

const ROUTES_UNPLATED: &str = "F.Cu to: -5.842 -5.08 -3.963 -6.959; -3.963 -6.959 0 -6.959; V 0 -6.959|B.Cu to: 0 -6.959 3.963 -6.9595; 3.963 -6.959 5.842 -5.08|F.Cu from: 0 -5.93 1.029 -6.959; 4.166 -6.959 7.085 -4.04; 7.085 -4.04 7.085 -2.54; 1.029 -6.959 4.166 -6.959; V 0 -5.93|B.Cu from: -4.166 -6.959 -1.029 -6.959; -7.085 -2.54 -7.085 -4.04; -7.085 -4.04 -4.166 -6.959; -1.029 -6.959 0 -5.93";
const ROUTES_SAME_SIDE: &str = "F.Cu from: 7.085 -4.415 7.085 -2.54; 7.75 -5.08 7.085 -4.415; V 7.75 -5.08|B.Cu from: 5.842 -5.08 7.75 -5.08|B.Cu to: -7.085 -4.415 -7.085 -2.54; -7.75 -5.08 -7.085 -4.415; V -7.75 -5.08|F.Cu to: -5.842 -5.08 -7.75 -5.08";
const HOTSWAP_SILK: &str = "PS -3.6 -6.5 -3.8 -6.5 -4.1 -6.45 -4.4 -6.35 -4.6 -6.25 -4.75 -6.15 -4.95 -6 -5.1 -5.85 -5.25 -5.65 -5.4 -5.4 -5.5 -5 -5.5 -4.6 -5.35 -4.5 -5.2 -4.4 -4.75 -4.65 -4.5 -4.75 -4.05 -4.85 -3.55 -4.85 -2.95 -4.7 -2.45 -4.4 -2.15 -4.15 -1.75 -3.6 -1.55 -3.05 -1.5 -2.6 -1.25 -2.8 -0.9 -2.9 -0.4 -2.95 1.65 -2.95 1.2 -3.2 0.95 -3.4 0.65 -3.75 0.5 -4 0.35 -4.35 0.25 -4.75 0.25 -5.05 0.25 -5.4 0.3 -5.65 0.45 -6.05 0.75 -6.5";
const MASK_NPTH: &str = "\"F&B.Cu\" \"*.Mask\"";

fn body(p: &RenderContext<'_>) -> Result<String> {
    for name in [
        "switch_3dmodel_xyz_scale",
        "hotswap_3dmodel_xyz_scale",
        "keycap_3dmodel_xyz_offset",
        "keycap_3dmodel_xyz_scale",
        "keycap_3dmodel_xyz_rotation",
    ] {
        p.vec3(name)?;
    }
    // Socket side is opposite the switch; correct the downloaded housing datum.
    const SW_XY: f64 = 0.00709;
    let (side, reversible, hotswap) = (p.side(), p.flag("reversible"), p.flag("hotswap"));
    let (back, pcb_t) = (side == "B", p.number("pcb_thickness"));
    let model_rot = if back {
        [180.0, 0.0, 0.0]
    } else {
        [0.0, 180.0, 0.0]
    };
    let sw_rot = p.vec3("switch_3dmodel_xyz_rotation")?.unwrap_or(model_rot);
    let sw_off = p.vec3("switch_3dmodel_xyz_offset")?.unwrap_or([
        if back { SW_XY } else { -SW_XY },
        if back { -SW_XY } else { SW_XY },
        -pcb_t + 0.24252,
    ]);
    let hs_rot = p.vec3("hotswap_3dmodel_xyz_rotation")?.unwrap_or(model_rot);
    let hs_off = p
        .vec3("hotswap_3dmodel_xyz_offset")?
        .unwrap_or([0.0, 0.0, -pcb_t - 0.27094]);

    let (rot, plated) = (p.rotation(), p.flag("include_plated_holes"));
    let center_sz = if plated { 4.4 } else { 4.1 };
    let (stab_drill, stab_sz) = (
        p.number("stabilizers_diameter"),
        p.number("stabilizers_diameter") + if plated { 0.3 } else { 0.0 },
    );
    let stab_nets = plated && p.flag("include_stabilizer_nets");
    let kc = |k| [0, 1, 2].map(|i| p.component(k, i));

    let mut w = SexprWriter::kicad7(8192, rot);
    w.fp_head("ceoloide:switch_mx", side_layer(side, "Cu"), p)
        .ref_prop(p, [0.0, -7.5], Some(180.0), side_layer(side, "SilkS"));

    // The stabilizer and center holes are always present: stabilizers at ±5.08 mm
    // with `stabilizers_diameter` (+ 0.3 mm annular ring when plated) and the
    // 4.1 mm center hole. Solder pads (2.286 mm at ±5.08/±3.81 extremes) reach
    // 6.223 mm and stay inside this base.
    let base = 7.0_f64
        .max(5.08 + stab_sz / 2.0 + 0.25)
        .max(center_sz / 2.0 + 0.25);
    let mut courtyard = [-base, -base, base, base];
    if hotswap {
        let outer_half_height = p.number("outer_pad_height") / 2.0 + 0.25;
        courtyard[1] = courtyard[1].min(-2.54 - outer_half_height);
        courtyard[3] = courtyard[3].max(-2.54 + outer_half_height);
        let inner = 5.842 + 1.275 + 0.25;
        if reversible || !back {
            courtyard[0] = courtyard[0].min(-inner);
            courtyard[2] = courtyard[2].max(5.81 + p.number("outer_pad_width_front") + 0.25);
        }
        if reversible || back {
            courtyard[0] = courtyard[0].min(-5.81 - p.number("outer_pad_width_back") - 0.25);
            courtyard[2] = courtyard[2].max(inner);
        }
    }
    emit_courtyard_rect(&mut w, side, reversible, courtyard);

    let center_net = (plated && p.flag("include_centerhole_net")).then(|| p.net("CENTERHOLE"));
    if plated {
        w.tht(
            "",
            "circle",
            [0.0, 0.0],
            [center_sz; 2],
            Drill::Circle(4.1),
            center_net,
        )
        .tht(
            "",
            "circle",
            [5.08, 0.0],
            [stab_sz; 2],
            Drill::Circle(stab_drill),
            stab_nets.then(|| p.net("RIGHTSTAB")),
        )
        .tht(
            "",
            "circle",
            [-5.08, 0.0],
            [stab_sz; 2],
            Drill::Circle(stab_drill),
            stab_nets.then(|| p.net("LEFTSTAB")),
        );
    } else {
        w.npth("circle", [0.0, 0.0], [center_sz; 2], Drill::Circle(4.1))
            .npth(
                "circle",
                [5.08, 0.0],
                [stab_sz; 2],
                Drill::Circle(stab_drill),
            )
            .npth(
                "circle",
                [-5.08, 0.0],
                [stab_sz; 2],
                Drill::Circle(stab_drill),
            );
    }

    if p.flag("include_corner_marks") {
        w.draw("Dwgs.User", "0.15", CORNER_MARKS);
    }
    if p.flag("include_keycap") {
        emit_keycap_rect(&mut w, p, StrokeStyle::LayerStroke);
    }
    if hotswap {
        let (same_side, oh, silk) = (
            p.flag("hotswap_pads_same_side"),
            p.number("outer_pad_height"),
            p.flag("include_silkscreen"),
        );
        if reversible || side == "F" {
            const FL: &str = "\"F.Cu\" \"F.Paste\" \"F.Mask\"";
            let ow = p.number("outer_pad_width_front");
            w.rot(180.0)
                .npth_layers(
                    "circle",
                    [-2.54, -5.08],
                    [3.0, 3.0],
                    Drill::Circle(3.0),
                    MASK_NPTH,
                )
                .npth_layers(
                    "circle",
                    [3.81, -2.54],
                    [3.0, 3.0],
                    Drill::Circle(3.0),
                    MASK_NPTH,
                )
                .rot(rot)
                .smd(
                    "1",
                    [5.81 + ow / 2.0, -2.54],
                    [ow, oh],
                    FL,
                    Some(p.net("from")),
                );
            if reversible {
                w.smd_chamfer(
                    "2",
                    [-5.842, -5.08],
                    [2.55, 2.5],
                    FL,
                    0.2,
                    ("bottom_right", Some(p.net("to"))),
                );
            } else {
                w.smd("2", [-5.842, -5.08], [2.55, 2.5], FL, Some(p.net("to")));
                if silk {
                    w.style(StrokeStyle::StrokeLayer)
                        .draw_mx("F.SilkS", "0.4", HOTSWAP_SILK);
                }
            }
        }
        if reversible || side == "B" {
            const BL: &str = "\"B.Cu\" \"B.Paste\" \"B.Mask\"";
            let ow = p.number("outer_pad_width_back");
            let (net1, net2) = if same_side {
                (p.net("to"), p.net("from"))
            } else {
                (p.net("from"), p.net("to"))
            };
            w.rot(180.0)
                .npth_layers(
                    "circle",
                    [2.54, -5.08],
                    [3.0, 3.0],
                    Drill::Circle(3.0),
                    MASK_NPTH,
                )
                .npth_layers(
                    "circle",
                    [-3.81, -2.54],
                    [3.0, 3.0],
                    Drill::Circle(3.0),
                    MASK_NPTH,
                )
                .rot(rot)
                .smd("1", [-5.81 - ow / 2.0, -2.54], [ow, oh], BL, Some(net1));
            if reversible {
                w.smd_chamfer(
                    "2",
                    [5.842, -5.08],
                    [2.55, 2.5],
                    BL,
                    0.2,
                    ("bottom_left", Some(net2)),
                );
            } else {
                w.smd("2", [5.842, -5.08], [2.55, 2.5], BL, Some(net2));
                if silk {
                    w.style(StrokeStyle::StrokeLayer)
                        .draw("B.SilkS", "0.4", HOTSWAP_SILK);
                }
            }
        }
        w.model_p(p, "hotswap", hs_off, hs_rot);
        if silk && reversible {
            w.style(StrokeStyle::StrokeLayerDefault)
                .draw("B.SilkS", "0.1", "1.22 -3.77 0 -2.52; 0 -2.52 -1.88 -2.52")
                .draw("F.SilkS", "0.1", "-1.22 -3.77 0 -2.52; 0 -2.52 1.88 -2.52");
        }
    }
    if p.flag("solder") {
        let ys = if hotswap { 1.0 } else { -1.0 };
        let x1s = if hotswap { -1.0 } else { 1.0 };
        let (fn_, tn) = (Some(p.net("from")), Some(p.net("to")));
        if reversible || side == "F" {
            w.tht_at(
                "1",
                "circle",
                ([ys * 2.54, ys * 5.08], None),
                [2.286, 2.286],
                Drill::Circle(1.4986),
                (MASK_NPTH, fn_),
            )
            .tht_at(
                "2",
                "circle",
                ([x1s * 3.81, ys * 2.54], None),
                [2.286, 2.286],
                Drill::Circle(1.4986),
                (MASK_NPTH, tn),
            );
        }
        if reversible || side == "B" {
            w.tht_at(
                "1",
                "circle",
                ([x1s * 2.54, ys * 5.08], None),
                [2.286, 2.286],
                Drill::Circle(1.4986),
                (MASK_NPTH, fn_),
            )
            .tht_at(
                "2",
                "circle",
                ([ys * 3.81, ys * 2.54], None),
                [2.286, 2.286],
                Drill::Circle(1.4986),
                (MASK_NPTH, tn),
            );
        }
    }
    w.model_p(p, "switch", sw_off, sw_rot)
        .model_p(
            p,
            "keycap",
            kc("keycap_3dmodel_xyz_offset"),
            kc("keycap_3dmodel_xyz_rotation"),
        )
        .raw("\n  )\n");
    if reversible && hotswap && p.flag("include_traces_vias") && !plated {
        emit_switch_routes(
            &mut w,
            p,
            if p.flag("hotswap_pads_same_side") {
                ROUTES_SAME_SIDE
            } else {
                ROUTES_UNPLATED
            },
        );
    }
    Ok(w.finish())
}
