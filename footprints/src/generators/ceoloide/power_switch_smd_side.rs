//! `ceoloide/power_switch_smd_side`
//!
//! Ported from `power_switch_smd_side.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Authors: @infused-kim + @ceoloide improvements
use std::collections::BTreeMap;

use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::{PartKind, Vec2};
use boardstudio_contracts::PortInterface;
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "PWR"), bool("reversible", false), bool("invert_behavior", false),
    bool("include_silkscreen", true), bool("include_courtyard", true),
    model_c("switch", "${KIPRJMOD}/models/boardstudio/infused-kim/Switch_Power.step", "[0,0,0]", "[-90,0,-90]", "[1,1,1]"),
    net_defaults[("from", "BAT_P"), ("to", "RAW")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/power_switch_smd_side",
    display_name: "power switch smd side",
    kind: PartKind::Passive,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

/// Power switch actuator-tip access interface.
pub fn port_interfaces(_parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    vec![PortInterface {
        id: "power-switch".into(),
        label: "Power switch".into(),
        at: Vec2 { x: 2.845, y: 0.0 },
        out: Vec2 { x: 1.0, y: 0.0 },
        width: 7.0,
        z_bottom: 0.0,
        height: 2.5,
        corner_radius: 0.5,
        max_reach: None,
        cable_access: None,
    }]
}

const FAB_F: &str = "-1.305 -3.35 -1.305 3.35; 1.295 -3.35 -1.305 -3.35; 1.295 3.35 1.295 -3.35; -1.305 3.35 1.295 3.35; 2.595 0.1 1.295 0.1; 2.645 0.15 2.595 0.1; 2.845 0.35 2.645 0.15; 2.845 1.2 2.845 0.35; 2.645 1.4 2.845 1.2; 1.345 1.4 2.645 1.4";
const FAB_B: &str = "2.595 -0.1 1.295 -0.1; -1.305 3.35 -1.305 -3.35; 2.645 -0.15 2.595 -0.1; 2.845 -1.2 2.845 -0.35; 1.345 -1.4 2.645 -1.4; 2.845 -0.35 2.645 -0.15; 2.645 -1.4 2.845 -1.2; 1.295 -3.35 1.295 3.35; 1.295 3.35 -1.305 3.35; -1.305 -3.35 1.295 -3.35";
const SILK_F: &str = "0.415 -3.45 -0.375 -3.45; -0.375 3.45 0.415 3.45; -1.425 1.6 -1.425 -0.1; 1.425 2.85 1.425 -2.85; -1.425 -1.4 -1.425 -1.6";
const SILK_B: &str = "-1.425 1.4 -1.425 1.6; 0.415 3.45 -0.375 3.45; -0.375 -3.45 0.415 -3.45; -1.425 -1.6 -1.425 0.1; 1.425 -2.85 1.425 2.85";
const CRTYD_F: &str = "1.795 4.4 -2.755 4.4; 1.795 1.65 1.795 4.4; 3.095 1.65 1.795 1.65; 3.095 -1.65 3.095 1.65; 1.795 -1.65 3.095 -1.65; 1.795 -4.4 1.795 -1.65; -2.755 -4.4 1.795 -4.4; -2.755 4.4 -2.755 -4.4";
const CRTYD_B: &str = "-2.755 -4.4 -2.755 4.4; 3.095 1.65 3.095 -1.65; 1.795 1.65 3.095 1.65; 1.795 -4.4 -2.755 -4.4; 1.795 -1.65 1.795 -4.4; 3.095 -1.65 1.795 -1.65; 1.795 4.4 1.795 1.65; -2.755 4.4 1.795 4.4";

fn body(p: &RenderContext<'_>) -> Result<String> {
    for name in [
        "switch_3dmodel_xyz_offset",
        "switch_3dmodel_xyz_scale",
        "switch_3dmodel_xyz_rotation",
    ] {
        p.vec3(name)?;
    }
    let (side, reversible, invert, rot) = (
        p.side(),
        p.flag("reversible"),
        p.flag("invert_behavior"),
        p.rotation(),
    );
    let (from_net, to_net) = (p.net("from"), p.net("to"));
    let (on_y, off_y) = if invert { (-5.0, 5.0) } else { (5.0, -5.0) };

    let mut w = SexprWriter::kicad7(4096, rot);
    w.fp_head("ceoloide:power_switch_smd_side", side_layer(side, "Cu"), p)
        .ref_prop(p, [-3.6, 0.0], Some(-90.0 + rot), side_layer(side, "SilkS"))
        .atom("(attr smd)");

    for (active, suffix, fab, silk, crtyd, pad_rot, ax, py) in [
        (
            side == "F" || reversible,
            "F",
            FAB_F,
            SILK_F,
            CRTYD_F,
            90.0 + rot,
            [1.125, -1.085, -1.085, 1.125],
            [2.25, -0.75, -2.25],
        ),
        (
            side == "B" || reversible,
            "B",
            FAB_B,
            SILK_B,
            CRTYD_B,
            270.0 + rot,
            [-1.085, 1.125, -1.085, 1.125],
            [-2.25, 0.75, 2.25],
        ),
    ] {
        if active {
            let layers = if suffix == "F" {
                "\"F.Cu\" \"F.Paste\" \"F.Mask\""
            } else {
                "\"B.Cu\" \"B.Paste\" \"B.Mask\""
            };
            w.draw(side_layer(suffix, "Fab"), "0.1", fab).rot(pad_rot);
            for (i, x) in ax.into_iter().enumerate() {
                w.smd(
                    "",
                    [x, if i < 2 { -3.65 } else { 3.65 }],
                    [1.0, 0.8],
                    layers,
                    None,
                );
            }
            let (n1, n3) = if (suffix == "F") != invert {
                (Some(from_net), None)
            } else {
                (None, Some(from_net))
            };
            for (name, y, net) in [
                ("1", py[0], n1),
                ("2", py[1], Some(to_net)),
                ("3", py[2], n3),
            ] {
                w.smd(name, [-1.735, y], [0.7, 1.5], layers, net);
            }
            if p.flag("include_silkscreen") {
                let (sl, just) = (
                    side_layer(suffix, "SilkS"),
                    (suffix == "B").then_some("mirror"),
                );
                if suffix == "B" {
                    w.text(
                        "user",
                        p.reference(),
                        [-3.5, 0.0],
                        Some(90.0 + rot),
                        sl,
                        just,
                    );
                }
                w.text("user", "ON", [0.0, on_y], Some(rot), sl, just)
                    .text("user", "OFF", [0.0, off_y], Some(rot), sl, just)
                    .draw(sl, "0.12", silk);
            }
            if p.flag("include_courtyard") {
                w.draw(side_layer(suffix, "CrtYd"), "0.05", crtyd);
            }
        }
    }
    w.model_p(
        p,
        "switch",
        [0, 1, 2].map(|i| p.component("switch_3dmodel_xyz_offset", i)),
        [0, 1, 2].map(|i| p.component("switch_3dmodel_xyz_rotation", i)),
    )
    .rot(90.0 + rot);
    for y in [-1.5, 1.5] {
        w.npth("circle", [0.025, y], [0.9, 0.9], Drill::Circle(0.9));
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}
