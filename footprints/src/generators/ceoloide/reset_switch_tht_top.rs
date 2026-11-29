//! `ceoloide/reset_switch_tht_top`
//!
//! Ported from `reset_switch_tht_top.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Authors: @ceoloide
use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::emit_courtyard_rect;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "RST"), bool("reversible", false), bool("include_silkscreen", true),
    net_defaults[("from", "GND"), ("to", "RST")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/reset_switch_tht_top",
    display_name: "reset switch tht top",
    kind: PartKind::Custom,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

const SILK_F: &str = "-3 1.75 3 1.75; 3 1.75 3 1.5; -3 1.75 -3 1.5; -3 -1.75 -3 -1.5; -3 -1.75 3 -1.75; 3 -1.75 3 -1.5";
const SILK_B: &str = "3 1.5 3 1.75; 3 1.75 -3 1.75; -3 1.75 -3 1.5; -3 -1.5 -3 -1.75; -3 -1.75 3 -1.75; 3 -1.75 3 -1.5";

fn body(p: &RenderContext<'_>) -> Result<String> {
    // Match the PTS636 THT drawing and preserve the 0.35 mm annular ring.
    const PIN_HALF: f64 = 3.2;
    let (side, reversible, silk, rot) = (
        p.side(),
        p.flag("reversible"),
        p.flag("include_silkscreen"),
        p.rotation(),
    );
    let mut w = SexprWriter::kicad7(2048, rot);
    w.fp_head("ceoloide:reset_switch_tht_top", side_layer(side, "Cu"), p)
        .ref_prop(p, [0.0, 2.55], Some(90.0 + rot), side_layer(side, "SilkS"));

    emit_courtyard_rect(&mut w, side, reversible, [-4.40, -2.00, 4.40, 2.00]);

    for (active, suffix, lines, justify) in [
        (silk && (side == "F" || reversible), "F", SILK_F, None),
        (
            silk && (side == "B" || reversible),
            "B",
            SILK_B,
            Some("mirror"),
        ),
    ] {
        if active {
            let layer = side_layer(suffix, "SilkS");
            w.text("user", "RST", [0.0, 0.0], Some(rot), layer, justify)
                .draw(layer, "0.15", lines);
        }
    }
    w.tht(
        "2",
        "circle",
        [-PIN_HALF, 0.0],
        [1.9, 1.9],
        Drill::Circle(1.2),
        Some(p.net("from")),
    )
    .tht(
        "1",
        "circle",
        [PIN_HALF, 0.0],
        [1.9, 1.9],
        Drill::Circle(1.2),
        Some(p.net("to")),
    )
    .raw("\n  )\n");
    Ok(w.finish())
}

/// Declarative top-face actuator access interface for top-actuated THT reset switches.
pub fn top_interfaces(
    _parameters: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<boardstudio_contracts::TopInterface> {
    let rect = |min_x: f64, min_y: f64, max_x: f64, max_y: f64| {
        vec![
            boardstudio_contracts::Vec2 { x: min_x, y: min_y },
            boardstudio_contracts::Vec2 { x: max_x, y: min_y },
            boardstudio_contracts::Vec2 { x: max_x, y: max_y },
            boardstudio_contracts::Vec2 { x: min_x, y: max_y },
        ]
    };
    vec![boardstudio_contracts::TopInterface {
        id: "reset-access".into(),
        label: "Reset button".into(),
        body: rect(-4.4, -2.0, 4.4, 2.0),
        aperture: Some(rect(-2.0, -1.75, 2.0, 1.75)),
        z_bottom: 0.0,
        height: 3.5,
        max_proud_mm: 0.0,
        recess: None,
        face: boardstudio_contracts::TopInterfaceFace::Top,
    }]
}
