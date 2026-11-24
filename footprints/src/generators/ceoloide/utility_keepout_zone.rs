//! `ceoloide/utility_keepout_zone`: a keepout area over a polygon.
//!
//! Ported from `utility_keepout_zone.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::generators::util::{points_text, yes_no};
use crate::number::js_number as n;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("name", ""),
    bool("locked", false),
    bool("tracks_allowed", true),
    bool("vias_allowed", true),
    bool("pads_allowed", true),
    bool("copperpour_allowed", true),
    bool("footprints_allowed", true),
    str("outline_type", "edge"),
    num("hatch_pitch", 1.0),
    arr("points", "[[0,0],[420,0],[420,297],[0,297]]"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/utility_keepout_zone",
    display_name: "utility keepout zone",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT",
        author: "@ceoloide",
    },
    body: crate::registry::Body::Text(body),
};

fn body(p: &RenderContext<'_>) -> Result<String> {
    let pitch = p.number("hatch_pitch");
    if !(0.0..=2.0).contains(&pitch) {
        return Err(GeneratorError::rejected(
            SPEC.source,
            Some("hatch_pitch"),
            format!(
                "Parameter hatch_pitch must be a positive number below 2mm to avoid KiCad issues. Current value: {}mm",
                n(pitch)
            ),
        ));
    }
    let polygon_pts = points_text(SPEC.source, p, "points")?;
    let name = p.text("name");
    let allow = |k: &str| if p.flag(k) { "allowed" } else { "not_allowed" };
    let mut w = SexprWriter::kicad7(512, 0.0);
    w.raw("\n  (zone (net 0) (net_name \"\") (locked ")
        .raw(yes_no(p.flag("locked")))
        .raw(") (layers \"")
        .raw(p.side())
        .raw(".Cu\")");
    if !name.is_empty() {
        w.raw(" (name").quoted(name).close();
    }
    w.raw(" (hatch ").raw(p.text("outline_type")).num(pitch)
        .raw(") (connect_pads (clearance 0)) (min_thickness 0.25) (filled_areas_thickness no) (keepout (tracks ")
        .raw(allow("tracks_allowed")).raw(") (vias ").raw(allow("vias_allowed"))
        .raw(") (pads ").raw(allow("pads_allowed")).raw(") (copperpour ").raw(allow("copperpour_allowed"))
        .raw(") (footprints ").raw(allow("footprints_allowed"))
        .raw(")) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts ")
        .raw(&polygon_pts).raw(")))\n");
    Ok(w.finish())
}
