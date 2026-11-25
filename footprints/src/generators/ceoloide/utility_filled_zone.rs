//! `ceoloide/utility_filled_zone`: a copper zone over a polygon.
//!
//! Ported from `utility_filled_zone.js` of ceoloide/ergogen-footprints.
//! Copyright (c) 2023 Marco Massarelli
//! SPDX-License-Identifier: MIT
//! Author: @ceoloide
//!
//! The source tested `p.prority` (a typo), so `priority` was never written to
//! the zone. That behaviour is kept until it is decided separately.
use crate::Result;
use crate::context::RenderContext;
use crate::generators::util::{points_text, yes_no};
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::SexprWriter;
use crate::types::PartKind;

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    net("net", "GND"),
    str("name", ""),
    num("priority", 0.0),
    bool("locked", false),
    str("corner_smoothing", "chamfer"),
    num("smoothing_radius", 0.5),
    str("connect_pads", ""),
    num("pad_clearance", 0.508),
    num("min_thickness", 0.25),
    num("thermal_gap", 0.5),
    num("thermal_bridge_width", 0.5),
    str("remove_islands", "never"),
    num("min_island_size", 5.0),
    str("fill_type", "solid"),
    num("hatch_thickness", 1.0),
    num("hatch_gap", 1.5),
    num("hatch_orientation", 0.0),
    num("hatch_smoothing_level", 0.0),
    num("hatch_smoothing_value", 0.1),
    arr("points", "[[0,0],[420,0],[420,297],[0,297]]"),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "ceoloide/utility_filled_zone",
    display_name: "utility filled zone",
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
    let polygon_pts = points_text("ceoloide/utility_filled_zone", p, "points")?;
    let net = p.net("net");
    let (name, fill_type, smoothing, islands) = (
        p.text("name"),
        p.text("fill_type"),
        p.text("corner_smoothing"),
        p.text("remove_islands"),
    );
    let solid = fill_type == "solid";
    let hatch_smoothing_level = p.number("hatch_smoothing_level");
    let hatch_smoothing = solid || hatch_smoothing_level < 1.0;

    let mut w = SexprWriter::kicad7(1024, 0.0);
    w.raw("\n  (zone (net ")
        .raw(&net.index.to_string())
        .raw(") (net_name")
        .quoted(&net.name)
        .raw(") (locked ")
        .raw(yes_no(p.flag("locked")))
        .raw(") (layers \"")
        .raw(p.side())
        .raw(".Cu\")");
    if !name.is_empty() {
        w.raw(" (name").quoted(name).close();
    }
    // `p.prority` never exists in the source, so priority is never written.
    w.raw(" (hatch edge 0.5) (connect_pads ")
        .raw(p.text("connect_pads"))
        .raw(" (clearance")
        .num(p.number("pad_clearance"))
        .raw(")) (min_thickness")
        .num(p.number("min_thickness"))
        .raw(") (filled_areas_thickness no) (fill ");
    if solid {
        w.raw("yes");
    } else {
        w.raw("(mode ").raw(fill_type).close();
    }
    w.raw(" (thermal_gap")
        .num(p.number("thermal_gap"))
        .raw(") (thermal_bridge_width")
        .num(p.number("thermal_bridge_width"))
        .close();
    if !smoothing.is_empty() {
        w.raw(" (smoothing ")
            .raw(smoothing)
            .raw(") (radius")
            .num(p.number("smoothing_radius"))
            .close();
    }
    if islands != "always" {
        w.raw(" (island_removal_mode ")
            .raw(if islands == "never" { "1" } else { "2" })
            .raw(") (island_area_min")
            .num(p.number("min_island_size"))
            .close();
    }
    if !solid {
        w.raw(" (hatch_thickness")
            .num(p.number("hatch_thickness"))
            .raw(") (hatch_gap")
            .num(p.number("hatch_gap"))
            .raw(") (hatch_orientation")
            .num(p.number("hatch_orientation"))
            .close();
    }
    if !hatch_smoothing {
        w.raw(" (hatch_smoothing_level")
            .num(hatch_smoothing_level)
            .raw(") (hatch_smoothing_value")
            .num(p.number("hatch_smoothing_value"))
            .close();
    }
    if !solid {
        w.raw(" (hatch_border_algorithm hatch_thickness) (hatch_min_hole_area 0.3)");
    }
    w.raw(") (polygon (pts ").raw(&polygon_pts).raw(")))\n");
    Ok(w.finish())
}
