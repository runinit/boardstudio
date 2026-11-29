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
    let (x, y, dx, dy, width, bottom, height) = match name {
        "mcu_nice_nano" => (-0.127, 18.034, 0., 1., 10., 1.5, 4.5),
        "mcu_supermini_nrf52840" => (-0.127, 17.20, 0., 1., 10., 1.5, 4.5),
        // The shared ProMicro source supplies the board edge. Unlike its USB-C
        // callers it does not declare a standalone connector drawing.
        "mcu_promicro" => (0., 16.51, 0., 1., 9., 1.5, 4.5),
        "trrs_pj320a" => {
            let stagger = part.generator_flag(definition, "reversible", false)
                && !part.generator_flag(definition, "symmetric", false);
            (if stagger { 1.15 } else { 0. }, 2., 0., 1., 6.5, 0., 6.5)
        }
        "power_switch_smd_side" => (2.845, 0., 1., 0., 7., 0., 2.5),
        "reset_switch_smd_side" => (0., 2.75, 0., 1., 4., 0., 2.2),
        _ => return None,
    };
    Some(PortSpec {
        at: Vec2 { x, y },
        out: Vec2 { x: dx, y: dy },
        width,
        bottom,
        height,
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

pub(super) fn openings(
    document: &ProjectDoc,
    board: &Board,
    config: &MechanicalConfiguration,
    wall: &[Contour],
    floor: &mut f64,
    map: &mut KeepoutMap,
) -> Vec<CaseOpening> {
    let mut openings = Vec::new();
    if super::construction::uses_sheet_bottom(config)
        && !config.integrated_plate_frame
        && !config.middle_frame.unwrap_or(false)
    {
        return openings;
    }
    for part in document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id))
    {
        if config.disabled_auto_ports.contains(&part.id) {
            continue;
        }
        let Some(definition) = document
            .definitions
            .iter()
            .find(|def| def.id == part.definition_id)
        else {
            continue;
        };
        let Some(spec) = spec(part, definition) else {
            continue;
        };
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
        let reserved_reach = if config.mount == MechanicalMount::Gasket {
            MAX_REACH
        } else {
            reach
        };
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
            continue;
        }
        let points = rectangle(half_width, reach);
        let swept = rectangle(half_width, reserved_reach);
        let bounds = points_bounds(&swept);
        if map.entries().iter().any(|obstacle| {
            let same_layer = obstacle.z.map_or(
                obstacle.band == band || obstacle.band == Band::FullStack,
                |(lo, hi)| lo < top && hi > bottom,
            );
            same_layer
                && obstacle.owner != part.id
                && obstacle.kind != KeepoutKind::KeycapEnvelope
                && obstacle.overlaps(&swept, bounds)
        }) {
            continue;
        }
        // A connector mounted under the PCB may set the enclosure depth.
        // Keep the cut entirely above the structural bottom skin.
        *floor = floor.min(bottom);
        let min_floor =
            super::dfm::bottom_rules(config).map_or(0.8, |rules| rules.min_pocket_floor.0);
        let z =
            bottom.max(*floor - config.bottom_thickness + min_floor.max(config.bottom_thickness));
        if top <= z {
            continue;
        }
        openings.push(CaseOpening {
            points,
            z,
            height: top - z,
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

/// Fit previously reserved gasket ports to the shell that the supports produced.
/// The continuation was cleared in stage one, and the original anchor remains
/// the reach datum even when the gasket adds an exterior offset.
pub(super) fn fit_gasket_openings(bodies: &mut [CaseIR], automatic: &[CaseOpening]) {
    for body in bodies
        .iter_mut()
        .filter(|body| matches!(body.body.id.as_str(), "bottom" | "retainer"))
    {
        let Some(openings) = body.body.openings.as_mut() else {
            continue;
        };
        openings.retain_mut(|opening| {
            if !automatic.contains(opening) {
                return true;
            }
            let [start, end, other_end, other_start] = opening.points.as_mut_slice() else {
                return false;
            };
            let out = scale(sub(*end, *start), 1. / distance(*start, *end));
            let first = add(*start, scale(out, THROUGH_WALL));
            let last = add(*other_start, scale(out, THROUGH_WALL));
            let mid = scale(add(first, last), 0.5);
            let Some(reach) = wall_reach([first, mid, last], out, &body.contours) else {
                return false;
            };
            let through = scale(out, reach + THROUGH_WALL);
            *end = add(first, through);
            *other_end = add(last, through);
            true
        });
    }
}
