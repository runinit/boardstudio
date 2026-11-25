//! Shared ceoloide rendering: display jumper/net setup, jumper pads, and traces.
//!
//! Used by the CC-BY-NC-SA-4.0 display and ProMicro-family MCU generators;
//! MIT-licensed ceoloide generators keep their own copies so the two
//! licence families never mix.
//! Derived from `display_ssd1306.js`, `display_nice_view.js`, `mcu_nice_nano.js`,
//! and `mcu_supermini_nrf52840.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @infused-kim + @ceoloide improvements
use crate::context::{NetRef, RenderContext};
use crate::sexpr_writer::SexprWriter;

/// The net lists a reversible display derives from its pin and local nets:
/// destination order, jumper placement and silk offsets follow the
/// `invert_labels_position` / `invert_jumpers_position` flags.
pub(crate) struct DisplayJumperNets {
    pub dst_nets: Vec<NetRef>,
    pub socket_nets: Vec<NetRef>,
    pub jumpers_offset: f64,
    pub labels_offset: f64,
    pub jumpers_front_top: Vec<NetRef>,
    pub jumpers_front_bottom: Vec<NetRef>,
    pub jumpers_back_top: Vec<NetRef>,
    pub jumpers_back_bottom: Vec<NetRef>,
}

pub(crate) fn display_jumper_nets(
    p: &RenderContext<'_>,
    mut dst_nets: Vec<NetRef>,
    local_nets: Vec<NetRef>,
) -> DisplayJumperNets {
    let reversible = p.flag("reversible");
    if reversible || p.side() == "B" {
        dst_nets.reverse();
    }
    let socket_nets = if reversible {
        local_nets.clone()
    } else {
        dst_nets.clone()
    };
    let (mut jumpers_offset, mut labels_offset) = (0.0, 3.75);
    let (mut jumpers_front_top, mut jumpers_front_bottom) = (dst_nets.clone(), local_nets.clone());
    let mut jumpers_back_top = dst_nets.clone();
    let mut jumpers_back_bottom: Vec<NetRef> = local_nets.iter().rev().cloned().collect();
    if p.flag("invert_labels_position") {
        labels_offset = if reversible && !p.flag("invert_jumpers_position") {
            -1.62
        } else {
            0.0
        };
    } else if reversible && p.flag("invert_jumpers_position") {
        labels_offset = 1.62 + 3.75;
    }
    if p.flag("invert_jumpers_position") {
        jumpers_offset = 4.4;
        jumpers_front_top = local_nets.clone();
        jumpers_front_bottom = dst_nets.clone();
        jumpers_back_top = local_nets.iter().rev().cloned().collect();
        jumpers_back_bottom = dst_nets.clone();
    }
    DisplayJumperNets {
        dst_nets,
        socket_nets,
        jumpers_offset,
        labels_offset,
        jumpers_front_top,
        jumpers_front_bottom,
        jumpers_back_top,
        jumpers_back_bottom,
    }
}

/// Emits two rows of 4 reversible jumper SMD pads for `display_nice_view` and `display_ssd1306`.
pub(crate) fn emit_jumper_row_pair(
    w: &mut SexprWriter,
    xs: &[f64; 4],
    ys: [f64; 2],
    layers: &str,
    names: ([&str; 4], [&str; 4]),
    nets: ([&NetRef; 4], [&NetRef; 4]),
) {
    for (row_y, row_names, row_nets) in [(ys[0], names.0, nets.0), (ys[1], names.1, nets.1)] {
        for i in 0..4 {
            w.smd(
                row_names[i],
                [xs[i], row_y],
                [0.6, 1.2],
                layers,
                Some(row_nets[i]),
            );
        }
    }
}

/// Emits the 4 front + 4 back copper segments for reversible displays.
pub(crate) fn emit_display_traces(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    xs: [f64; 4],
    y_end: f64,
    nets: [u32; 4],
    gnd_f: usize,
    gnd_b: usize,
) {
    let (sig_w, gnd_w) = (p.number("signal_trace_width"), p.number("gnd_trace_width"));
    for (layer, gnd_idx) in [("F.Cu", gnd_f), ("B.Cu", gnd_b)] {
        for i in 0..4 {
            w.seg(
                p,
                [xs[i], 16.7],
                [xs[i], y_end],
                if i == gnd_idx { gnd_w } else { sig_w },
                (layer, None),
                nets[i],
            );
        }
    }
}
