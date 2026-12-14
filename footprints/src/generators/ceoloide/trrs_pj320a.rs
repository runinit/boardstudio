//! `ceoloide/trrs_pj320a`
//!
//! Ported from `trrs_pj320a.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Authors: @ergogen + @ceoloide improvements
use std::collections::BTreeMap;

use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::{emit_courtyard_rect, join_numbers};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::{PartKind, Vec2};
use boardstudio_contracts::PortInterface;
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "TRRS"), bool("reversible", false), bool("symmetric", false),
    str("trrs_3dmodel_filename", "${KIPRJMOD}/models/boardstudio/keebio/PJ-320A.step"),
    arr("trrs_3dmodel_xyz_scale", "[1,1,1]"), arr("trrs_3dmodel_xyz_rotation", "[]"), arr("trrs_3dmodel_xyz_offset", "[]"),
    net_defaults[("TP", "TP"), ("R1", "R1"), ("R2", "R2"), ("SL", "SL")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/trrs_pj320a",
    display_name: "trrs pj320a",
    kind: PartKind::Connector,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ergogen + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

/// TRRS barrel access interface. The staggered reversible layout shifts the
/// connector center by half a pin pitch, exactly as the renderer does.
pub fn port_interfaces(parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    let flag = |name: &str| {
        parameters
            .get(name)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let stagger = flag("reversible") && !flag("symmetric");
    vec![PortInterface {
        id: "trrs".into(),
        label: "TRRS".into(),
        at: Vec2 {
            x: if stagger { 1.15 } else { 0.0 },
            y: 2.0,
        },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 6.5,
        z_bottom: 0.0,
        height: 6.5,
        corner_radius: 3.25,
        max_reach: None,
        cable_access: None,
    }]
}

const OUTLINE: [[f64; 4]; 7] = [
    [2.8, -2.0, -2.8, -2.0],
    [-2.8, 0.0, -2.8, -2.0],
    [2.8, 0.0, 2.8, -2.0],
    [-3.05, 0.0, -3.05, 12.1],
    [3.05, 0.0, 3.05, 12.1],
    [3.05, 12.1, -3.05, 12.1],
    [3.05, 0.0, -3.05, 0.0],
];

fn emit_pins(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    neg: f64,
    pos: f64,
    symmetric: bool,
    reversible: bool,
) {
    let specs: [(&str, f64, f64, f64, f64, &str); 4] = if symmetric && reversible {
        [
            ("2", pos, 3.2, 2.2, 1.5, "SL"),
            ("3", pos, 6.2, 2.2, 1.5, "R2"),
            ("4", pos, 10.75, 3.3, 2.6, "TP"),
            ("", 0.0, 0.0, 0.0, 0.0, ""),
        ]
    } else {
        [
            ("2", pos, 3.2, 2.2, 1.5, "SL"),
            ("3", pos, 6.2, 2.2, 1.5, "R2"),
            ("4", pos, 10.2, 2.2, 1.5, "TP"),
            ("5", neg, 11.3, 2.2, 1.5, "R1"),
        ]
    };
    for &(name, x, y, h, dh, net) in &specs[..if symmetric && reversible { 3 } else { 4 }] {
        w.tht(
            name,
            "oval",
            [x, y],
            [1.6, h],
            Drill::Oval(0.9, dh),
            Some(p.net(net)),
        );
    }
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (reversible, symmetric, front) =
        (p.flag("reversible"), p.flag("symmetric"), p.side() == "F");
    let fp_name = match (reversible, symmetric) {
        (true, true) => "ceoloide:trrs_pj320a (reversible, symmetric)",
        (true, false) => "ceoloide:trrs_pj320a (reversible)",
        (false, _) => "ceoloide:trrs_pj320a",
    };
    // The staggered reversible layout shifts the connector center by half a pin pitch.
    let center = if reversible && !symmetric {
        if front { 1.15 } else { -1.15 }
    } else {
        0.0
    };
    p.vec3("trrs_3dmodel_xyz_scale")?;
    let mrot = p.vec3("trrs_3dmodel_xyz_rotation")?.unwrap_or([
        -90.0,
        0.0,
        if front { 180.0 } else { 0.0 },
    ]);
    let moff = p
        .vec3("trrs_3dmodel_xyz_offset")?
        .unwrap_or([center, 0.0, 0.0]);
    let rot = p.rotation();

    let mut w = SexprWriter::kicad7(4096, rot);
    w.fp_head(fp_name, side_layer(p.side(), "Cu"), p).ref_prop(
        p,
        [0.0, 14.2],
        Some(rot),
        side_layer(p.side(), "SilkS"),
    );

    let dx = if reversible && !symmetric { 1.15 } else { 0.0 };
    let hx = if reversible && !symmetric { 4.50 } else { 3.35 };
    emit_courtyard_rect(&mut w, p.side(), reversible, [-hx, -2.25, hx, 12.65]);
    for &[x1, y1, x2, y2] in &OUTLINE {
        w.line([x1 + dx, y1, x2 + dx, y2], "Dwgs.User", 0.15);
    }
    for x in if reversible && symmetric {
        &[0.0][..]
    } else if reversible {
        &[-1.15, 1.15][..]
    } else {
        &[0.0][..]
    } {
        for y in [8.6, 1.6] {
            w.npth("circle", [*x, y], [1.5, 1.5], Drill::Circle(1.5));
        }
    }
    if reversible && symmetric {
        emit_pins(&mut w, p, 2.3, -2.3, true, true);
        emit_pins(&mut w, p, -2.3, 2.3, true, true);
    } else if reversible {
        emit_pins(&mut w, p, -1.15, 3.45, false, true);
        emit_pins(&mut w, p, 1.15, -3.45, false, true);
    } else {
        let (neg, pos) = if front { (-2.3, 2.3) } else { (2.3, -2.3) };
        emit_pins(&mut w, p, neg, pos, symmetric, false);
    }
    w.model_scale_str(
        p.text("trrs_3dmodel_filename"),
        moff,
        &join_numbers(p.list("trrs_3dmodel_xyz_scale")),
        mrot,
    )
    .raw("\n  )\n");
    Ok(w.finish())
}
