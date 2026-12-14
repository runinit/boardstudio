//! USB roof coordination for top windows (Wave 1 Lane B).
//!
//! Edge USB-C cable corridors cut side walls via `ports`; top windows bridge
//! solid roof stock over displays. When a display bridge would cover a swept
//! USB footprint the cable path blocks, so [`usb_footprints`] exposes the
//! swept USB XY + Z for the bridge to fail loudly (Wave 2 resolves the overlap
//! by moving hardware; never silently clip the connector).
//!
//! Stack seam: swept Z uses the existing `clearance::part_z_offset_mm` offset;
//! the coordinator swaps in `ResolvedPartMount` after merge.

use crate::mechanical::clearance::part_z_offset_mm;
use crate::mechanical::datums::port_vertical_travel;
use crate::mechanical::keepouts::{Band, component_band};
use crate::mechanical::ports::access as port_access;
use crate::model::*;
use std::collections::HashMap;

/// One swept USB footprint: `(part_id, xy, z_bottom, z_top)` in world space,
/// padded + traveled, extending `seating_offset_mm` outward from the receptacle
/// face so display bridges can test overlap.
pub fn usb_footprints(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> Vec<(String, Vec<Vec2>, f64, f64)> {
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == config.board_id)
    else {
        return Vec::new();
    };
    let definitions: HashMap<&str, &PartDefinition> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    let travel = port_vertical_travel(config, false);
    let pad = port_access::fit_pad(config.clearance, travel);
    let mut out = Vec::new();
    for part in document
        .parts
        .iter()
        .filter(|part| board.part_ids.contains(&part.id) && !part.is_visual_only())
    {
        let Some(definition) = definitions.get(part.definition_id.as_str()) else {
            continue;
        };
        let interfaces = if definition.port_interfaces.is_empty() {
            crate::mechanical::ports::registry_port_interfaces(part, definition)
        } else {
            definition.port_interfaces.clone()
        };
        let Ok(z_offset) = part_z_offset_mm(document, &config.board_id, part, &definitions) else {
            continue;
        };
        let evaluated = poses.evaluated_part(part);
        // One shared sweep with the board ports, including the underside sign
        // (back/reversed parts mirror below the PCB while travel stays world).
        let is_underside = component_band(&evaluated, definition) == Band::PcbBottom;
        let base_z = if is_underside {
            -config.pcb_thickness - z_offset
        } else {
            z_offset
        };
        for interface in &interfaces {
            let Some(cable) = port_access::effective_cable_access(interface, definition) else {
                continue;
            };
            if !interface.out.x.is_finite()
                || !interface.out.y.is_finite()
                || interface.out.x.hypot(interface.out.y) <= 1e-9
            {
                continue;
            }
            let (swept_width, bottom, top) = port_access::swept_aperture(
                interface.width,
                interface.z_bottom,
                interface.height,
                Some(cable),
                pad,
                travel,
                is_underside,
                base_z,
            );
            let world = |point: Vec2| {
                crate::geometry::part_to_world(point, &evaluated.pose, evaluated.side.clone())
            };
            let at = world(interface.at);
            let out_dir = {
                let tip = world(Vec2 {
                    x: interface.at.x + interface.out.x,
                    y: interface.at.y + interface.out.y,
                });
                Vec2 {
                    x: tip.x - at.x,
                    y: tip.y - at.y,
                }
            };
            let len = out_dir.x.hypot(out_dir.y);
            if !len.is_finite() || len <= 1e-9 {
                continue;
            }
            let out_unit = Vec2 {
                x: out_dir.x / len,
                y: out_dir.y / len,
            };
            let lateral = Vec2 {
                x: -out_unit.y,
                y: out_unit.x,
            };
            let half = swept_width / 2.0;
            // Footprint from 1 mm inside the face (receptacle body) to the
            // overmold shoulder so the bridge overlap test covers the boot entry.
            let inner = Vec2 {
                x: at.x - out_unit.x * 1.0,
                y: at.y - out_unit.y * 1.0,
            };
            let outer = Vec2 {
                x: at.x + out_unit.x * cable.seating_offset_mm,
                y: at.y + out_unit.y * cable.seating_offset_mm,
            };
            let footprint = vec![
                Vec2 {
                    x: inner.x - lateral.x * half,
                    y: inner.y - lateral.y * half,
                },
                Vec2 {
                    x: outer.x - lateral.x * half,
                    y: outer.y - lateral.y * half,
                },
                Vec2 {
                    x: outer.x + lateral.x * half,
                    y: outer.y + lateral.y * half,
                },
                Vec2 {
                    x: inner.x + lateral.x * half,
                    y: inner.y + lateral.y * half,
                },
            ];
            out.push((part.id.clone(), footprint, bottom, top));
        }
    }
    out
}

/// Whether a bridged roof `cover` ring overlaps a USB footprint in XY with Z
/// overlap against the roof band; returns the blocking USB part IDs.
pub fn bridge_usb_overlaps(
    cover: &[Vec<Vec2>],
    footprints: &[(String, Vec<Vec2>, f64, f64)],
    roof_lo: f64,
    roof_hi: f64,
) -> Vec<String> {
    let mut hits = Vec::new();
    for (part_id, footprint, usb_lo, usb_hi) in footprints {
        if *usb_hi <= roof_lo || *usb_lo >= roof_hi {
            continue;
        }
        if cover
            .iter()
            .any(|ring| crate::geometry2d::overlaps(ring, footprint))
            && !hits.iter().any(|hit: &String| hit == part_id)
        {
            hits.push(part_id.clone());
        }
    }
    hits
}
