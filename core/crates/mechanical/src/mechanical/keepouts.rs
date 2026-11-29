//! Board-space occupancy shared by the automatic case placement stages.

use super::{
    effective_family, is_switch_position, part_geometry::battery_keepout, transform_part_points,
};
use crate::geometry2d::{centered_rect, overlaps, points_bounds, rect_corners};
use crate::model::*;
use boardstudio_contracts::polygon_contains;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Band {
    Plate,
    PcbTop,
    PcbBottom,
    FullStack,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum KeepoutKind {
    SwitchCutout,
    SwitchHousing,
    HotswapSocket,
    KeycapEnvelope,
    Stabilizer,
    ComponentBody,
    ModuleVolume,
    BatteryAndCable,
    PortAccessCorridor,
    ExistingHardware,
}

pub(super) struct Keepout {
    pub(super) owner: String,
    pub(super) kind: KeepoutKind,
    pub(super) band: Band,
    pub(super) points: Vec<Vec2>,
    pub(super) z: Option<(f64, f64)>,
    bounds: (Vec2, Vec2),
    circle: Option<(Vec2, f64)>,
}

#[derive(Default)]
pub(super) struct KeepoutMap {
    entries: Vec<Keepout>,
    controllers: Vec<Vec2>,
}

impl KeepoutMap {
    pub(super) fn entries(&self) -> &[Keepout] {
        &self.entries
    }

    pub(super) fn closest_controller(&self, at: Vec2) -> Option<Vec2> {
        use crate::geometry2d::distance;
        self.controllers
            .iter()
            .copied()
            .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)))
    }

    pub(super) fn add(&mut self, owner: &str, kind: KeepoutKind, band: Band, points: Vec<Vec2>) {
        if crate::geometry2d::is_finite_polygon(&points) {
            self.entries.push(Keepout {
                owner: owner.into(),
                kind,
                band,
                bounds: points_bounds(&points),
                points,
                z: None,
                circle: None,
            });
        }
    }

    pub(super) fn add_with_z(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        band: Band,
        points: Vec<Vec2>,
        z: (f64, f64),
    ) {
        let previous = self.entries.len();
        self.add(owner, kind, band, points);
        if let Some(entry) = self.entries.get_mut(previous) {
            entry.z = Some(z);
        }
    }

    pub(super) fn add_volume(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        volume: &CaseOpening,
        config: &MechanicalConfiguration,
    ) {
        let top = volume.z + volume.height;
        let band = if top <= -config.pcb_thickness {
            Band::PcbBottom
        } else if volume.z >= config.plate_to_pcb {
            Band::Plate
        } else if volume.z >= 0.0 && top <= config.plate_to_pcb {
            Band::PcbTop
        } else {
            Band::FullStack
        };
        self.add_with_z(owner, kind, band, volume.points.clone(), (volume.z, top));
    }

    pub(super) fn add_mount(&mut self, mount: &Mount) {
        let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
        if !radius.is_finite() || radius <= 0.0 {
            return;
        }
        let previous = self.entries.len();
        self.add(
            &mount.id,
            KeepoutKind::ExistingHardware,
            Band::FullStack,
            crate::geometry2d::regular_polygon(mount.at, radius, radius, 32, true),
        );
        if let Some(entry) = self.entries.get_mut(previous) {
            entry.circle = Some((mount.at, radius));
        }
    }

    pub(super) fn add_battery(&mut self, battery: &MechanicalBattery, clearance: f64) {
        self.add(
            "battery",
            KeepoutKind::BatteryAndCable,
            Band::PcbBottom,
            battery_keepout(battery, clearance),
        );
    }

    pub(super) fn from_configuration(config: &MechanicalConfiguration) -> Self {
        let mut map = Self::default();
        for mount in config
            .mounts
            .iter()
            .chain(config.closure_mounts.iter().flatten())
        {
            map.add_mount(mount);
        }
        for opening in config.openings.iter().flatten() {
            map.add_volume(
                &opening.id,
                KeepoutKind::PortAccessCorridor,
                &opening.as_case_opening(),
                config,
            );
        }
        if let Some(battery) = &config.battery
            && [
                battery.at.x,
                battery.at.y,
                battery.cable_exit.x,
                battery.cable_exit.y,
                battery.size.x,
                battery.size.y,
            ]
            .iter()
            .all(|value| value.is_finite())
        {
            map.add_battery(battery, config.clearance);
        }
        map
    }
}

impl Keepout {
    pub(super) fn overlaps(&self, points: &[Vec2], (min, max): (Vec2, Vec2)) -> bool {
        let (lo, hi) = self.bounds;
        if lo.x > max.x || hi.x < min.x || lo.y > max.y || hi.y < min.y {
            return false;
        }
        if let Some((at, radius)) = self.circle {
            return polygon_contains(points, at) || edge_distance(points, at) < radius;
        }
        overlaps(points, &self.points)
    }

    pub(super) fn clears_circle(&self, at: Vec2, radius: f64) -> bool {
        let (min, max) = self.bounds;
        if at.x < min.x - radius
            || at.x > max.x + radius
            || at.y < min.y - radius
            || at.y > max.y + radius
        {
            return true;
        }
        if let Some((center, other)) = self.circle {
            return crate::geometry2d::distance(center, at) >= other + radius;
        }
        !polygon_contains(&self.points, at) && edge_distance(&self.points, at) >= radius
    }
}

pub(super) fn edge_distance(points: &[Vec2], at: Vec2) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&from, &to)| crate::geometry2d::point_segment_distance(at, from, to))
        .fold(f64::INFINITY, f64::min)
}

pub(super) fn component_band(part: &Part, definition: &PartDefinition) -> Band {
    let controller = super::ports::is_controller(definition);
    if (part.side == Side::Back)
        ^ (controller && part.generator_flag(definition, "reverse_mount", false))
    {
        Band::PcbBottom
    } else {
        Band::PcbTop
    }
}

pub(super) fn add_part(
    map: &mut KeepoutMap,
    config: &MechanicalConfiguration,
    part: &Part,
    definition: &PartDefinition,
) {
    if super::ports::is_controller(definition) {
        map.controllers.push(part.pose.at);
    }
    if is_switch_position(part, definition) {
        let family = effective_family(config, part, definition);
        let choc = matches!(
            family,
            Some(MechanicalSwitchFamily::ChocV1 | MechanicalSwitchFamily::ChocV2)
        );
        let size = if choc { 15.0 } else { 15.6 };
        let (housing_band, housing_z) = if part.side == Side::Front {
            (Band::Plate, (0.0, config.plate_to_pcb + 6.0))
        } else {
            (
                Band::PcbBottom,
                (
                    -config.pcb_thickness - config.plate_to_pcb - 6.0,
                    -config.pcb_thickness,
                ),
            )
        };
        map.add_with_z(
            &part.id,
            KeepoutKind::SwitchHousing,
            housing_band,
            transform_part_points(part, &centered_rect(Vec2 { x: size, y: size })),
            housing_z,
        );
        let mut add = |kind, band, points: &[Vec2]| {
            map.add(&part.id, kind, band, transform_part_points(part, points));
        };
        if let Some(size) = part.keycap.or(definition.keycap) {
            add(
                KeepoutKind::KeycapEnvelope,
                Band::Plate,
                &centered_rect(size),
            );
        }
        let mx = family == Some(MechanicalSwitchFamily::Mx);
        let underside = if part.side == Side::Front {
            Band::PcbBottom
        } else {
            Band::PcbTop
        };
        if (choc || mx)
            && definition.generator.is_some()
            && part.generator_flag(definition, "hotswap", true)
        {
            // Conservative socket housing across the two staggered contacts. The
            // socket is opposite the switch face, including on a flipped half.
            let pad = |name| {
                part.generator_parameter(definition, name)
                    .and_then(serde_json::Value::as_f64)
                    .filter(|width| width.is_finite() && *width > 0.)
                    .unwrap_or(2.6)
            };
            let (left, right, tip) = if choc {
                (
                    -(9.825_f64.max(7.225 + pad("outer_pad_width_front"))),
                    7.,
                    8.45,
                )
            } else {
                (-7.42, 5.81 + pad("outer_pad_width_front") + 0.25, 7.)
            };
            add(
                KeepoutKind::HotswapSocket,
                underside,
                &rect_corners(Vec2 { x: left, y: 0.25 }, Vec2 { x: right, y: tip }),
            );
            if part.generator_flag(definition, "reversible", false) {
                let other_edge = if choc {
                    7.225 + pad("outer_pad_width_back")
                } else {
                    5.81 + pad("outer_pad_width_back") + 0.25
                };
                add(
                    KeepoutKind::HotswapSocket,
                    if part.side == Side::Front {
                        Band::PcbTop
                    } else {
                        Band::PcbBottom
                    },
                    &rect_corners(
                        Vec2 {
                            x: -right.abs().max(other_edge),
                            y: 0.25,
                        },
                        Vec2 { x: -left, y: tip },
                    ),
                );
            }
        } else {
            // Soldered switches expose through-hole pins and center bosses on the
            // opposite PCB face, so battery routing must clear their pin span.
            add(
                KeepoutKind::ComponentBody,
                underside,
                &centered_rect(Vec2 { x: 11.0, y: 11.0 }),
            );
        }
    } else {
        let mut add = |kind, band, points: &[Vec2]| {
            map.add(&part.id, kind, band, transform_part_points(part, points));
        };
        let courtyard = definition.effective_courtyard(part.keycap);
        let kind = if definition
            .kicad_source
            .as_ref()
            .is_some_and(|source| source.source.contains("(footprint \"STAB_MX_"))
        {
            KeepoutKind::Stabilizer
        } else if definition.kind == PartKind::Utility {
            KeepoutKind::ExistingHardware
        } else {
            KeepoutKind::ComponentBody
        };
        let band = if kind == KeepoutKind::ComponentBody {
            component_band(part, definition)
        } else {
            Band::FullStack
        };
        add(kind, band, &courtyard.points);
    }
}
