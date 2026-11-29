//! `boardstudio/gasket_tab`
//!
//! BoardStudio-original parametric PCB gasket tab (`BoardStudio:GasketTab`).
//! SPDX-License-Identifier: MIT OR Apache-2.0
//! Author: BoardStudio
use std::collections::BTreeMap;
use std::f64::consts::FRAC_1_SQRT_2;

use boardstudio_contracts::{
    ExactRing, GasketContactZone, MountingTabInterface, RingSegment, TabKeepoutPolicy,
};
use serde_json::Value;

use crate::Result;
use crate::context::RenderContext;
use crate::error::GeneratorError;
use crate::number::js_number;
use crate::params::{ParamSpec, param_specs};
use crate::registry::{GeneratorSpec, License};
use crate::sexpr_writer::{SexprWriter, side_layer};
use crate::types::{PartKind, Vec2};

static PARAMS: &[ParamSpec] = param_specs!(
    side,
    str("designator", "GT"),
    str("profile", "simple-rounded"),
    num("width", 14.0),
    num("protrusion", 4.0),
    num("tip_radius", 1.2),
    num("root_fillet", 0.8),
    num("total_width", 57.0),
    num("neck_width", 11.5),
    num("root_relief", 1.0),
    num("wing_tip_radius", 1.5),
    num("wing_pad_length", 12.0),
    bool("electrical_keepout", true),
);

pub static SPEC: GeneratorSpec = GeneratorSpec {
    source: "boardstudio/gasket_tab",
    display_name: "gasket tab",
    kind: PartKind::Utility,
    matrix_terminals: None,
    keycap_parameters: None,
    parameters: PARAMS,
    license: License {
        spdx: "MIT OR Apache-2.0",
        author: "BoardStudio",
    },
    body: crate::registry::Body::Text(body),
};

/// Inward root overlap (mm) of the tab solid into the PCB body, so the
/// outline union stays watertight.
const ROOT_OVERLAP: f64 = 1.0;

/// Outward extension (mm) of an open root-relief slot past the wing tip wall,
/// guaranteeing the slot breaks through regardless of float error.
const SLOT_MOUTH_OVERSHOOT: f64 = 1.0;

/// Copper/measurement margin (mm) around the tab solid for keepout zones and
/// courtyard rectangles.
const TAB_MARGIN: f64 = 0.5;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Profile {
    SimpleRounded,
    DoubleWing,
    Unknown,
}

struct Dims {
    profile: Profile,
    width: f64,
    protrusion: f64,
    tip_radius: f64,
    root_fillet: f64,
    total_width: f64,
    neck_width: f64,
    root_relief: f64,
    wing_tip_radius: f64,
    wing_pad_length: f64,
    electrical_keepout: bool,
}

fn profile_of(text: &str) -> Profile {
    match text {
        "simple-rounded" => Profile::SimpleRounded,
        "double-wing" => Profile::DoubleWing,
        _ => Profile::Unknown,
    }
}

fn dims_from_context(p: &RenderContext<'_>) -> Dims {
    Dims {
        profile: profile_of(p.text("profile")),
        width: p.number("width"),
        protrusion: p.number("protrusion"),
        tip_radius: p.number("tip_radius"),
        root_fillet: p.number("root_fillet"),
        total_width: p.number("total_width"),
        neck_width: p.number("neck_width"),
        root_relief: p.number("root_relief"),
        wing_tip_radius: p.number("wing_tip_radius"),
        wing_pad_length: p.number("wing_pad_length"),
        electrical_keepout: p.flag("electrical_keepout"),
    }
}

fn dims_from_map(parameters: &BTreeMap<String, Value>) -> Dims {
    let number = |name: &str, default: f64| {
        parameters
            .get(name)
            .and_then(Value::as_f64)
            .unwrap_or(default)
    };
    let flag = |name: &str, default: bool| {
        parameters
            .get(name)
            .and_then(Value::as_bool)
            .unwrap_or(default)
    };
    Dims {
        profile: parameters
            .get("profile")
            .and_then(Value::as_str)
            .map(profile_of)
            .unwrap_or(Profile::SimpleRounded),
        width: number("width", 14.0),
        protrusion: number("protrusion", 4.0),
        tip_radius: number("tip_radius", 1.2),
        root_fillet: number("root_fillet", 0.8),
        total_width: number("total_width", 57.0),
        neck_width: number("neck_width", 11.5),
        root_relief: number("root_relief", 1.0),
        wing_tip_radius: number("wing_tip_radius", 1.5),
        wing_pad_length: number("wing_pad_length", 12.0),
        electrical_keepout: flag("electrical_keepout", true),
    }
}

fn rejected(parameter: &str, message: String) -> GeneratorError {
    GeneratorError::rejected(SPEC.source, Some(parameter), message)
}

fn point(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

/// Validate resolved dimensions and build the declarative tab interface.
///
/// Footprint-local document coordinates: origin at the root center on the
/// board edge line, `+Y` outward. Ring arcs preserve tip radii and slot ends
/// losslessly; ring windings are counter-clockwise solids and clockwise holes.
fn resolve_interface(dims: &Dims) -> Result<MountingTabInterface> {
    let policy = if dims.electrical_keepout {
        TabKeepoutPolicy::ElectricalAndMechanical
    } else {
        TabKeepoutPolicy::MechanicalOnly
    };
    match dims.profile {
        Profile::SimpleRounded => {
            let (w, p, rt, rf) = (
                dims.width,
                dims.protrusion,
                dims.tip_radius,
                dims.root_fillet,
            );
            if !w.is_finite() || w <= 4.0 {
                return Err(rejected(
                    "width",
                    format!(
                        "Parameter width must be greater than 4mm so the contact zone fits. Current value: {}mm",
                        js_number(w)
                    ),
                ));
            }
            if !p.is_finite() || p <= 1.5 {
                return Err(rejected(
                    "protrusion",
                    format!(
                        "Parameter protrusion must be greater than 1.5mm so the contact zone fits. Current value: {}mm",
                        js_number(p)
                    ),
                ));
            }
            if !rt.is_finite() || rt < 0.0 {
                return Err(rejected(
                    "tip_radius",
                    format!(
                        "Parameter tip_radius must not be negative. Current value: {}mm",
                        js_number(rt)
                    ),
                ));
            }
            if rt >= w / 2.0 || rt > p {
                return Err(rejected(
                    "tip_radius",
                    format!(
                        "Parameter tip_radius must be less than half the width and at most the protrusion. Current value: {}mm",
                        js_number(rt)
                    ),
                ));
            }
            if !rf.is_finite() || rf < 0.0 || rf > w / 2.0 || rf > p {
                return Err(rejected(
                    "root_fillet",
                    format!(
                        "Parameter root_fillet must be within 0 and the tab extents. Current value: {}mm",
                        js_number(rf)
                    ),
                ));
            }
            let hw = w / 2.0;
            Ok(MountingTabInterface {
                local_id: "tab-0".into(),
                outward_normal: point(0.0, 1.0),
                material_polygon: rounded_top_bar(hw, p, rt, rf),
                root_relief_cutouts: Vec::new(),
                contact_pads: vec![GasketContactZone {
                    id: "pad-0".into(),
                    points: vec![
                        point(-hw + 2.0, 1.0),
                        point(hw - 2.0, 1.0),
                        point(hw - 2.0, p - 0.5),
                        point(-hw + 2.0, p - 0.5),
                    ],
                }],
                keepout_policy: policy,
            })
        }
        Profile::DoubleWing => {
            let (t, n, p, s, rt, lp) = (
                dims.total_width,
                dims.neck_width,
                dims.protrusion,
                dims.root_relief,
                dims.wing_tip_radius,
                dims.wing_pad_length,
            );
            if !n.is_finite() || n <= 0.0 {
                return Err(rejected(
                    "neck_width",
                    format!(
                        "Parameter neck_width must be positive. Current value: {}mm",
                        js_number(n)
                    ),
                ));
            }
            if !t.is_finite() || t <= n {
                return Err(rejected(
                    "total_width",
                    format!(
                        "Parameter total_width must be greater than neck_width. Current value: {}mm",
                        js_number(t)
                    ),
                ));
            }
            if !s.is_finite() || s <= 0.0 {
                return Err(rejected(
                    "root_relief",
                    format!(
                        "Parameter root_relief must be positive. Current value: {}mm",
                        js_number(s)
                    ),
                ));
            }
            if !p.is_finite() || p - s < 1.0 {
                return Err(rejected(
                    "protrusion",
                    format!(
                        "Parameter protrusion must exceed root_relief by at least 1mm so the wing bar fits its contact zones. Current value: {}mm",
                        js_number(p)
                    ),
                ));
            }
            if !rt.is_finite() || rt < 0.0 {
                return Err(rejected(
                    "wing_tip_radius",
                    format!(
                        "Parameter wing_tip_radius must not be negative. Current value: {}mm",
                        js_number(rt)
                    ),
                ));
            }
            if rt >= t / 2.0 || rt > p {
                return Err(rejected(
                    "wing_tip_radius",
                    format!(
                        "Parameter wing_tip_radius must be less than half the total width and at most the protrusion. Current value: {}mm",
                        js_number(rt)
                    ),
                ));
            }
            if !lp.is_finite() || lp <= 0.0 || lp > (t - n) / 2.0 {
                return Err(rejected(
                    "wing_pad_length",
                    format!(
                        "Parameter wing_pad_length must fit on one wing. Current value: {}mm",
                        js_number(lp)
                    ),
                ));
            }
            let (hw, nw) = (t / 2.0, n / 2.0);
            let wing_center = (nw + hw) / 2.0;
            let zone = |id: &str, center: f64| GasketContactZone {
                id: id.into(),
                points: vec![
                    point(center - lp / 2.0, s + 0.5),
                    point(center + lp / 2.0, s + 0.5),
                    point(center + lp / 2.0, p - 0.5),
                    point(center - lp / 2.0, p - 0.5),
                ],
            };
            Ok(MountingTabInterface {
                local_id: "tab-0".into(),
                outward_normal: point(0.0, 1.0),
                material_polygon: rounded_top_bar(hw, p, rt, 0.0),
                root_relief_cutouts: vec![
                    ExactRing {
                        start: point(-nw - s / 2.0, 0.0),
                        segments: vec![
                            RingSegment::Line {
                                end: point(-hw - SLOT_MOUTH_OVERSHOOT, 0.0),
                            },
                            RingSegment::Line {
                                end: point(-hw - SLOT_MOUTH_OVERSHOOT, s),
                            },
                            RingSegment::Line {
                                end: point(-nw - s / 2.0, s),
                            },
                            RingSegment::Arc {
                                end: point(-nw - s / 2.0, 0.0),
                                center: point(-nw - s / 2.0, s / 2.0),
                                ccw: false,
                            },
                        ],
                    },
                    ExactRing {
                        start: point(nw + s / 2.0, s),
                        segments: vec![
                            RingSegment::Line {
                                end: point(hw + SLOT_MOUTH_OVERSHOOT, s),
                            },
                            RingSegment::Line {
                                end: point(hw + SLOT_MOUTH_OVERSHOOT, 0.0),
                            },
                            RingSegment::Line {
                                end: point(nw + s / 2.0, 0.0),
                            },
                            RingSegment::Arc {
                                end: point(nw + s / 2.0, s),
                                center: point(nw + s / 2.0, s / 2.0),
                                ccw: false,
                            },
                        ],
                    },
                ],
                contact_pads: vec![
                    zone("wing-left", -wing_center),
                    zone("wing-right", wing_center),
                ],
                keepout_policy: policy,
            })
        }
        Profile::Unknown => Err(GeneratorError::rejected(
            SPEC.source,
            Some("profile"),
            "Unknown gasket tab profile; expected \"simple-rounded\" or \"double-wing\".",
        )),
    }
}

/// Solid ring of a tab ear from the root overlap (`-ROOT_OVERLAP`) to
/// `protrusion`, with `tip`-radius outer corners and optional concave
/// `root_fillet` stress-relief arcs at `y in [0, root_fillet]`.
fn rounded_top_bar(half_width: f64, protrusion: f64, tip: f64, root_fillet: f64) -> ExactRing {
    let base_hw = half_width + root_fillet;
    let start = point(-base_hw, -ROOT_OVERLAP);
    let mut segments = Vec::with_capacity(10);
    if root_fillet > 0.0 {
        segments.push(RingSegment::Line {
            end: point(-base_hw, 0.0),
        });
        segments.push(RingSegment::Arc {
            end: point(-half_width, root_fillet),
            center: point(-base_hw, root_fillet),
            ccw: true,
        });
    }
    if tip > 0.0 {
        segments.push(RingSegment::Line {
            end: point(-half_width, protrusion - tip),
        });
        segments.push(RingSegment::Arc {
            end: point(-half_width + tip, protrusion),
            center: point(-half_width + tip, protrusion - tip),
            ccw: false,
        });
        segments.push(RingSegment::Line {
            end: point(half_width - tip, protrusion),
        });
        segments.push(RingSegment::Arc {
            end: point(half_width, protrusion - tip),
            center: point(half_width - tip, protrusion - tip),
            ccw: false,
        });
    } else {
        segments.push(RingSegment::Line {
            end: point(-half_width, protrusion),
        });
        segments.push(RingSegment::Line {
            end: point(half_width, protrusion),
        });
    }
    if root_fillet > 0.0 {
        segments.push(RingSegment::Line {
            end: point(half_width, root_fillet),
        });
        segments.push(RingSegment::Arc {
            end: point(base_hw, 0.0),
            center: point(base_hw, root_fillet),
            ccw: true,
        });
    }
    segments.push(RingSegment::Line {
        end: point(base_hw, -ROOT_OVERLAP),
    });
    segments.push(RingSegment::Line { end: start });
    ExactRing { start, segments }
}

/// Declarative mounting-tab interface for one generator: exactly one tab for
/// valid `boardstudio/gasket_tab` parameters, none otherwise or for invalid
/// parameters (rendering rejects those loudly).
pub fn mounting_tab_interfaces(parameters: &BTreeMap<String, Value>) -> Vec<MountingTabInterface> {
    resolve_interface(&dims_from_map(parameters))
        .map(|interface| vec![interface])
        .unwrap_or_default()
}

/// A Fab/CrtYd line sketch built in footprint-local document coordinates
/// (`+Y` outward); emission negates Y into KiCad coordinates.
struct Sketch {
    text: String,
}

impl Sketch {
    fn new() -> Self {
        Self {
            text: String::new(),
        }
    }

    fn line(&mut self, x1: f64, y1: f64, x2: f64, y2: f64) {
        use std::fmt::Write as _;
        let _ = write!(
            self.text,
            "{} {} {} {}; ",
            js_number(x1),
            js_number(-y1),
            js_number(x2),
            js_number(-y2)
        );
    }

    fn arc(&mut self, sx: f64, sy: f64, mx: f64, my: f64, ex: f64, ey: f64) {
        use std::fmt::Write as _;
        let _ = write!(
            self.text,
            "A {} {} {} {} {} {}; ",
            js_number(sx),
            js_number(-sy),
            js_number(mx),
            js_number(-my),
            js_number(ex),
            js_number(-ey)
        );
    }

    fn crosshair(&mut self, cx: f64, cy: f64, size: f64) {
        self.line(cx - size, cy, cx + size, cy);
        self.line(cx, cy - size, cx, cy + size);
    }
}

/// Midpoint of a 90-degree corner arc through `(dx, dy)` from `center`.
fn corner_mid(center: (f64, f64), radius: f64, dx: f64, dy: f64) -> (f64, f64) {
    let offset = radius * FRAC_1_SQRT_2;
    (center.0 + dx * offset, center.1 + dy * offset)
}

fn sketch_simple(sketch: &mut Sketch, dims: &Dims) {
    let (hw, p, rt, rf) = (
        dims.width / 2.0,
        dims.protrusion,
        dims.tip_radius,
        dims.root_fillet,
    );
    if rt > 0.0 {
        sketch.line(-hw, -ROOT_OVERLAP, -hw, p - rt);
        let mid = corner_mid((-hw + rt, p - rt), rt, -1.0, 1.0);
        sketch.arc(-hw, p - rt, mid.0, mid.1, -hw + rt, p);
        sketch.line(-hw + rt, p, hw - rt, p);
        let mid = corner_mid((hw - rt, p - rt), rt, 1.0, 1.0);
        sketch.arc(hw - rt, p, mid.0, mid.1, hw, p - rt);
        sketch.line(hw, p - rt, hw, -ROOT_OVERLAP);
    } else {
        sketch.line(-hw, -ROOT_OVERLAP, -hw, p);
        sketch.line(-hw, p, hw, p);
        sketch.line(hw, p, hw, -ROOT_OVERLAP);
    }
    sketch.line(hw, -ROOT_OVERLAP, -hw, -ROOT_OVERLAP);
    if rf > 0.0 {
        let mid = corner_mid((-hw - rf, rf), rf, 1.0, -1.0);
        sketch.arc(-hw - rf, 0.0, mid.0, mid.1, -hw, rf);
        let mid = corner_mid((hw + rf, rf), rf, -1.0, -1.0);
        sketch.arc(hw, rf, mid.0, mid.1, hw + rf, 0.0);
    }
    sketch.line(-hw - rf, 0.0, -hw - rf - 1.0, 0.0);
    sketch.line(hw + rf, 0.0, hw + rf + 1.0, 0.0);
    sketch.crosshair(0.0, 0.0, 0.6);
    sketch.crosshair(0.0, (1.0 + p - 0.5) / 2.0, 0.3);
}

fn sketch_double_wing(sketch: &mut Sketch, dims: &Dims) {
    let (hw, nw, p, s, rt) = (
        dims.total_width / 2.0,
        dims.neck_width / 2.0,
        dims.protrusion,
        dims.root_relief,
        dims.wing_tip_radius,
    );
    if rt > 0.0 {
        sketch.line(-hw, s, -hw, p - rt);
        let mid = corner_mid((-hw + rt, p - rt), rt, -1.0, 1.0);
        sketch.arc(-hw, p - rt, mid.0, mid.1, -hw + rt, p);
        sketch.line(-hw + rt, p, hw - rt, p);
        let mid = corner_mid((hw - rt, p - rt), rt, 1.0, 1.0);
        sketch.arc(hw - rt, p, mid.0, mid.1, hw, p - rt);
        sketch.line(hw, p - rt, hw, s);
    } else {
        sketch.line(-hw, s, -hw, p);
        sketch.line(-hw, p, hw, p);
        sketch.line(hw, p, hw, s);
    }
    sketch.line(hw, s, -hw, s);
    sketch.line(-nw, 0.0, -nw, -ROOT_OVERLAP);
    sketch.line(-nw, -ROOT_OVERLAP, nw, -ROOT_OVERLAP);
    sketch.line(nw, -ROOT_OVERLAP, nw, 0.0);
    sketch.line(-hw, 0.0, -nw - s / 2.0, 0.0);
    sketch.arc(-nw - s / 2.0, 0.0, -nw, s / 2.0, -nw - s / 2.0, s);
    sketch.line(-nw - s / 2.0, s, -hw, s);
    sketch.line(nw + s / 2.0, 0.0, hw, 0.0);
    sketch.arc(nw + s / 2.0, 0.0, nw, s / 2.0, nw + s / 2.0, s);
    sketch.line(nw + s / 2.0, s, hw, s);
    sketch.crosshair(0.0, 0.0, 0.6);
    let wing_center = (nw + hw) / 2.0;
    sketch.crosshair(-wing_center, (s + p) / 2.0, 0.4);
    sketch.crosshair(wing_center, (s + p) / 2.0, 0.4);
}

fn emit_keepout_zone(w: &mut SexprWriter, face: &str, corners: [[f64; 2]; 4]) {
    // Emit inside the footprint with `(footprints allowed)` so the GasketTab
    // footprint itself passes KiCad DRC while blocking tracks, vias, pads, and
    // copper pours across the flex neck and gasket contact zones.
    w.raw("\n    (zone (net 0) (net_name \"\") (layers \"")
        .raw(face)
        .raw(".Cu\") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (filled_areas_thickness no) (keepout (tracks not_allowed) (vias not_allowed) (pads not_allowed) (copperpour not_allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts");
    for [x, y] in corners {
        w.raw(" (xy ")
            .raw(&js_number(x))
            .raw(" ")
            .raw(&js_number(y))
            .raw(")");
    }
    w.raw(")))");
}

fn body(p: &RenderContext<'_>) -> Result<String> {
    let dims = dims_from_context(p);
    let interface = resolve_interface(&dims)?;
    let (half_width, protrusion, label) = match dims.profile {
        Profile::SimpleRounded => (
            dims.width / 2.0,
            dims.protrusion,
            format!(
                "TAB {}x{} R{}",
                js_number(dims.width),
                js_number(dims.protrusion),
                js_number(dims.tip_radius)
            ),
        ),
        Profile::DoubleWing => (
            dims.total_width / 2.0,
            dims.protrusion,
            format!(
                "WINGTAB {} N{} P{}",
                js_number(dims.total_width),
                js_number(dims.neck_width),
                js_number(dims.protrusion)
            ),
        ),
        // Unreachable: `resolve_interface` above already rejected it.
        Profile::Unknown => {
            return Err(rejected(
                "profile",
                "Unknown gasket tab profile; expected \"simple-rounded\" or \"double-wing\"."
                    .to_owned(),
            ));
        }
    };
    let mut sketch = Sketch::new();
    match dims.profile {
        Profile::SimpleRounded => sketch_simple(&mut sketch, &dims),
        Profile::DoubleWing => sketch_double_wing(&mut sketch, &dims),
        Profile::Unknown => {}
    }

    let rot = p.rotation();
    let mut w = SexprWriter::kicad7(4096, rot);
    w.fp_head("BoardStudio:GasketTab", side_layer(p.side(), "Cu"), p)
        .ref_prop(p, [0.0, 4.2], Some(rot), side_layer(p.side(), "SilkS"))
        .atom("(attr board_only exclude_from_pos_files exclude_from_bom)");
    for (face, justify) in [("F", None), ("B", Some("mirror"))] {
        w.draw(side_layer(face, "Fab"), "0.1", &sketch.text);
        for zone in &interface.contact_pads {
            let (mut x0, mut x1, mut y0, mut y1) = (
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            );
            for point in &zone.points {
                x0 = x0.min(point.x);
                x1 = x1.max(point.x);
                y0 = y0.min(point.y);
                y1 = y1.max(point.y);
            }
            w.rect([x0, -y1, x1, -y0], side_layer(face, "Fab"), 0.1, None);
        }
        w.text(
            "user",
            &label,
            [0.0, 2.8],
            Some(rot),
            side_layer(face, "Fab"),
            justify,
        );
        w.rect(
            [
                -half_width - TAB_MARGIN,
                -(protrusion + TAB_MARGIN),
                half_width + TAB_MARGIN,
                ROOT_OVERLAP + TAB_MARGIN,
            ],
            side_layer(face, "CrtYd"),
            0.05,
            Some("none"),
        );
    }
    if dims.electrical_keepout {
        let corners = [
            [-half_width - TAB_MARGIN, -(protrusion + TAB_MARGIN)],
            [half_width + TAB_MARGIN, -(protrusion + TAB_MARGIN)],
            [half_width + TAB_MARGIN, ROOT_OVERLAP + TAB_MARGIN],
            [-half_width - TAB_MARGIN, ROOT_OVERLAP + TAB_MARGIN],
        ];
        emit_keepout_zone(&mut w, "F", corners);
        emit_keepout_zone(&mut w, "B", corners);
    }
    w.raw("\n  )\n");
    Ok(w.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nets::NoNets;
    use crate::registry::GENERATOR_VERSION;
    use crate::sexpr::serialize;
    use crate::types::GeneratorRef;
    use serde_json::json;

    fn render(parameters: serde_json::Value) -> Result<String> {
        let generator = GeneratorRef {
            source: SPEC.source.to_owned(),
            version: GENERATOR_VERSION.to_owned(),
            parameters: serde_json::from_value(parameters).unwrap(),
        };
        let forms =
            crate::generators::bundled().render("definition", &generator, None, &mut NoNets)?;
        Ok(forms.iter().map(serialize).collect::<Vec<_>>().join("\n"))
    }

    fn rendered(parameters: serde_json::Value) -> String {
        render(parameters).unwrap()
    }

    fn interfaces(parameters: serde_json::Value) -> Vec<MountingTabInterface> {
        mounting_tab_interfaces(&serde_json::from_value(parameters).unwrap())
    }

    fn arc_radii(ring: &ExactRing) -> Vec<f64> {
        ring.segments
            .iter()
            .filter_map(|segment| match segment {
                RingSegment::Arc { end, center, .. } => {
                    Some((end.x - center.x).hypot(end.y - center.y))
                }
                RingSegment::Line { .. } => None,
            })
            .collect()
    }

    #[test]
    fn both_profiles_render_without_edge_cuts_and_with_guides_and_keepouts() {
        for (parameters, label) in [
            (json!({}), "TAB 14x4 R1.2"),
            (json!({"profile": "double-wing"}), "WINGTAB 57 N11.5 P4"),
        ] {
            let text = rendered(parameters);
            assert!(
                text.contains("(footprint \"BoardStudio:GasketTab\""),
                "footprint form"
            );
            assert!(
                !text.contains("Edge.Cuts"),
                "tab outline never emits Edge.Cuts"
            );
            for layer in ["F.Fab", "B.Fab", "F.CrtYd", "B.CrtYd"] {
                assert!(text.contains(layer), "{layer} guides are present");
            }
            assert!(
                text.contains("(attr board_only exclude_from_pos_files exclude_from_bom)"),
                "board-only assembly exclusion"
            );
            assert!(text.contains(label), "dimension label {label}");
            assert_eq!(text.matches("(zone ").count(), 2, "F.Cu + B.Cu keepouts");
            assert!(text.contains("(layers \"F.Cu\")"), "front keepout layer");
            assert!(text.contains("(layers \"B.Cu\")"), "back keepout layer");
            for rule in [
                "(tracks not_allowed)",
                "(vias not_allowed)",
                "(pads not_allowed)",
                "(copperpour not_allowed)",
                "(footprints allowed)",
            ] {
                assert!(text.contains(rule), "{rule}");
            }
        }
    }

    #[test]
    fn mechanical_only_omits_zones_but_keeps_guides() {
        let text = rendered(json!({"electrical_keepout": false}));
        assert!(!text.contains("(zone "), "no copper keepout zones");
        for layer in ["F.Fab", "B.Fab", "F.CrtYd", "B.CrtYd"] {
            assert!(text.contains(layer), "{layer} guides stay");
        }
        let found = interfaces(json!({"electrical_keepout": false}));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].keepout_policy, TabKeepoutPolicy::MechanicalOnly);
        let found = interfaces(json!({}));
        assert_eq!(
            found[0].keepout_policy,
            TabKeepoutPolicy::ElectricalAndMechanical
        );
    }

    #[test]
    fn simple_interface_geometry_has_root_overlap_and_rounded_tips() {
        let found = interfaces(json!({}));
        assert_eq!(found.len(), 1);
        let interface = &found[0];
        assert_eq!(interface.local_id, "tab-0");
        assert_eq!(interface.outward_normal, point(0.0, 1.0));
        assert_eq!(interface.material_polygon.start, point(-7.8, -1.0));
        let radii = arc_radii(&interface.material_polygon);
        assert_eq!(radii.len(), 4);
        assert!((radii[0] - 0.8).abs() < 1e-9 && (radii[1] - 1.2).abs() < 1e-9);
        assert!((radii[2] - 1.2).abs() < 1e-9 && (radii[3] - 0.8).abs() < 1e-9);
        assert!(interface.root_relief_cutouts.is_empty());
        assert_eq!(interface.contact_pads.len(), 1);
        assert_eq!(interface.contact_pads[0].id, "pad-0");
        assert_eq!(
            interface.contact_pads[0].points,
            vec![
                point(-5.0, 1.0),
                point(5.0, 1.0),
                point(5.0, 3.5),
                point(-5.0, 3.5),
            ]
        );
    }

    #[test]
    fn double_wing_interface_has_slots_and_arc_preserving_radii() {
        let found = interfaces(json!({"profile": "double-wing"}));
        assert_eq!(found.len(), 1);
        let interface = &found[0];
        assert_eq!(interface.material_polygon.start, point(-28.5, -1.0));
        let radii = arc_radii(&interface.material_polygon);
        assert_eq!(radii.len(), 2);
        assert!((radii[0] - 1.5).abs() < 1e-9 && (radii[1] - 1.5).abs() < 1e-9);
        assert_eq!(interface.root_relief_cutouts.len(), 2);
        for cutout in &interface.root_relief_cutouts {
            let radii = arc_radii(cutout);
            assert_eq!(radii.len(), 1);
            assert!((radii[0] - 0.5).abs() < 1e-9, "R0.5 slot end");
        }
        assert_eq!(
            interface
                .contact_pads
                .iter()
                .map(|zone| zone.id.as_str())
                .collect::<Vec<_>>(),
            vec!["wing-left", "wing-right"]
        );
        for zone in &interface.contact_pads {
            assert_eq!(zone.points.len(), 4);
            assert!(
                zone.points.iter().all(|p| p.y > 1.0 && p.y < 4.0),
                "contacts sit on the wing bar"
            );
        }
    }

    #[test]
    fn invalid_parameters_are_rejected_and_report_no_interface() {
        for parameters in [
            json!({"profile": "tri-wing"}),
            json!({"width": 2.0}),
            json!({"protrusion": 1.0}),
            json!({"tip_radius": 9.0}),
            json!({"profile": "double-wing", "neck_width": 60.0}),
            json!({"profile": "double-wing", "wing_pad_length": 30.0}),
        ] {
            assert!(render(parameters.clone()).is_err(), "{parameters}");
            assert!(interfaces(parameters).is_empty());
        }
    }
}
