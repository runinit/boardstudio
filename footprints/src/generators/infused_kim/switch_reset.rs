//! `infused-kim/switch_reset`
//!
//! Ported from `switch_reset.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use std::collections::BTreeMap;

use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::{ModelDefaults, atom_or_string};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, side_layer};
use crate::types::{PartKind, Vec2};
use boardstudio_contracts::PortInterface;
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "SW"), bool("reverse", false), net_defaults[("from", "GND"), ("to", "RST")],
    model_is("switch", "${KIPRJMOD}/models/boardstudio/infused-kim/Switch_Reset.step"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/switch_reset",
    display_name: "switch reset",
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

/// Reset switch actuator-tip access interface.
///
/// Same switch class as `ceoloide/reset_switch_smd_side` (id, label, opening
/// size), but anchored to this footprint's own actuator: its button face is at
/// local `x = 2.1` exiting `+X`, where the ceoloide part exits `+Y`.
pub fn port_interfaces(_parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    vec![PortInterface {
        id: "reset-switch".into(),
        label: "Reset switch".into(),
        at: Vec2 { x: 2.1, y: 0.0 },
        out: Vec2 { x: 1.0, y: 0.0 },
        width: 4.0,
        z_bottom: 0.0,
        height: 2.2,
        corner_radius: 0.5,
        max_reach: None,
        cable_access: None,
    }]
}

const LINES_F: &str = "@F.CrtYd 0.05; 1.7 2.75 -1.7 2.75; -1.7 2.75 -1.7 -2.75; @F.Fab 0.1; 2.1 0.85 2.1 -0.85; @F.CrtYd 0.05; 1.7 -1.1 2.35 -1.1; -1.7 -2.75 1.7 -2.75; @F.Fab 0.1; 1.45 -1.75 1.45 1.75; @F.CrtYd 0.05; 1.7 1.1 1.7 2.75; 2.35 1.1 1.7 1.1; 1.7 -2.75 1.7 -1.1; @F.SilkS 0.12; 1.55 -1.75 1.55 1.75; @F.Fab 0.1; 2.1 -0.85 1.45 -0.85; @F.CrtYd 0.05; 2.35 -1.1 2.35 1.1; @F.Fab 0.1; 2.1 0.85 1.45 0.85; @F.SilkS 0.12; -1.55 1.75 -1.55 -1.75; @F.Fab 0.1; 1.45 1.75 -1.4 1.75; -1.45 1.75 -1.45 -1.75; -1.45 -1.75 1.45 -1.75";
const LINES_B: &str = "@B.Fab 0.1; -1.45 1.75 1.45 1.75; 1.45 1.75 1.45 -1.75; @B.CrtYd 0.05; 1.7 -1.1 1.7 -2.75; 2.35 -1.1 1.7 -1.1; 1.7 2.75 1.7 1.1; @B.SilkS 0.12; 1.55 1.75 1.55 -1.75; @B.Fab 0.1; 2.1 0.85 1.45 0.85; @B.CrtYd 0.05; 2.35 1.1 2.35 -1.1; @B.Fab 0.1; 2.1 -0.85 1.45 -0.85; @B.SilkS 0.12; -1.55 -1.75 -1.55 1.75; @B.Fab 0.1; 1.45 -1.75 -1.4 -1.75; -1.45 -1.75 -1.45 1.75; @B.CrtYd 0.05; 1.7 -2.75 -1.7 -2.75; -1.7 -2.75 -1.7 2.75; @B.Fab 0.1; 2.1 -0.85 2.1 0.85; @B.CrtYd 0.05; 1.7 1.1 2.35 1.1; -1.7 2.75 1.7 2.75";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (side, reverse, rot, fn_, tn) = (
        p.side(),
        p.flag("reverse"),
        p.rotation(),
        p.net("from"),
        p.net("to"),
    );
    let mut w = SexprWriter::kicad5(4096, 90.0 + rot);
    w.mod_head("sw_reset_side", "64473C6F", p, Some("smd"))
        .ref_text(p, [0.0, 3.5], Some(rot), side_layer(side, "SilkS"));

    if side == "F" || reverse {
        w.draw("F.CrtYd", "0.05", LINES_F);
        for (name, x, y, net) in [
            ("1", -0.72, -1.8, fn_),
            ("1", -0.72, 1.8, fn_),
            ("2", 0.72, -1.8, tn),
            ("2", 0.72, 1.8, tn),
        ] {
            w.smd(name, [x, y], [1.4, 1.05], "F.Cu F.Paste F.Mask", Some(net));
        }
    }
    if side == "B" || reverse {
        w.draw("B.Fab", "0.1", LINES_B).rot(270.0 + rot);
        for (name, x, y, net) in [
            ("1", -0.72, -1.8, fn_),
            ("2", 0.72, 1.8, tn),
            ("2", 0.72, -1.8, tn),
            ("1", -0.72, 1.8, fn_),
        ] {
            w.smd(name, [x, y], [1.4, 1.05], "B.Cu B.Paste B.Mask", Some(net));
        }
        w.text_ex(
            "user",
            &atom_or_string(p.reference()),
            false,
            ([0.0, 3.5], Some(rot)),
            "B.SilkS",
            crate::sexpr_writer::TextStyle {
                font: [1.0, 1.0, 0.15],
                justify: Some("mirror"),
                unlocked: false,
            },
        );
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
