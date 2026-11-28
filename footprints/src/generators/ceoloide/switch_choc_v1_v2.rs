//! `ceoloide/switch_choc_v1_v2`
//!
//! Ported from `switch_choc_v1_v2.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Authors: @ergogen + @infused-kim, @ceoloide, @grazfather, @nxtk improvements
use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::generators::switch_shared::{
    CORNER_MARKS, emit_keycap_rect, emit_switch_routes, outer_pad_rratio,
};
use crate::generators::util::emit_courtyard_rect_faces;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, KeycapParameters, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "S"), num("pcb_thickness", 1.6), bool("reversible", false),
    bool("hotswap_pads_same_side", false), bool("include_traces_vias", true), num("trace_width", 0.2),
    num("via_size", 0.6), num("via_drill", 0.3), bool("locked_traces_vias", false), bool("hotswap", true),
    bool("include_plated_holes", false), bool("include_stabilizer_nets", false), bool("include_centerhole_net", false),
    bool("solder", false), num("outer_pad_width_front", 2.6), num("outer_pad_width_back", 2.6),
    bool("include_keycap", true), num("keycap_width", 18.0), num("keycap_height", 18.0),
    bool("include_corner_marks", false), bool("include_choc_v1_led_cutout_marks", false),
    bool("include_choc_v2_led_cutout_marks", false), bool("include_stabilizer_pad", true),
    bool("oval_stabilizer_pad", false), bool("choc_v1_support", true), bool("choc_v2_support", true),
    num("choc_v1_stabilizers_diameter", 1.9), num("center_hole_diameter", 0.0), bool("allow_soldermask_bridges", true),
    model_c("switch", "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Switch.step", "[]", "[]", "[1,1,1]"),
    model_c("hotswap", "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Hotswap.step", "[]", "[]", "[1,1,1]"),
    model_c("keycap", "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Keycap_MBK_Black_1u.step", "[]", "[]", "[1,1,1]"),
    nets["from", "to"], net_defaults[("CENTERHOLE", "GND"), ("LEFTSTAB", "D1"), ("RIGHTSTAB", "D2")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/switch_choc_v1_v2",
    display_name: "switch choc v1 v2",
    kind: PartKind::Switch,
    matrix_terminals: Some(("from", "to")),
    keycap_parameters: Some(KeycapParameters {
        width: "keycap_width",
        height: "keycap_height",
    }),
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@ergogen + @infused-kim, @ceoloide, @grazfather, @nxtk improvements",
    },
    body: crate::registry::Body::Text(body),
};

const ROUTES_UNPLATED: &str = "F.Cu from: 3.275 -5.95 1.2 -3.875; 1.2 -3.875 0 -3.875; V 0 -3.875|B.Cu from: -1.2 -3.875 0 -3.875; -3.275 -5.95 -1.2 -3.875|F.Cu to: -6.421 -1.896 -2.154 -1.896; -0.975 -3.075 0 -3.075; -8.275 -3.75 -6.421 -1.896; -2.154 -1.896 -0.975 -3.075; V 0 -3.075|B.Cu to: 2.140166 -1.896 0.961166 -3.075; 6.421 -1.896 2.140166 -1.896; 0.961166 -3.075 0 -3.075; 8.275 -3.75 6.421 -1.896";
const ROUTES_SAME_SIDE: &str = "F.Cu from: 3.275 -5.95 7.775 -5.95; V 7.775 -5.95|B.Cu from: 7.775 -3.75 7.775 -5.95|F.Cu to: -7.775 -3.75 -7.775 -5.95; V -7.775 -5.95|B.Cu to: -3.275 -5.95 -7.775 -5.95";
const SILK_F: &str = "-7 -5.6 -7 -6.2; -7 -6.2 -2.52 -6.2; -2 -6.78 -2 -7.7; -1.5 -8.2 -2 -7.7; 1.5 -8.2 -1.5 -8.2; 2 -7.7 1.5 -8.2; A -2 -6.78 -2.139878 -6.382304 -2.52 -6.2; -7 -1.5 -7 -2; -2.5 -1.5 -7 -1.5; -2.5 -2.2 -2.5 -1.5; 1.5 -3.7 -0.8 -3.7; 2 -4.2 1.5 -3.7; A -2.5 -2.22 -1.956518 -3.312082 -0.8 -3.7";
const SILK_B: &str = "-1.5 -8.2 -2 -7.7; 1.5 -8.2 -1.5 -8.2; 2 -7.7 1.5 -8.2; 2 -7.7 2 -6.78; 2.52 -6.2 7 -6.2; 7 -6.2 7 -5.6; A 2.52 -6.2 2.139878 -6.382304 2 -6.78; -1.5 -3.7 -2 -4.2; 0.8 -3.7 -1.5 -3.7; 2.5 -1.5 2.5 -2.2; 7 -1.5 2.5 -1.5; 7 -2 7 -1.5; A 0.8 -3.7 1.956518 -3.312082 2.5 -2.22";
const LAYERS_ALL: &str = "\"*.Cu\" \"*.Mask\"";

fn body(p: &RenderContext<'_>) -> Result<String> {
    const DEFAULT_SWITCH: &str = "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Switch.step";
    const DEFAULT_HOTSWAP: &str = "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Hotswap.step";
    const DEFAULT_KEYCAP: &str =
        "${KIPRJMOD}/models/boardstudio/infused-kim/Choc_V1_Keycap_MBK_Black_1u.step";
    for name in [
        "switch_3dmodel_xyz_scale",
        "hotswap_3dmodel_xyz_scale",
        "keycap_3dmodel_xyz_scale",
    ] {
        p.vec3(name)?;
    }

    // Without Choc V1 support the bundled V1 models no longer match the footprint.
    let (mut sw_file, mut hs_file, mut kc_file) = (
        p.text("switch_3dmodel_filename"),
        p.text("hotswap_3dmodel_filename"),
        p.text("keycap_3dmodel_filename"),
    );
    let (mut sw_rot_p, mut sw_off_p) = (
        p.vec3("switch_3dmodel_xyz_rotation")?,
        p.vec3("switch_3dmodel_xyz_offset")?,
    );
    let (side, reversible, hotswap) = (p.side(), p.flag("reversible"), p.flag("hotswap"));
    let pcb_thickness = p.number("pcb_thickness");
    if !p.flag("choc_v1_support") {
        if !p.flag("choc_v2_support") {
            if sw_file == DEFAULT_SWITCH {
                sw_file = "";
            }
            if hs_file == DEFAULT_HOTSWAP {
                hs_file = "";
            }
            if kc_file == DEFAULT_KEYCAP {
                kc_file = "";
            }
        } else {
            if sw_file == DEFAULT_SWITCH {
                let automatic = sw_rot_p.is_none()
                    && sw_off_p.is_none()
                    && p.list("switch_3dmodel_xyz_scale")
                        .iter()
                        .all(|v| v.as_f64() == Some(1.0));
                let cd = p.number("center_hole_diameter");
                if automatic
                    && (!p.flag("include_stabilizer_pad")
                        || p.flag("oval_stabilizer_pad")
                        || (cd > 0.0 && cd < 4.8))
                {
                    return Err(GeneratorError::rejected(
                        SPEC.source,
                        Some("switch_3dmodel_filename"),
                        "The bundled Choc V2 model requires the round stabilizer hole and a center drill of at least 4.8 mm. Use a matching model or transform for modified hardware.",
                    ));
                }
                sw_file = "${KIPRJMOD}/models/boardstudio/koktoh/Choc_V2_Red.step";
                if sw_rot_p.is_none() {
                    sw_rot_p = Some(if side == "F" {
                        [180.0, 0.0, 0.0]
                    } else {
                        [0.0, 180.0, 0.0]
                    });
                }
                if sw_off_p.is_none() {
                    sw_off_p = Some([0.0, 0.0, -pcb_thickness]);
                }
            }
            if kc_file == DEFAULT_KEYCAP {
                kc_file = "";
            }
        }
    }

    let center_d = if p.number("center_hole_diameter") > 0.0 {
        p.number("center_hole_diameter")
    } else if p.flag("choc_v2_support") {
        5.0
    } else {
        3.4
    };
    let swapped = hotswap && p.flag("solder");
    let plated = p.flag("include_plated_holes");
    // Per-face bounds: the front outer pad sits on the left and the back outer
    // pad on the right, so each face extends only toward its own pads. The
    // 19.65 mm union stays the definition-level envelope; emitting it on both
    // faces would overlap adjacent keys at 18 mm pitch on each face.
    let mut front = [-7.0_f64, -7.0, 7.0, 7.0];
    let mut back = [-7.0_f64, -7.0, 7.0, 7.0];
    if p.flag("choc_v1_support") {
        let sz = p.number("choc_v1_stabilizers_diameter") + if plated { 0.3 } else { 0.0 };
        let reach = 5.5 + sz / 2.0 + 0.25;
        front[0] = front[0].min(-reach);
        front[2] = front[2].max(reach);
        back[0] = back[0].min(-reach);
        back[2] = back[2].max(reach);
    }
    if hotswap {
        // Outer pad center shifts outward from ±8.275 when width differs from 2.6 mm,
        // placing its outer edge at 6.975 + ow.
        if reversible || side == "F" {
            front[0] = front[0].min(-(6.975 + p.number("outer_pad_width_front") + 0.25));
        }
        if reversible || side == "B" {
            back[2] = back[2].max(6.975 + p.number("outer_pad_width_back") + 0.25);
        }
        front[1] = front[1].min(-8.45);
        back[1] = back[1].min(-8.45);
    }
    if p.flag("solder") {
        // Solder pad "2" (2.032 mm circle at y = ±5.9) reaches ±6.916 mm (+0.25 mm = ±7.166 mm).
        if swapped {
            front[3] = front[3].max(7.166);
            back[3] = back[3].max(7.166);
        } else {
            front[1] = front[1].min(-7.166);
            back[1] = back[1].min(-7.166);
        }
    }

    let model_rot = if side == "B" {
        [180.0, 0.0, 0.0]
    } else {
        [0.0, 180.0, 0.0]
    };
    let model_off = [0.0, 0.0, -pcb_thickness];
    let (rot, r195) = (p.rotation(), 195.0 + p.rotation());
    let sc = |k| [0, 1, 2].map(|i| p.component(k, i));

    let mut w = SexprWriter::kicad7(16 * 1024, rot);
    w.fp_head("ceoloide:switch_choc_v1_v2", side_layer(side, "Cu"), p)
        .ref_prop(p, [0.0, 8.8], Some(rot), side_layer(side, "SilkS"))
        .raw(if p.flag("allow_soldermask_bridges") {
            "\n  (attr exclude_from_pos_files exclude_from_bom allow_soldermask_bridges)"
        } else {
            "\n  (attr exclude_from_pos_files exclude_from_bom)"
        });

    emit_courtyard_rect_faces(&mut w, side, reversible, front, back);

    let center_net = (plated && p.flag("include_centerhole_net")).then(|| p.net("CENTERHOLE"));
    if plated {
        w.tht(
            "",
            "circle",
            [0.0, 0.0],
            [center_d + 0.3; 2],
            Drill::Circle(center_d),
            center_net,
        );
    } else {
        w.npth("circle", [0.0, 0.0], [center_d; 2], Drill::Circle(center_d));
    }
    if p.flag("choc_v1_support") {
        let d = p.number("choc_v1_stabilizers_diameter");
        let sz = d + if plated { 0.3 } else { 0.0 };
        for x in [5.5, -5.5] {
            if plated {
                w.tht("", "circle", [x, 0.0], [sz; 2], Drill::Circle(d), None);
            } else {
                w.npth("circle", [x, 0.0], [sz; 2], Drill::Circle(d));
            }
        }
    }
    if p.flag("include_corner_marks") {
        w.draw("Dwgs.User", "0.15", CORNER_MARKS);
    }
    if p.flag("include_keycap") {
        emit_keycap_rect(&mut w, p, StrokeStyle::LayerStroke);
    }
    if p.flag("include_stabilizer_pad") && p.flag("choc_v2_support") {
        let (both_stabs, oval) = (reversible || swapped, p.flag("oval_stabilizer_pad"));
        let xs = if swapped { -1.0 } else { 1.0 };
        let stab_net = |k| {
            swapped
                .then(|| p.net("to"))
                .or_else(|| p.flag("include_stabilizer_nets").then(|| p.net(k)))
        };
        for (cond, x, xr, net) in [
            (
                both_stabs || side == "F",
                xs * 5.0,
                if swapped { "-5.00" } else { "5.00" },
                stab_net("RIGHTSTAB"),
            ),
            (
                both_stabs || side == "B",
                -xs * 5.0,
                if swapped { "5.00" } else { "-5.00" },
                stab_net("LEFTSTAB"),
            ),
        ] {
            if cond && oval {
                w.tht(
                    "",
                    "oval",
                    [x, 5.15],
                    [2.4, 1.2],
                    Drill::Oval(1.6, 0.4),
                    net,
                );
            } else if cond {
                w.pad_raw_x(
                    "",
                    "thru_hole",
                    "circle",
                    (xr, 5.15),
                    [1.9, 1.9],
                    (LAYERS_ALL, Some(1.6), net),
                );
            }
        }
    }
    if p.flag("include_choc_v1_led_cutout_marks") {
        w.raw("\n  (fp_rect (start -2.65 6.325) (end 2.65 3.075) (layer \"Dwgs.User\") (width 0.15) (stroke (width 0.15) (type solid)) (fill none))");
    }
    if p.flag("include_choc_v2_led_cutout_marks") {
        w.raw("\n  (fp_rect (start -2.75 6.405) (end 2.75 3.455) (layer \"Dwgs.User\") (width 0.15) (stroke (width 0.15) (type solid)) (fill none))");
    }

    if hotswap {
        let (same_side, from_net, to_net) =
            (p.flag("hotswap_pads_same_side"), p.net("from"), p.net("to"));
        if plated {
            w.tht(
                if reversible { "" } else { "1" },
                "circle",
                [0.0, -5.95],
                [3.3, 3.3],
                Drill::Circle(3.0),
                (!reversible).then_some(from_net),
            );
        } else {
            w.npth("circle", [0.0, -5.95], [3.0, 3.0], Drill::Circle(3.0));
        }

        if reversible || side == "F" {
            const FL: &str = "\"F.Cu\" \"F.Paste\" \"F.Mask\"";
            w.draw("F.SilkS", "0.15", SILK_F);
            let ow = p.number("outer_pad_width_front");
            let rr = outer_pad_rratio(2.15, ow);
            let (ox, mx) = (-7.6475 + (2.6 - ow) / 2.0, -8.2475 + (2.6 - ow) / 2.0);
            if plated {
                w.rot(r195)
                    .tht(
                        if reversible { "1" } else { "2" },
                        "circle",
                        [-5.0, -3.75],
                        [3.3, 3.3],
                        Drill::Circle(3.0),
                        Some(if reversible { from_net } else { to_net }),
                    )
                    .rot(rot);
                if reversible {
                    w.smd_r("2", [3.245, -5.95], [2.65, 2.15], FL, 0.1, Some(to_net))
                        .smd_r(
                            "1",
                            [ox, -3.75],
                            [ow + 1.2, 2.15],
                            "\"F.Cu\"",
                            0.1,
                            Some(from_net),
                        );
                } else {
                    w.smd_r(
                        "1",
                        [2.648, -5.95],
                        [3.8, 2.15],
                        "\"F.Cu\"",
                        0.1,
                        Some(from_net),
                    )
                    .smd_r(
                        "",
                        [3.248, -5.95],
                        [2.6, 2.15],
                        "\"F.Paste\" \"F.Mask\"",
                        0.1,
                        None,
                    )
                    .smd_r(
                        "2",
                        [ox, -3.75],
                        [ow + 1.2, 2.15],
                        "\"F.Cu\"",
                        0.1,
                        Some(to_net),
                    );
                }
                w.smd_r(
                    "",
                    [mx, -3.75],
                    [ow, 2.15],
                    "\"F.Paste\" \"F.Mask\"",
                    rr,
                    None,
                );
            } else {
                w.rot(r195)
                    .npth("circle", [-5.0, -3.75], [3.0, 3.0], Drill::Circle(3.0))
                    .rot(rot);
                if reversible {
                    w.smd_chamfer(
                        "1",
                        [3.275, -5.95],
                        [2.6, 2.6],
                        FL,
                        0.455,
                        ("bottom_right", Some(from_net)),
                    );
                } else {
                    w.smd("1", [3.275, -5.95], [2.6, 2.6], FL, Some(from_net));
                }
                w.smd(
                    "2",
                    [-8.275 + (2.6 - ow) / 2.0, -3.75],
                    [ow, 2.6],
                    FL,
                    Some(to_net),
                );
            }
        }
        if reversible || side == "B" {
            const BL: &str = "\"B.Cu\" \"B.Paste\" \"B.Mask\"";
            w.draw("B.SilkS", "0.15", SILK_B);
            let ow = p.number("outer_pad_width_back");
            let rr = outer_pad_rratio(2.15, ow);
            let (ox, mx) = (7.6475 - (2.6 - ow) / 2.0, 8.2475 - (2.6 - ow) / 2.0);
            if plated {
                w.rot(r195)
                    .tht(
                        "2",
                        "circle",
                        [5.0, -3.75],
                        [3.3, 3.3],
                        Drill::Circle(3.0),
                        Some(to_net),
                    )
                    .rot(rot);
                if reversible {
                    w.smd_r("1", [-3.245, -5.95], [2.65, 2.15], BL, 0.1, Some(from_net));
                } else {
                    w.smd_r(
                        "1",
                        [-2.648, -5.95],
                        [3.8, 2.15],
                        "\"B.Cu\"",
                        0.1,
                        Some(from_net),
                    )
                    .smd_r(
                        "",
                        [-3.248, -5.95],
                        [2.6, 2.15],
                        "\"B.Paste\" \"B.Mask\"",
                        0.1,
                        None,
                    );
                }
                w.smd_r(
                    "2",
                    [ox, -3.75],
                    [ow + 1.2, 2.15],
                    "\"B.Cu\"",
                    0.1,
                    Some(to_net),
                )
                .smd_r(
                    "",
                    [mx, -3.75],
                    [ow, 2.15],
                    "\"B.Paste\" \"B.Mask\"",
                    rr,
                    None,
                );
            } else {
                let (net1, net2) = if same_side {
                    (to_net, from_net)
                } else {
                    (from_net, to_net)
                };
                if reversible {
                    w.smd_chamfer(
                        "1",
                        [-3.275, -5.95],
                        [2.6, 2.6],
                        BL,
                        0.455,
                        ("bottom_left", Some(net1)),
                    );
                } else {
                    w.smd("1", [-3.275, -5.95], [2.6, 2.6], BL, Some(net1));
                }
                w.smd(
                    "2",
                    [8.275 - (2.6 - ow) / 2.0, -3.75],
                    [ow, 2.6],
                    BL,
                    Some(net2),
                )
                .rot(r195)
                .npth("circle", [5.0, -3.75], [3.0, 3.0], Drill::Circle(3.0))
                .rot(rot);
            }
        }
        let hs_rot = p.vec3("hotswap_3dmodel_xyz_rotation")?.unwrap_or(model_rot);
        let hs_off = p.vec3("hotswap_3dmodel_xyz_offset")?.unwrap_or(model_off);
        w.model_kicad(hs_file, hs_off, sc("hotswap_3dmodel_xyz_scale"), hs_rot);
    }
    if p.flag("solder") {
        let s = if swapped { 1.0 } else { -1.0 };
        let (from_net, to_net) = (p.net("from"), p.net("to"));
        w.rot(r195).tht(
            "2",
            "circle",
            [0.0, s * 5.9],
            [2.032, 2.032],
            Drill::Circle(1.27),
            Some(from_net),
        );
        if reversible || side == "F" {
            w.tht(
                "1",
                "circle",
                [s * 5.0, s * 3.8],
                [2.032, 2.032],
                Drill::Circle(1.27),
                Some(to_net),
            );
        }
        if reversible || side == "B" {
            w.tht(
                "1",
                "circle",
                [-s * 5.0, s * 3.8],
                [2.032, 2.032],
                Drill::Circle(1.27),
                Some(to_net),
            );
        }
        w.rot(rot);
    }
    let kc_rot = p.vec3("keycap_3dmodel_xyz_rotation")?.unwrap_or(model_rot);
    let kc_off = p
        .vec3("keycap_3dmodel_xyz_offset")?
        .unwrap_or([0.0, 0.0, -pcb_thickness - 6.6]);
    w.model_kicad(
        sw_file,
        sw_off_p.unwrap_or(model_off),
        sc("switch_3dmodel_xyz_scale"),
        sw_rot_p.unwrap_or(model_rot),
    )
    .model_kicad(kc_file, kc_off, sc("keycap_3dmodel_xyz_scale"), kc_rot)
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
