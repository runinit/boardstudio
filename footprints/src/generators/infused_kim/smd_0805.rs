//! `infused-kim/smd_0805`
//!
//! Ported from `smd_0805.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use crate::Result;
use crate::context::{NetRef, RenderContext};
use crate::generators::util::{ModelDefaults, model_side, side_label_justify};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, side_layer};
use crate::types::PartKind;

const DEFAULT_MODEL: &str = "${KIPRJMOD}/models/boardstudio/infused-kim/SMD_0805_Resistor.step";

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "SMD"), bool("reverse", true), num("space", 2.0), bool("mirror", true),
    bool("swap_pad_direction", false), num("components", 2.0),
    net_defaults[
        ("net_1_from", "SMD_1_F"), ("net_1_to", "SMD_1_T"), ("net_2_from", "SMD_2_F"), ("net_2_to", "SMD_2_T"),
        ("net_3_from", "SMD_3_F"), ("net_3_to", "SMD_3_T"), ("net_4_from", "SMD_4_F"), ("net_4_to", "SMD_4_T"),
        ("net_5_from", "SMD_5_F"), ("net_5_to", "SMD_5_T"), ("net_6_from", "SMD_6_F"), ("net_6_to", "SMD_6_T"),
    ],
    strs[("label_1", ""), ("label_2", ""), ("label_3", ""), ("label_4", ""), ("label_5", ""), ("label_6", "")],
    bool("label_at_bottom", false), str("component_3dmodel_side", ""),
    model_i("component_1", DEFAULT_MODEL), model_i("component_2", DEFAULT_MODEL), model_i("component_3", DEFAULT_MODEL),
    model_i("component_4", DEFAULT_MODEL), model_i("component_5", DEFAULT_MODEL), model_i("component_6", DEFAULT_MODEL),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/smd_0805",
    display_name: "smd 0805",
    kind: PartKind::Passive,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim",
    },
    body: crate::registry::Body::Text(body),
};

const FAB_BOX: [[f64; 4]; 4] = [
    [0.625, -1.0, 0.625, 1.0],
    [-0.625, -1.0, 0.625, -1.0],
    [-0.625, 1.0, -0.625, -1.0],
    [0.625, 1.0, -0.625, 1.0],
];
const CRTYD_BOX: [[f64; 4]; 4] = [
    [0.95, -1.68, 0.95, 1.68],
    [-0.95, -1.68, 0.95, -1.68],
    [-0.95, 1.68, -0.95, -1.68],
    [0.95, 1.68, -0.95, 1.68],
];
const SILK_MARKS: [[f64; 4]; 2] = [
    [0.735, 0.227064, 0.735, -0.227064],
    [-0.735, 0.227064, -0.735, -0.227064],
];

fn emit_component(
    w: &mut SexprWriter,
    p: &RenderContext<'_>,
    idx_count: (usize, usize),
    nets: (&NetRef, &NetRef),
    label: &str,
    side_pfx: &str,
) -> Result<()> {
    let (idx, count) = idx_count;
    let (space, rot, bot) = (p.number("space"), p.rotation(), p.flag("label_at_bottom"));
    let pos_x = (1.025 + space) * (idx as f64 - (count as f64 - 1.0) / 2.0);
    let pad_rot = 90.0 + rot;
    for (lines, sfx, width) in [
        (&FAB_BOX[..], "Fab", 0.1),
        (&CRTYD_BOX[..], "CrtYd", 0.05),
        (&SILK_MARKS[..], "SilkS", 0.12),
    ] {
        let layer = side_layer(side_pfx, sfx);
        for &[x1, y1, x2, y2] in lines {
            w.line([x1 + pos_x, y1, x2 + pos_x, y2], layer, width);
        }
    }
    let layers = if side_pfx == "F" {
        "F.Cu F.Paste F.Mask"
    } else {
        "B.Cu B.Paste B.Mask"
    };
    w.rot(pad_rot)
        .smd_r(
            &(idx * 2 + 1).to_string(),
            [pos_x, 0.9125],
            [1.025, 1.4],
            layers,
            0.243902,
            Some(nets.0),
        )
        .smd_r(
            &(idx * 2 + 2).to_string(),
            [pos_x, -0.9125],
            [1.025, 1.4],
            layers,
            0.243902,
            Some(nets.1),
        );
    if !label.is_empty() {
        w.text_ex(
            "user",
            label,
            true,
            ([pos_x, 0.0], Some(pad_rot)),
            side_layer(side_pfx, "Fab"),
            crate::sexpr_writer::TextStyle {
                font: [0.5, 0.5, 0.08],
                justify: (side_pfx == "B").then_some("mirror"),
                unlocked: false,
            },
        )
        .text_ex(
            "user",
            label,
            true,
            ([pos_x, if bot { 1.88 } else { -1.88 }], Some(pad_rot)),
            side_layer(side_pfx, "SilkS"),
            crate::sexpr_writer::TextStyle {
                font: [1.0, 1.0, 0.1],
                justify: Some(side_label_justify(rot, bot, side_pfx)),
                unlocked: false,
            },
        );
    }
    let pfx = format!("component_{}", idx + 1);
    if side_pfx == model_side(p, p.text("component_3dmodel_side"), "F")
        && !p.text(&format!("{pfx}_3dmodel_filename")).is_empty()
    {
        let bx = if p.flag("mirror") { -pos_x } else { pos_x };
        w.model_inf(
            p,
            &pfx,
            "component_3dmodel_side",
            ModelDefaults {
                default_side: "F",
                rotation_f: [0.0, 0.0, 0.0],
                offset_f: [pos_x, 0.0, 0.0],
                rotation_b: [0.0, 180.0, 0.0],
                offset_b: [bx, 0.0, -1.6],
            },
        )?;
    }
    Ok(())
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let requested = p.number("components").min(6.0);
    let (mut entries, mut i) = (Vec::new(), 0usize);
    while (i as f64) < requested {
        entries.push((
            p.net(&format!("net_{}_from", i + 1)),
            p.net(&format!("net_{}_to", i + 1)),
            p.text(&format!("label_{}", i + 1)),
        ));
        i += 1;
    }
    let (side, reverse, swap, mirror) = (
        p.side(),
        p.flag("reverse"),
        p.flag("swap_pad_direction"),
        p.flag("mirror"),
    );
    let mut w = SexprWriter::kicad5(4096, p.rotation());
    w.mod_head("smd_805", "6446BF3D", p, Some("smd"))
        .ref_text(p, [0.0, 3.0], None, "F.SilkS");
    for (active, layer, rev) in [
        (side == "F" || reverse, "F", false),
        (side == "B" || reverse, "B", mirror),
    ] {
        if active {
            let n = entries.len();
            for idx in 0..n {
                let (f, t, label) = entries[if rev { n - 1 - idx } else { idx }];
                emit_component(
                    &mut w,
                    p,
                    (idx, n),
                    if swap { (t, f) } else { (f, t) },
                    label,
                    layer,
                )?;
            }
        }
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}
