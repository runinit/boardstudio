//! `ceoloide/mcu_supermini_nrf52840`
//!
//! Ported from `mcu_supermini_nrf52840.js` of ceoloide/ergogen-footprints.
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
use boardstudio_contracts::{
    PortInterface, SocketConstruction, SocketContactGroup, SocketLayout, SocketRequirement,
};
use serde_json::Value;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "MCU"), bool("reversible", false), bool("reverse_mount", false),
    bool("include_traces", true), bool("include_extra_pins", false), bool("invert_jumpers_position", false),
    bool("only_required_jumpers", false), bool("use_rectangular_jumpers", false), num("pcb_thickness", 1.6),
    num("via_size", 0.8), num("via_drill", 0.4), bool("show_instructions", true),
    bool("show_silk_labels", true), bool("show_silk_labels_on_both_sides", false), bool("show_via_labels", true),
    model_c("mcu", "${KIPRJMOD}/models/boardstudio/tsuki/nrf52840.step", "[]", "[]", "[1,1,1]"),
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
    source: "ceoloide/mcu_supermini_nrf52840",
    display_name: "mcu supermini nrf52840",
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
            y: 17.20,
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

/// Extra-pin row height shared with [`body`]: `-13.2548 + 25.4`.
const EXTRA_Y_MM: f64 = -13.2548 + 25.4;

/// Universal mounting contact groups (Wave 1A A2): the two required ProMicro
/// rows plus the optional extra-pin row when `include_extra_pins` renders it.
/// Positions are footprint-local Y-up. The reversible `only_required_jumpers`
/// build splits the extras across both sides with a central gap; jumper vias
/// stay excluded. Extra `pad-{index}` IDs follow the shared emission ordering
/// after the socket rows, aligned with the X-sorted positions.
pub fn socket_layout(parameters: &BTreeMap<String, Value>) -> Option<SocketLayout> {
    let reversible = mcu_promicro::reversible_from_parameters(parameters);
    let only_required = mcu_promicro::only_required_from_parameters(parameters);
    let mut groups = mcu_promicro::base_socket_groups(reversible, only_required);
    if !mcu_promicro::extra_pins_enabled(parameters) {
        return Some(SocketLayout { groups });
    }
    let invert = mcu_promicro::invert_pins_from_parameters(parameters);
    let s = if invert { 1.0 } else { -1.0 };
    let (x26, x29) = if invert { (2.0, -2.0) } else { (-2.0, 2.0) };
    let total_rows = mcu_promicro::total_row_pads(reversible, only_required);
    // Emission order with pad indices, mirroring `body`: pads 25-27 (plain) or
    // 25, 26, 28, 29 (reversible + only-required).
    let mut extra_emission: Vec<(f64, f64, usize)> = Vec::new();
    if !reversible {
        extra_emission.extend(
            [
                (s * 4.54, EXTRA_Y_MM),
                (x26, EXTRA_Y_MM),
                (-s * 0.54, EXTRA_Y_MM),
            ]
            .into_iter()
            .enumerate()
            .map(|(offset, (x, y))| (x, y, total_rows + offset)),
        );
    }
    if reversible && only_required {
        extra_emission.extend(
            [
                (s * 4.54, EXTRA_Y_MM),
                (x26, EXTRA_Y_MM),
                (-s * 4.54, EXTRA_Y_MM),
                (x29, EXTRA_Y_MM),
            ]
            .into_iter()
            .enumerate()
            .map(|(offset, (x, y))| (x, y, total_rows + offset)),
        );
    }
    if extra_emission.is_empty() {
        return Some(SocketLayout { groups });
    }
    extra_emission.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let positions = extra_emission
        .iter()
        .map(|(x, y, _)| Vec2 {
            x: *x,
            y: mcu_promicro::footprint_y(*y),
        })
        .collect::<Vec<_>>();
    let pad_ids = extra_emission
        .iter()
        .map(|(_, _, index)| format!("pad-{index}"))
        .collect::<Vec<_>>();
    #[allow(clippy::cast_possible_truncation)]
    let populated = positions.len() as u32;
    groups.push(SocketContactGroup {
        id: "extra".into(),
        pad_ids,
        positions,
        pitch_mm: mcu_promicro::SOCKET_PITCH_MM,
        orientation_deg: 0.0,
        spacing_mm: None,
        populated_count: populated,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Optional,
    });
    Some(SocketLayout { groups })
}

const USB_LINES: &str =
    "3.556 -17.20 3.556 -16.51; -3.81 -16.51 -3.81 -17.20; -3.81 -17.20 3.556 -17.20";

fn body(p: &RenderContext<'_>) -> Result<String> {
    mcu_promicro::reject_inverted_jumpers(SPEC.source, p)?;
    p.vec3("mcu_3dmodel_xyz_scale")?;
    // Reversible pin rows require back mounting, regardless of footprint layer.
    let (flip_layer, mounting_back) = (
        p.flag("reversible") && p.side() == "F",
        p.flag("reversible") || p.side() == "B",
    );
    // Wave 1A: the footprint carries only the PCB origin offset; the resolved
    // `SocketKind` standoff applies downstream in `ResolvedPartMount`.
    let mh = if p.flag("reverse_mount") { 0.0 } else { 1.6 };
    let moff = p.vec3("mcu_3dmodel_xyz_offset")?.unwrap_or([
        (if mounting_back { 1.0 } else { -1.0 })
            * if p.flag("reverse_mount") { -8.89 } else { 8.89 },
        (if p.side() == "B" { -1.0 } else { 1.0 }) * 16.5,
        if flip_layer {
            -p.number("pcb_thickness") - mh
        } else {
            mh
        },
    ]);
    let mrot = p.vec3("mcu_3dmodel_xyz_rotation")?.unwrap_or([
        if p.flag("reverse_mount") != flip_layer {
            180.0
        } else {
            0.0
        },
        0.0,
        if p.side() == "B" { -90.0 } else { 90.0 },
    ]);
    let mscale = [0, 1, 2].map(|i| p.component("mcu_3dmodel_xyz_scale", i));

    mcu_promicro::render_promicro_body(
        p,
        "ceoloide:mcu_supermini_nrf52840",
        10,
        (USB_LINES, -17.20),
        [moff, mscale, mrot],
        |w, p, invert_pins| {
            const L: &str = "\"*.Cu\" \"*.Mask\"";
            let (y, s) = (-13.2548 + 25.4, if invert_pins { 1.0 } else { -1.0 });
            let (x26, x29) = if invert_pins {
                ("2.00", "-2.00")
            } else {
                ("-2.00", "2.00")
            };
            if p.flag("include_extra_pins") && !p.flag("reversible") {
                w.tht(
                    "25",
                    "circle",
                    [s * 4.54, y],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P101")),
                )
                .pad_raw_x(
                    "26",
                    "thru_hole",
                    "circle",
                    (x26, y),
                    [1.7, 1.7],
                    (L, Some(1.0), Some(p.net("P102"))),
                )
                .tht(
                    "27",
                    "circle",
                    [-s * 0.54, y],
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
                    "25",
                    "circle",
                    [s * 4.54, y],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P101")),
                )
                .pad_raw_x(
                    "26",
                    "thru_hole",
                    "circle",
                    (x26, y),
                    [1.7, 1.7],
                    (L, Some(1.0), Some(p.net("P102"))),
                )
                .tht(
                    "28",
                    "circle",
                    [-s * 4.54, y],
                    [1.7, 1.7],
                    Drill::Circle(1.0),
                    Some(p.net("P101")),
                )
                .pad_raw_x(
                    "29",
                    "thru_hole",
                    "circle",
                    (x29, y),
                    [1.7, 1.7],
                    (L, Some(1.0), Some(p.net("P102"))),
                );
            }
        },
    )
}
