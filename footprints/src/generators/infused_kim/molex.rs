//! Shared Molex Pico-EzMate connector rendering: lines, pads, and 3D-model pair.
//!
//! Used by `conn_molex_pico_ezmate_1x02` and `conn_molex_pico_ezmate_1x05`.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::{ModelDefaults, atom_or_string};
use crate::sexpr_writer::SexprWriter;

pub(crate) struct MolexPad {
    pub name: &'static str,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub net_param: &'static str,
}

pub(crate) struct MolexLayout {
    pub name: &'static str,
    pub tedit: &'static str,
    pub ref_at: [f64; 2],
    pub ref_quoted: bool,
    pub user_r: bool,
    pub front_lines: &'static str,
    pub front_pads: &'static [MolexPad],
    pub back_lines: &'static str,
    pub back_pads: &'static [MolexPad],
}

pub(crate) const fn mpad(
    name: &'static str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    net_param: &'static str,
) -> MolexPad {
    MolexPad {
        name,
        x,
        y,
        w,
        h,
        net_param,
    }
}

fn emit_pads(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    pads: &[MolexPad],
    layers: &str,
    pad_rot: f64,
) {
    w.rot(pad_rot);
    for pad in pads {
        let net = (!pad.net_param.is_empty()).then(|| p.net(pad.net_param));
        w.smd_r(pad.name, [pad.x, pad.y], [pad.w, pad.h], layers, 0.25, net);
    }
}

pub(crate) fn render_molex(p: &RenderContext<'_>, l: &MolexLayout) -> Result<String> {
    let (side, reverse, rot) = (p.side(), p.flag("reverse"), p.rotation());
    let mut w = SexprWriter::kicad5(4096, rot);
    w.mod_head(l.name, l.tedit, p, Some("smd"));
    if side == "F" || reverse {
        if l.ref_quoted {
            w.ref_text(p, l.ref_at, Some(rot), "F.SilkS");
        } else {
            w.raw("\n  (fp_text reference ")
                .raw(&atom_or_string(p.reference()))
                .at(l.ref_at, Some(rot))
                .raw(" (layer F.SilkS)")
                .raw(p.ref_hide())
                .raw(" (effects (font (size 1 1) (thickness 0.15))))");
        }
        w.draw("F.SilkS", "0.12", l.front_lines);
        if l.user_r {
            w.text_ex(
                "user",
                "%R",
                false,
                ([0.0, 0.27], Some(rot)),
                "F.Fab",
                crate::sexpr_writer::TextStyle {
                    font: [1.0, 1.0, 0.15],
                    justify: None,
                    unlocked: false,
                },
            );
        }
        emit_pads(&mut w, p, l.front_pads, "F.Cu F.Paste F.Mask", rot);
    }
    if side == "B" || reverse {
        if l.user_r {
            w.text_ex(
                "user",
                "%R",
                false,
                ([0.0, 0.27], Some(180.0 + rot)),
                "B.Fab",
                crate::sexpr_writer::TextStyle {
                    font: [1.0, 1.0, 0.15],
                    justify: Some("mirror"),
                    unlocked: false,
                },
            );
        }
        w.draw("B.SilkS", "0.12", l.back_lines);
        emit_pads(&mut w, p, l.back_pads, "B.Cu B.Paste B.Mask", 180.0 + rot);
    }
    w.model_inf(
        p,
        "cable",
        "cable_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [0.0, 0.0, 0.0],
            offset_f: [0.0, 0.0, 0.8],
            rotation_b: [0.0, 180.0, 0.0],
            offset_b: [0.0, 0.0, -(1.6 + 0.8)],
        },
    )?
    .model_inf(
        p,
        "socket",
        "socket_3dmodel_side",
        ModelDefaults {
            default_side: "F",
            rotation_f: [-90.0, 0.0, 0.0],
            offset_f: [0.0, 0.0, 1.4],
            rotation_b: [-90.0, 180.0, 0.0],
            offset_b: [0.0, 0.0, -3.0],
        },
    )?
    .raw("\n  )\n");
    Ok(w.finish())
}
