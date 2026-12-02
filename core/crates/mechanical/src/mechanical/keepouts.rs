//! Board-space occupancy shared by the automatic case placement stages.

use super::{
    datums::EnclosureDatums, effective_family, is_switch_position, part_geometry::battery_keepout,
    transform_part_points,
};
use crate::geometry2d::{centered_rect, overlaps, points_bounds, rect_corners};
use crate::model::*;
use boardstudio_contracts::polygon_contains;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Band {
    PcbTop,
    PcbBottom,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum KeepoutKind {
    SwitchCutout,
    SwitchHousing,
    HotswapSocket,
    SwitchPin,
    KeycapEnvelope,
    Stabilizer,
    ComponentBody,
    ModuleVolume,
    BatteryAndCable,
    PortAccessCorridor,
    ExistingHardware,
}

impl KeepoutKind {
    /// Shallow switch underside features (hotswap sockets and trimmed switch
    /// leads) that a deeper battery cavity can stack cleanly underneath.
    pub(super) fn is_switch_underside(self) -> bool {
        matches!(self, Self::HotswapSocket | Self::SwitchPin)
    }
}

pub(crate) struct Keepout {
    pub(crate) owner: String,
    pub(crate) kind: KeepoutKind,
    pub(crate) points: Vec<Vec2>,
    pub(crate) z_range: (f64, f64),
    pub(crate) bounds: (Vec2, Vec2),
    pub(crate) circle: Option<(Vec2, f64)>,
    /// Reserved from a footprint courtyard alone (XY only, full cavity band on
    /// the mounted face). Live evaluation treats a clearance shortfall against
    /// such an entry as amber; red requires footprint overlap (plan §6.2).
    pub(crate) courtyard_only: bool,
}

pub(crate) struct KeepoutMap {
    entries: Vec<Keepout>,
    controllers: Vec<Vec2>,
    datums: EnclosureDatums,
    stack_range: (f64, f64),
    suspension_top: f64,
}

impl KeepoutMap {
    pub(crate) fn entries(&self) -> &[Keepout] {
        &self.entries
    }

    pub(crate) fn stack_range(&self) -> (f64, f64) {
        self.stack_range
    }

    pub(crate) fn suspension_top(&self) -> f64 {
        self.suspension_top
    }

    pub(crate) fn plate_bottom(&self) -> f64 {
        self.datums.plate_bottom
    }

    pub(super) fn closest_controller(&self, at: Vec2) -> Option<Vec2> {
        use crate::geometry2d::distance;
        self.controllers
            .iter()
            .copied()
            .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)))
    }

    /// The Z span used by legacy through-stack fasteners.
    pub(super) fn occupied_range(&self) -> (f64, f64) {
        self.entries
            .iter()
            .fold(self.stack_range, |(lo, hi), entry| {
                (lo.min(entry.z_range.0), hi.max(entry.z_range.1))
            })
    }

    pub(super) fn pcb_bottom(&self) -> f64 {
        self.datums.pcb_bottom
    }

    pub(super) fn clear_circle_in_z_range(
        &self,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        ignore_kinds: &[KeepoutKind],
    ) -> bool {
        self.entries.iter().all(|entry| {
            !entry.intersects_z_range(z_min, z_max)
                || ignore_kinds.contains(&entry.kind)
                || entry.clears_circle(at, radius)
        })
    }

    pub(super) fn overlaps_in_z_range(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_min: f64,
        z_max: f64,
    ) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.intersects_z_range(z_min, z_max) && entry.overlaps(points, bounds))
    }

    /// Highest Z at which a battery covering `points` can sit without hitting
    /// switch underside features (hotswap sockets or trimmed through-hole
    /// leads). Returns `pcb_bottom` when clear so thin cells keep the case
    /// shallow; drops below overlapping switch sockets/pins with `clearance`
    /// vertical air gap so larger packs sit in a deeper cavity beneath them.
    pub(super) fn battery_ceiling_z(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        clearance: f64,
    ) -> f64 {
        let pcb_bottom = self.datums.pcb_bottom;
        let lowest_switch = self
            .entries
            .iter()
            .filter(|entry| {
                entry.kind.is_switch_underside()
                    && entry.z_range.0 < pcb_bottom - 1e-6
                    && entry.overlaps(points, bounds)
            })
            .map(|entry| entry.z_range.0)
            .reduce(f64::min);
        match lowest_switch {
            Some(z) => z - clearance.max(0.0),
            None => pcb_bottom,
        }
    }

    pub(super) fn add_with_z(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        points: Vec<Vec2>,
        z_range: (f64, f64),
    ) {
        self.insert(owner, kind, points, z_range, None, false);
    }

    fn add_courtyard_with_z(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        points: Vec<Vec2>,
        z_range: (f64, f64),
    ) {
        self.insert(owner, kind, points, z_range, None, true);
    }

    fn insert(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        points: Vec<Vec2>,
        z_range: (f64, f64),
        circle: Option<(Vec2, f64)>,
        courtyard_only: bool,
    ) {
        let (lo, hi) = z_range;
        if lo.is_finite()
            && hi.is_finite()
            && lo < hi
            && crate::geometry2d::is_finite_polygon(&points)
        {
            self.entries.push(Keepout {
                owner: owner.into(),
                kind,
                bounds: points_bounds(&points),
                points,
                z_range,
                circle,
                courtyard_only,
            });
        }
    }

    pub(super) fn add_volume(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        volume: &CaseOpening,
        _config: &MechanicalConfiguration,
    ) {
        self.add_with_z(
            owner,
            kind,
            volume.points.clone(),
            (volume.z, volume.z + volume.height),
        );
    }

    pub(super) fn add_mount(&mut self, mount: &Mount) {
        let top = if mount
            .id
            .starts_with(super::placement::MOUNT_PROPOSAL_PREFIX)
        {
            self.datums.plate_bottom
        } else {
            self.suspension_top
        };
        self.add_mount_below(mount, top);
    }

    fn add_mount_below(&mut self, mount: &Mount, top: f64) {
        let Some(radius) = mount_radius(mount) else {
            return;
        };
        let z_range = mount_z_band(mount, top, self.stack_range);
        self.insert(
            &mount.id,
            KeepoutKind::ExistingHardware,
            crate::geometry2d::regular_polygon(mount.at, radius, radius, 32, true),
            z_range,
            Some((mount.at, radius)),
            false,
        );
    }

    pub(super) fn add_battery(&mut self, battery: &MechanicalBattery, clearance: f64) {
        let points = battery_keepout(battery, clearance);
        let bounds = points_bounds(&points);
        let top = self.battery_ceiling_z(&points, bounds, clearance);
        self.add_with_z(
            "battery",
            KeepoutKind::BatteryAndCable,
            points,
            (top - battery.size.z, top),
        );
    }

    /// Refreshes any pre-registered battery keepout to its settled vertical
    /// band `(z_min, z_max)` after switch underside keepouts are collected.
    pub(super) fn set_battery_z_range(&mut self, z_min: f64, z_max: f64) {
        if !z_min.is_finite() || !z_max.is_finite() || z_min >= z_max {
            return;
        }
        for entry in &mut self.entries {
            if entry.kind == KeepoutKind::BatteryAndCable {
                entry.z_range = (z_min, z_max);
            }
        }
    }

    pub(crate) fn from_configuration(config: &MechanicalConfiguration) -> Self {
        let battery_height = config
            .battery
            .as_ref()
            .map_or(config.battery_height, |battery| battery.size.z);
        let datums = EnclosureDatums::solve(config, -config.pcb_thickness, battery_height);
        let stack_range = (datums.bottom_z, datums.enclosure_top_for_config(config));
        let suspension_top = if match &config.architecture {
            Some(architecture) => matches!(architecture, EnclosureArchitecture::Tray),
            None => config.mount == MechanicalMount::Tray,
        } {
            datums.pcb_bottom
        } else {
            datums.plate_bottom
        };
        let mut map = Self {
            entries: Vec::new(),
            controllers: Vec::new(),
            datums,
            stack_range,
            suspension_top,
        };
        for mount in &config.mounts {
            map.add_mount_below(mount, suspension_top);
        }
        for mount in config.closure_mounts.iter().flatten() {
            map.add_mount_below(mount, map.datums.plate_bottom);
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

/// Mount boss/hole radius shared by keepout insertion, placement, and the
/// live interference evaluator.
pub(crate) fn mount_radius(mount: &Mount) -> Option<f64> {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
    (radius.is_finite() && radius > 0.0).then_some(radius)
}

/// Z span of a mount below its suspension/closure `top`, matching
/// `KeepoutMap::add_mount_below`.
pub(crate) fn mount_z_band(mount: &Mount, top: f64, stack_range: (f64, f64)) -> (f64, f64) {
    match (&mount.kind, mount.height) {
        (MountKind::Boss, Some(height)) if height.is_finite() && height > 0.0 => {
            (top - height, top)
        }
        _ => stack_range,
    }
}

/// The exact keepout-build sequence of the compiler's placement stage,
/// shared with `live_interference::build_live_snapshot` so the live
/// evaluator can never drift from the compiler (plan §3.2).
pub(crate) fn build_keepouts(
    resolver: &mut super::MechanicalResolver<'_>,
    board: &Board,
    contours: &[Contour],
    frame_contours: &[Contour],
) -> super::PlacementGeometry {
    let pcb_bottom = -resolver.config.pcb_thickness;
    let bottom_foam_z = pcb_bottom - resolver.config.bottom_foam_thickness;
    let mut keepouts = KeepoutMap::from_configuration(resolver.config);
    let mut geometry =
        super::part_geometry::collect_part_geometry(resolver, board, contours, &mut keepouts);
    let component_volumes = &mut geometry.component_volumes;
    let profile_openings = &mut geometry.profile_openings;
    let module_resolution = crate::modules::resolve(resolver.document, &resolver.config.board_id);
    let part_volume_count = component_volumes.len();
    let module_floor = resolver.collect_module_and_hardware(
        board,
        &module_resolution,
        component_volumes,
        profile_openings,
        &mut keepouts,
    );
    for (index, (owner, volume)) in component_volumes.iter().enumerate() {
        let kind = if index < part_volume_count {
            KeepoutKind::ComponentBody
        } else {
            KeepoutKind::ModuleVolume
        };
        keepouts.add_volume(owner, kind, volume, resolver.config);
    }
    for opening in profile_openings {
        keepouts.add_volume(
            "",
            KeepoutKind::PortAccessCorridor,
            opening,
            resolver.config,
        );
    }
    let mut floor_z = bottom_foam_z.min(module_floor);
    if super::dfm::bottom_rules(resolver.config).is_some() {
        // Reserve room for sockets and trimmed leads even when a footprint
        // supplies no vertical envelope. Deeper authored volumes lower it further.
        const MIN_UNDER_PCB_CLEARANCE: f64 = 2.5;
        floor_z = floor_z.min(pcb_bottom - MIN_UNDER_PCB_CLEARANCE);
    }
    floor_z = component_volumes
        .iter()
        .map(|(_, volume)| volume.z)
        .fold(floor_z, f64::min);
    let auto_openings = super::ports::openings(
        resolver.document,
        resolver.config,
        frame_contours,
        &mut floor_z,
        &mut keepouts,
        &mut resolver.result.diagnostics,
    );

    super::PlacementGeometry {
        keepouts,
        part_geometry: geometry,
        part_volume_count,
        modules: module_resolution,
        auto_openings,
        floor_z,
    }
}

impl Keepout {
    pub(super) fn intersects_z_range(&self, z_min: f64, z_max: f64) -> bool {
        self.z_range.0 < z_max - 1e-6 && self.z_range.1 > z_min + 1e-6
    }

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

pub(crate) fn edge_distance(points: &[Vec2], at: Vec2) -> f64 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&from, &to)| crate::geometry2d::point_segment_distance(at, from, to))
        .fold(f64::INFINITY, f64::min)
}

pub(super) fn component_band(part: &Part, definition: &PartDefinition) -> Band {
    if (part.side == Side::Back) ^ part.generator_flag(definition, "reverse_mount", false) {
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
    has_synthesized_volume: bool,
) {
    let (pcb_bottom, pcb_top) = map.datums.pcb_range();
    let (plate_bottom, plate_top) = map.datums.plate_range();
    let (under_pcb_floor, _) = map.datums.under_pcb_range();
    let stack_range = map.stack_range;
    // Front-side ranges reflect through the board when the part is on the back.
    let on_part_side = |(lo, hi)| {
        if part.side == Side::Front {
            (lo, hi)
        } else {
            (pcb_bottom - hi, pcb_bottom - lo)
        }
    };
    if super::ports::is_controller(definition) {
        map.controllers.push(part.pose.at);
    }
    let mut add = |kind, z_range, points: &[Vec2]| {
        map.add_with_z(&part.id, kind, transform_part_points(part, points), z_range);
    };
    if is_switch_position(part, definition) {
        let family = effective_family(config, part, definition);
        let choc = matches!(
            family,
            Some(MechanicalSwitchFamily::ChocV1 | MechanicalSwitchFamily::ChocV2)
        );
        let size = if choc { 15.0 } else { 15.6 };
        // The housing spans the plate and PCB. Below the board the socket or
        // pin span reserves its own smaller footprint.
        add(
            KeepoutKind::SwitchHousing,
            on_part_side((pcb_bottom, plate_top)),
            &centered_rect(Vec2 { x: size, y: size }),
        );
        if let Some(size) = part.keycap.or(definition.keycap) {
            // Use a family envelope when the keycap supplies only planar dimensions.
            let keycap_clearance = if choc { 6.0 } else { 12.0 };
            add(
                KeepoutKind::KeycapEnvelope,
                on_part_side((plate_top, plate_top + keycap_clearance)),
                &centered_rect(size),
            );
        }
        let mx = family == Some(MechanicalSwitchFamily::Mx);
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
            let socket_height = 2.0;
            add(
                KeepoutKind::HotswapSocket,
                on_part_side((pcb_bottom - socket_height, pcb_bottom)),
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
                    on_part_side((pcb_top, pcb_top + socket_height)),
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
            // opposite PCB face, so flush battery routing clears them and deeper
            // batteries stack beneath their pin span.
            add(
                KeepoutKind::SwitchPin,
                on_part_side((pcb_bottom - UNSPECIFIED_UNDER_PCB_DEPTH, pcb_bottom)),
                &centered_rect(Vec2 { x: 11.0, y: 11.0 }),
            );
        }
    } else {
        let courtyard = definition.effective_courtyard(part.keycap);
        if super::rules::is_imported_mx_stabilizer(definition) {
            // PCB-mount stabilizers occupy both the upper housing/plate zone
            // and the under-PCB screw/clip footprint, so reserve the full stack.
            add(KeepoutKind::Stabilizer, stack_range, &courtyard.points);
        } else if definition.kind == PartKind::Utility {
            if definition.mounting_tabs.is_empty() {
                add(
                    KeepoutKind::ExistingHardware,
                    stack_range,
                    &courtyard.points,
                );
            }
        } else if !has_synthesized_volume && !has_body_volume(config, definition) {
            // Volumes supplied by the profile are added after part geometry
            // collection. A courtyard supplies only XY, so reserve the cavity
            // on its mounted face for parts without authored height data.
            let z_range = if component_band(part, definition) == Band::PcbBottom {
                (
                    under_pcb_floor.min(pcb_bottom - UNSPECIFIED_UNDER_PCB_DEPTH),
                    pcb_bottom,
                )
            } else {
                (pcb_top, plate_bottom)
            };
            map.add_courtyard_with_z(
                &part.id,
                KeepoutKind::ComponentBody,
                transform_part_points(part, &courtyard.points),
                z_range,
            );
        }
    }
}

// Matches the resolver's allowance for sockets and trimmed leads without volumes.
const UNSPECIFIED_UNDER_PCB_DEPTH: f64 = 2.5;

fn has_body_volume(config: &MechanicalConfiguration, definition: &PartDefinition) -> bool {
    config
        .profiles
        .iter()
        .find(|profile| profile.definition_id == definition.id)
        .or(definition.mechanical_profile.as_ref())
        .and_then(|profile| profile.clearance_volumes.as_ref())
        .is_some_and(|volumes| {
            volumes.iter().any(|volume| {
                volume.z.is_finite()
                    && volume.height.is_finite()
                    && volume.height > 0.0
                    && crate::geometry2d::is_finite_polygon(&volume.points)
            })
        })
}
