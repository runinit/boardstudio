//! `infused-kim/conn_molex_pico_ezmate_1x05`
//!
//! Ported from `conn_molex_pico_ezmate_1x05.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use super::molex::{self, MolexLayout, mpad};
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "CONN"), bool("reverse", false),
    net_defaults[("pad_1", "CONN_1"), ("pad_2", "CONN_2"), ("pad_3", "CONN_3"), ("pad_4", "CONN_4"), ("pad_5", "CONN_5")],
    model_is("cable", "${KIPRJMOD}/models/boardstudio/infused-kim/Molex_Ezmate_Pico_Cable_5pin.step"),
    model_is("socket", "${KIPRJMOD}/models/boardstudio/infused-kim/Molex_Ezmate_Pico_Socket_5pin.step"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/conn_molex_pico_ezmate_1x05",
    display_name: "conn molex pico ezmate 1x05",
    kind: PartKind::Connector,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "CC-BY-NC-SA-4.0",
        author: "@infused-kim",
    },
    body: crate::registry::Body::Text(body),
};

const LAYOUT: MolexLayout = MolexLayout {
    name: "conn_molex_pico_ezmate_1x05",
    tedit: "644602FB",
    ref_at: [0.0, 0.25],
    ref_quoted: true,
    user_r: true,
    front_lines: "@F.SilkS 0.12; -2.96 -2.09 -2.96 -2.3; 4.01 1.24 4.01 -2.09; 4.01 -2.09 2.96 -2.09; -2.94 2.63 -2.44 2.63; -2.44 2.63 -2.14 2.13; -2.14 2.13 2.14 2.13; 2.14 2.13 2.44 2.63; 2.44 2.63 2.94 2.63; @F.Fab 0.1; -3.9 2.52 -2.55 2.52; -2.55 2.52 -2.25 2.02; -2.25 2.02 2.25 2.02; 2.25 2.02 2.55 2.52; 2.55 2.52 3.9 2.52; -3.9 -1.98 -3.9 2.52; 3.9 -1.98 3.9 2.52; @F.CrtYd 0.05; -4.4 -2.8 -4.4 3.02; -4.4 3.02 4.4 3.02; 4.4 3.02 4.4 -2.8; 4.4 -2.8 -4.4 -2.8; @F.Fab 0.1; -2.9 -1.98 -2.4 -1.272893; -2.4 -1.272893 -1.9 -1.98; -3.9 -1.98 3.9 -1.98; @F.SilkS 0.12; -4.01 1.24 -4.01 -2.09; -4.01 -2.09 -2.96 -2.09",
    front_pads: &[
        mpad("1", -2.4, -1.875, 0.6, 0.85, "pad_1"),
        mpad("MP", 3.55, 1.9, 0.7, 0.8, ""),
        mpad("MP", -3.55, 1.9, 0.7, 0.8, ""),
        mpad("2", -1.2, -1.875, 0.6, 0.85, "pad_2"),
        mpad("4", 1.2, -1.875, 0.6, 0.85, "pad_4"),
        mpad("5", 2.4, -1.875, 0.6, 0.85, "pad_5"),
        mpad("3", 0.0, -1.875, 0.6, 0.85, "pad_3"),
    ],
    back_lines: "@B.SilkS 0.12; 2.94 2.63 2.44 2.63; -2.14 2.13 -2.44 2.63; -2.44 2.63 -2.94 2.63; @B.Fab 0.1; 3.9 2.52 2.55 2.52; 2.55 2.52 2.25 2.02; 2.25 2.02 -2.25 2.02; -2.25 2.02 -2.55 2.52; @B.SilkS 0.12; 2.44 2.63 2.14 2.13; 2.14 2.13 -2.14 2.13; 2.96 -2.09 2.96 -2.3; -4.01 -2.09 -2.96 -2.09; @B.Fab 0.1; -2.55 2.52 -3.9 2.52; 3.9 -1.98 3.9 2.52; -3.9 -1.98 -3.9 2.52; @B.CrtYd 0.05; 4.4 -2.8 4.4 3.02; 4.4 3.02 -4.4 3.02; -4.4 3.02 -4.4 -2.8; -4.4 -2.8 4.4 -2.8; @B.Fab 0.1; 2.9 -1.98 2.4 -1.272893; 2.4 -1.272893 1.9 -1.98; 3.9 -1.98 -3.9 -1.98; @B.SilkS 0.12; 4.01 1.24 4.01 -2.09; 4.01 -2.09 2.96 -2.09; -4.01 1.24 -4.01 -2.09",
    back_pads: &[
        mpad("3", 0.0, -1.875, 0.6, 0.85, "pad_3"),
        mpad("MP", 3.55, 1.9, 0.7, 0.8, ""),
        mpad("4", -1.2, -1.875, 0.6, 0.85, "pad_4"),
        mpad("5", -2.4, -1.875, 0.6, 0.85, "pad_5"),
        mpad("2", 1.2, -1.875, 0.6, 0.85, "pad_2"),
        mpad("1", 2.4, -1.875, 0.6, 0.85, "pad_1"),
        mpad("MP", -3.55, 1.9, 0.7, 0.8, ""),
    ],
};

fn body(p: &RenderContext<'_>) -> Result<String> {
    molex::render_molex(p, &LAYOUT)
}
