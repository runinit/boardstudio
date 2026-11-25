//! Switch helpers shared across MIT and CC-BY-NC-SA-4.0 switch generators.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
use crate::context::RenderContext;
use crate::sexpr_writer::{SexprWriter, StrokeStyle};

/// Emit switch trace segments & vias from a compact `|`-separated leg spec:
/// `"<layer> <net_param>: x1 y1 x2 y2; ... [; V vx vy]"` (`V` emits via at `(vx, vy)`).
pub(crate) fn emit_switch_routes(w: &mut SexprWriter, p: &RenderContext<'_>, spec: &str) {
    let width = p.number("trace_width");
    let locked = Some(p.flag("locked_traces_vias"));
    let via_sz = [p.number("via_size"), p.number("via_drill")];
    for leg in spec.split('|') {
        let Some((hdr, body)) = leg.split_once(':') else {
            continue;
        };
        let mut h = hdr.split_whitespace();
        let (Some(layer), Some(net_param)) = (h.next(), h.next()) else {
            continue;
        };
        let net = p.net(net_param).index;
        for step in body.split(';') {
            let toks: Vec<&str> = step.split_whitespace().collect();
            let pf = |i: usize| toks[i].parse::<f64>().unwrap_or(0.0);
            if toks.len() == 3 && toks[0] == "V" {
                w.via(p, [pf(1), pf(2)], via_sz, locked, net);
            } else if toks.len() == 4 {
                w.seg(
                    p,
                    [pf(0), pf(1)],
                    [pf(2), pf(3)],
                    width,
                    (layer, locked),
                    net,
                );
            }
        }
    }
}

/// Standard 14x14 mm keycap corner bracket marks on `Dwgs.User`.
pub(crate) fn emit_keycap_rect(w: &mut SexprWriter, p: &RenderContext<'_>, style: StrokeStyle) {
    let (xo, yo) = (
        0.5 * p.number("keycap_width"),
        0.5 * p.number("keycap_height"),
    );
    w.style(style)
        .rect([xo, yo, -xo, -yo], "Dwgs.User", 0.15, Some("none"));
}

pub(crate) const CORNER_MARKS: &str =
    "-7 -6 -7 -7; -7 7 -6 7; -6 -7 -7 -7; -7 7 -7 6; 7 6 7 7; 7 -7 6 -7; 6 7 7 7; 7 -7 7 -6";

/// Outer SMD pad corner-rounding ratio scaled when pad width narrows below `pad_height`.
pub(crate) fn outer_pad_rratio(pad_height: f64, pad_width: f64) -> f64 {
    let ratio = pad_height / pad_width;
    if ratio <= 1.0 { 0.1 } else { 0.1 * ratio }
}
