//! Wall cuts for edge-access parts.
//!
//! Port geometry resolves from each definition's declarative `port_interfaces`
//! first, so custom and imported parts get automatic case openings without
//! hardcoded entries here; generator-backed definitions that predate the
//! metadata keep the legacy source table below. Openings that straddle the
//! parting seam of a multi-body enclosure split across the straddled bodies.

use super::compilers::{LegacyCutDedup, push_prism_cut};
use super::datums::{body_z_span, enclosure_wall_top};
use super::keepouts::{Band, KeepoutKind, KeepoutMap, component_band};
use crate::geometry2d::{add, distance, points_bounds, scale, sub};
use crate::mechanical_checks::minimum_web;
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use std::collections::HashMap;

const MAX_REACH: f64 = 18.0;
const THROUGH_WALL: f64 = 0.05;

fn source(definition: &PartDefinition) -> Option<&str> {
    definition
        .generator
        .as_ref()?
        .source
        .strip_prefix("ceoloide/")
}

pub(super) fn is_controller(definition: &PartDefinition) -> bool {
    matches!(
        source(definition),
        Some("mcu_nice_nano" | "mcu_promicro" | "mcu_supermini_nrf52840")
    )
}

struct PortSpec<'a> {
    label: &'a str,
    at: Vec2,
    out: Vec2,
    width: f64,
    bottom: f64,
    height: f64,
    corner_radius: f64,
    max_reach: f64,
}

/// Vertical sweep envelope applied to board-mounted edge ports (e.g. gasket
/// typing travel or future socket/stack tolerance).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PortVerticalSweep {
    pub(super) down: f64,
    pub(super) up: f64,
    pub(super) tolerance: f64,
}

impl PortVerticalSweep {
    pub(super) fn for_config(config: &MechanicalConfiguration) -> Self {
        match &config.architecture {
            Some(EnclosureArchitecture::Gasket {
                compression: Some(spec),
                ..
            }) => Self {
                down: spec.downward_travel_mm.max(0.0),
                up: spec.upward_travel_mm.max(0.0),
                tolerance: spec.tolerance_mm.max(0.0),
            },
            Some(EnclosureArchitecture::Gasket { .. }) => {
                let (down, up, tolerance) = super::datums::effective_gasket_travel(config);
                Self {
                    down,
                    up,
                    tolerance,
                }
            }
            None if config.mount == MechanicalMount::Gasket => {
                let (down, up, tolerance) = super::datums::effective_gasket_travel(config);
                Self {
                    down,
                    up,
                    tolerance,
                }
            }
            _ => Self::default(),
        }
    }

    pub(super) fn is_active(self) -> bool {
        self.down > 0.0 || self.up > 0.0 || self.tolerance > 0.0
    }
}

fn validate_interface(interface: &PortInterface) -> Result<Vec2, &'static str> {
    if ![
        interface.at.x,
        interface.at.y,
        interface.out.x,
        interface.out.y,
        interface.width,
        interface.z_bottom,
        interface.height,
        interface.corner_radius,
    ]
    .iter()
    .all(|v| v.is_finite())
        || interface.width <= 0.0
        || interface.height <= 0.0
        || interface.corner_radius < 0.0
        || interface
            .max_reach
            .is_some_and(|reach| !reach.is_finite() || reach <= 0.0)
    {
        return Err("the declared port interface has non-finite or non-positive dimensions.");
    }
    let len = interface.out.x.hypot(interface.out.y);
    if !len.is_finite() || len <= 1e-9 {
        return Err("the declared port interface has a zero-length outward direction.");
    }
    Ok(Vec2 {
        x: interface.out.x / len,
        y: interface.out.y / len,
    })
}

fn specs<'a>(
    part: &Part,
    definition: &'a PartDefinition,
) -> Vec<Result<PortSpec<'a>, &'static str>> {
    if !definition.port_interfaces.is_empty() {
        return definition
            .port_interfaces
            .iter()
            .map(|interface| {
                let out = validate_interface(interface)?;
                Ok(interface_spec(part, definition, interface, out))
            })
            .collect();
    }
    legacy_spec(part, definition).into_iter().map(Ok).collect()
}

#[cfg(test)]
fn spec<'a>(part: &Part, definition: &'a PartDefinition) -> Option<PortSpec<'a>> {
    specs(part, definition).into_iter().find_map(Result::ok)
}

/// A declared interface, with live generator flags applied and normalized `out`.
///
/// The catalogue computes `port_interfaces` at default parameters, but the
/// part's merged parameters can shift the physical connector: the staggered
/// reversible TRRS layout moves the barrel by half a pin pitch, so the live
/// flags win here exactly as they do in the footprint renderer.
fn interface_spec<'a>(
    part: &Part,
    definition: &PartDefinition,
    interface: &'a PortInterface,
    out: Vec2,
) -> PortSpec<'a> {
    let mut at = interface.at;
    if source(definition) == Some("trrs_pj320a") && interface.id == "trrs" {
        at.x = if trrs_stagger(part, definition) {
            1.15
        } else {
            0.0
        };
    }
    PortSpec {
        label: interface.label.as_str(),
        at,
        out,
        width: interface.width,
        bottom: interface.z_bottom,
        height: interface.height,
        corner_radius: interface.corner_radius,
        max_reach: interface.max_reach.unwrap_or(MAX_REACH),
    }
}

/// Whether the staggered reversible TRRS layout shifts the barrel center.
fn trrs_stagger(part: &Part, definition: &PartDefinition) -> bool {
    part.generator_flag(definition, "reversible", false)
        && !part.generator_flag(definition, "symmetric", false)
}

/// Legacy generator-source table for definitions that predate `port_interfaces`.
fn legacy_spec<'a>(part: &Part, definition: &'a PartDefinition) -> Option<PortSpec<'a>> {
    let name = source(definition)?;
    // Anchors follow the USB drawing edge, TRRS barrel, and actuator tips.
    // KiCad generator Y is inverted in BoardStudio's footprint coordinates.
    // Width and height include plug or fingertip access.
    let (label, x, y, dx, dy, width, bottom, height) = match name {
        "mcu_nice_nano" => ("USB-C", -0.127, 18.034, 0., 1., 10., 1.5, 4.5),
        "mcu_supermini_nrf52840" => ("USB-C", -0.127, 17.20, 0., 1., 10., 1.5, 4.5),
        // The shared ProMicro source supplies the board edge. Unlike its USB-C
        // callers it does not declare a standalone connector drawing.
        "mcu_promicro" => ("USB", 0., 16.51, 0., 1., 9., 1.5, 4.5),
        "trrs_pj320a" => (
            "TRRS",
            if trrs_stagger(part, definition) {
                1.15
            } else {
                0.
            },
            2.,
            0.,
            1.,
            6.5,
            0.,
            6.5,
        ),
        "power_switch_smd_side" => ("Power switch", 2.845, 0., 1., 0., 7., 0., 2.5),
        "reset_switch_smd_side" => ("Reset switch", 0., 2.75, 0., 1., 4., 0., 2.2),
        _ => return None,
    };
    Some(PortSpec {
        label,
        at: Vec2 { x, y },
        out: Vec2 { x: dx, y: dy },
        width,
        bottom,
        height,
        corner_radius: 0.0,
        max_reach: MAX_REACH,
    })
}

/// Supported access interfaces on this board, including disabled or currently
/// obstructed candidates so the user can control the same part across edits.
pub fn auto_port_candidates<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<Item = (&'a Part, &'a str)> + use<'a> {
    port_parts(document, board_id).filter_map(|(part, _, spec)| Some((part, spec.ok()?.label)))
}

/// Board parts whose socket standoff and vertical stacking the Case inspector
/// edits: socketed controllers, parts carrying top-face interfaces (displays,
/// top-actuated switches) and parts that already carry socket/stack mounting
/// so existing values stay editable.
pub fn part_mounting_candidates<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<Item = (&'a Part, &'a PartDefinition)> + use<'a> {
    let board = document.boards.iter().find(|board| board.id == board_id);
    document
        .parts
        .iter()
        .filter(move |part| {
            board.is_some_and(|board| board.part_ids.contains(&part.id))
                && !super::clearance::is_mirrored_part_id(&part.id)
        })
        .filter_map(|part| {
            let definition = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)?;
            (is_controller(definition)
                || !super::clearance::resolve_top_interfaces(part, definition).is_empty()
                || part.socket_kind().is_some()
                || part.stacked_on().is_some())
            .then_some((part, definition))
        })
}

fn port_parts<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<
    Item = (
        &'a Part,
        &'a PartDefinition,
        Result<PortSpec<'a>, &'static str>,
    ),
> + use<'a> {
    let board = document.boards.iter().find(|board| board.id == board_id);
    document.parts.iter().flat_map(move |part| {
        if !board.is_some_and(|board| board.part_ids.contains(&part.id)) {
            return Vec::new();
        }
        let Some(definition) = document
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)
        else {
            return Vec::new();
        };
        specs(part, definition)
            .into_iter()
            .map(move |spec| (part, definition, spec))
            .collect()
    })
}

fn ray_exit(at: Vec2, out: Vec2, ring: &Contour, max_reach: f64) -> Option<f64> {
    let cross = |a: Vec2, b: Vec2| a.x * b.y - a.y * b.x;
    ring.points
        .iter()
        .zip(ring.points.iter().cycle().skip(1))
        .filter_map(|(&start, &end)| {
            let edge = sub(end, start);
            let divisor = cross(out, edge);
            if divisor.abs() < 1e-9 {
                return None;
            }
            let relative = sub(start, at);
            let reach = cross(relative, edge) / divisor;
            let fraction = cross(relative, out) / divisor;
            (reach > 0.0 && reach <= max_reach && (0.0..=1.0).contains(&fraction)).then_some(reach)
        })
        .min_by(f64::total_cmp)
}

fn wall_reach(anchors: [Vec2; 3], out: Vec2, wall: &[Contour], max_reach: f64) -> Option<f64> {
    let ring = wall.iter().find(|ring| {
        !ring.hole
            && anchors
                .iter()
                .all(|&point| polygon_contains(&ring.points, point))
    })?;
    anchors.into_iter().try_fold(0.0_f64, |max, anchor| {
        Some(max.max(ray_exit(anchor, out, ring, max_reach)?))
    })
}

#[derive(Clone, Debug)]
pub(super) struct AutoPort {
    pub(super) part_id: String,
    pub(super) max_reach: f64,
    pub(super) corner_radius: f64,
    pub(super) opening: CaseOpening,
}

fn skipped(part_id: &str, reason: &str) -> Finding {
    super::gasket::case_finding(
        format!("mechanical:auto-port-skipped:{part_id}"),
        Severity::Warning,
        format!("Automatic port opening was skipped: {reason}"),
        vec![part_id.into()],
    )
}

fn unreachable_wall_message(max_reach: f64) -> String {
    if max_reach == MAX_REACH {
        "the connector cannot reach the perimeter wall within 18 mm.".into()
    } else {
        format!("the connector cannot reach the perimeter wall within {max_reach} mm.")
    }
}

fn finished_wall_message(max_reach: f64) -> String {
    if max_reach == MAX_REACH {
        "the finished perimeter wall is beyond the 18 mm access reach.".into()
    } else {
        format!("the finished perimeter wall is beyond the {max_reach} mm access reach.")
    }
}

pub(super) fn openings(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    wall: &[Contour],
    floor: &mut f64,
    map: &mut KeepoutMap,
    findings: &mut Vec<Finding>,
) -> Vec<AutoPort> {
    let mut openings = Vec::new();
    let open_sides = super::construction::uses_sheet_bottom(config)
        && !config.integrated_plate_frame
        && !config.middle_frame.unwrap_or(false);
    let extends_wall = config.mount == MechanicalMount::Gasket
        || ["bottom", "plate", "middle-frame"]
            .iter()
            .any(|id| super::dfm::cavity_corner_radius(config, id, 0.).is_some());
    let definitions: HashMap<_, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    for (part, definition, spec_result) in port_parts(document, &config.board_id) {
        if config.disabled_auto_ports.contains(&part.id) {
            continue;
        }
        // The part geometry pass reports invalid socket or stack specifications.
        let Ok(z_offset) =
            super::clearance::part_z_offset_mm(document, &config.board_id, part, &definitions)
        else {
            continue;
        };
        let mut skip = |reason| findings.push(skipped(&part.id, reason));
        let spec = match spec_result {
            Ok(spec) => spec,
            Err(reason) => {
                skip(reason);
                continue;
            }
        };
        if open_sides {
            skip("the sheet bottom has no perimeter wall.");
            continue;
        }
        let part = crate::matrix::layout::evaluated_part(document, part);
        let world = |point| crate::geometry::part_to_world(point, &part.pose, part.side.clone());
        let at = world(spec.at);
        let out = sub(world(add(spec.at, spec.out)), at);
        let lateral = Vec2 {
            x: -out.y,
            y: out.x,
        };
        let band = component_band(&part, definition);
        let sweep = PortVerticalSweep::for_config(config);
        let pad = if sweep.is_active() {
            config.clearance.max(0.50)
        } else {
            config.clearance.max(0.2)
        };
        let half_width = spec.width / 2.0 + pad;
        // Check both jambs as well as the center, so an oblique cut actually
        // crosses the wall for its full width, even on a chamfered outline.
        let anchors = [-half_width, 0., half_width].map(|shift| add(at, scale(lateral, shift)));
        let Some(reach) = wall_reach(anchors, out, wall, spec.max_reach) else {
            skip(&unreachable_wall_message(spec.max_reach));
            continue;
        };
        let rectangle = |half_width, reach| {
            let offset = scale(lateral, half_width);
            let start = sub(at, scale(out, THROUGH_WALL));
            let end = add(at, scale(out, reach + THROUGH_WALL));
            vec![
                sub(start, offset),
                sub(end, offset),
                add(end, offset),
                add(start, offset),
            ]
        };
        // Gasket walls are built after the support layout. Reserve the full
        // bounded continuation so a later lobe or tower cannot close the port.
        let reserved_reach = if extends_wall { spec.max_reach } else { reach };
        let offset_bottom = z_offset + spec.bottom;
        let (mut bottom, mut top) = if band == Band::PcbBottom {
            let top = -config.pcb_thickness - offset_bottom + pad;
            (top - spec.height - 2.0 * pad, top)
        } else {
            (offset_bottom - pad, offset_bottom + spec.height + pad)
        };
        if sweep.is_active() {
            bottom -= sweep.down + sweep.tolerance;
            top += sweep.up + sweep.tolerance;
        }
        let wall_top = enclosure_wall_top(config);
        if bottom >= wall_top {
            skip("the access opening is above the perimeter wall.");
            continue;
        }
        let points = rectangle(half_width, reach);
        let swept = rectangle(half_width, reserved_reach);
        let bounds = points_bounds(&swept);
        if map.entries().iter().any(|obstacle| {
            obstacle.intersects_z_range(bottom, top)
                && obstacle.owner != part.id
                && obstacle.kind != KeepoutKind::KeycapEnvelope
                && obstacle.overlaps(&swept, bounds)
        }) {
            skip("a switch or component obstructs the access path.");
            continue;
        }
        // A connector mounted under the PCB may set the enclosure depth.
        // Keep the cut entirely above the structural bottom skin.
        let candidate_floor = floor.min(bottom);
        let min_floor =
            super::dfm::bottom_rules(config).map_or(0.8, |rules| rules.min_pocket_floor.0);
        let z = bottom.max(
            candidate_floor - config.bottom_thickness + min_floor.max(config.bottom_thickness),
        );
        if top <= z {
            skip("the access opening would cut into the required floor thickness.");
            continue;
        }
        *floor = candidate_floor;
        let max_corner = ((top - z) / 2.0).min(half_width);
        openings.push(AutoPort {
            part_id: part.id.clone(),
            max_reach: spec.max_reach,
            corner_radius: spec.corner_radius.min(max_corner).max(0.0),
            opening: CaseOpening {
                points,
                z,
                height: top - z,
            },
        });
        map.add_with_z(
            &part.id,
            KeepoutKind::PortAccessCorridor,
            rectangle(half_width + minimum_web(config), reserved_reach),
            (z, top),
        );
    }
    openings
}

/// USB-C access interface for a modular daughterboard bay.
///
/// Unified C3/S1/C5 bays and custom bays share the interchangeable USB-C
/// insert envelope: a 12.0 x 6.5 mm opening with a 1.5 mm corner radius,
/// centered on the daughterboard's rear edge (+Y) at the bay offset. The
/// anchor sits flush with the bay mounting surface; the bay compiler offsets
/// it by the bay Z when it resolves the opening against the case walls.
// Wave 5C's attachment compiler is the first caller; unit tests pin it now.
pub(super) fn daughterboard_port_interface(spec: &DaughterboardSpec) -> PortInterface {
    // The USB-C connector envelope is identical across unified presets and
    // custom bays; the match keeps preset support explicit so a future preset
    // with measured stack differences lands here.
    match spec.preset {
        DaughterboardPreset::UnifiedC3
        | DaughterboardPreset::UnifiedS1
        | DaughterboardPreset::UnifiedC5
        | DaughterboardPreset::Custom => PortInterface {
            id: format!("{}:usb-c", spec.id),
            label: "USB-C".into(),
            at: Vec2 {
                x: spec.offset.x,
                y: spec.offset.y + spec.depth / 2.0,
            },
            out: Vec2 { x: 0.0, y: 1.0 },
            width: 12.0,
            z_bottom: 0.0,
            height: 6.5,
            corner_radius: 1.5,
            max_reach: None,
        },
    }
}

/// Extends a 4-point port opening polygon so its outer edge crosses `contours`
/// within `max_reach`. Returns `false` if the polygon is malformed or the wall
/// is unreachable within `max_reach`.
fn fit_port_to_contours(points: &mut [Vec2], contours: &[Contour], max_reach: f64) -> bool {
    let [start, end, other_end, other_start] = points else {
        return false;
    };
    let length = distance(*start, *end);
    if !length.is_finite() || length <= 1e-9 {
        return false;
    }
    let out = scale(sub(*end, *start), 1.0 / length);
    let first = add(*start, scale(out, THROUGH_WALL));
    let last = add(*other_start, scale(out, THROUGH_WALL));
    let mid = scale(add(first, last), 0.5);
    let Some(reach) = wall_reach([first, mid, last], out, contours, max_reach) else {
        return false;
    };
    let through = scale(out, reach + THROUGH_WALL);
    *end = add(first, through);
    *other_end = add(last, through);
    true
}

/// Walled enclosure bodies straddled by `port`, with their exact Z overlaps.
///
/// A body straddles the port when its role is `BottomCase`/`TopCase`/`MidLayer`,
/// the port's Z span overlaps the body's span, and the port corridor crosses
/// the body's outer wall within `max_reach`. Returns body indices with their
/// exact `[overlap_lo, overlap_hi]`.
fn straddled_bodies(
    bodies: &[CaseIR],
    port: &CaseOpening,
    max_reach: f64,
) -> Vec<(usize, f64, f64)> {
    let [start, end, _, other_start] = port.points.as_slice() else {
        return Vec::new();
    };
    let length = distance(*start, *end);
    if !length.is_finite()
        || length <= 1e-9
        || !port.z.is_finite()
        || !port.height.is_finite()
        || port.height <= 0.0
    {
        return Vec::new();
    }
    let out = scale(sub(*end, *start), 1.0 / length);
    let first = add(*start, scale(out, THROUGH_WALL));
    let last = add(*other_start, scale(out, THROUGH_WALL));
    let mid = scale(add(first, last), 0.5);
    let top = port.z + port.height;
    bodies
        .iter()
        .enumerate()
        .filter_map(|(index, body)| {
            if !matches!(
                body.body.role,
                Some(BodyRole::BottomCase | BodyRole::TopCase | BodyRole::MidLayer)
            ) {
                return None;
            }
            let (body_lo, body_hi) = body_z_span(body)?;
            let overlap_lo = port.z.max(body_lo);
            let overlap_hi = top.min(body_hi);
            if overlap_hi <= overlap_lo {
                return None;
            }
            wall_reach([first, mid, last], out, &body.contours, max_reach)?;
            Some((index, overlap_lo, overlap_hi))
        })
        .collect()
}

/// Split a port opening across every enclosure body its Z span straddles.
///
/// When a port's Z span crosses the parting seam between two or more walled
/// enclosure bodies, each straddled body receives its exact Z-clipped, wall-fitted
/// share tagged `FeatureSemantic::PortCutout` (replacing any pre-populated
/// unclipped copy of `port` on that body). With `insert`, each housing cutout
/// widens to the interchangeable insert pocket and the pre-allocated
/// `PortInsert` body is settled (see [`emit_port_insert`]).
/// Build an `ExactRing` for a 4-corner port prism, rounding its corners by
/// `corner_radius` when positive and geometrically valid.
fn rounded_opening_ring(points: &[Vec2], corner_radius: f64) -> ExactRing {
    if !corner_radius.is_finite() || corner_radius <= 1e-6 || points.len() != 4 {
        return ExactRing::from_polygon(points);
    }
    let edges: Vec<f64> = (0..4)
        .map(|i| distance(points[i], points[(i + 1) % 4]))
        .collect();
    let min_edge = edges.iter().copied().fold(f64::INFINITY, f64::min);
    let r = corner_radius.min(min_edge * 0.45);
    if r <= 1e-6 {
        return ExactRing::from_polygon(points);
    }
    let mut area2 = 0.0;
    for i in 0..4 {
        let a = points[i];
        let b = points[(i + 1) % 4];
        area2 += a.x * b.y - b.x * a.y;
    }
    let ccw = area2 >= 0.0;
    let mut segments = Vec::with_capacity(8);
    let mut start = None;
    for i in 0..4 {
        let prev = points[(i + 3) % 4];
        let curr = points[i];
        let next = points[(i + 1) % 4];
        let d_in = distance(prev, curr);
        let d_out = distance(curr, next);
        if d_in <= 1e-9 || d_out <= 1e-9 {
            return ExactRing::from_polygon(points);
        }
        let u_in = scale(sub(prev, curr), 1.0 / d_in);
        let u_out = scale(sub(next, curr), 1.0 / d_out);
        let p_in = add(curr, scale(u_in, r));
        let p_out = add(curr, scale(u_out, r));
        let center = add(p_in, scale(u_out, r));
        if start.is_none() {
            start = Some(p_in);
        } else {
            segments.push(RingSegment::Line { end: p_in });
        }
        segments.push(RingSegment::Arc {
            end: p_out,
            center,
            ccw,
        });
    }
    let Some(start) = start else {
        return ExactRing::from_polygon(points);
    };
    segments.push(RingSegment::Line { end: start });
    ExactRing { start, segments }
}

#[cfg(test)]
pub(super) fn split_port_across_bodies(
    bodies: &mut [CaseIR],
    port: &CaseOpening,
    max_reach: f64,
    insert: Option<&PortInsertSpec>,
    diagnostics: &mut Vec<Finding>,
) {
    split_port_across_bodies_with_radius(bodies, port, max_reach, 0.0, insert, diagnostics);
}

fn split_port_across_bodies_with_radius(
    bodies: &mut [CaseIR],
    port: &CaseOpening,
    max_reach: f64,
    corner_radius: f64,
    insert: Option<&PortInsertSpec>,
    diagnostics: &mut Vec<Finding>,
) {
    let straddled = straddled_bodies(bodies, port, max_reach);
    if straddled.len() < 2 {
        return;
    }
    let mut fitted_reference: Option<CaseOpening> = None;
    for &(index, overlap_lo, overlap_hi) in &straddled {
        let mut opening = CaseOpening {
            points: port.points.clone(),
            z: overlap_lo,
            height: overlap_hi - overlap_lo,
        };
        fit_port_to_contours(&mut opening.points, &bodies[index].contours, max_reach);
        if fitted_reference.is_none() {
            fitted_reference = Some(CaseOpening {
                points: opening.points.clone(),
                z: port.z,
                height: port.height,
            });
        }
        if let Some(insert) = insert.filter(|insert| valid_insert(insert)) {
            widen_to_pocket(&mut opening, insert);
        }
        push_prism_cut(
            &mut bodies[index].body,
            "port",
            rounded_opening_ring(&opening.points, corner_radius),
            opening,
            Some(FeatureSemantic::PortCutout),
            Some(FeatureSemantic::PortCutout),
            LegacyCutDedup::ReplaceOriginal(port),
        );
    }
    if let Some(insert) = insert {
        let insert_ref = fitted_reference.as_ref().unwrap_or(port);
        emit_port_insert(bodies, &straddled, insert_ref, insert, diagnostics);
    }
}

/// Whether an insert spec carries usable pocket dimensions.
fn valid_insert(insert: &PortInsertSpec) -> bool {
    [insert.width, insert.height, insert.depth]
        .iter()
        .all(|&side| side.is_finite() && side > 0.0)
}

/// Widen a housing cutout laterally to fit the interchangeable insert pocket,
/// keeping the port centerline. The Z span stays the body's exact overlap:
/// the insert plug itself crosses the parting seam.
fn widen_to_pocket(opening: &mut CaseOpening, insert: &PortInsertSpec) {
    let [start, end, other_end, other_start] = opening.points.as_mut_slice() else {
        return;
    };
    let inner = scale(add(*start, *other_start), 0.5);
    let outer = scale(add(*end, *other_end), 0.5);
    let half = distance(*start, inner);
    let want = insert.width / 2.0;
    if !half.is_finite() || half <= 1e-9 || want <= half {
        return;
    }
    let grow = want / half;
    *start = add(inner, scale(sub(*start, inner), grow));
    *other_start = add(inner, scale(sub(*other_start, inner), grow));
    *end = add(outer, scale(sub(*end, outer), grow));
    *other_end = add(outer, scale(sub(*other_end, outer), grow));
}

/// `vector` as a unit vector, or `fallback` when it is degenerate.
fn unit_or(vector: Vec2, fallback: Vec2) -> Vec2 {
    let length = distance(Vec2 { x: 0.0, y: 0.0 }, vector);
    if length.is_finite() && length > 1e-9 {
        scale(vector, 1.0 / length)
    } else {
        fallback
    }
}

/// Settle the interchangeable insert plug into its pre-allocated body.
///
/// The attachment compiler allocates the `PortInsert` body shell (identity,
/// kind, process); the split works over a fixed body slice, so the solver
/// only settles the plug footprint and Z span here. The plug fills the full
/// port span so it crosses the parting seam with the pocket.
fn emit_port_insert(
    bodies: &mut [CaseIR],
    straddled: &[(usize, f64, f64)],
    port: &CaseOpening,
    insert: &PortInsertSpec,
    diagnostics: &mut Vec<Finding>,
) {
    let targets: Vec<String> = straddled
        .iter()
        .map(|&(index, _, _)| bodies[index].body.id.clone())
        .collect();
    if !valid_insert(insert) {
        diagnostics.push(super::gasket::case_finding(
            format!("mechanical:port-insert-invalid:{}", insert.id),
            Severity::Warning,
            format!(
                "Port insert {} has invalid dimensions; the housing pockets keep the exact port width.",
                insert.id
            ),
            targets,
        ));
        return;
    }
    if insert.height > port.height {
        diagnostics.push(super::gasket::case_finding(
            format!("mechanical:port-insert-misfit:{}", insert.id),
            Severity::Warning,
            format!(
                "Port insert {} is {} mm tall but the port cutout is only {} mm tall.",
                insert.id, insert.height, port.height
            ),
            targets.clone(),
        ));
    }
    let prefixed = format!("port-insert:{}", insert.id);
    let Some(slot) = bodies.iter_mut().find(|body| {
        body.body.role == Some(BodyRole::PortInsert)
            && (body.body.id == insert.id || body.body.id == prefixed)
    }) else {
        diagnostics.push(super::gasket::case_finding(
            format!("mechanical:port-insert-missing:{}", insert.id),
            Severity::Warning,
            format!(
                "Port insert {} has no allocated insert body; the housing pockets were cut without the insert solid.",
                insert.id
            ),
            targets,
        ));
        return;
    };
    let [start, end, other_end, other_start] = port.points.as_slice() else {
        return;
    };
    let lateral = unit_or(sub(*other_start, *start), Vec2 { x: 1.0, y: 0.0 });
    let outward = unit_or(sub(*end, *start), Vec2 { x: 0.0, y: 1.0 });
    let half_width = scale(lateral, insert.width / 2.0);
    let half_depth = scale(outward, insert.depth / 2.0);
    // `end` and `other_end` extend `THROUGH_WALL` past the outer wall face;
    // anchor the insert flush with that outer face, extending `depth` inward.
    let outer_face = sub(
        scale(add(*end, *other_end), 0.5),
        scale(outward, THROUGH_WALL),
    );
    let center = sub(outer_face, half_depth);
    slot.contours = vec![Contour {
        points: vec![
            sub(sub(center, half_width), half_depth),
            add(sub(center, half_depth), half_width),
            add(add(center, half_width), half_depth),
            sub(add(center, half_depth), half_width),
        ],
        hole: false,
    }];
    slot.body.z = Some(port.z + (port.height - insert.height) / 2.0);
    slot.body.thickness = insert.height;
}

/// Apply attachment-emitted ports (such as a daughterboard USB-C corridor) across
/// single-body OR multi-body housings (including gasket mode, where `fit_openings`
/// skips re-splitting regular board ports), warning if no enclosure wall matches (H3).
pub(super) fn apply_extra_ports(
    bodies: &mut [CaseIR],
    extra_ports: &[AutoPort],
    port_inserts: &[PortInsertSpec],
    gasket: bool,
    findings: &mut Vec<Finding>,
) {
    for port in extra_ports {
        let straddled = straddled_bodies(bodies, &port.opening, port.max_reach);
        if straddled.is_empty() {
            findings.push(skipped(
                &port.part_id,
                &finished_wall_message(port.max_reach),
            ));
            continue;
        }
        if straddled.len() >= 2 {
            // Non-gasket multi-body ports were already split in `fit_openings`;
            // gasket mode skips that loop, so split attachment ports explicitly here.
            if gasket {
                let insert = port_inserts
                    .iter()
                    .find(|spec| spec.port_id == port.part_id);
                split_port_across_bodies_with_radius(
                    bodies,
                    &port.opening,
                    port.max_reach,
                    port.corner_radius,
                    insert,
                    findings,
                );
            }
            continue;
        }
        let (index, overlap_lo, overlap_hi) = straddled[0];
        let mut opening = CaseOpening {
            points: port.opening.points.clone(),
            z: overlap_lo,
            height: overlap_hi - overlap_lo,
        };
        fit_port_to_contours(&mut opening.points, &bodies[index].contours, port.max_reach);
        push_prism_cut(
            &mut bodies[index].body,
            "port",
            rounded_opening_ring(&opening.points, port.corner_radius),
            opening,
            Some(FeatureSemantic::PortCutout),
            Some(FeatureSemantic::PortCutout),
            LegacyCutDedup::SkipIfPresent,
        );
    }
}

/// Fit reserved ports to walls extended by the gasket perimeter or CNC corner
/// clearance, then split any seam-straddling ports across their walled bodies.
pub(super) fn fit_openings(
    bodies: &mut [CaseIR],
    automatic: &[AutoPort],
    port_inserts: &[PortInsertSpec],
    gasket: bool,
    findings: &mut Vec<Finding>,
) {
    let mut reported = std::collections::BTreeSet::new();
    let mut fitted: Vec<CaseOpening> = automatic.iter().map(|port| port.opening.clone()).collect();
    for body in bodies.iter_mut().filter(|body| {
        body.body.cavity_corner_radius.is_some()
            || (gasket && matches!(body.body.id.as_str(), "bottom" | "top-case"))
    }) {
        let Some(openings) = body.body.openings.as_mut() else {
            continue;
        };
        openings.retain_mut(|opening| {
            let Some(port_index) = automatic.iter().position(|port| port.opening == *opening)
            else {
                return true;
            };
            let port = &automatic[port_index];
            if !fit_port_to_contours(&mut opening.points, &body.contours, port.max_reach) {
                if reported.insert(&port.part_id) {
                    findings.push(skipped(
                        &port.part_id,
                        &finished_wall_message(port.max_reach),
                    ));
                }
                return false;
            }
            fitted[port_index] = opening.clone();
            true
        });
    }
    if !gasket {
        for (port, current) in automatic.iter().zip(&fitted) {
            let insert = port_inserts
                .iter()
                .find(|spec| spec.port_id == port.part_id);
            split_port_across_bodies_with_radius(
                bodies,
                current,
                port.max_reach,
                port.corner_radius,
                insert,
                findings,
            );
        }
    }
}

#[cfg(test)]
mod tests;
