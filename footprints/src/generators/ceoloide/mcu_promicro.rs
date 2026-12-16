//! Shared ProMicro-family MCU body: socket rows, jumper traces and labels.
//!
//! The `mcu_nice_nano` and `mcu_supermini_nrf52840` generators differ only in
//! parameters, footprint name, extra-pin placement and 3D-model defaults; the
//! row, trace and silkscreen rendering below is byte-identical between them.
//! Derived from `mcu_nice_nano.js` and `mcu_supermini_nrf52840.js` of
//! ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @infused-kim + @ceoloide improvements
use std::collections::BTreeMap;

use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::error::GeneratorError;
use crate::generators::util::emit_courtyard_rect;
use crate::number::js_number as n;
use crate::sexpr_writer::{Drill, SexprWriter, side_layer};
use crate::types::Vec2;
use boardstudio_contracts::{
    PortInterface, SocketConstruction, SocketContactGroup, SocketLayout, SocketRequirement,
};
use serde_json::Value;

/// ProMicro-family socket row geometry: two 12-position rows at X ±7.62 mm,
/// Y from -12.7 mm step 2.54 mm (Wave 1A universal contact groups).
pub(crate) const SOCKET_ROW_X_MM: f64 = 7.62;
pub(crate) const SOCKET_ROW_Y0_MM: f64 = -12.7;
pub(crate) const SOCKET_PITCH_MM: f64 = 2.54;
pub(crate) const SOCKET_ROW_COUNT: usize = 12;

pub(crate) const PIN_NAMES: [[&str; 2]; 12] = [
    ["P1", "RAW"],
    ["P0", "GND"],
    ["GND", "RST"],
    ["GND", "VCC"],
    ["P2", "P21"],
    ["P3", "P20"],
    ["P4", "P19"],
    ["P5", "P18"],
    ["P6", "P15"],
    ["P7", "P14"],
    ["P8", "P16"],
    ["P9", "P10"],
];
const BOARD_OUTLINE: &str = "-8.89 -16.51 8.89 -16.51; -8.89 -16.51 -8.89 16.57; 8.89 -16.51 8.89 16.57; -8.89 16.57 8.89 16.57";
const SOCKET_SILK_F: &str = "6.29 -14.03 8.95 -14.03; 6.29 -14.03 6.29 16.57; 6.29 16.57 8.95 16.57; -6.29 -14.03 -6.29 16.57; 8.95 -14.03 8.95 16.57; -8.95 -14.03 -6.29 -14.03; -8.95 -14.03 -8.95 16.57; -8.95 16.57 -6.29 16.57";
const SOCKET_SILK_B: &str = "-6.29 -14.03 -8.95 -14.03; -6.29 -14.03 -6.29 16.57; -6.29 16.57 -8.95 16.57; -8.95 -14.03 -8.95 16.57; 8.95 -14.03 6.29 -14.03; 8.95 -14.03 8.95 16.57; 8.95 16.57 6.29 16.57; 6.29 -14.03 6.29 16.57";
const CHEV_OF: &str = "-0.5 -0.625 -0.25 -0.625 0.25 0 -0.25 0.625 -0.5 0.625";
const CHEV_IF: &str = "-0.65 -0.625 0.5 -0.625 0.5 0.625 -0.65 0.625 -0.15 0";
const CHEV_OB: &str = "-0.5 0.625 -0.25 0.625 0.25 0 -0.25 -0.625 -0.5 -0.625";
const CHEV_IB: &str = "-0.65 0.625 0.5 0.625 0.5 -0.625 -0.65 -0.625 -0.15 0";
const PAD_F: &str = "\"F.Cu\" \"F.Paste\" \"F.Mask\"";
const PAD_B: &str = "\"B.Cu\" \"B.Paste\" \"B.Mask\"";

/// USB access interface for the legacy shared `ceoloide/mcu_promicro` source.
/// Unlike its USB-C callers this module declares no standalone `SPEC`; the
/// interface still describes the shared board edge for saved definitions that
/// reference the source directly.
pub fn port_interfaces(_parameters: &BTreeMap<String, Value>) -> Vec<PortInterface> {
    usb_port("usb", "USB", [0.0, 16.51], 9.0, 1.2)
}

pub(super) fn usb_port(
    id: &str,
    label: &str,
    [x, y]: [f64; 2],
    width: f64,
    corner_radius: f64,
) -> Vec<PortInterface> {
    vec![PortInterface {
        id: id.into(),
        label: label.into(),
        at: Vec2 { x, y },
        out: Vec2 { x: 0.0, y: 1.0 },
        width,
        z_bottom: 1.5,
        height: 4.5,
        corner_radius,
        max_reach: None,
        cable_access: None,
    }]
}

/// The two main rows stay at fixed X ±7.62 mm even when pin columns flip.
fn invert_pins(side: &str, rev: bool, rm: bool) -> bool {
    (side == "B" && !rm && !rev) || (side == "F" && rm && !rev) || (!rm && rev)
}

#[derive(Clone, Copy)]
pub(super) enum Board {
    NiceNano,
    SuperMini,
}

impl Board {
    /// Keep the copper and optional contact IDs in the same emission order.
    /// Reversible SuperMini skips pin 27, leaving a gap between its two pairs.
    fn extra_pins(
        self,
        invert: bool,
        reversible: bool,
    ) -> impl Iterator<Item = (&'static str, &'static str, [f64; 2])> {
        let s = if invert { 1.0 } else { -1.0 };
        let (outer, inner, center, y) = match self {
            Self::NiceNano => (s * 5.08, s * 2.54, 0.0, 10.16),
            Self::SuperMini => (s * 4.54, s * 2.0, -s * 0.54, -13.2548 + 25.4),
        };
        let include_center = !reversible || matches!(self, Self::NiceNano);
        [
            Some(("25", "P101", [outer, y])),
            Some(("26", "P102", [inner, y])),
            include_center.then_some(("27", "P107", [center, y])),
            reversible.then_some(("28", "P101", [-outer, y])),
            reversible.then_some(("29", "P102", [-inner, y])),
        ]
        .into_iter()
        .flatten()
    }
}

fn include_extras(enabled: bool, reversible: bool, only_required: bool) -> bool {
    enabled && (!reversible || only_required)
}

/// Jumper pads per reversible row: 2 vias plus 8 SMD/chevron pads, matching
/// `emit_socket_row` (rectangular and chevron builds emit the same count).
pub(crate) const JUMPER_PADS_PER_ROW: usize = 10;
/// Socket pads per row (left plus right).
pub(crate) const SOCKET_PADS_PER_ROW: usize = 2;

/// Pad indexing and copper emission must agree about which rows carry jumpers.
fn row_has_jumpers(reversible: bool, only_required: bool, row: usize) -> bool {
    reversible && (row < 4 || !only_required)
}

/// Pad index of the left socket pad in `row`; the right pad is `+1`.
/// Counts prior rows' socket pads plus jumper pads so `pad-{index}` IDs match
/// `geometry::geometry` emission order without re-rendering.
fn row_socket_base(reversible: bool, only_required: bool, row: usize) -> usize {
    let mut base = 0;
    for prior in 0..row {
        base += SOCKET_PADS_PER_ROW;
        if row_has_jumpers(reversible, only_required, prior) {
            base += JUMPER_PADS_PER_ROW;
        }
    }
    base
}

/// KiCad Y (down) to footprint-local Y (up), mirroring `geometry::point`.
fn footprint_y(kicad_y: f64) -> f64 {
    -kicad_y
}

/// Exact ProMicro-family mounting rows in footprint-local Y-up, excluding
/// jumper vias (±3.4 mm) and reversible chevron pads (Wave 1A A2).
/// Positions follow emission order (row 0 first); in Y-up that runs toward
/// -Y, so `orientation_deg` is -90. Each position carries its actual
/// `pad-{index}` ID from the shared emission ordering.
fn base_socket_groups(reversible: bool, only_required: bool) -> Vec<SocketContactGroup> {
    [(-SOCKET_ROW_X_MM, "left", 0), (SOCKET_ROW_X_MM, "right", 1)]
        .map(|(x, id, side_offset)| {
            let mut positions = Vec::with_capacity(SOCKET_ROW_COUNT);
            let mut pad_ids = Vec::with_capacity(SOCKET_ROW_COUNT);
            for row in 0..SOCKET_ROW_COUNT {
                #[allow(clippy::cast_precision_loss)]
                let kicad_y = SOCKET_ROW_Y0_MM + (row as f64) * SOCKET_PITCH_MM;
                positions.push(Vec2 {
                    x,
                    y: footprint_y(kicad_y),
                });
                pad_ids.push(format!(
                    "pad-{}",
                    row_socket_base(reversible, only_required, row) + side_offset
                ));
            }
            SocketContactGroup {
                id: id.into(),
                pad_ids,
                positions,
                pitch_mm: SOCKET_PITCH_MM,
                orientation_deg: -90.0,
                spacing_mm: Some(2.0 * SOCKET_ROW_X_MM),
                #[allow(clippy::cast_possible_truncation)]
                populated_count: SOCKET_ROW_COUNT as u32,
                construction: SocketConstruction::Strip,
                requirement: SocketRequirement::Required,
            }
        })
        .to_vec()
}

/// Finalize the optional `"extra"` contact group from KiCad `(x, y, pad_index)`
/// emission entries. Sort by KiCad X then Y before converting to footprint-local Y-up.
fn optional_contact_group(mut extra_emission: Vec<(f64, f64, usize)>) -> SocketContactGroup {
    extra_emission.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let positions = extra_emission
        .iter()
        .map(|(x, y, _)| Vec2 {
            x: *x,
            y: footprint_y(*y),
        })
        .collect::<Vec<_>>();
    let pad_ids = extra_emission
        .iter()
        .map(|(_, _, index)| format!("pad-{index}"))
        .collect::<Vec<_>>();
    #[allow(clippy::cast_possible_truncation)]
    let populated = positions.len() as u32;
    SocketContactGroup {
        id: "extra".into(),
        pad_ids,
        positions,
        pitch_mm: SOCKET_PITCH_MM,
        orientation_deg: 0.0,
        spacing_mm: None,
        populated_count: populated,
        construction: SocketConstruction::Strip,
        requirement: SocketRequirement::Optional,
    }
}

/// Socket layout for the legacy shared `ceoloide/mcu_promicro` source: the two
/// required mounting rows with no extras.
pub fn socket_layout(parameters: &BTreeMap<String, Value>) -> Option<SocketLayout> {
    Some(layout_for(parameters, None))
}

pub(super) fn layout_for(
    parameters: &BTreeMap<String, Value>,
    board: Option<Board>,
) -> SocketLayout {
    let flag = |name: &str| {
        parameters
            .get(name)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    let reversible = flag("reversible");
    let only_required = flag("only_required_jumpers");
    let mut groups = base_socket_groups(reversible, only_required);
    if let Some(board) = board
        && include_extras(flag("include_extra_pins"), reversible, only_required)
    {
        let side = parameters
            .get("side")
            .and_then(Value::as_str)
            .unwrap_or("F");
        let invert = invert_pins(side, reversible, flag("reverse_mount"));
        let base = row_socket_base(reversible, only_required, SOCKET_ROW_COUNT);
        let extras = board
            .extra_pins(invert, reversible)
            .enumerate()
            .map(|(i, (_, _, [x, y]))| (x, y, base + i))
            .collect();
        groups.push(optional_contact_group(extras));
    }
    SocketLayout { groups }
}

pub(crate) fn pin_label(p: &RenderContext<'_>, pin: &str) -> String {
    let label = p.text(&format!("{pin}_label"));
    if label.is_empty() {
        p.net(pin).name.clone()
    } else {
        label.to_owned()
    }
}

fn push_chevron_pad(
    w: &mut SexprWriter,
    name: &str,
    at: ([f64; 2], f64),
    layers: &str,
    net: &NetRef,
    pts: &str,
) {
    w.raw("\n    (pad ").quoted(name).atom("smd custom").at(at.0, Some(at.1))
        .atom("(size 0.2 0.2) (layers ").raw(layers).close().net(net)
        .raw("\n      (zone_connect 2)\n      (options (clearance outline) (anchor rect))\n      (primitives\n        (gr_poly (pts");
    let mut it = pts.split_whitespace();
    while let (Some(x), Some(y)) = (it.next(), it.next()) {
        w.raw(" (xy").atom(x).atom(y).close();
    }
    w.raw(") (width 0) (fill yes))\n    ))");
}

fn emit_traces_row(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    row: usize,
    invert_pins: bool,
) -> Result<()> {
    let (r, y) = (row as f64, -12.7 + (row as f64) * 2.54);
    let (net_l, net_r) = (
        p.net(PIN_NAMES[row][usize::from(invert_pins)]).index,
        p.net(PIN_NAMES[row][usize::from(!invert_pins)]).index,
    );
    let xj = if p.flag("use_rectangular_jumpers") {
        4.58
    } else {
        4.775
    };
    let (ll, lr) = (
        p.local_net(&n(24.0 - r))?.index,
        p.local_net(&n(1.0 + r))?.index,
    );
    w.seg(p, [xj, y], [3.4, y], 0.25, ("F.Cu", None), net_r)
        .seg(p, [-xj, y], [-3.4, y], 0.25, ("F.Cu", None), net_l)
        .seg(p, [-7.62, y], [-5.5, y], 0.25, ("F.Cu", None), ll)
        .seg(p, [-7.62, y], [-5.5, y], 0.25, ("B.Cu", None), ll)
        .seg(p, [5.5, y], [7.62, y], 0.25, ("F.Cu", None), lr)
        .seg(p, [7.62, y], [5.5, y], 0.25, ("B.Cu", None), lr);
    for &(ax, ay, bx, by, net) in &[
        (-2.604695, 0.23, 3.17, 0.23, net_r),
        (-4.775, 0.0, -4.425305, 0.0, net_r),
        (-3.700305, 0.725, -3.099695, 0.725, net_r),
        (-4.425305, 0.0, -3.700305, 0.725, net_r),
        (-3.099695, 0.725, -2.604695, 0.23, net_r),
        (4.775, 0.0, 4.425305, 0.0, net_l),
        (2.594695, -0.22, -3.18, -0.22, net_l),
        (4.425305, 0.0, 3.700305, -0.725, net_l),
        (3.700305, -0.725, 3.099695, -0.725, net_l),
        (3.099695, -0.725, 2.594695, -0.22, net_l),
    ] {
        w.seg(
            p,
            [ax, ay + (r * 2.54) - 12.7],
            [bx, by + (r * 2.54) - 12.7],
            0.25,
            ("B.Cu", None),
            net,
        );
    }
    Ok(())
}

pub(crate) fn traces(w: &mut SexprWriter, p: &RenderContext<'_>, invert_pins: bool) -> Result<()> {
    for row in 0..12 {
        if row < 4 || !p.flag("only_required_jumpers") {
            emit_traces_row(w, p, row, invert_pins)?;
        }
    }
    Ok(())
}

fn silk_label_x(label: &str, jumpers_here: bool) -> f64 {
    if jumpers_here {
        if label.encode_utf16().count() > 2 {
            1.45
        } else {
            2.04
        }
    } else {
        4.47
    }
}

fn emit_socket_row(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    row: usize,
    lr_pins: (&str, &str),
    opts: (usize, bool, bool, bool),
) -> Result<()> {
    let (extra_pin_row, invert_pins, show_via_labels, show_silk_labels) = opts;
    let (r, y, rot) = (row as f64, -12.7 + 2.54 * (row as f64), p.rotation());
    let (sock_l, sock_r, via_l, via_r) = (n(24.0 - r), n(1.0 + r), n(124.0 - r), n(101.0 + r));
    let (net_l, net_r, lbl_l, lbl_r) = (
        p.net(lr_pins.0),
        p.net(lr_pins.1),
        pin_label(p, lr_pins.0),
        pin_label(p, lr_pins.1),
    );
    let reversible = p.flag("reversible");
    let (extra, only_req) = (
        p.flag("include_extra_pins"),
        p.flag("only_required_jumpers"),
    );
    let jumpers_here = row_has_jumpers(reversible, only_req, row);

    // Always allocate both row local nets in declaration order to match Ergogen's eager template evaluation.
    let (ll, lr) = (p.local_net(&sock_l)?, p.local_net(&sock_r)?);
    w.tht(
        &sock_l,
        "circle",
        [-7.62, y],
        [1.7, 1.7],
        Drill::Circle(1.0),
        Some(if jumpers_here { &ll } else { net_l }),
    )
    .tht(
        &sock_r,
        "circle",
        [7.62, y],
        [1.7, 1.7],
        Drill::Circle(1.0),
        Some(if jumpers_here { &lr } else { net_r }),
    );

    if jumpers_here {
        let (vs, vd) = (p.number("via_size"), p.number("via_drill"));
        w.tht(
            &via_l,
            "circle",
            [-3.4, y],
            [vs, vs],
            Drill::Circle(vd),
            Some(net_l),
        )
        .tht(
            &via_r,
            "circle",
            [3.4, y],
            [vs, vs],
            Drill::Circle(vd),
            Some(net_r),
        );
        if p.flag("use_rectangular_jumpers") {
            for (name, x, layers, net) in [
                (&sock_l, -5.48, PAD_F, &ll),
                (&via_l, -4.58, PAD_F, net_l),
                (&via_r, 4.58, PAD_F, net_r),
                (&sock_r, 5.48, PAD_F, &lr),
                (&sock_l, -5.48, PAD_B, &ll),
                (&via_r, -4.58, PAD_B, net_r),
                (&via_l, 4.58, PAD_B, net_l),
                (&sock_r, 5.48, PAD_B, &lr),
            ] {
                w.smd(name, [x, y], [0.6, 1.2], layers, Some(net));
            }
        } else {
            let r180 = 180.0 + rot;
            for &(name, x, rp, layers, net, pts) in &[
                (&sock_l, -5.5, rot, PAD_F, &ll, CHEV_OF),
                (&via_l, -4.775, rot, PAD_F, net_l, CHEV_IF),
                (&via_r, 4.775, r180, PAD_F, net_r, CHEV_IF),
                (&sock_r, 5.5, r180, PAD_F, &lr, CHEV_OF),
                (&sock_l, -5.5, rot, PAD_B, &ll, CHEV_OB),
                (&via_r, -4.775, rot, PAD_B, net_r, CHEV_IB),
                (&via_l, 4.775, r180, PAD_B, net_l, CHEV_IB),
                (&sock_r, 5.5, r180, PAD_B, &lr, CHEV_OB),
            ] {
                push_chevron_pad(w, name, ([x, y], rp), layers, net, pts);
            }
        }
    }

    if show_silk_labels {
        let hide_extra = row != extra_pin_row;
        let show_a = hide_extra
            || !extra
            || (extra && invert_pins && !reversible)
            || (extra && !only_req && reversible);
        let show_b = hide_extra
            || !extra
            || (extra && !invert_pins && !reversible)
            || (extra && !only_req && reversible);
        let both = p.flag("show_silk_labels_on_both_sides");
        if reversible || both || p.side() == "F" {
            if show_a {
                w.text(
                    "user",
                    &lbl_l,
                    [-silk_label_x(&lbl_l, jumpers_here), y],
                    Some(rot),
                    "F.SilkS",
                    None,
                );
            }
            if show_b {
                w.text(
                    "user",
                    &lbl_r,
                    [silk_label_x(&lbl_r, jumpers_here), y],
                    Some(rot),
                    "F.SilkS",
                    None,
                );
            }
        }
        if reversible || both || p.side() == "B" {
            // Mirror labels on back layer; reversible layouts flip left/right assignments.
            if show_b {
                let x = silk_label_x(&lbl_r, jumpers_here);
                w.text(
                    "user",
                    &lbl_r,
                    [if reversible { -x } else { x }, y],
                    Some(rot),
                    "B.SilkS",
                    Some("mirror"),
                );
            }
            if show_a {
                let x = silk_label_x(&lbl_l, jumpers_here);
                w.text(
                    "user",
                    &lbl_l,
                    [if reversible { x } else { -x }, y],
                    Some(rot),
                    "B.SilkS",
                    Some("mirror"),
                );
            }
        }
    }

    if show_via_labels && jumpers_here {
        let (yf, r180) = (-13.5 + 2.54 * r, 180.0 + rot);
        w.text_ex(
            "user",
            &lbl_l,
            true,
            ([-3.262, yf], Some(rot)),
            "F.Fab",
            crate::sexpr_writer::TextStyle {
                font: [0.5, 0.5, 0.08],
                justify: None,
                unlocked: false,
            },
        )
        .text_ex(
            "user",
            &lbl_r,
            true,
            ([3.262, yf], Some(rot)),
            "F.Fab",
            crate::sexpr_writer::TextStyle {
                font: [0.5, 0.5, 0.08],
                justify: None,
                unlocked: false,
            },
        )
        .text_ex(
            "user",
            &lbl_l,
            true,
            ([-3.262, yf], Some(r180)),
            "B.Fab",
            crate::sexpr_writer::TextStyle {
                font: [0.5, 0.5, 0.08],
                justify: Some("mirror"),
                unlocked: false,
            },
        )
        .text_ex(
            "user",
            &lbl_r,
            true,
            ([3.262, yf], Some(r180)),
            "B.Fab",
            crate::sexpr_writer::TextStyle {
                font: [0.5, 0.5, 0.08],
                justify: Some("mirror"),
                unlocked: false,
            },
        );
    }
    Ok(())
}

pub(crate) fn reject_inverted_jumpers(source: &str, p: &RenderContext<'_>) -> Result<()> {
    if p.flag("invert_jumpers_position") {
        return Err(GeneratorError::rejected(
            source,
            Some("invert_jumpers_position"),
            "invert_jumpers_position is unsupported; set it to false and use the documented jumper assembly.",
        ));
    }
    Ok(())
}

pub(super) fn render_promicro_body(
    p: &RenderContext<'_>,
    fp_name: &str,
    board: Board,
    (usb_lines, usb_top): (&str, f64),
    model: [[f64; 3]; 3],
) -> Result<String> {
    let (reversible, rot) = (p.flag("reversible"), p.rotation());
    let invert = invert_pins(p.side(), reversible, p.flag("reverse_mount"));
    let extra_pin_row = match board {
        Board::NiceNano => 9,
        Board::SuperMini => 10,
    };
    let mut w = SexprWriter::kicad7(32 * 1024, rot);
    w.fp_head(fp_name, side_layer(p.side(), "Cu"), p)
        .ref_prop(p, [0.0, -15.0], Some(rot), side_layer(p.side(), "SilkS"))
        .atom("(attr exclude_from_pos_files exclude_from_bom)")
        .draw("Dwgs.User", "0.15", usb_lines)
        .draw("Dwgs.User", "0.15", BOARD_OUTLINE);
    emit_courtyard_rect(
        &mut w,
        p.side(),
        reversible,
        [-9.20, usb_top - 0.25, 9.20, 16.82],
    );

    let (show_silk, show_via) = (p.flag("show_silk_labels"), p.flag("show_via_labels"));
    for (row, pins) in PIN_NAMES.iter().enumerate() {
        emit_socket_row(
            &mut w,
            p,
            row,
            (pins[usize::from(invert)], pins[usize::from(!invert)]),
            (extra_pin_row, invert, show_via, show_silk),
        )?;
    }
    if show_silk {
        let both = p.flag("show_silk_labels_on_both_sides");
        if reversible || both || p.side() == "F" {
            let s = if invert { 1.0 } else { -1.0 };
            w.draw("F.SilkS", "0.12", SOCKET_SILK_F).line(
                [s * 6.29, -11.43, s * 8.95, -11.43],
                "F.SilkS",
                0.12,
            );
        }
        if reversible || both || p.side() == "B" {
            let s = if invert != reversible { 1.0 } else { -1.0 };
            w.draw("B.SilkS", "0.12", SOCKET_SILK_B).line(
                [s * 8.95, -11.43, s * 6.29, -11.43],
                "B.SilkS",
                0.12,
            );
        }
    }
    if include_extras(
        p.flag("include_extra_pins"),
        reversible,
        p.flag("only_required_jumpers"),
    ) {
        for (name, pin, [x, y]) in board.extra_pins(invert, reversible) {
            let net = Some(p.net(pin));
            if matches!((board, name), (Board::SuperMini, "26" | "29")) {
                // The SuperMini goldens retain trailing zeros on these X coordinates.
                w.pad_raw_x(
                    name,
                    "thru_hole",
                    "circle",
                    (&format!("{x:.2}"), y),
                    [1.7, 1.7],
                    ("\"*.Cu\" \"*.Mask\"", Some(1.0), net),
                );
            } else {
                w.tht(name, "circle", [x, y], [1.7, 1.7], Drill::Circle(1.0), net);
            }
        }
    }

    if reversible && p.flag("show_instructions") {
        let arrow = if p.flag("reverse_mount") {
            "\u{2193}"
        } else {
            "\u{2191}"
        };
        w.text(
            "user",
            &format!("R hand back side (M{arrow})"),
            [0.0, -15.245],
            Some(rot),
            "F.SilkS",
            None,
        )
        .text(
            "user",
            &format!("L hand back side (M{arrow})"),
            [0.0, -15.245],
            Some(rot),
            "B.SilkS",
            Some("mirror"),
        );
    }
    w.model_kicad(p.text("mcu_3dmodel_filename"), model[0], model[1], model[2])
        .raw("\n  )\n");
    if reversible && p.flag("include_traces") {
        traces(&mut w, p, invert)?;
    }
    Ok(w.finish())
}
