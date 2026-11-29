//! Wall cuts for the supported edge-access footprint generators.

use super::keepouts::{Band, KeepoutKind, KeepoutMap, component_band};
use crate::geometry2d::{add, distance, points_bounds, scale, sub};
use crate::mechanical_checks::minimum_web;
use crate::model::*;
use boardstudio_contracts::polygon_contains;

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

struct PortSpec {
    label: &'static str,
    at: Vec2,
    out: Vec2,
    width: f64,
    bottom: f64,
    height: f64,
}

fn spec(part: &Part, definition: &PartDefinition) -> Option<PortSpec> {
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
        "trrs_pj320a" => {
            let stagger = part.generator_flag(definition, "reversible", false)
                && !part.generator_flag(definition, "symmetric", false);
            (
                "TRRS",
                if stagger { 1.15 } else { 0. },
                2.,
                0.,
                1.,
                6.5,
                0.,
                6.5,
            )
        }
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
    })
}

/// Supported access interfaces on this board, including disabled or currently
/// obstructed candidates so the user can control the same part across edits.
pub fn auto_port_candidates<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<Item = (&'a Part, &'static str)> + use<'a> {
    port_parts(document, board_id).map(|(part, _, spec)| (part, spec.label))
}

fn port_parts<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
) -> impl Iterator<Item = (&'a Part, &'a PartDefinition, PortSpec)> + use<'a> {
    let board = document.boards.iter().find(|board| board.id == board_id);
    document.parts.iter().filter_map(move |part| {
        if !board.is_some_and(|board| board.part_ids.contains(&part.id)) {
            return None;
        }
        let definition = document
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)?;
        Some((part, definition, spec(part, definition)?))
    })
}

fn ray_exit(at: Vec2, out: Vec2, ring: &Contour) -> Option<f64> {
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
            (reach > 0.0 && reach <= MAX_REACH && (0.0..=1.0).contains(&fraction)).then_some(reach)
        })
        .min_by(f64::total_cmp)
}

fn wall_reach(anchors: [Vec2; 3], out: Vec2, wall: &[Contour]) -> Option<f64> {
    let ring = wall.iter().find(|ring| {
        !ring.hole
            && anchors
                .iter()
                .all(|&point| polygon_contains(&ring.points, point))
    })?;
    anchors.into_iter().try_fold(0.0_f64, |max, anchor| {
        Some(max.max(ray_exit(anchor, out, ring)?))
    })
}

pub(super) struct AutoPort {
    part_id: String,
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
    for (part, definition, spec) in port_parts(document, &config.board_id) {
        if config.disabled_auto_ports.contains(&part.id) {
            continue;
        }
        let mut skip = |reason| findings.push(skipped(&part.id, reason));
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
        let pad = config.clearance.max(0.2);
        let half_width = spec.width / 2.0 + pad;
        // Check both jambs as well as the center, so an oblique cut actually
        // crosses the wall for its full width, even on a chamfered outline.
        let anchors = [-half_width, 0., half_width].map(|shift| add(at, scale(lateral, shift)));
        let Some(reach) = wall_reach(anchors, out, wall) else {
            skip("the connector cannot reach the perimeter wall within 18 mm.");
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
        let reserved_reach = if extends_wall { MAX_REACH } else { reach };
        let (bottom, top) = if band == Band::PcbBottom {
            let top = -config.pcb_thickness - spec.bottom + pad;
            (top - spec.height - 2.0 * pad, top)
        } else {
            (spec.bottom - pad, spec.bottom + spec.height + pad)
        };
        let wall_top = config.plate_to_pcb
            - if config.mount == MechanicalMount::Gasket {
                config.gasket_travel.unwrap_or(0.)
            } else {
                0.
            };
        if bottom >= wall_top {
            skip("the access opening is above the perimeter wall.");
            continue;
        }
        let points = rectangle(half_width, reach);
        let swept = rectangle(half_width, reserved_reach);
        let bounds = points_bounds(&swept);
        if map.entries().iter().any(|obstacle| {
            let same_layer = obstacle.z.map_or(
                obstacle.band == band
                    || obstacle.band == Band::FullStack
                    || (obstacle.band == Band::Plate && top > config.plate_to_pcb),
                |(lo, hi)| lo < top && hi > bottom,
            );
            same_layer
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
        openings.push(AutoPort {
            part_id: part.id.clone(),
            opening: CaseOpening {
                points,
                z,
                height: top - z,
            },
        });
        map.add(
            &part.id,
            KeepoutKind::PortAccessCorridor,
            Band::FullStack,
            rectangle(half_width + minimum_web(config), reserved_reach),
        );
    }
    openings
}

/// Fit reserved ports to walls extended by the gasket perimeter or CNC corner clearance.
pub(super) fn fit_openings(
    bodies: &mut [CaseIR],
    automatic: &[AutoPort],
    gasket: bool,
    findings: &mut Vec<Finding>,
) {
    let mut reported = std::collections::BTreeSet::new();
    for body in bodies.iter_mut().filter(|body| {
        body.body.cavity_corner_radius.is_some()
            || (gasket && matches!(body.body.id.as_str(), "bottom" | "top-case"))
    }) {
        let Some(openings) = body.body.openings.as_mut() else {
            continue;
        };
        openings.retain_mut(|opening| {
            let Some(port) = automatic.iter().find(|port| port.opening == *opening) else {
                return true;
            };
            let [start, end, other_end, other_start] = opening.points.as_mut_slice() else {
                return false;
            };
            let out = scale(sub(*end, *start), 1. / distance(*start, *end));
            let first = add(*start, scale(out, THROUGH_WALL));
            let last = add(*other_start, scale(out, THROUGH_WALL));
            let mid = scale(add(first, last), 0.5);
            let Some(reach) = wall_reach([first, mid, last], out, &body.contours) else {
                if reported.insert(&port.part_id) {
                    findings.push(skipped(
                        &port.part_id,
                        "the finished perimeter wall is beyond the 18 mm access reach.",
                    ));
                }
                return false;
            };
            let through = scale(out, reach + THROUGH_WALL);
            *end = add(first, through);
            *other_end = add(last, through);
            true
        });
    }
}
