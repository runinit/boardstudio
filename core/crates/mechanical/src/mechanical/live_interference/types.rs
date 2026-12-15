use super::super::battery_fit::{
    BatteryFitContext, BatteryFitResult, BatteryObstacleQuery, ObstaclePurposeVisitor,
    ObstacleVisitor, obstacle_horizontal_clearance_mm, solve_battery_fit,
};
use super::super::keepouts::{KeepoutKind, compiled_mount_z_band_with_closure_mode, mount_z_band};
use crate::mechanical::tilt::SlopedUnderside;
use crate::model::*;
use boardstudio_model::mechanical::change::MountCollection;

/// One retained keepout in a snapshot.
#[derive(Clone, Debug)]
pub(super) struct SnapshotKeepout {
    pub(super) owner: String,
    pub(super) kind: KeepoutKind,
    pub(super) purpose: ObstaclePurpose,
    pub(super) points: Vec<Vec2>,
    pub(super) bounds: (Vec2, Vec2),
    pub(super) circle: Option<(Vec2, f64)>,
    pub(super) z_range: (f64, f64),
    pub(super) courtyard_only: bool,
}

/// Maximum number of interference hits returned per `evaluate_drag` call,
/// sorted worst-first by `deficit_mm`.
pub const MAX_LIVE_HITS: usize = 8;

/// Magnetic-closure blocker ids shared by the live evaluator, the placement
/// draft, and UI attribution.
pub const BLOCKER_RAIL_LENGTH: &str = "rail-length";
pub const BLOCKER_RAIL_RUN: &str = "rail-run";
pub const BLOCKER_RAIL_DISCS: &str = "rail-discs";
pub const BLOCKER_POCKET_FLOOR: &str = "pocket-floor";
pub const BLOCKER_POCKET_ROOF: &str = "pocket-roof";
pub const BLOCKER_CLOSURE_SITE: &str = "closure-site";
pub const BLOCKER_CASE_HOLE: &str = "case-hole";

/// Human label for a `LiveBlockerKind::MagneticFit` blocker id.
pub fn magnetic_fit_label(blocker_id: &str) -> &'static str {
    match blocker_id {
        BLOCKER_RAIL_LENGTH => "minimum magnetic rail length",
        BLOCKER_RAIL_RUN => "straight perimeter run",
        BLOCKER_RAIL_DISCS => "circular disc pocket fit",
        BLOCKER_POCKET_FLOOR => "blind pocket floor",
        BLOCKER_POCKET_ROOF => "blind pocket roof",
        _ => "magnetic closure fit",
    }
}

/// Human label for a `LiveBlockerKind::CaseWall` blocker id.
pub fn case_wall_label(blocker_id: &str) -> &'static str {
    match blocker_id {
        BLOCKER_CASE_HOLE => "cutout",
        BLOCKER_CLOSURE_SITE => "closure site",
        _ => "case wall",
    }
}

/// Support end gap; mirrors `gasket::internal::TAB_MARGIN`.
pub(super) const SUPPORT_END_GAP_MM: f64 = 0.5;

/// Built once at gesture Start (or first hover) and reused for every frame.
#[derive(Clone, Debug, Default)]
pub struct LiveClearanceSnapshot {
    pub(super) keepouts: Vec<SnapshotKeepout>,
    pub(super) base_rings: Vec<Contour>,
    pub(super) outer: Vec<Contour>,
    /// Structural skeleton (mounts/lands/battery boundary, excluding the
    /// overlap sliding gap). Empty on bare fixtures falls back to `outer`.
    pub(super) structural: Vec<Contour>,
    pub(super) holes: Vec<Vec<Vec2>>,
    pub(super) supports: Vec<MechanicalGasketSupport>,
    pub(super) tracks: Vec<MechanicalGasketTrack>,
    pub(super) magnetic_rails: Vec<ResolvedMagneticRail>,
    pub(super) closure_spec: Option<CaseClosureSpec>,
    pub(super) magnetic_shell: Option<MagneticShell>,
    /// Compiler-published eligible gasket closure sites (screws or magnets).
    pub(super) closure_sites: Vec<MechanicalClosureSite>,
    pub(super) mounts: Vec<(Mount, MountCollection)>,
    /// Typed case region of each region-bound closure mount, keyed by mount id.
    /// Hand-added closures carry no region and may sit on any region's sites.
    pub(super) closure_regions: std::collections::BTreeMap<String, String>,
    pub(super) battery: Option<MechanicalBattery>,
    pub(super) clearance: f64,
    pub(super) gasket_pad_inner: f64,
    pub(super) gasket_upper_z: Option<(f64, f64)>,
    /// Compiled gasket style (`None` for non-gasket architectures).
    pub(super) gasket_style: Option<GasketStyle>,
    /// Compiled tadpole stem Z band and explosion group, recovered from the
    /// `gasket:{id}:tadpole-stem` body.
    pub(super) gasket_tadpole_stem: Option<((f64, f64), ExplosionGroup)>,
    pub(super) minimum_wall: f64,
    pub(super) settings_tolerance: f64,
    pub(super) pcb_bottom: f64,
    pub(super) plate_bottom: f64,
    pub(super) suspension_top: f64,
    pub(super) stack_range: (f64, f64),
    pub(super) travel_down: f64,
    pub(super) travel_up: f64,
    pub(super) travel_tolerance: f64,
    pub(super) tray_driver_radius: Option<f64>,
    pub(super) battery_sloped_plane: Option<SlopedUnderside>,
    pub(super) battery_fit_context: Option<LiveBatteryFitContext>,
    /// Candidate floor during an active battery swap (`None` when using accepted floor).
    pub(super) active_floor_z: Option<f64>,
    /// Evaluate `Rigid`/`Tray` closure mounts using their explicit `mount.height`
    /// (`closure_boss_span`) even before `closure_mounts` is authored in `config`,
    /// matching persisted `SetClosureMounts` behavior.
    pub(super) materialize_closure_span: bool,
    pub(super) config: Option<MechanicalConfiguration>,
    /// Evaluated under-controller mounts by part id (Wave 3G): resolved once
    /// at snapshot build with `evaluated_part`, so draft battery fit uses the
    /// same contacts/owner filtering as committed `solve_placed_battery_fit`.
    pub(super) under_controller_mounts: std::collections::BTreeMap<
        String,
        boardstudio_core_mechanical_base::mechanical::battery_under_controller::UnderControllerMount,
    >,
}

impl BatteryObstacleQuery for LiveClearanceSnapshot {
    fn pcb_bottom(&self) -> f64 {
        self.pcb_bottom
    }

    fn visit_overlaps(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstacleVisitor<'_>,
    ) {
        self.visit_overlaps_with_purpose(points, bounds, &mut |owner, kind, _, z_range| {
            visit(owner, kind, z_range);
        });
    }

    fn visit_overlaps_with_purpose(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstaclePurposeVisitor<'_>,
    ) {
        let (min, max) = bounds;
        for entry in &self.keepouts {
            if entry.kind == KeepoutKind::ExistingHardware && entry.circle.is_some() {
                continue;
            }
            let (lo, hi) = entry.bounds;
            if lo.x > max.x || hi.x < min.x || lo.y > max.y || hi.y < min.y {
                continue;
            }
            let hit = if let Some((at, radius)) = entry.circle {
                boardstudio_contracts::polygon_contains(points, at)
                    || crate::geometry2d::point_ring_distance(at, points) < radius
            } else {
                crate::geometry2d::overlaps(points, &entry.points)
            };
            if hit {
                visit(&entry.owner, entry.kind, entry.purpose, entry.z_range);
            }
        }
    }

    fn min_obstacle_clearance_mm(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_range: (f64, f64),
    ) -> f64 {
        let mut best = f64::INFINITY;
        for entry in &self.keepouts {
            if let Some(d) = obstacle_horizontal_clearance_mm(
                entry.kind,
                entry.purpose,
                &entry.points,
                entry.bounds,
                entry.circle,
                entry.z_range,
                points,
                bounds,
                self.pcb_bottom,
                z_range,
                best,
            ) {
                best = best.min(d);
                if best <= 0.0 {
                    return 0.0;
                }
            }
        }
        best
    }
}

impl LiveClearanceSnapshot {
    /// Accepted enclosure height (mm) recorded when this snapshot was built.
    pub fn accepted_enclosure_height_mm(&self) -> Option<f64> {
        self.battery_fit_context
            .as_ref()
            .map(|ctx| ctx.accepted_enclosure_height_mm)
    }

    /// Accepted inner floor Z (mm) recorded when this snapshot was built.
    pub fn accepted_floor_z(&self) -> Option<f64> {
        self.battery_fit_context
            .as_ref()
            .map(|ctx| ctx.accepted_floor_z)
    }

    /// Solves the shared battery fit for `battery` against this snapshot's
    /// current keepouts, mounts, and construction configuration.
    pub fn solve_battery_fit(&self, battery: &MechanicalBattery) -> Option<BatteryFitResult> {
        let (mounts, closure_mounts) = self.battery_mounts()?;
        self.solve_battery_fit_with_mounts(battery, &mounts, &closure_mounts)
    }

    /// Split once per solve, search round or map batch. Bare snapshots have no fit to run.
    pub(super) fn battery_mounts(&self) -> Option<(Vec<Mount>, Vec<Mount>)> {
        self.config.as_ref()?;
        self.battery_fit_context.as_ref()?;
        let mut mounts = Vec::new();
        let mut closure_mounts = Vec::new();
        for (mount, collection) in &self.mounts {
            match collection {
                MountCollection::Suspension => mounts.push(mount.clone()),
                MountCollection::Closure => closure_mounts.push(mount.clone()),
            }
        }
        Some((mounts, closure_mounts))
    }

    pub(super) fn battery_outer_contours(&self) -> &[Contour] {
        // Battery pocket/tilt lives in the structural tub, never the shroud.
        if !self.structural.is_empty() {
            &self.structural
        } else if !self.outer.is_empty() {
            &self.outer
        } else {
            &self.base_rings
        }
    }

    pub(super) fn battery_fit_inputs<'a>(
        &'a self,
        mounts: &'a [Mount],
        closure_mounts: &'a [Mount],
    ) -> Option<BatteryFitContext<'a>> {
        let config = self.config.as_ref()?;
        let fit_ctx = self.battery_fit_context.as_ref()?;
        Some(BatteryFitContext {
            config,
            nominal_floor_z: fit_ctx.nominal_floor_z,
            occupied_floor_z: fit_ctx.occupied_floor_z,
            min_pocket_floor_mm: fit_ctx.min_pocket_floor_mm,
            board_contours: &self.base_rings,
            base_board_contours: fit_ctx.base_board_contours.as_deref(),
            frame_bounds: fit_ctx.frame_bounds,
            outer_contours: self.battery_outer_contours(),
            mounts,
            closure_mounts,
            gasket_mode: crate::mechanical::gasket::GasketSpec::of(&config.architecture).is_some(),
            occupied_bands: &fit_ctx.occupied_bands,
        })
    }

    pub(super) fn solve_battery_fit_with_mounts(
        &self,
        battery: &MechanicalBattery,
        mounts: &[Mount],
        closure_mounts: &[Mount],
    ) -> Option<BatteryFitResult> {
        let ctx = self.battery_fit_inputs(mounts, closure_mounts)?;
        // Under-controller cells solve via the shared ready/unready dispatch:
        // ready mounts use owner filtering + corridor checks; missing or
        // unready targets (including cross-board controllers) solve plainly
        // plus one unknown-obstacle finding so drafts block cleanly.
        if let BatteryPlacement::UnderController { part_id } = &battery.placement {
            return Some(
                boardstudio_core_mechanical_base::mechanical::battery_under_controller::solve_under_controller_fit(
                    &ctx,
                    battery,
                    self,
                    part_id,
                    self.under_controller_mounts.get(part_id),
                ),
            );
        }
        Some(solve_battery_fit(&ctx, Some(battery), self))
    }
}

/// Magnetic closure datums recovered from the compiled case bodies.
#[derive(Clone, Debug)]
pub(super) struct MagneticShell {
    pub(super) floor: f64,
    pub(super) seam: f64,
    pub(super) roof: f64,
    pub(super) step_interior: Vec<Contour>,
    pub(super) top_cutouts: Vec<Vec<Vec2>>,
    pub(super) gasket_tower: Option<GasketTower>,
    pub(super) gasket_grooves: Vec<CaseOpening>,
    pub(super) magnet_pocket_radius: Option<f64>,
    pub(super) lower_pocket: Option<(f64, f64)>,
    pub(super) upper_pocket: Option<(f64, f64)>,
    pub(super) lower_bar_rounded: bool,
    pub(super) upper_bar_rounded: bool,
}

#[derive(Clone, Debug)]
pub(super) struct GasketTower {
    pub(super) inner: f64,
    pub(super) width: f64,
    pub(super) extra_length: f64,
    pub(super) z_band: (f64, f64),
}

impl SnapshotKeepout {
    pub(super) fn from_live(e: &LiveKeepout) -> Self {
        Self {
            owner: e.owner.clone(),
            kind: map_live_kind(e.kind),
            purpose: e.purpose,
            points: e.points.clone(),
            bounds: e.bounds,
            circle: e.circle,
            z_range: e.z_range,
            courtyard_only: e.courtyard_only,
        }
    }
    pub(super) fn from_entry(e: &crate::mechanical::keepouts::Keepout) -> Self {
        Self {
            owner: e.owner.clone(),
            kind: e.kind,
            purpose: e.purpose,
            points: e.points.clone(),
            bounds: e.bounds,
            circle: e.circle,
            z_range: e.z_range,
            courtyard_only: e.courtyard_only,
        }
    }
}

pub(super) fn map_live_kind(kind: LiveKeepoutKind) -> KeepoutKind {
    match kind {
        LiveKeepoutKind::SwitchCutout => KeepoutKind::SwitchCutout,
        LiveKeepoutKind::SwitchPin => KeepoutKind::SwitchPin,
        LiveKeepoutKind::SwitchHousing => KeepoutKind::SwitchHousing,
        LiveKeepoutKind::HotswapSocket => KeepoutKind::HotswapSocket,
        LiveKeepoutKind::Stabilizer => KeepoutKind::Stabilizer,
        LiveKeepoutKind::Component => KeepoutKind::ComponentBody,
        LiveKeepoutKind::Module => KeepoutKind::ModuleVolume,
        LiveKeepoutKind::BatteryAndCable => KeepoutKind::BatteryAndCable,
        LiveKeepoutKind::PortCorridor | LiveKeepoutKind::CaseOpening => {
            KeepoutKind::PortAccessCorridor
        }
        LiveKeepoutKind::KeycapEnvelope => KeepoutKind::KeycapEnvelope,
        LiveKeepoutKind::Mount | LiveKeepoutKind::GasketSupport | LiveKeepoutKind::MagneticRail => {
            KeepoutKind::ExistingHardware
        }
    }
}

impl MagneticShell {
    pub(super) fn from_live(shell: &LiveMagneticShell, tower: Option<LiveGasketTower>) -> Self {
        Self {
            floor: shell.floor,
            seam: shell.seam,
            roof: shell.roof,
            step_interior: shell.step_interior.clone(),
            top_cutouts: shell.top_cutouts.clone(),
            gasket_tower: tower.map(|t| GasketTower {
                inner: t.inner,
                width: t.width,
                extra_length: t.extra_length,
                z_band: t.z_band,
            }),
            gasket_grooves: shell.gasket_grooves.clone(),
            magnet_pocket_radius: shell.magnet_pocket_radius,
            lower_pocket: shell.lower_pocket,
            upper_pocket: shell.upper_pocket,
            lower_bar_rounded: shell.lower_bar_rounded,
            upper_bar_rounded: shell.upper_bar_rounded,
        }
    }
}

/// Stack datums for a snapshot, from compiler datums or a bare-fixture fallback.
pub(super) struct SnapshotDatums {
    pub(super) pcb_bottom: f64,
    pub(super) plate_bottom: f64,
    pub(super) suspension_top: f64,
    pub(super) stack_range: (f64, f64),
    pub(super) minimum_wall: f64,
    pub(super) settings_tolerance: f64,
    pub(super) travel_down: f64,
    pub(super) travel_up: f64,
    pub(super) travel_tolerance: f64,
    pub(super) tray_driver_radius: Option<f64>,
    pub(super) clearance: f64,
}

impl SnapshotDatums {
    pub(super) fn from_live(d: LiveStackDatums) -> Self {
        Self {
            pcb_bottom: d.pcb_bottom,
            plate_bottom: d.plate_bottom,
            suspension_top: d.suspension_top,
            stack_range: d.stack_range,
            minimum_wall: sanitized(d.minimum_wall),
            settings_tolerance: sanitized(d.settings_tolerance),
            travel_down: sanitized(d.travel_down),
            travel_up: sanitized(d.travel_up),
            travel_tolerance: sanitized(d.travel_tolerance),
            tray_driver_radius: d.tray_driver_radius,
            clearance: sanitized(d.clearance),
        }
    }
    pub(super) fn from_config(config: &MechanicalConfiguration) -> Self {
        let map = crate::mechanical::keepouts::KeepoutMap::from_configuration(config);
        let spec = crate::mechanical::gasket::GasketSpec::of(&config.architecture);
        let (mw, tol) = spec.map_or(
            (
                GasketTuningSpec::default().minimum_wall_mm,
                GasketCompressionSpec::poron_default().tolerance_mm,
            ),
            |s| (s.tuning.minimum_wall_mm, s.compression.tolerance_mm),
        );
        let (td, tu, tt) = spec.map_or((0.0, 0.0, 0.0), |s| {
            (
                sanitized(s.compression.downward_travel_mm),
                sanitized(s.compression.upward_travel_mm),
                sanitized(s.compression.tolerance_mm),
            )
        });
        let tray = if config.architecture.is_tray() {
            let r = crate::mechanical::types::TRAY_PLATE_DRIVER_HOLE_MM / 2.0
                + crate::mechanical::dfm::minimum_web(config);
            (r.is_finite() && r > 0.0).then_some(r)
        } else {
            None
        };
        Self {
            pcb_bottom: map.pcb_bottom(),
            plate_bottom: map.plate_bottom(),
            suspension_top: map.suspension_top(),
            stack_range: map.stack_range(),
            minimum_wall: sanitized(mw) + sanitized(tol),
            settings_tolerance: sanitized(tol),
            travel_down: td,
            travel_up: tu,
            travel_tolerance: tt,
            tray_driver_radius: tray,
            clearance: sanitized(config.clearance),
        }
    }
}

/// Magnetic closure checks use the case compiler's minimum blind floor, roof,
/// and radial septum. Discrete magnets have a fixed 1 mm minimum.
pub(super) fn magnetic_min_wall(snapshot: &LiveClearanceSnapshot) -> f64 {
    match &snapshot.closure_spec {
        Some(CaseClosureSpec::Magnets { .. }) => 1.0,
        Some(CaseClosureSpec::MagneticRails { min_wall_mm, .. }) => *min_wall_mm,
        _ => 0.0,
    }
}

pub(super) fn is_magnet_mount(
    snapshot: &LiveClearanceSnapshot,
    collection: MountCollection,
) -> bool {
    collection == MountCollection::Closure
        && matches!(snapshot.closure_spec, Some(CaseClosureSpec::Magnets { .. }))
}

/// Classification of the obstacle blocking a dragged item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveBlockerKind {
    /// Switch housing or switch cutout.
    Switch,
    /// Hotswap socket body / clearance.
    HotswapSocket,
    /// MCU, display, or any component/module body.
    Component,
    /// Stabilizer footprint / wire zone.
    Stabilizer,
    /// Battery or cable corridor.
    Battery,
    /// Port access corridor or shell opening.
    Port,
    /// Outer wall, corner radius zone, or cavity wall.
    CaseWall,
    /// Suspension, closure, or tray-standoff mount.
    SiblingMount,
    /// Sibling gasket support or PCB/plate tab.
    SiblingGasket,
    SiblingMagneticRail,
    StepLip,
    Pcb,
    CaseExterior,
    /// A rail or pocket whose own dimensions cannot be built.
    MagneticFit,
    /// Keycap envelope (for targets reaching the plate-top band).
    KeycapEnvelope,
}

/// World-space anchor for the interference marker / viewport callout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkerPose {
    pub at: Vec2,
    pub z: f64,
}

/// Single interference or clearance-shortfall hit produced by `evaluate_drag`.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveInterference {
    pub target_id: String,
    pub blocker_id: String,
    pub kind: LiveBlockerKind,
    /// `> 0`: overlap / shortfall depth in mm (red). `<= 0` with `near == true`:
    /// inside required clearance but not yet touching (amber); magnitude is the
    /// remaining gap.
    pub deficit_mm: f64,
    pub near: bool,
    pub marker_pose: MarkerPose,
}

/// Pending dragged geometry evaluated against a `LiveClearanceSnapshot`.
#[derive(Clone, Debug, PartialEq)]
pub enum DragTarget {
    GasketSupport {
        support: MechanicalGasketSupport,
    },
    GasketTab {
        tab_id: String,
        outline: Vec<Vec2>,
        z: (f64, f64),
    },
    Mount {
        mount: Mount,
        collection: MountCollection,
    },
    MagneticRail {
        rail: ResolvedMagneticRail,
    },
    Port {
        opening_id: String,
        points: Vec<Vec2>,
        z: (f64, f64),
    },
    Battery {
        battery: MechanicalBattery,
    },
    Component {
        part_id: String,
        footprint: Vec<Vec2>,
        z: (f64, f64),
    },
}

pub(super) fn sanitized(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

pub(super) fn mount_top(
    snapshot: &LiveClearanceSnapshot,
    mount: &Mount,
    collection: MountCollection,
) -> f64 {
    match collection {
        MountCollection::Closure => snapshot.plate_bottom,
        MountCollection::Suspension => {
            if mount
                .id
                .starts_with(crate::mechanical::placement::MOUNT_PROPOSAL_PREFIX)
            {
                snapshot.plate_bottom
            } else {
                snapshot.suspension_top
            }
        }
    }
}

pub(super) fn mount_z_band_for_snapshot(
    snapshot: &LiveClearanceSnapshot,
    mount: &Mount,
    collection: MountCollection,
) -> (f64, f64) {
    if let (Some(config), Some(floor_z)) = (
        snapshot.config.as_ref(),
        snapshot
            .active_floor_z
            .or_else(|| snapshot.accepted_floor_z()),
    ) {
        return compiled_mount_z_band_with_closure_mode(
            mount,
            collection == MountCollection::Closure,
            config,
            floor_z,
            snapshot.pcb_bottom,
            snapshot.plate_bottom,
            snapshot.stack_range,
            snapshot.materialize_closure_span,
        );
    }
    mount_z_band(
        mount,
        mount_top(snapshot, mount, collection),
        snapshot.stack_range,
    )
}
