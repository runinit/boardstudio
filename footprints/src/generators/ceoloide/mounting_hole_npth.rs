//! `ceoloide/mounting_hole_npth`: a non-plated mounting hole.
//!
//! Ported from `mounting_hole_npth.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
//!
//! `hole_size` and `hole_drill` are numbers; the source declared them as strings.
use crate::Expr;
use crate::Result;
use crate::build::{at, atom, effects, form, layer, nums, placement, string};
use crate::context::RenderContext;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "MH"),
    num("hole_size", 2.2),
    num("hole_drill", 2.2),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/mounting_hole_npth",
    display_name: "mounting hole npth",
    kind: PartKind::Custom,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Forms(body),
};

fn body(p: &RenderContext<'_>) -> Result<Vec<Expr>> {
    let size = p.number("hole_size");
    let mut items = vec![
        string("ceoloide:mounting_hole_npth"),
        layer(p, "Cu"),
        placement(p),
        form(
            "property",
            [
                string("Reference"),
                string(p.reference()),
                at(0.0, 2.55, p.rotation()),
                layer(p, "SilkS"),
                effects(1.0, 0.15),
            ],
        ),
        form(
            "pad",
            [
                string(""),
                atom("np_thru_hole"),
                atom("circle"),
                at(0.0, 0.0, p.rotation()),
                nums("size", &[size, size]),
                nums("drill", &[p.number("hole_drill")]),
                form("layers", [string("*.Cu"), string("*.Mask")]),
            ],
        ),
    ];
    let courtyard_r = size.max(p.number("hole_drill")) / 2.0 + 0.25;
    for face in ["F.CrtYd", "B.CrtYd"] {
        items.push(form(
            "fp_circle",
            [
                nums("center", &[0.0, 0.0]),
                nums("end", &[courtyard_r, 0.0]),
                form("layer", [string(face)]),
                form(
                    "stroke",
                    [nums("width", &[0.05]), form("type", [atom("solid")])],
                ),
                form("fill", [atom("none")]),
            ],
        ));
    }
    Ok(vec![form("footprint", items)])
}
