//! Board-space occupancy shared by the automatic case placement stages.

use super::datums::EnclosureDatums;
use super::part_geometry::{effective_battery_keepout, sloped_plane_for_battery};
use super::profiles::{effective_family, is_switch_position, transform_part_points};
use super::tilt::SlopedUnderside;
use crate::geometry2d::{centered_rect, overlaps, points_bounds, rect_corners};
use crate::model::*;
use boardstudio_contracts::polygon_contains;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Band {
    PcbTop,
    PcbBottom,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum KeepoutKind {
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
    pub fn is_switch_underside(self) -> bool {
        matches!(self, Self::HotswapSocket | Self::SwitchPin)
    }

    pub fn default_purpose(self) -> ObstaclePurpose {
        match self {
            Self::HotswapSocket | Self::SwitchPin => ObstaclePurpose::Stackable,
            Self::SwitchCutout
            | Self::SwitchHousing
            | Self::KeycapEnvelope
            | Self::Stabilizer
            | Self::ComponentBody
            | Self::ModuleVolume
            | Self::BatteryAndCable
            | Self::PortAccessCorridor
            | Self::ExistingHardware => ObstaclePurpose::Protected,
        }
    }

    pub fn to_live_kind(self) -> LiveKeepoutKind {
        match self {
            Self::SwitchCutout => LiveKeepoutKind::SwitchCutout,
            Self::SwitchPin => LiveKeepoutKind::SwitchPin,
            Self::SwitchHousing => LiveKeepoutKind::SwitchHousing,
            Self::HotswapSocket => LiveKeepoutKind::HotswapSocket,
            Self::KeycapEnvelope => LiveKeepoutKind::KeycapEnvelope,
            Self::Stabilizer => LiveKeepoutKind::Stabilizer,
            Self::ComponentBody => LiveKeepoutKind::Component,
            Self::ModuleVolume => LiveKeepoutKind::Module,
            Self::BatteryAndCable => LiveKeepoutKind::BatteryAndCable,
            Self::PortAccessCorridor => LiveKeepoutKind::PortCorridor,
            Self::ExistingHardware => LiveKeepoutKind::Mount,
        }
    }
}

#[derive(Clone)]
pub struct Keepout {
    pub owner: String,
    pub kind: KeepoutKind,
    pub purpose: ObstaclePurpose,
    pub points: Vec<Vec2>,
    pub z_range: (f64, f64),
    pub bounds: (Vec2, Vec2),
    pub circle: Option<(Vec2, f64)>,
    /// Reserved from a footprint courtyard alone (XY only, full cavity band on
    /// the mounted face). Live evaluation treats a clearance shortfall against
    /// such an entry as amber; red requires footprint overlap (plan §6.2).
    pub courtyard_only: bool,
}

#[derive(Clone)]
pub struct KeepoutMap {
    entries: Vec<Keepout>,
    controllers: Vec<Vec2>,
    datums: EnclosureDatums,
    stack_range: (f64, f64),
    suspension_top: f64,
    grid: KeepoutGrid,
}

/// Deterministic uniform-grid index over keepout entries.
///
/// Point-circle and AABB clearance queries only test entries whose stored
/// bounds overlap the query box (plus a small overflow list for non-finite
/// or very large entries). Every skipped entry is one the per-entry AABB
/// prefilter would also clear, so indexed queries return the exact same
/// result as the linear scan; see `for_each_candidate`.
///
/// Buckets live in a hash map over absolute cell coordinates, so inserts
/// are O(1) with no extent tracking or rebuilds; the map is only ever read
/// by point lookup, never iterated, keeping query order deterministic.
#[derive(Clone, Default)]
struct KeepoutGrid {
    buckets: std::collections::HashMap<(i64, i64), Vec<u32>, CellBuildHasher>,
    overflow: Vec<u32>,
}

/// FNV-1a `BuildHasher` for grid cells: lookups hash two integers on every
/// candidate test, where `SipHash` overhead is measurable and its DoS
/// resistance buys nothing (keys are internal coordinates).
#[derive(Clone, Default)]
struct CellBuildHasher;

struct CellHasher(u64);

impl std::hash::BuildHasher for CellBuildHasher {
    type Hasher = CellHasher;

    fn build_hasher(&self) -> CellHasher {
        CellHasher(0xcbf29ce484222325)
    }
}

impl std::hash::Hasher for CellHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
}

/// Grid resolution: switch housings are ~15 mm, so 16 mm cells hold ~1 entry
/// each on dense boards while keeping bucket fan-out small.
const GRID_CELL_MM: f64 = 16.0;
/// Entries spanning more than this many cells per axis live in `overflow` so
/// one huge volume cannot pollute every bucket it crosses.
const GRID_MAX_SPAN_CELLS: i64 = 8;
/// Queries spanning more than this many cells per axis scan every entry
/// instead of probing thousands of mostly empty cells.
const GRID_MAX_QUERY_SPAN_CELLS: i64 = 64;

fn finite_bounds(lo: Vec2, hi: Vec2) -> bool {
    lo.x.is_finite() && lo.y.is_finite() && hi.x.is_finite() && hi.y.is_finite()
}

fn span_cells(lo: Vec2, hi: Vec2) -> (i64, i64, i64, i64) {
    let column = |x: f64| (x / GRID_CELL_MM).floor() as i64;
    let row = |y: f64| (y / GRID_CELL_MM).floor() as i64;
    (column(lo.x), row(lo.y), column(hi.x), row(hi.y))
}

impl KeepoutGrid {
    fn insert(&mut self, bounds: (Vec2, Vec2), idx: u32) {
        let (lo, hi) = bounds;
        if !finite_bounds(lo, hi) {
            self.overflow.push(idx);
            return;
        }
        let (c0, r0, c1, r1) = span_cells(lo, hi);
        if c0 <= c1
            && r0 <= r1
            && c1.saturating_sub(c0) <= GRID_MAX_SPAN_CELLS
            && r1.saturating_sub(r0) <= GRID_MAX_SPAN_CELLS
        {
            for r in r0..=r1 {
                for c in c0..=c1 {
                    self.buckets.entry((c, r)).or_default().push(idx);
                }
            }
        } else {
            self.overflow.push(idx);
        }
    }
}

impl KeepoutMap {
    pub fn entries(&self) -> &[Keepout] {
        &self.entries
    }

    pub fn to_live_keepouts(&self) -> Vec<LiveKeepout> {
        self.entries
            .iter()
            .map(|entry| LiveKeepout {
                owner: entry.owner.clone(),
                kind: entry.kind.to_live_kind(),
                purpose: entry.purpose,
                points: entry.points.clone(),
                bounds: entry.bounds,
                circle: entry.circle,
                z_range: entry.z_range,
                courtyard_only: entry.courtyard_only,
            })
            .collect()
    }

    pub fn controllers(&self) -> &[Vec2] {
        &self.controllers
    }

    pub fn stack_range(&self) -> (f64, f64) {
        self.stack_range
    }

    pub fn suspension_top(&self) -> f64 {
        self.suspension_top
    }

    pub fn plate_bottom(&self) -> f64 {
        self.datums.plate_bottom
    }

    pub fn closest_controller(&self, at: Vec2) -> Option<Vec2> {
        use crate::geometry2d::distance;
        self.controllers
            .iter()
            .copied()
            .min_by(|a, b| distance(*a, at).total_cmp(&distance(*b, at)))
    }

    /// The Z span used by legacy through-stack fasteners.
    pub fn occupied_range(&self) -> (f64, f64) {
        self.entries
            .iter()
            .fold(self.stack_range, |(lo, hi), entry| {
                (lo.min(entry.z_range.0), hi.max(entry.z_range.1))
            })
    }

    pub fn pcb_bottom(&self) -> f64 {
        self.datums.pcb_bottom
    }

    /// Visits every entry that can possibly interact with the query box, in
    /// deterministic order (overflow first, then cells left-to-right,
    /// bottom-to-top, entries in insertion order). Entries may repeat on cell
    /// boundaries; every query below is idempotent under repeats (boolean
    /// and/or over pure per-entry predicates, and a minimum over finite
    /// values), so repeats only cost extra predicate evaluations.
    ///
    /// Skipped entries are exactly those whose stored bounds are disjoint
    /// from the query box: `clears_circle`/`overlaps` clear those via their
    /// own AABB prefilter, so indexed queries agree with the linear scan.
    pub(super) fn for_each_candidate(
        &self,
        lo: Vec2,
        hi: Vec2,
        mut visit: impl FnMut(&Keepout) -> bool,
    ) {
        for idx in &self.grid.overflow {
            if let Some(entry) = self.entries.get(*idx as usize)
                && !visit(entry)
            {
                return;
            }
        }
        if self.grid.buckets.is_empty() {
            return;
        }
        let (c0, r0, c1, r1) = span_cells(lo, hi);
        if c1.saturating_sub(c0) > GRID_MAX_QUERY_SPAN_CELLS
            || r1.saturating_sub(r0) > GRID_MAX_QUERY_SPAN_CELLS
        {
            // Huge query box: scan everything in linear order rather than
            // probing thousands of mostly empty cells.
            for entry in &self.entries {
                if !visit(entry) {
                    return;
                }
            }
            return;
        }
        for r in r0..=r1 {
            for c in c0..=c1 {
                let Some(bucket) = self.grid.buckets.get(&(c, r)) else {
                    continue;
                };
                for idx in bucket {
                    if let Some(entry) = self.entries.get(*idx as usize)
                        && !visit(entry)
                    {
                        return;
                    }
                }
            }
        }
    }

    pub fn clear_circle_in_z_range(
        &self,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        ignore_kinds: &[KeepoutKind],
    ) -> bool {
        if !radius.is_finite() || radius < 0.0 || !at.x.is_finite() || !at.y.is_finite() {
            return Self::clear_circle_linear(
                &self.entries,
                at,
                radius,
                z_min,
                z_max,
                ignore_kinds,
            );
        }
        // The query box matches `clears_circle`'s early-out band exactly, so
        // the grid only skips entries that test would also clear.
        let lo = Vec2 {
            x: at.x - radius,
            y: at.y - radius,
        };
        let hi = Vec2 {
            x: at.x + radius,
            y: at.y + radius,
        };
        let mut clear = true;
        self.for_each_candidate(lo, hi, |entry| {
            clear = !entry.intersects_z_range(z_min, z_max)
                || ignore_kinds.contains(&entry.kind)
                || entry.clears_circle(at, radius);
            clear
        });
        clear
    }

    fn clear_circle_linear(
        entries: &[Keepout],
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        ignore_kinds: &[KeepoutKind],
    ) -> bool {
        entries.iter().all(|entry| {
            !entry.intersects_z_range(z_min, z_max)
                || ignore_kinds.contains(&entry.kind)
                || entry.clears_circle(at, radius)
        })
    }

    pub fn overlaps_in_z_range(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_min: f64,
        z_max: f64,
    ) -> bool {
        self.any_overlap(points, bounds, |entry| {
            entry.intersects_z_range(z_min, z_max)
        })
    }

    pub fn overlaps_excluding_owner(&self, points: &[Vec2], owner: Option<&str>) -> bool {
        self.any_overlap(points, points_bounds(points), |entry| {
            owner != Some(entry.owner.as_str())
        })
    }

    fn any_overlap(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        accepts: impl Fn(&Keepout) -> bool,
    ) -> bool {
        let overlaps = |entry: &Keepout| accepts(entry) && entry.overlaps(points, bounds);
        let (lo, hi) = bounds;
        if !finite_bounds(lo, hi) || lo.x > hi.x || lo.y > hi.y {
            return self.entries.iter().any(overlaps);
        }
        let mut hit = false;
        self.for_each_candidate(lo, hi, |entry| {
            hit = overlaps(entry);
            !hit
        });
        hit
    }

    pub fn overlaps_unknown_under_pcb(&self, points: &[Vec2], bounds: (Vec2, Vec2)) -> bool {
        let pcb_bottom = self.datums.pcb_bottom;
        self.any_overlap(points, bounds, |entry| {
            matches!(entry.purpose, ObstaclePurpose::Unknown(_))
                && entry.z_range.0 < pcb_bottom - 1e-6
        })
    }

    pub fn overlaps_protected_underside(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        battery_z_min: f64,
    ) -> bool {
        let pcb_bottom = self.datums.pcb_bottom;
        self.any_overlap(points, bounds, |entry| {
            entry.kind != KeepoutKind::BatteryAndCable
                && super::battery_fit::is_protected_underside_access(
                    entry.kind,
                    entry.purpose,
                    entry.z_range,
                    pcb_bottom,
                    battery_z_min,
                )
        })
    }

    /// Highest Z at which a battery covering `points` can sit without hitting
    /// stackable underside features (hotswap sockets, trimmed switch leads, or
    /// eligible stackable component bodies). Returns `pcb_bottom` when clear so
    /// thin cells keep the case shallow; drops below overlapping stackable
    /// features with `clearance` vertical air gap so larger packs sit in a
    /// deeper cavity beneath them.
    pub fn battery_ceiling_z(&self, points: &[Vec2], bounds: (Vec2, Vec2), clearance: f64) -> f64 {
        let pcb_bottom = self.datums.pcb_bottom;
        let (lo, hi) = bounds;
        if !finite_bounds(lo, hi) || lo.x > hi.x || lo.y > hi.y {
            return Self::battery_ceiling_linear(
                &self.entries,
                points,
                bounds,
                pcb_bottom,
                clearance,
            );
        }
        let mut lowest_stackable: Option<f64> = None;
        self.for_each_candidate(lo, hi, |entry| {
            if entry.purpose == ObstaclePurpose::Stackable
                && entry.z_range.0 < pcb_bottom - 1e-6
                && entry.overlaps(points, bounds)
            {
                lowest_stackable = Some(
                    lowest_stackable.map_or(entry.z_range.0, |best: f64| best.min(entry.z_range.0)),
                );
            }
            true
        });
        match lowest_stackable {
            Some(z) => z - clearance.max(0.0),
            None => pcb_bottom,
        }
    }

    fn battery_ceiling_linear(
        entries: &[Keepout],
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        pcb_bottom: f64,
        clearance: f64,
    ) -> f64 {
        let lowest_stackable = entries
            .iter()
            .filter(|entry| {
                entry.purpose == ObstaclePurpose::Stackable
                    && entry.z_range.0 < pcb_bottom - 1e-6
                    && entry.overlaps(points, bounds)
            })
            .map(|entry| entry.z_range.0)
            .reduce(f64::min);
        match lowest_stackable {
            Some(z) => z - clearance.max(0.0),
            None => pcb_bottom,
        }
    }

    pub fn add_with_z(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        points: Vec<Vec2>,
        z_range: (f64, f64),
    ) {
        self.add_with_purpose(owner, kind, kind.default_purpose(), points, z_range);
    }

    pub fn add_with_purpose(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        purpose: ObstaclePurpose,
        points: Vec<Vec2>,
        z_range: (f64, f64),
    ) {
        self.insert(owner, kind, purpose, points, z_range, None, false);
    }

    fn add_courtyard_with_z(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        points: Vec<Vec2>,
        z_range: (f64, f64),
    ) {
        self.insert(
            owner,
            kind,
            ObstaclePurpose::Unknown(UnknownObstacleReason::MissingGeometry),
            points,
            z_range,
            None,
            true,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        purpose: ObstaclePurpose,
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
            let bounds = points_bounds(&points);
            self.entries.push(Keepout {
                owner: owner.into(),
                kind,
                purpose,
                bounds,
                points,
                z_range,
                circle,
                courtyard_only,
            });
            let idx = self.entries.len() as u32 - 1;
            self.grid.insert(bounds, idx);
        }
    }

    pub fn add_volume(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        volume: &CaseOpening,
        config: &MechanicalConfiguration,
    ) {
        self.add_volume_with_purpose(owner, kind, kind.default_purpose(), volume, config);
    }

    pub fn add_volume_with_purpose(
        &mut self,
        owner: &str,
        kind: KeepoutKind,
        purpose: ObstaclePurpose,
        volume: &CaseOpening,
        _config: &MechanicalConfiguration,
    ) {
        self.add_with_purpose(
            owner,
            kind,
            purpose,
            volume.points.clone(),
            (volume.z, volume.z + volume.height),
        );
    }

    pub fn add_mount(&mut self, mount: &Mount) {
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
            ObstaclePurpose::Protected,
            crate::geometry2d::regular_polygon(mount.at, radius, radius, 32, true),
            z_range,
            Some((mount.at, radius)),
            false,
        );
    }

    /// Registers a battery keepout using its sloped 8-corner XY shadow when `sloped` is active.
    pub fn add_battery_sloped(
        &mut self,
        battery: &MechanicalBattery,
        sloped: Option<&SlopedUnderside>,
        clearance: f64,
    ) {
        let points = effective_battery_keepout(battery, sloped, clearance);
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
    pub fn set_battery_z_range(&mut self, z_min: f64, z_max: f64) {
        if !z_min.is_finite() || !z_max.is_finite() || z_min >= z_max {
            return;
        }
        for entry in &mut self.entries {
            if entry.kind == KeepoutKind::BatteryAndCable {
                entry.z_range = (z_min, z_max);
            }
        }
    }

    pub fn from_configuration(config: &MechanicalConfiguration) -> Self {
        let mut __input =
            crate::mechanical::datums::DatumSolveInput::new(config, -config.pcb_thickness);
        __input.battery_height = config.battery_height();
        let datums = EnclosureDatums::solve(__input);
        let stack_range = (datums.bottom_z, datums.enclosure_top_for_config(config));
        let suspension_top = if config.architecture.is_tray() {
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
            grid: KeepoutGrid::default(),
        };
        for mount in &config.mounts {
            map.add_mount_below(mount, suspension_top);
        }
        for closure in config.active_closure_mounts() {
            map.add_mount_below(&closure.mount, map.datums.plate_bottom);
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
                battery.angle_deg,
            ]
            .iter()
            .all(|value| value.is_finite())
        {
            let sloped = sloped_plane_for_battery(config, battery);
            map.add_battery_sloped(battery, sloped.as_ref(), config.clearance);
        }
        map
    }
}

/// Mount boss/hole radius shared by keepout insertion, placement, and the
/// live interference evaluator.
pub fn mount_radius(mount: &Mount) -> Option<f64> {
    let radius = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.0;
    (radius.is_finite() && radius > 0.0).then_some(radius)
}

/// Z span of a mount below its suspension/closure `top`, matching
/// `KeepoutMap::add_mount_below`.
pub fn mount_z_band(mount: &Mount, top: f64, stack_range: (f64, f64)) -> (f64, f64) {
    match (&mount.kind, mount.height) {
        (MountKind::Boss, Some(height)) if height.is_finite() && height > 0.0 => {
            (top - height, top)
        }
        _ => stack_range,
    }
}

/// Compiled `(z_from, z_to)` span of a closure joint above `floor_z`,
/// shared by `compilers/shared.rs::closure_joint` and `compiled_mount_z_band`.
pub fn closure_boss_span(mount: &Mount, floor_z: f64) -> (f64, f64) {
    let height = if mount.kind == MountKind::Boss {
        mount.height.unwrap_or(0.0)
    } else {
        0.0
    };
    (floor_z, floor_z + height)
}

/// Compiled Z span for a suspension or closure mount matching architecture compilers.
pub fn compiled_mount_z_band(
    mount: &Mount,
    is_closure: bool,
    config: &MechanicalConfiguration,
    floor_z: f64,
    pcb_bottom: f64,
    plate_bottom: f64,
    stack_range: (f64, f64),
) -> (f64, f64) {
    compiled_mount_z_band_with_closure_mode(
        mount,
        is_closure,
        config,
        floor_z,
        pcb_bottom,
        plate_bottom,
        stack_range,
        false,
    )
}

/// Like [`compiled_mount_z_band`], optionally evaluating unauthored `Rigid`/`Tray`
/// closures with their explicit `mount.height` (`closure_boss_span`) to preview
/// newly materialized `SetClosureMounts` persistence before commit.
#[allow(clippy::too_many_arguments)]
pub fn compiled_mount_z_band_with_closure_mode(
    mount: &Mount,
    is_closure: bool,
    config: &MechanicalConfiguration,
    floor_z: f64,
    pcb_bottom: f64,
    plate_bottom: f64,
    stack_range: (f64, f64),
    assume_authored_closures: bool,
) -> (f64, f64) {
    let plate_top = plate_bottom + config.plate_thickness;
    let valid = |lo: f64, hi: f64| lo.is_finite() && hi.is_finite() && hi > lo + 1e-6;
    if is_closure {
        match &config.architecture {
            EnclosureArchitecture::TwoPiece { .. }
            | EnclosureArchitecture::TopMount { .. }
            | EnclosureArchitecture::BottomMount { .. }
            | EnclosureArchitecture::IntegratedPlate { .. } => {
                return super::datums::two_piece_closure_z_span(
                    &config.architecture,
                    floor_z - config.bottom_thickness,
                    plate_bottom,
                    plate_top,
                )
                .filter(|(lo, hi)| valid(*lo, *hi))
                .unwrap_or(stack_range);
            }
            EnclosureArchitecture::Sandwich { layers } => {
                return super::battery_fit::sandwich_closure_z_span(
                    layers,
                    floor_z - config.bottom_thickness,
                    plate_bottom,
                )
                .filter(|(lo, hi)| valid(*lo, *hi))
                .unwrap_or(stack_range);
            }
            EnclosureArchitecture::Gasket { .. } => {
                return super::datums::gasket_closure_z_span(config, floor_z, plate_top)
                    .filter(|(lo, hi)| valid(*lo, *hi))
                    .unwrap_or(stack_range);
            }
            EnclosureArchitecture::Rigid { .. } | EnclosureArchitecture::Tray { .. } => {
                if mount.kind != MountKind::Boss {
                    return stack_range;
                }
                if config.has_authored_closure_mounts() || assume_authored_closures {
                    let (z_from, z_to) = closure_boss_span(mount, floor_z);
                    return if z_from.is_finite() && z_to.is_finite() && z_to > z_from {
                        (z_from, z_to)
                    } else {
                        stack_range
                    };
                }
                return if valid(floor_z, plate_bottom) {
                    (floor_z, plate_bottom)
                } else {
                    stack_range
                };
            }
        }
    }
    match &config.architecture {
        EnclosureArchitecture::TopMount { .. } => {
            super::datums::two_piece_resolved_top_z(&config.architecture, plate_top)
                .filter(|top_z| valid(plate_top, *top_z))
                .map_or(stack_range, |top_z| (plate_top, top_z))
        }
        EnclosureArchitecture::BottomMount { .. } => {
            if valid(floor_z, plate_bottom) {
                (floor_z, plate_bottom)
            } else {
                stack_range
            }
        }
        _ => {
            if mount.kind != MountKind::Boss {
                return stack_range;
            }
            let top = if config.architecture.is_tray() {
                pcb_bottom
            } else {
                plate_bottom
            };
            if valid(floor_z, top) {
                (floor_z, top)
            } else {
                stack_range
            }
        }
    }
}

impl Keepout {
    pub fn intersects_z_range(&self, z_min: f64, z_max: f64) -> bool {
        self.z_range.0 < z_max - 1e-6 && self.z_range.1 > z_min + 1e-6
    }

    pub fn overlaps(&self, points: &[Vec2], (min, max): (Vec2, Vec2)) -> bool {
        let (lo, hi) = self.bounds;
        if lo.x > max.x || hi.x < min.x || lo.y > max.y || hi.y < min.y {
            return false;
        }
        if let Some((at, radius)) = self.circle {
            return polygon_contains(points, at) || edge_distance(points, at) < radius;
        }
        overlaps(points, &self.points)
    }

    pub fn clears_circle(&self, at: Vec2, radius: f64) -> bool {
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

pub fn edge_distance(points: &[Vec2], at: Vec2) -> f64 {
    crate::geometry2d::point_ring_distance(at, points)
}

pub fn component_band(part: &Part, definition: &PartDefinition) -> Band {
    // SuperMini's reversible pin rows register the MCU on the back even
    // when the footprint is on F.Cu, as in its generated STEP transform.
    let back = part.side == Side::Back
        || (definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == "ceoloide/mcu_supermini_nrf52840")
            && part.generator_flag(definition, "reversible", false));
    if back ^ part.generator_flag(definition, "reverse_mount", false) {
        Band::PcbBottom
    } else {
        Band::PcbTop
    }
}

pub fn add_part(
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
    if super::ports::is_controller(definition) || definition.kind == PartKind::Controller {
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
    for iface in super::clearance::resolve_top_interfaces(part, definition) {
        if matches!(
            (&part.side, iface.face),
            (Side::Front, TopInterfaceFace::Bottom) | (Side::Back, TopInterfaceFace::Top)
        ) {
            let poly = iface.aperture.as_deref().unwrap_or(&iface.body);
            if poly.len() >= 3 && crate::geometry2d::is_finite_polygon(poly) {
                map.add_with_purpose(
                    &part.id,
                    KeepoutKind::PortAccessCorridor,
                    ObstaclePurpose::Protected,
                    transform_part_points(part, poly),
                    (pcb_bottom - 0.5, pcb_bottom),
                );
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{rectangle, rigid_configuration};

    #[test]
    fn reversible_supermini_seats_on_the_back_of_either_footprint_layer() {
        use crate::test_support::{definition, part_at};
        use serde_json::json;
        let def = definition(
            "mini",
            "controller",
            Some((
                "ceoloide/mcu_supermini_nrf52840",
                json!({"reversible": true}),
            )),
        );
        let mut part = part_at("controller", "mini", 12.0, 8.0);
        for side in [Side::Front, Side::Back] {
            part.side = side;
            part.generator_parameters = None;
            assert_eq!(component_band(&part, &def), Band::PcbBottom);
            part.generator_parameters = Some([("reverse_mount".into(), json!(true))].into());
            assert_eq!(component_band(&part, &def), Band::PcbTop);
        }
        part.side = Side::Front;
        part.generator_parameters = Some([("reversible".into(), json!(false))].into());
        assert_eq!(component_band(&part, &def), Band::PcbTop);
    }

    fn linear_clear(
        map: &KeepoutMap,
        at: Vec2,
        radius: f64,
        z_min: f64,
        z_max: f64,
        ignore_kinds: &[KeepoutKind],
    ) -> bool {
        KeepoutMap::clear_circle_linear(map.entries(), at, radius, z_min, z_max, ignore_kinds)
    }

    fn linear_overlaps(
        map: &KeepoutMap,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_min: f64,
        z_max: f64,
    ) -> bool {
        map.entries()
            .iter()
            .any(|entry| entry.intersects_z_range(z_min, z_max) && entry.overlaps(points, bounds))
    }

    fn linear_ceiling(
        map: &KeepoutMap,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        clearance: f64,
    ) -> f64 {
        KeepoutMap::battery_ceiling_linear(
            map.entries(),
            points,
            bounds,
            map.datums.pcb_bottom,
            clearance,
        )
    }

    fn populate(map: &mut KeepoutMap, x0: f64, columns: usize, rows: usize) {
        for row in 0..rows {
            for column in 0..columns {
                let x = x0 + column as f64 * 19.05;
                let y = row as f64 * 19.05;
                let id = format!("sw-{x0}-{row}-{column}");
                map.add_with_z(
                    &id,
                    KeepoutKind::SwitchHousing,
                    rectangle(x - 7.8, y - 7.8, x + 7.8, y + 7.8).points,
                    (-1.6, 5.0),
                );
                map.add_with_z(
                    &id,
                    KeepoutKind::HotswapSocket,
                    rectangle(x - 9.8, y + 0.25, x + 7.0, y + 8.45).points,
                    (-3.6, -1.6),
                );
                if (row + column) % 3 == 0 {
                    map.add_with_z(
                        &id,
                        KeepoutKind::SwitchPin,
                        rectangle(x - 5.5, y - 5.5, x + 5.5, y + 5.5).points,
                        (-4.1, -1.6),
                    );
                }
            }
        }
        map.add_mount(&Mount {
            id: "mount-1".into(),
            at: Vec2 {
                x: x0 + 9.5,
                y: -14.0,
            },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: Some(4.0),
        });
    }

    #[test]
    fn spatial_index_agrees_with_linear_scan() {
        let config = rigid_configuration("board");
        let mut map = KeepoutMap::from_configuration(&config);
        // Phase 1 fills cells over a small region; phase 2 lands far
        // outside it and adds a huge overflow entry.
        let base = map.entries().len();
        populate(&mut map, 0.0, 6, 6);
        // 36 housings + 36 sockets + 12 pins + 1 mount circle.
        assert_eq!(map.entries().len() - base, 36 + 36 + 12 + 1);
        let own_tab = rectangle(-1.0, -1.0, 1.0, 1.0);
        assert!(map.overlaps_excluding_owner(&own_tab.points, None));
        assert!(!map.overlaps_excluding_owner(&own_tab.points, Some("sw-0-0-0")));
        let across_tab = rectangle(-1.0, -1.0, 20.0, 1.0);
        assert!(map.overlaps_excluding_owner(&across_tab.points, Some("sw-0-0-0")));
        let probe = Vec2 { x: 9.5, y: 9.5 };
        assert_eq!(
            map.clear_circle_in_z_range(probe, 2.0, -10.0, 10.0, &[]),
            linear_clear(&map, probe, 2.0, -10.0, 10.0, &[])
        );
        populate(&mut map, 400.0, 6, 6);
        map.add_with_z(
            "hall",
            KeepoutKind::PortAccessCorridor,
            rectangle(-50.0, -50.0, 600.0, 200.0).points,
            (-2.0, 2.0),
        );
        map.add_volume(
            "module",
            KeepoutKind::ModuleVolume,
            &CaseOpening {
                points: rectangle(120.0, 40.0, 300.0, 90.0).points,
                z: -4.0,
                height: 8.0,
            },
            &config,
        );

        let z_ranges = [(-10.0, 10.0), (-2.0, 0.0), (0.0, 6.0), (4.999, 5.001)];
        let ignore_sets: [&[KeepoutKind]; 3] = [
            &[],
            &[KeepoutKind::HotswapSocket],
            &[KeepoutKind::SwitchHousing],
        ];
        let mut compared = 0;
        let mut x = -60.0;
        while x <= 610.0 {
            let mut y = -60.0;
            while y <= 210.0 {
                let at = Vec2 { x, y };
                for radius in [0.25, 1.0, 3.5, 8.0] {
                    for (z_min, z_max) in z_ranges {
                        for ignore in ignore_sets {
                            assert_eq!(
                                map.clear_circle_in_z_range(at, radius, z_min, z_max, ignore),
                                linear_clear(&map, at, radius, z_min, z_max, ignore),
                                "clear at {at:?} r={radius} z=({z_min},{z_max}) ignore={ignore:?}"
                            );
                            compared += 1;
                        }
                    }
                }
                // Exact cell-boundary queries: cells are absolute multiples
                // of 16 mm, so multiples of 16 straddle bucket edges.
                for edge in [0.0, 16.0, 32.0, 400.0, 416.0] {
                    let corner = Vec2 { x: edge, y };
                    for (z_min, z_max) in [(0.0, 6.0), (-10.0, 10.0)] {
                        assert_eq!(
                            map.clear_circle_in_z_range(corner, 2.0, z_min, z_max, &[]),
                            linear_clear(&map, corner, 2.0, z_min, z_max, &[]),
                            "edge at {corner:?}"
                        );
                        compared += 1;
                    }
                }
                y += 9.0;
            }
            x += 9.0;
        }
        assert!(compared > 50_000, "compared {compared}");

        // AABB overlap queries over small rects on a coarser sweep.
        let mut x = -60.0;
        while x <= 610.0 {
            let mut y = -60.0;
            while y <= 210.0 {
                let rect = rectangle(x, y, x + 5.0, y + 5.0);
                let bounds = points_bounds(&rect.points);
                for (z_min, z_max) in z_ranges {
                    assert_eq!(
                        map.overlaps_in_z_range(&rect.points, bounds, z_min, z_max),
                        linear_overlaps(&map, &rect.points, bounds, z_min, z_max),
                        "overlaps at ({x},{y})"
                    );
                    assert_eq!(
                        map.battery_ceiling_z(&rect.points, bounds, 0.2),
                        linear_ceiling(&map, &rect.points, bounds, 0.2),
                        "ceiling at ({x},{y})"
                    );
                }
                y += 11.0;
            }
            x += 11.0;
        }

        // Degenerate inputs fall back to the linear scan exactly.
        for radius in [f64::NAN, -1.0, f64::INFINITY] {
            assert_eq!(
                map.clear_circle_in_z_range(probe, radius, -10.0, 10.0, &[]),
                linear_clear(&map, probe, radius, -10.0, 10.0, &[])
            );
        }
        let nan = Vec2 {
            x: f64::NAN,
            y: 0.0,
        };
        assert_eq!(
            map.clear_circle_in_z_range(nan, 2.0, -10.0, 10.0, &[]),
            linear_clear(&map, nan, 2.0, -10.0, 10.0, &[])
        );
        let bad = (Vec2 { x: 5.0, y: 5.0 }, Vec2 { x: 1.0, y: 1.0 });
        let points = rectangle(1.0, 1.0, 5.0, 5.0).points;
        assert_eq!(
            map.overlaps_in_z_range(&points, bad, -10.0, 10.0),
            linear_overlaps(&map, &points, bad, -10.0, 10.0)
        );
        assert_eq!(
            map.battery_ceiling_z(&points, bad, 0.2),
            linear_ceiling(&map, &points, bad, 0.2)
        );
    }

    #[test]
    fn to_live_keepouts_maps_all_variants_and_fields() {
        let config = rigid_configuration("board");
        let mut map = KeepoutMap::from_configuration(&config);
        let pts = rectangle(1.0, 2.0, 5.0, 6.0).points;
        let expected_bounds = points_bounds(&pts);
        let cases = [
            (
                "cut",
                KeepoutKind::SwitchCutout,
                LiveKeepoutKind::SwitchCutout,
                false,
            ),
            (
                "sw",
                KeepoutKind::SwitchHousing,
                LiveKeepoutKind::SwitchHousing,
                false,
            ),
            (
                "pin",
                KeepoutKind::SwitchPin,
                LiveKeepoutKind::SwitchPin,
                false,
            ),
            (
                "sock",
                KeepoutKind::HotswapSocket,
                LiveKeepoutKind::HotswapSocket,
                false,
            ),
            (
                "cap",
                KeepoutKind::KeycapEnvelope,
                LiveKeepoutKind::KeycapEnvelope,
                false,
            ),
            (
                "stab",
                KeepoutKind::Stabilizer,
                LiveKeepoutKind::Stabilizer,
                false,
            ),
            (
                "comp",
                KeepoutKind::ComponentBody,
                LiveKeepoutKind::Component,
                true,
            ),
            (
                "mod",
                KeepoutKind::ModuleVolume,
                LiveKeepoutKind::Module,
                false,
            ),
            (
                "bat",
                KeepoutKind::BatteryAndCable,
                LiveKeepoutKind::BatteryAndCable,
                false,
            ),
            (
                "port",
                KeepoutKind::PortAccessCorridor,
                LiveKeepoutKind::PortCorridor,
                false,
            ),
        ];
        for (owner, kind, _, courtyard) in cases {
            if courtyard {
                map.add_courtyard_with_z(owner, kind, pts.clone(), (-3.0, -1.6));
            } else {
                map.add_with_z(owner, kind, pts.clone(), (-3.0, 4.0));
            }
        }
        map.add_mount(&Mount {
            id: "m1".into(),
            at: Vec2 { x: 10.0, y: 12.0 },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: Some(3.0),
        });

        let live = map.to_live_keepouts();
        assert_eq!(live.len(), map.entries().len());
        for (owner, _, expected_kind, expected_courtyard) in cases {
            let entry = live
                .iter()
                .find(|k| k.owner == owner)
                .unwrap_or_else(|| panic!("missing live keepout for {owner}"));
            assert_eq!(entry.kind, expected_kind);
            assert_eq!(entry.points, pts);
            assert_eq!(entry.bounds, expected_bounds);
            assert_eq!(entry.circle, None);
            assert_eq!(entry.courtyard_only, expected_courtyard);
        }
        let m1 = live
            .iter()
            .find(|k| k.owner == "m1")
            .expect("mount live keepout");
        assert_eq!(m1.kind, LiveKeepoutKind::Mount);
        assert_eq!(m1.circle, Some((Vec2 { x: 10.0, y: 12.0 }, 2.5)));
        assert!(!m1.courtyard_only);
    }
}
