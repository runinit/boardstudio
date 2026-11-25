//! `infused-kim/conn_molex_pico_ezmate_1x02`
//!
//! Ported from `conn_molex_pico_ezmate_1x02.js` of infused-kim/kb_ergogen_fp.
//! SPDX-License-Identifier: CC-BY-NC-SA-4.0 (see the vendored LICENSE)
//! Author: @infused-kim
use super::molex::{self, MolexLayout, mpad};
use crate::Result;
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side, str("designator", "CONN"), bool("reverse", false), net_defaults[("pad_1", "RAW"), ("pad_2", "GND")],
    model_is("cable", "${KIPRJMOD}/models/boardstudio/infused-kim/Molex_Ezmate_Pico_Cable_2pin.step"),
    model_is("socket", "${KIPRJMOD}/models/boardstudio/infused-kim/Molex_Ezmate_Pico_Socket_2pin.step"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "infused-kim/conn_molex_pico_ezmate_1x02",
    display_name: "conn molex pico ezmate 1x02",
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
    name: "conn_molex_pico_ezmate_1x02",
    tedit: "6445F610",
    ref_at: [0.1, 3.9],
    ref_quoted: false,
    user_r: false,
    front_lines: "@F.SilkS 0.12; 0.64 2.63 1.14 2.63; 0.34 2.13 0.64 2.63; -0.34 2.13 0.34 2.13; -0.64 2.63 -0.34 2.13; @F.Fab 0.1; -0.45 2.02 0.45 2.02; -0.75 2.52 -0.45 2.02; -2.1 2.52 -0.75 2.52; @F.SilkS 0.12; -1.16 -2.09 -1.16 -2.3; -2.21 -2.09 -1.16 -2.09; -2.21 1.24 -2.21 -2.09; @F.Fab 0.1; -2.1 -1.98 2.1 -1.98; @F.SilkS 0.12; -1.14 2.63 -0.64 2.63; 2.21 -2.09 1.16 -2.09; 2.21 1.24 2.21 -2.09; @F.Fab 0.1; -0.6 -1.272893 -0.1 -1.98; -1.1 -1.98 -0.6 -1.272893; @F.CrtYd 0.05; 2.6 -2.8 -2.6 -2.8; -2.6 -2.8 -2.6 3.02; @F.Fab 0.1; 2.1 -1.98 2.1 2.52; -2.1 -1.98 -2.1 2.52; 0.75 2.52 2.1 2.52; 0.45 2.02 0.75 2.52; @F.CrtYd 0.05; 2.6 3.02 2.6 -2.8; -2.6 3.02 2.6 3.02",
    front_pads: &[
        mpad("MP", 1.75, 1.9, 0.7, 0.8, ""),
        mpad("MP", -1.75, 1.9, 0.7, 0.8, ""),
        mpad("2", 0.6, -1.875, 0.6, 0.85, "pad_2"),
        mpad("1", -0.6, -1.875, 0.6, 0.85, "pad_1"),
    ],
    back_lines: "@B.SilkS 0.12; -0.34 2.13 -0.64 2.63; @B.CrtYd 0.05; -2.6 3.02 -2.6 -2.8; 2.6 3.02 -2.6 3.02; @B.SilkS 0.12; -0.64 2.63 -1.14 2.63; 1.16 -2.09 1.16 -2.3; 2.21 -2.09 1.16 -2.09; 2.21 1.24 2.21 -2.09; @B.Fab 0.1; 2.1 -1.98 -2.1 -1.98; @B.SilkS 0.12; 1.14 2.63 0.64 2.63; -2.21 -2.09 -1.16 -2.09; -2.21 1.24 -2.21 -2.09; @B.Fab 0.1; 0.6 -1.272893 0.1 -1.98; 1.1 -1.98 0.6 -1.272893; @B.CrtYd 0.05; -2.6 -2.8 2.6 -2.8; 2.6 -2.8 2.6 3.02; @B.Fab 0.1; -2.1 -1.98 -2.1 2.52; 2.1 -1.98 2.1 2.52; -0.75 2.52 -2.1 2.52; -0.45 2.02 -0.75 2.52; @B.SilkS 0.12; 0.64 2.63 0.34 2.13; @B.Fab 0.1; 0.45 2.02 -0.45 2.02; 0.75 2.52 0.45 2.02; 2.1 2.52 0.75 2.52; @B.SilkS 0.12; 0.34 2.13 -0.34 2.13",
    back_pads: &[
        mpad("MP", 1.75, 1.9, 0.7, 0.8, ""),
        mpad("2", -0.6, -1.875, 0.6, 0.85, "pad_2"),
        mpad("1", 0.6, -1.875, 0.6, 0.85, "pad_1"),
        mpad("MP", -1.75, 1.9, 0.7, 0.8, ""),
    ],
};

fn body(p: &RenderContext<'_>) -> Result<String> {
    molex::render_molex(p, &LAYOUT)
}
