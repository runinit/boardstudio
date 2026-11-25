//! `ceoloide/battery_connector_molex_pico_ezmate_1x02`
//!
//! Ported from `battery_connector_molex_pico_ezmate_1x02.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0
//! Author: @infused-kim + @ceoloide improvements
use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::join_numbers;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, side_layer};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "CONN"), bool("reversible", false),
    bool("include_silkscreen", true), bool("include_fabrication", true), bool("include_courtyard", true),
    str("socket_3dmodel_filename", "${KIPRJMOD}/models/boardstudio/infused-kim/Molex_Ezmate_Pico_Socket_2pin.step"),
    arr("socket_3dmodel_xyz_scale", "[1,1,1]"), arr("socket_3dmodel_xyz_rotation", "[]"), arr("socket_3dmodel_xyz_offset", "[0,0,1.4]"),
    str("cable_3dmodel_filename", "${KIPRJMOD}/models/boardstudio/infused-kim/Molex_Ezmate_Pico_Cable_2pin.step"),
    arr("cable_3dmodel_xyz_scale", "[1,1,1]"), arr("cable_3dmodel_xyz_rotation", "[]"), arr("cable_3dmodel_xyz_offset", "[0,0,0.8]"),
    net_defaults[("BAT_P", "BAT_P"), ("BAT_N", "GND")],
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/battery_connector_molex_pico_ezmate_1x02",
    display_name: "battery connector molex pico ezmate 1x02",
    kind: PartKind::Connector,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim + @ceoloide improvements",
    },
    body: crate::registry::Body::Text(body),
};

const SILK_F: &str = "0.5 3.85 1.5 3.85; 1 4.35 1 3.35; -0.5 3.85 -1.5 3.85; 0.64 2.63 1.14 2.63; 0.34 2.13 0.64 2.63; -0.34 2.13 0.34 2.13; -0.64 2.63 -0.34 2.13; -1.16 -2.09 -1.16 -2.3; -2.21 -2.09 -1.16 -2.09; -2.21 1.24 -2.21 -2.09; -1.14 2.63 -0.64 2.63; 2.21 -2.09 1.16 -2.09; 2.21 1.24 2.21 -2.09";
const FAB_F: &str = "-0.45 2.02 0.45 2.02; -0.75 2.52 -0.45 2.02; -2.1 2.52 -0.75 2.52; -2.1 -1.98 2.1 -1.98; -0.6 -1.272893 -0.1 -1.98; -1.1 -1.98 -0.6 -1.272893; 2.1 -1.98 2.1 2.52; -2.1 -1.98 -2.1 2.52; 0.75 2.52 2.1 2.52; 0.45 2.02 0.75 2.52";
const CRTYD_F: &str =
    "2.6 -2.8 -2.6 -2.8; -2.6 -2.8 -2.6 6.75; 2.6 6.75 2.6 -2.8; -2.6 6.75 2.6 6.75";
const SILK_B: &str = "0.5 3.85 1.5 3.85; -0.5 3.85 -1.5 3.85; -1 4.35 -1 3.35; -0.34 2.13 -0.64 2.63; -0.64 2.63 -1.14 2.63; 1.16 -2.09 1.16 -2.3; 2.21 -2.09 1.16 -2.09; 2.21 1.24 2.21 -2.09; -2.21 -2.09 -1.16 -2.09; -2.21 1.24 -2.21 -2.09; 0.64 2.63 0.34 2.13; 1.14 2.63 0.64 2.63; 0.34 2.13 -0.34 2.13";
const FAB_B: &str = "2.1 -1.98 -2.1 -1.98; 0.6 -1.272893 0.1 -1.98; 1.1 -1.98 0.6 -1.272893; -2.1 -1.98 -2.1 2.52; 2.1 -1.98 2.1 2.52; -0.75 2.52 -2.1 2.52; -0.45 2.02 -0.75 2.52; 0.45 2.02 -0.45 2.02; 0.75 2.52 0.45 2.02; 2.1 2.52 0.75 2.52";
const CRTYD_B: &str =
    "-2.6 6.75 -2.6 -2.8; 2.6 6.75 -2.6 6.75; -2.6 -2.8 2.6 -2.8; 2.6 -2.8 2.6 6.75";

fn body(p: &RenderContext<'_>) -> Result<String> {
    let (side, reversible, rot) = (p.side(), p.flag("reversible"), p.rotation());
    let mut w = SexprWriter::kicad7(4096, rot);
    w.fp_head(
        "ceoloide:battery_connector_molex_pico_ezmate_1x02",
        side_layer(side, "Cu"),
        p,
    )
    .ref_prop(p, [0.1, 3.9], Some(rot), side_layer(side, "SilkS"))
    .atom("(attr smd)");

    for &(active, s, pad_rot, layers, n_pos, n_neg, silk, crtyd, fab) in &[
        (
            side == "F" || reversible,
            "F",
            rot,
            "\"F.Cu\" \"F.Paste\" \"F.Mask\"",
            "BAT_P",
            "BAT_N",
            SILK_F,
            CRTYD_F,
            FAB_F,
        ),
        (
            side == "B" || reversible,
            "B",
            180.0 + rot,
            "\"B.Cu\" \"B.Paste\" \"B.Mask\"",
            "BAT_N",
            "BAT_P",
            SILK_B,
            CRTYD_B,
            FAB_B,
        ),
    ] {
        if active {
            let (p06, pm06) = if s == "F" { ("2", "1") } else { ("1", "2") };
            w.rot(pad_rot)
                .smd_r("", [1.75, 1.9], [0.7, 0.8], layers, 0.25, None)
                .smd_r("", [-1.75, 1.9], [0.7, 0.8], layers, 0.25, None)
                .smd_r(
                    p06,
                    [0.6, -1.875],
                    [0.6, 0.85],
                    layers,
                    0.25,
                    Some(p.net(n_pos)),
                )
                .smd_r(
                    pm06,
                    [-0.6, -1.875],
                    [0.6, 0.85],
                    layers,
                    0.25,
                    Some(p.net(n_neg)),
                );
            if p.flag("include_silkscreen") {
                w.draw(side_layer(s, "SilkS"), "0.12", silk);
            }
            if p.flag("include_courtyard") {
                w.draw(side_layer(s, "CrtYd"), "0.05", crtyd);
            }
            if p.flag("include_fabrication") {
                w.draw(side_layer(s, "Fab"), "0.1", fab);
            }
        }
    }

    // KiCad flips a back-side model around X; turn it to match the mirrored pins.
    let turn = if side == "B" { 180.0 } else { 0.0 };
    for (name, default_rot) in [("socket", [-90.0, 0.0, turn]), ("cable", [0.0, 0.0, turn])] {
        let filename = p.text(&format!("{name}_3dmodel_filename"));
        let angles = p
            .vec3(&format!("{name}_3dmodel_xyz_rotation"))?
            .unwrap_or(default_rot);
        let (offset, scale) = (
            p.list(&format!("{name}_3dmodel_xyz_offset")),
            p.list(&format!("{name}_3dmodel_xyz_scale")),
        );
        if !filename.is_empty() {
            w.raw("\n  (model")
                .quoted(filename)
                .raw("\n    (offset (xyz ")
                .raw(&join_numbers(offset))
                .raw("))")
                .raw("\n    (scale (xyz ")
                .raw(&join_numbers(scale))
                .raw("))")
                .raw("\n    (rotate")
                .xyz(angles)
                .raw(")\n  )");
        }
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}
