//! `infused-kim/switch_power`
//!
//! Ported from `switch_power.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use std::collections::BTreeMap;

use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::ModelDefaults;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter};
use crate::types::{PartKind, Vec2};
use boardstudio_contracts::PortInterface;
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "SW"), bool("reverse", false), net_defaults[("from", "BAT_P"), ("to", "RAW")],
    model_is("switch", "${KIPRJMOD}/models/boardstudio/infused-kim/Switch_Power.step"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/switch_power",
    display_name: "switch power",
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

/// Power switch actuator-tip access interface, matching
/// `ceoloide/power_switch_smd_side` (identical switch geometry).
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

const LINES_F: &str = "@F.SilkS 0.12; 0.415 -3.45 -0.375 -3.45; -0.375 3.45 0.415 3.45; -1.425 1.6 -1.425 -0.1; 1.425 2.85 1.425 -2.85; @F.CrtYd 0.05; 1.795 4.4 -2.755 4.4; 1.795 1.65 1.795 4.4; 3.095 1.65 1.795 1.65; 3.095 -1.65 3.095 1.65; 1.795 -1.65 3.095 -1.65; 1.795 -4.4 1.795 -1.65; -2.755 -4.4 1.795 -4.4; -2.755 4.4 -2.755 -4.4; @F.SilkS 0.12; -1.425 -1.4 -1.425 -1.6; @F.Fab 0.1; -1.305 -3.35 -1.305 3.35; 1.295 -3.35 -1.305 -3.35; 1.295 3.35 1.295 -3.35; -1.305 3.35 1.295 3.35; 2.595 0.1 1.295 0.1; 2.645 0.15 2.595 0.1; 2.845 0.35 2.645 0.15; 2.845 1.2 2.845 0.35; 2.645 1.4 2.845 1.2; 1.345 1.4 2.645 1.4";
const LINES_B: &str = "@B.Fab 0.1; 2.595 -0.1 1.295 -0.1; -1.305 3.35 -1.305 -3.35; 2.645 -0.15 2.595 -0.1; @B.SilkS 0.12; -1.425 1.4 -1.425 1.6; 0.415 3.45 -0.375 3.45; -0.375 -3.45 0.415 -3.45; -1.425 -1.6 -1.425 0.1; 1.425 -2.85 1.425 2.85; @B.CrtYd 0.05; 1.795 4.4 1.795 1.65; -2.755 4.4 1.795 4.4; @B.Fab 0.1; 2.845 -1.2 2.845 -0.35; 1.345 -1.4 2.645 -1.4; @B.CrtYd 0.05; 1.795 -4.4 -2.755 -4.4; 1.795 -1.65 1.795 -4.4; 3.095 -1.65 1.795 -1.65; @B.Fab 0.1; 2.845 -0.35 2.645 -0.15; 2.645 -1.4 2.845 -1.2; 1.295 -3.35 1.295 3.35; 1.295 3.35 -1.305 3.35; -1.305 -3.35 1.295 -3.35; @B.CrtYd 0.05; -2.755 -4.4 -2.755 4.4; 3.095 1.65 3.095 -1.65; 1.795 1.65 3.095 1.65";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (side, reverse, rot) = (p.side(), p.flag("reverse"), p.rotation());
    let (r90, r270, from_net, to_net) = (90.0 + rot, 270.0 + rot, p.net("from"), p.net("to"));
    let mut w = SexprWriter::kicad5(4096, r90);
    w.mod_head("power_switch", "644556E6", p, Some("smd"));
    if side == "F" || reverse {
        w.ref_text(p, [-3.6, 0.0], Some(-90.0 + rot), "F.SilkS")
            .draw("F.SilkS", "0.12", LINES_F);
        for (name, x, y, pw, ph, net) in [
            ("", 1.125, -3.65, 1.0, 0.8, None),
            ("", -1.085, -3.65, 1.0, 0.8, None),
            ("", -1.085, 3.65, 1.0, 0.8, None),
            ("1", -1.735, 2.25, 0.7, 1.5, None),
            ("2", -1.735, -0.75, 0.7, 1.5, Some(from_net)),
            ("3", -1.735, -2.25, 0.7, 1.5, Some(to_net)),
            ("", 1.125, 3.65, 1.0, 0.8, None),
        ] {
            w.smd(name, [x, y], [pw, ph], "F.Cu F.Paste F.Mask", net);
        }
    }
    if side == "B" || reverse {
        w.text(
            "user",
            p.reference(),
            [-3.5, 0.0],
            Some(r90),
            "B.SilkS",
            Some("mirror"),
        )
        .draw("B.SilkS", "0.12", LINES_B)
        .rot(r270);
        for (name, x, y, pw, ph, net) in [
            ("", -1.085, -3.65, 1.0, 0.8, None),
            ("", 1.125, -3.65, 1.0, 0.8, None),
            ("4", -1.735, 2.25, 0.7, 1.5, None),
            ("", -1.085, 3.65, 1.0, 0.8, None),
            ("5", -1.735, 0.75, 0.7, 1.5, Some(from_net)),
            ("6", -1.735, -2.25, 0.7, 1.5, Some(to_net)),
            ("", 1.125, 3.65, 1.0, 0.8, None),
        ] {
            w.smd(name, [x, y], [pw, ph], "B.Cu B.Paste B.Mask", net);
        }
        w.rot(r90);
    }
    for y in [-1.5, 1.5] {
        w.npth("circle", [0.025, y], [0.9, 0.9], Drill::Circle(0.9));
    }
    w.model_inf(
        p,
        "switch",
        "switch_3dmodel_side",
        ModelDefaults {
            default_side: "B",
            rotation_f: [-90.0, 0.0, -90.0],
            offset_f: [0.0, 0.0, 0.0],
            rotation_b: [90.0, 0.0, 90.0],
            offset_b: [0.0, 0.0, -1.6],
        },
    )?
    .raw("\n  )\n");
    Ok(w.finish())
}
