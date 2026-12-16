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
    pub labels_offset: f64,
    jumper_pins: [(usize, f64); 4],
}

pub(crate) fn display_jumper_nets(
    p: &RenderContext<'_>,
    mut dst_nets: Vec<NetRef>,
    local_nets: Vec<NetRef>,
    jumper_pins: [(usize, f64); 4],
) -> DisplayJumperNets {
    let reversible = p.flag("reversible");
    if reversible || p.side() == "B" {
        dst_nets.reverse();
    }
    let invert_jumpers = p.flag("invert_jumpers_position");
    let labels_offset = match (p.flag("invert_labels_position"), reversible, invert_jumpers) {
        (true, true, false) => -1.62,
        (true, _, _) => 0.0,
        (false, true, true) => 1.62 + 3.75,
        (false, _, _) => 3.75,
    };
    DisplayJumperNets {
        socket_nets: if reversible {
            local_nets
        } else {
            dst_nets.clone()
        },
        dst_nets,
        labels_offset,
        jumper_pins,
    }
}

impl DisplayJumperNets {
    /// Both faces use the same four header pins. Only the socket nets reverse
    /// on the back. Inverting the jumper position exchanges the two rows.
    pub(super) fn emit_jumpers(&self, w: &mut SexprWriter, p: &RenderContext<'_>) {
        if !p.flag("reversible") {
            return;
        }
        let inverted = p.flag("invert_jumpers_position");
        let offset = if inverted { 4.4 } else { 0.0 };
        for (back, angle, layers, top, bottom) in [
            (
                false,
                90.0,
                "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
                ["14", "15", "16", "17"],
                ["10", "11", "12", "13"],
            ),
            (
                true,
                270.0,
                "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
                ["24", "25", "26", "27"],
                ["20", "21", "22", "23"],
            ),
        ] {
            w.rot(angle + p.rotation());
            for (names, y, local) in [(top, 14.05, inverted), (bottom, 14.95, !inverted)] {
                for (name, (index, x)) in names.into_iter().zip(self.jumper_pins) {
                    let socket = if back {
                        self.socket_nets.len() - 1 - index
                    } else {
                        index
                    };
                    let net = if local {
                        &self.socket_nets[socket]
                    } else {
                        &self.dst_nets[index]
                    };
                    w.smd(
                        name,
                        [if back { -x } else { x }, y + offset],
                        [0.6, 1.2],
                        layers,
                        Some(net),
                    );
                }
            }
        }
    }

    /// Emit the four copper segments on each face in header order.
    pub(super) fn emit_traces(
        &self,
        w: &mut SexprWriter,
        p: &RenderContext<'_>,
        ground: [usize; 2],
    ) {
        if !p.flag("include_traces") || !p.flag("reversible") {
            return;
        }
        let y_end = if p.flag("invert_jumpers_position") {
            18.45
        } else {
            14.95
        };
        let (sig_w, gnd_w) = (p.number("signal_trace_width"), p.number("gnd_trace_width"));
        for (layer, gnd_idx) in ["F.Cu", "B.Cu"].into_iter().zip(ground) {
            for (i, (index, x)) in self.jumper_pins.into_iter().enumerate() {
                w.seg(
                    p,
                    [x, 16.7],
                    [x, y_end],
                    if i == gnd_idx { gnd_w } else { sig_w },
                    (layer, None),
                    self.socket_nets[index].index,
                );
            }
        }
    }
}
