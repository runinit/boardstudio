//! `ceoloide/reset_switch_smd_side`
//!
//! Ported from `reset_switch_smd_side.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Authors: @ceoloide
use std::collections::BTreeMap;

use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, StrokeStyle, side_layer};
use crate::types::{PartKind, Vec2};
use boardstudio_contracts::PortInterface;
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "RST"), bool("reversible", false), bool("include_bosses", false),
    bool("include_silkscreen", true), bool("include_courtyard", true),
    model_c("reset_switch", "${KIPRJMOD}/models/boardstudio/kicad/Panasonic_EVQPUJ_EVQPUA.step", "[0,0,0]", "[]", "[1,1,1]"),
    net_defaults[("from", "GND"), ("to", "RST")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/reset_switch_smd_side",
    display_name: "reset switch smd side",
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

/// Reset switch actuator-tip access interface.
pub fn port_interfaces(_parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    vec![PortInterface {
        id: "reset-switch".into(),
        label: "Reset switch".into(),
        at: Vec2 { x: 0.0, y: 2.75 },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 4.0,
        z_bottom: 0.0,
        height: 2.2,
        corner_radius: 0.5,
        max_reach: None,
        cable_access: None,
    }]
}

const DWGS: &str = "-2.35 -1.75 -2.35 1.75; -2.35 -1.75 2.35 -1.75; -2.35 1.75 2.35 1.75; -1.3 -2.75 -1.3 -1.75; -1.3 -2.75 1.3 -2.75; 1.3 -2.75 1.3 -1.75; 2.35 -1.75 2.35 1.75";
const SILK: &str = "-2.35 -1.5 -2.35 -1.75; -2.35 1.5 -2.35 1.75; -2.1 -1.75 -2.35 -1.75; -2.1 1.75 -2.35 1.75; 2.1 -1.75 2.35 -1.75; 2.1 1.75 2.35 1.75; 2.35 -1.5 2.35 -1.75; 2.35 1.5 2.35 1.75";

fn body(p: &RenderContext<'_>) -> Result<String> {
    // The bundled boss-compatible switch replaces the default model when bosses are on.
    let saved = p.text("reset_switch_3dmodel_filename");
    let model_file = if p.flag("include_bosses")
        && saved == "${KIPRJMOD}/models/boardstudio/kicad/Panasonic_EVQPUJ_EVQPUA.step"
    {
        "${KIPRJMOD}/models/boardstudio/kicad/Panasonic_EVQPUL_EVQPUC.step"
    } else {
        saved
    };
    let (side, reversible, rot) = (p.side(), p.flag("reversible"), p.rotation());
    let mrot = p.vec3("reset_switch_3dmodel_xyz_rotation")?.unwrap_or([
        0.0,
        0.0,
        if side == "B" { 180.0 } else { 0.0 },
    ]);
    for name in [
        "reset_switch_3dmodel_xyz_offset",
        "reset_switch_3dmodel_xyz_scale",
    ] {
        p.vec3(name)?;
    }

    let (r180, mut w) = (180.0 + rot, SexprWriter::kicad7(4096, rot));
    w.fp_head("ceoloide:reset_switch_smd_side", side_layer(side, "Cu"), p)
        .ref_prop(p, [0.0, 0.0], Some(rot), side_layer(side, "SilkS"))
        .atom("(attr smd)")
        .style(StrokeStyle::StrokeLayer)
        .draw("Dwgs.User", "0.1", DWGS)
        .rot(r180);

    if p.flag("include_bosses") {
        for y in [-1.375, 1.375] {
            w.npth("circle", [0.0, y], [0.75, 0.75], Drill::Circle(0.75));
        }
    }
    let (from_net, to_net) = (p.net("from"), p.net("to"));
    for (active, suffix, xl, xr) in [
        (side == "F" || reversible, "F", 2.625, -2.625),
        (side == "B" || reversible, "B", -2.625, 2.625),
    ] {
        if active {
            let layers = if suffix == "F" {
                "\"F.Cu\" \"F.Paste\" \"F.Mask\""
            } else {
                "\"B.Cu\" \"B.Paste\" \"B.Mask\""
            };
            for (name, x, y, net) in [
                ("1", xl, -0.85, from_net),
                ("2", xl, 0.85, to_net),
                ("3", xr, -0.85, from_net),
                ("4", xr, 0.85, to_net),
            ] {
                w.smd(name, [x, y], [1.55, 1.0], layers, Some(net));
            }
            if p.flag("include_silkscreen") {
                w.draw(side_layer(suffix, "SilkS"), "0.1", SILK);
            }
            if p.flag("include_courtyard") {
                w.rect(
                    [-3.65, -3.00, 3.65, 2.00],
                    side_layer(suffix, "CrtYd"),
                    0.05,
                    Some("none"),
                );
            }
        }
    }
    w.model_kicad(
        model_file,
        [0, 1, 2].map(|i| p.component("reset_switch_3dmodel_xyz_offset", i)),
        [0, 1, 2].map(|i| p.component("reset_switch_3dmodel_xyz_scale", i)),
        mrot,
    )
    .raw("\n  )\n");
    Ok(w.finish())
}
