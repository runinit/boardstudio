//! `ceoloide/mcu_nice_nano`
//!
//! Ported from `mcu_nice_nano.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @infused-kim + @ceoloide improvements
use std::collections::BTreeMap;

use super::mcu_promicro;
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::Drill;
use crate::types::{PartKind, Vec2};
use boardstudio_contracts::PortInterface;
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "MCU"), bool("reversible", false), bool("reverse_mount", false),
    bool("include_traces", true), bool("include_extra_pins", false), bool("invert_jumpers_position", false),
    bool("only_required_jumpers", false), bool("use_rectangular_jumpers", false),
    num("via_size", 0.8), num("via_drill", 0.4), bool("show_instructions", true),
    bool("show_silk_labels", true), bool("show_silk_labels_on_both_sides", false), bool("show_via_labels", true),
    model_c("mcu", "${KIPRJMOD}/models/boardstudio/infused-kim/Nice_Nano_V2.step", "[]", "[]", "[1,1,1]"),
    strs[
        ("RAW_label", ""), ("GND_label", ""), ("RST_label", ""), ("VCC_label", ""),
        ("P21_label", ""), ("P20_label", ""), ("P19_label", ""), ("P18_label", ""),
        ("P15_label", ""), ("P14_label", ""), ("P16_label", ""), ("P10_label", ""),
        ("P1_label", ""), ("P0_label", ""), ("P2_label", ""), ("P3_label", ""),
        ("P4_label", ""), ("P5_label", ""), ("P6_label", ""), ("P7_label", ""),
        ("P8_label", ""), ("P9_label", ""), ("P101_label", ""), ("P102_label", ""), ("P107_label", ""),
    ],
    net_defaults[
        ("RAW", "RAW"), ("GND", "GND"), ("RST", "RST"), ("VCC", "VCC"),
        ("P21", "P21"), ("P20", "P20"), ("P19", "P19"), ("P18", "P18"),
        ("P15", "P15"), ("P14", "P14"), ("P16", "P16"), ("P10", "P10"),
        ("P1", "P1"), ("P0", "P0"), ("P2", "P2"), ("P3", "P3"),
        ("P4", "P4"), ("P5", "P5"), ("P6", "P6"), ("P7", "P7"),
        ("P8", "P8"), ("P9", "P9"), ("P101", "P101"), ("P102", "P102"), ("P107", "P107"),
    ],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/mcu_nice_nano",
    display_name: "mcu nice nano",
    kind: PartKind::Controller,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

/// USB-C access interface at the connector drawing edge.
pub fn port_interfaces(_parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    vec![PortInterface {
        id: "usb-c".into(),
        label: "USB-C".into(),
        at: Vec2 {
            x: -0.127,
            y: 18.034,
        },
        out: Vec2 { x: 0.0, y: 1.0 },
        width: 10.0,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius: 1.5,
        max_reach: None,
        cable_access: None,
    }]
}

const USB_LINES: &str =
    "3.556 -18.034 3.556 -16.51; -3.81 -16.51 -3.81 -18.034; -3.81 -18.034 3.556 -18.034";

fn body(p: &RenderContext<'_>) -> Result<String> {
    mcu_promicro::reject_inverted_jumpers(SPEC.source, p)?;
    p.vec3("mcu_3dmodel_xyz_scale")?;
    // Match the bundled 5 mm socket stack and the model's board datum.
    let moff = p.vec3("mcu_3dmodel_xyz_offset")?.unwrap_or([
        0.0,
        if p.side() == "B" { 0.01002 } else { -0.01002 },
        5.0 + if p.flag("reverse_mount") { 0.0 } else { 1.6 },
    ]);
    let mrot = p.vec3("mcu_3dmodel_xyz_rotation")?.unwrap_or([
        0.0,
        if p.flag("reverse_mount") { 0.0 } else { 180.0 },
        if p.side() == "B" { 180.0 } else { 0.0 },
    ]);
    let mscale = [0, 1, 2].map(|i| p.component("mcu_3dmodel_xyz_scale", i));

    mcu_promicro::render_promicro_body(
        p,
        "ceoloide:mcu_nice_nano",
        9,
        (USB_LINES, -18.034),
        [moff, mscale, mrot],
        |w, p, invert_pins| {
            let s = if invert_pins { 1.0 } else { -1.0 };
            if p.flag("include_extra_pins")
                && (!p.flag("reversible") || p.flag("only_required_jumpers"))
            {
                w.tht(
                    "25",
                    "circle",
                    [s * 5.08, 10.16],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P101")),
                )
                .tht(
                    "26",
                    "circle",
                    [s * 2.54, 10.16],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P102")),
                )
                .tht(
                    "27",
                    "circle",
                    [0.0, 10.16],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P107")),
                );
            }
            if p.flag("include_extra_pins")
                && p.flag("reversible")
                && p.flag("only_required_jumpers")
            {
                w.tht(
                    "28",
                    "circle",
                    [-s * 5.08, 10.16],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P101")),
                )
                .tht(
                    "29",
                    "circle",
                    [-s * 2.54, 10.16],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P102")),
                );
            }
        },
    )
}
