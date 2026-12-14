//! Candidate evaluation in board coordinates. The caller owns the spatial index and draft peers.
use super::{
    battery::*,
    datums::{DatumSolveInput, EnclosureDatums, gasket_bottom_thickness},
    dfm,
    keepouts::{KeepoutKind, KeepoutMap},
    rules::{GasketFoam, GasketSettings, GasketSpec},
    tilt::{ResolvedUnderside, SlopedUnderside, supports_solid_battery_pocket},
};
use crate::{
    geometry::{
        exact_ring_contains, exact_ring_overlaps_polygon, exact_ring_within_contours,
        point_exact_ring_distance,
    },
    geometry2d::{
        bounds_min_distance, centered_rect, contour_bounds, inside_outline, point_ring_distance,
        points_bounds, polygon_distance, polygon_within_contours,
    },
    model::*,
};
use boardstudio_contracts::polygon_contains;

pub struct BatteryFitContext<'a> {
    pub config: &'a MechanicalConfiguration,
    pub nominal_floor_z: f64,
    pub occupied_floor_z: f64,
    pub min_pocket_floor_mm: f64,
    pub board_contours: &'a [Contour],
    pub base_board_contours: Option<&'a [Contour]>,
    pub frame_bounds: Option<(Vec2, Vec2)>,
    pub outer_contours: &'a [Contour],
    pub mounts: &'a [Mount],
    pub closure_mounts: &'a [Mount],
    pub gasket_mode: bool,
    /// Exact PCB and component/module Z bands (excluding the battery).
    pub occupied_bands: &'a [(f64, f64)],
}

#[derive(Clone, Debug, PartialEq)]
pub struct LimitingObstacle {
    pub owner_id: String,
    pub kind: KeepoutKind,
    pub z_bottom_mm: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryObstacleHit {
    pub owner_id: String,
    pub kind: KeepoutKind,
    pub z_range: (f64, f64),
}

pub type ObstacleVisitor<'a> = dyn FnMut(&str, KeepoutKind, (f64, f64)) + 'a;
pub type ObstaclePurposeVisitor<'a> =
    dyn FnMut(&str, KeepoutKind, ObstaclePurpose, (f64, f64)) + 'a;

/// Visit XY intersections only. Repeated grid hits are allowed. Skip mount circles
/// because the caller supplies the current draft mounts separately.
pub trait BatteryObstacleQuery {
    fn pcb_bottom(&self) -> f64;
    fn visit_overlaps(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstacleVisitor<'_>,
    );
    fn visit_overlaps_with_purpose(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstaclePurposeVisitor<'_>,
    ) {
        self.visit_overlaps(points, bounds, &mut |owner, kind, z_range| {
            visit(owner, kind, kind.default_purpose(), z_range);
        });
    }
    fn battery_ceiling_z(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        clearance: f64,
    ) -> (f64, Vec<LimitingObstacle>) {
        let pcb = self.pcb_bottom();
        let mut lowest = pcb;
        let mut limits = vec![];
        self.visit_overlaps_with_purpose(points, bounds, &mut |owner, kind, purpose, (z, _)| {
            if purpose == ObstaclePurpose::Stackable && z < pcb - 1e-6 && z <= lowest {
                if z < lowest {
                    limits.clear();
                    lowest = z;
                }
                limits.push(LimitingObstacle {
                    owner_id: owner.into(),
                    kind,
                    z_bottom_mm: z,
                });
            }
        });
        limits.sort_by(|a, b| (&a.owner_id, a.kind).cmp(&(&b.owner_id, b.kind)));
        limits.dedup();
        (
            if limits.is_empty() {
                pcb
            } else {
                lowest - clearance.max(0.)
            },
            limits,
        )
    }
    fn unknown_obstacles_in_ranges(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        ranges: &[(f64, f64)],
    ) -> Vec<(String, KeepoutKind, UnknownObstacleReason)> {
        let mut unknowns = Vec::new();
        self.visit_overlaps_with_purpose(points, bounds, &mut |owner, kind, purpose, z_range| {
            if kind != KeepoutKind::BatteryAndCable
                && let ObstaclePurpose::Unknown(reason) = purpose
                && ranges
                    .iter()
                    .any(|&(z_min, z_max)| z_range.0 < z_max - 1e-6 && z_range.1 > z_min + 1e-6)
            {
                unknowns.push((owner.into(), kind, reason));
            }
        });
        unknowns.sort();
        unknowns.dedup();
        unknowns
    }
    fn all_overlaps_excluding_battery(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_min: f64,
        z_max: f64,
    ) -> Vec<BatteryObstacleHit> {
        let mut hits: Vec<BatteryObstacleHit> = Vec::new();
        let pcb_bottom = self.pcb_bottom();
        self.visit_overlaps_with_purpose(points, bounds, &mut |owner, kind, purpose, z_range| {
            let intersects = (z_range.0 < z_max - 1e-6 && z_range.1 > z_min + 1e-6)
                || is_protected_underside_access(kind, purpose, z_range, pcb_bottom, z_min);
            if kind != KeepoutKind::BatteryAndCable
                && !matches!(purpose, ObstaclePurpose::Unknown(_))
                && intersects
            {
                hits.push(BatteryObstacleHit {
                    owner_id: owner.into(),
                    kind,
                    z_range,
                });
            }
        });
        hits.sort_by(|a, b| {
            (a.owner_id.as_str(), a.kind)
                .cmp(&(b.owner_id.as_str(), b.kind))
                .then_with(|| a.z_range.0.total_cmp(&b.z_range.0))
                .then_with(|| a.z_range.1.total_cmp(&b.z_range.1))
        });
        hits.dedup();
        hits
    }

    fn overlaps_excluding_battery(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_min: f64,
        z_max: f64,
    ) -> Option<BatteryObstacleHit> {
        self.all_overlaps_excluding_battery(points, bounds, z_min, z_max)
            .into_iter()
            .next()
    }

    /// Minimum horizontal clearance (mm) from `points` to the nearest non-battery
    /// obstacle intersecting `z_range` (or protected underside obstacle), or
    /// `f64::INFINITY` when none applies. Returns `0.0` on overlap.
    fn min_obstacle_clearance_mm(
        &self,
        _points: &[Vec2],
        _bounds: (Vec2, Vec2),
        _z_range: (f64, f64),
    ) -> f64 {
        f64::INFINITY
    }
}

/// Shared single-obstacle horizontal clearance helper used by [`KeepoutMap`]
/// and `LiveClearanceSnapshot`. Returns `None` when the entry is excluded,
/// Z-disjoint, or already beyond `best_so_far`.
#[allow(clippy::too_many_arguments)]
pub fn obstacle_horizontal_clearance_mm(
    kind: KeepoutKind,
    purpose: ObstaclePurpose,
    entry_points: &[Vec2],
    entry_bounds: (Vec2, Vec2),
    entry_circle: Option<(Vec2, f64)>,
    entry_z_range: (f64, f64),
    points: &[Vec2],
    bounds: (Vec2, Vec2),
    pcb_bottom: f64,
    z_range: (f64, f64),
    best_so_far: f64,
) -> Option<f64> {
    if kind == KeepoutKind::BatteryAndCable
        || (kind == KeepoutKind::ExistingHardware && entry_circle.is_some())
        || points.is_empty()
    {
        return None;
    }
    let relevant = (entry_z_range.0 < z_range.1 - 1e-6 && entry_z_range.1 > z_range.0 + 1e-6)
        || is_protected_underside_access(kind, purpose, entry_z_range, pcb_bottom, z_range.0);
    if !relevant {
        return None;
    }
    if best_so_far.is_finite() && bounds_min_distance(bounds, entry_bounds) >= best_so_far {
        return None;
    }
    if let Some((at, radius)) = entry_circle {
        if polygon_contains(points, at) {
            Some(0.0)
        } else {
            Some((point_ring_distance(at, points) - radius).max(0.0))
        }
    } else if entry_points.is_empty() {
        None
    } else {
        Some(polygon_distance(points, entry_points))
    }
}

/// Returns true when a protected underside obstacle or access corridor lies
/// between the PCB bottom and the lowered battery floor (`battery_z_min`), so
/// lowering the battery below stackable features never bypasses a protected
/// control, connector, or through-stack access path (including corridors
/// straddling `z = 0.0`).
pub fn is_protected_underside_access(
    kind: KeepoutKind,
    purpose: ObstaclePurpose,
    z_range: (f64, f64),
    pcb_bottom: f64,
    battery_z_min: f64,
) -> bool {
    purpose == ObstaclePurpose::Protected
        && z_range.0 < pcb_bottom - 1e-6
        && z_range.1 > battery_z_min + 1e-6
        && matches!(
            kind,
            KeepoutKind::ComponentBody
                | KeepoutKind::ModuleVolume
                | KeepoutKind::ExistingHardware
                | KeepoutKind::Stabilizer
                | KeepoutKind::PortAccessCorridor
        )
}

fn excess_min_decimals(excess: f64) -> usize {
    let magnitude = excess.abs();
    if !magnitude.is_finite() || magnitude <= 0.0 {
        return 1;
    }
    for d in 1..=6 {
        if magnitude >= 10_f64.powi(-(d as i32)) - 1e-12 {
            return d;
        }
    }
    6
}

/// Minimum decimal precision (`1..=6`, matching `1e-6` tolerance) so
/// `required_mm - limit_mm` rounds strictly above zero without sub-tenth
/// inflation (`20.06` vs `20.00` uses 2 decimals rather than 1), and
/// `required_mm` / `limit_mm` format as distinct strings.
pub fn violation_display_decimals(required_mm: f64, limit_mm: f64) -> usize {
    let excess = (required_mm - limit_mm).max(0.0);
    if !required_mm.is_finite() || !limit_mm.is_finite() || excess <= 0.0 {
        return 1;
    }
    for decimals in excess_min_decimals(excess)..=6 {
        let excess_str = format!("{excess:.decimals$}");
        let req_str = format!("{required_mm:.decimals$}");
        let lim_str = format!("{limit_mm:.decimals$}");
        if excess_str.bytes().any(|b| matches!(b, b'1'..=b'9')) && req_str != lim_str {
            return decimals;
        }
    }
    6
}

/// Formats `value` using [`violation_display_decimals(required_mm, limit_mm)`].
pub fn format_mm_for_violation(value: f64, required_mm: f64, limit_mm: f64) -> String {
    let decimals = violation_display_decimals(required_mm, limit_mm);
    format!("{value:.decimals$}")
}

/// Canonical vertical tolerance for optional `max_height_mm` checks
/// (matching compiler and placement solver).
pub const HEIGHT_TOLERANCE_MM: f64 = 1e-6;

/// Canonical height-cap exceedance check matching compiler and solver (`height > limit + 1e-6`).
pub fn exceeds_height_limit(height_mm: f64, limit_mm: f64) -> bool {
    height_mm.is_finite()
        && limit_mm.is_finite()
        && limit_mm > 0.0
        && height_mm > limit_mm + HEIGHT_TOLERANCE_MM
}

/// Formats a positive violation delta without inflating sub-`0.1 mm` values (`1..=6` decimals).
pub fn format_excess_mm(excess: f64) -> String {
    let magnitude = excess.abs();
    if !magnitude.is_finite() || magnitude <= 0.0 {
        return "0.0".to_owned();
    }
    let decimals = excess_min_decimals(magnitude);
    format!("{magnitude:.decimals$}")
}
impl BatteryObstacleQuery for KeepoutMap {
    fn pcb_bottom(&self) -> f64 {
        self.pcb_bottom()
    }
    fn visit_overlaps(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstacleVisitor<'_>,
    ) {
        self.for_each_candidate(bounds.0, bounds.1, |e| {
            if !(e.kind == KeepoutKind::ExistingHardware && e.circle.is_some())
                && e.overlaps(points, bounds)
            {
                visit(&e.owner, e.kind, e.z_range);
            }
            true
        });
    }
    fn visit_overlaps_with_purpose(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstaclePurposeVisitor<'_>,
    ) {
        self.for_each_candidate(bounds.0, bounds.1, |e| {
            if !(e.kind == KeepoutKind::ExistingHardware && e.circle.is_some())
                && e.overlaps(points, bounds)
            {
                visit(&e.owner, e.kind, e.purpose, e.z_range);
            }
            true
        });
    }
    fn min_obstacle_clearance_mm(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_range: (f64, f64),
    ) -> f64 {
        let pcb_bottom = self.pcb_bottom();
        let mut best = f64::INFINITY;
        for entry in self.entries() {
            if let Some(d) = obstacle_horizontal_clearance_mm(
                entry.kind,
                entry.purpose,
                &entry.points,
                entry.bounds,
                entry.circle,
                entry.z_range,
                points,
                bounds,
                pcb_bottom,
                z_range,
                best,
            ) {
                best = best.min(d);
                if best == 0.0 {
                    return 0.0;
                }
            }
        }
        best
    }
}

/// Obstacle view minus one part's own volumes (the part id plus its
/// `part:*` occupancy children: housings, carriers, pins, tails).
///
/// Under-controller cells tuck into the corridor their controller owns, so
/// the controller's volumes must not self-block the standard solve; the
/// corridor check (`battery_under_controller`) verifies the exact fit instead.
/// Only the blocking paths filter; the horizontal-clearance ranking signal
/// still sees the owner (conservative near the controller).
pub struct OwnerExcludingQuery<'a, Q: BatteryObstacleQuery + ?Sized> {
    pub query: &'a Q,
    pub owner_id: &'a str,
}

impl<Q: BatteryObstacleQuery + ?Sized> OwnerExcludingQuery<'_, Q> {
    fn excluded(&self, owner: &str) -> bool {
        owner == self.owner_id
            || (owner.len() > self.owner_id.len()
                && owner.starts_with(self.owner_id)
                && owner.as_bytes().get(self.owner_id.len()) == Some(&b':'))
    }
}

impl<Q: BatteryObstacleQuery + ?Sized> BatteryObstacleQuery for OwnerExcludingQuery<'_, Q> {
    fn pcb_bottom(&self) -> f64 {
        self.query.pcb_bottom()
    }
    fn visit_overlaps(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstacleVisitor<'_>,
    ) {
        self.query
            .visit_overlaps(points, bounds, &mut |owner, kind, z_range| {
                if !self.excluded(owner) {
                    visit(owner, kind, z_range);
                }
            });
    }
    fn visit_overlaps_with_purpose(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        visit: &mut ObstaclePurposeVisitor<'_>,
    ) {
        self.query.visit_overlaps_with_purpose(
            points,
            bounds,
            &mut |owner, kind, purpose, z_range| {
                if !self.excluded(owner) {
                    visit(owner, kind, purpose, z_range);
                }
            },
        );
    }
    fn min_obstacle_clearance_mm(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_range: (f64, f64),
    ) -> f64 {
        // Ranking signal only: deliberately unfiltered (conservative near the
        // controller) because the exact corridor web ranks under-controller
        // seats separately.
        self.query
            .min_obstacle_clearance_mm(points, bounds, z_range)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SandwichSpacerSuggestion {
    pub layer_id: String,
    pub additional_mm: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub enum BatteryBlockReason {
    Containment,
    ExitContainment,
    CableContainment,
    PocketContainment,
    InvalidDimensions,
    MountOverlap(String),
    ObstacleIntersection(BatteryObstacleHit),
    UnknownObstacle {
        owner_id: String,
        kind: KeepoutKind,
        reason: UnknownObstacleReason,
    },
    ExceedsMaxHeight {
        limit_mm: f64,
        required_mm: f64,
        limiting_half: Option<String>,
    },
    PocketFloor {
        stock_mm: f64,
        required_mm: f64,
    },
    WeightOverlap {
        weight_id: String,
        exposed: bool,
        fastener_overlap: bool,
        remaining_web_mm: f64,
        required_mm: f64,
    },
    BadgeOverlap {
        badge_id: String,
        remaining_web_mm: f64,
        required_mm: f64,
    },
    InvalidDatums,
    ClosureReach(String),
    SandwichLayer(String),
    /// Solid sandwich layer collides with PCB or components rather than the battery itself.
    SandwichOccupiedLayer(String),
    BelowBottom,
}
#[derive(Clone, Debug, PartialEq)]
pub struct BatteryFitFinding {
    pub reason: BatteryBlockReason,
    pub suggestion: Option<SandwichSpacerSuggestion>,
}
impl From<BatteryBlockReason> for BatteryFitFinding {
    fn from(reason: BatteryBlockReason) -> Self {
        Self {
            reason,
            suggestion: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatteryFitResult {
    pub datums: EnclosureDatums,
    pub underside_tilt: Option<SlopedUnderside>,
    pub pose: Option<Pose3>,
    pub physical_z_band: (f64, f64),
    /// Canonical Z band reserved for collision/keepout checks (includes gasket clearance when active).
    pub collision_z_band: (f64, f64),
    pub envelope_polygon: Vec<Vec2>,
    pub keepout_polygon: Vec<Vec2>,
    pub battery_ceiling_z: f64,
    pub floor_z: f64,
    pub bottom_z: f64,
    pub deepest_bottom_z: f64,
    pub enclosure_top_z: f64,
    pub enclosure_height_mm: f64,
    pub recessed_in_wedge: bool,
    pub recessed_in_floor: bool,
    pub sloped: bool,
    pub gasket_clearance_mm: f64,
    pub limiting_obstacles: Vec<LimitingObstacle>,
    pub findings: Vec<BatteryFitFinding>,
    pub pocket_floor_stock_mm: Option<f64>,
    pub resolved_underside_plane: Option<SlopedUnderside>,
}

impl BatteryFitResult {
    /// Returns `true` when the solved cell is recessed into either a sloped
    /// wedge or a flat bottom floor pocket.
    pub fn is_recessed(&self) -> bool {
        self.recessed_in_wedge || self.recessed_in_floor
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SandwichLayerCollision {
    pub layer_index: usize,
    pub layer_id: String,
    pub layer_name: String,
    pub layer_z_band: (f64, f64),
    pub occupied_band: (f64, f64),
    pub hits_battery: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SandwichValidation {
    pub elevations: Vec<f64>,
    pub battery_below_bottom: bool,
    pub collisions: Vec<SandwichLayerCollision>,
}

/// Validates every solid Sandwich layer against PCB, component, and battery
/// Z bands and checks whether the battery extends below the bottom plate.
pub fn validate_sandwich_stack(
    layers: &[StackLayerSpec],
    d: &EnclosureDatums,
    occupied_bands: &[(f64, f64)],
) -> Result<SandwichValidation, BatteryBlockReason> {
    if layers.is_empty()
        || layers
            .iter()
            .any(|l| !l.thickness.is_finite() || l.thickness <= 0.0)
    {
        return Err(BatteryBlockReason::InvalidDatums);
    }
    let elevations = sandwich_elevations(layers, d);
    if elevations
        .windows(2)
        .any(|p| !p[0].is_finite() || !p[1].is_finite() || p[0] >= p[1])
    {
        return Err(BatteryBlockReason::InvalidDatums);
    }
    let mut bands: Vec<(f64, f64)> = occupied_bands
        .iter()
        .copied()
        .filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && hi > lo)
        .collect();
    if bands.is_empty() {
        bands.push((d.pcb_bottom, d.pcb_top));
    }
    let battery_band = (d.battery_height.is_finite() && d.battery_height > 0.0)
        .then_some((d.battery_z, d.battery_z + d.battery_height));
    if let Some(band) = battery_band {
        bands.push(band);
    }
    let battery_below_bottom = d.battery_height > 0.0 && d.battery_z < elevations[0] - 1e-6;
    let mut collisions = Vec::new();
    for (layer_index, (l, &z)) in layers.iter().zip(&elevations).enumerate() {
        if solid_layer(l) {
            let mut combined: Option<(f64, f64)> = None;
            for &band in &bands {
                if layer_intersects(l, z, band) {
                    combined = Some(match combined {
                        Some((lo, hi)) => (lo.min(band.0), hi.max(band.1)),
                        None => band,
                    });
                }
            }
            if let Some(occupied_band) = combined {
                let hits_battery = battery_band.is_some_and(|band| layer_intersects(l, z, band));
                collisions.push(SandwichLayerCollision {
                    layer_index,
                    layer_id: l.id.clone(),
                    layer_name: l.name.clone(),
                    layer_z_band: (z, z + l.thickness),
                    occupied_band,
                    hits_battery,
                });
            }
        }
    }
    Ok(SandwichValidation {
        elevations,
        battery_below_bottom,
        collisions,
    })
}

pub fn sandwich_stack_elevations(
    layers: &[StackLayerSpec],
    bottom_z: f64,
    plate_bottom: f64,
) -> Vec<f64> {
    let anchor = layers
        .iter()
        .position(|l| l.kind == StackLayerKind::SwitchPlate);
    let mut elevations = vec![bottom_z; layers.len() + 1];
    let start = anchor.unwrap_or(0);
    if anchor.is_some() {
        elevations[start] = plate_bottom;
        for i in (0..start).rev() {
            elevations[i] = elevations[i + 1] - layers[i].thickness;
        }
    }
    for i in start..layers.len() {
        elevations[i + 1] = elevations[i] + layers[i].thickness;
    }
    elevations
}

pub fn sandwich_elevations(layers: &[StackLayerSpec], d: &EnclosureDatums) -> Vec<f64> {
    sandwich_stack_elevations(layers, d.bottom_z, d.plate_bottom)
}

/// Shared compiled Sandwich through-bolt span (`low..high` across all stack layers).
pub fn sandwich_closure_z_span(
    layers: &[StackLayerSpec],
    bottom_z: f64,
    plate_bottom: f64,
) -> Option<(f64, f64)> {
    if layers.is_empty() {
        return None;
    }
    let zs = sandwich_stack_elevations(layers, bottom_z, plate_bottom);
    Some((zs[0], zs[layers.len()]))
}
pub fn solid_layer(l: &StackLayerSpec) -> bool {
    l.kind == StackLayerKind::ClosedPlate
        || (l.kind == StackLayerKind::Diffuser && l.inset.is_none())
}
pub fn layer_intersects(l: &StackLayerSpec, z: f64, (lo, hi): (f64, f64)) -> bool {
    z < hi - 1e-6 && z + l.thickness > lo + 1e-6
}

pub fn round_up_tenth_mm(raw_mm: f64) -> f64 {
    ((raw_mm * 10.0 - 1e-9).ceil() / 10.0).max(0.1)
}

fn stack_span(
    layers: &[StackLayerSpec],
    d: &EnclosureDatums,
    occupied_bands: &[(f64, f64)],
    findings: &mut Vec<BatteryFitFinding>,
) -> (f64, f64) {
    let Ok(validation) = validate_sandwich_stack(layers, d, occupied_bands) else {
        findings.push(BatteryBlockReason::InvalidDatums.into());
        return (d.bottom_z, d.plate_top);
    };
    let zs = &validation.elevations;
    let first = findings.len();
    for c in &validation.collisions {
        let reason = if c.hits_battery {
            BatteryBlockReason::SandwichLayer(c.layer_id.clone())
        } else {
            BatteryBlockReason::SandwichOccupiedLayer(c.layer_id.clone())
        };
        findings.push(reason.into());
    }
    if d.battery_height > 0. {
        if validation.battery_below_bottom {
            findings.push(BatteryBlockReason::BelowBottom.into());
        }
        // Only a spacer below a fixed switch plate can lower the bottom.
        if findings.len() > first
            && let Some(anchor) = layers
                .iter()
                .position(|l| l.kind == StackLayerKind::SwitchPlate)
            && let Some(i) = layers[..anchor]
                .iter()
                .rposition(|l| l.kind == StackLayerKind::OpenMidFrame)
        {
            let band = (d.battery_z, d.battery_z + d.battery_height);
            let mut raw_additional = if validation.battery_below_bottom {
                zs[i] - band.0
            } else {
                0.0
            };
            for c in &validation.collisions {
                if c.layer_index < i {
                    raw_additional = raw_additional.max(zs[c.layer_index + 1] - c.occupied_band.0);
                }
            }
            if raw_additional > 1e-6 && raw_additional.is_finite() {
                let additional_mm = round_up_tenth_mm(raw_additional);
                let mut revised = layers.to_vec();
                revised[i].thickness += additional_mm;
                if validate_sandwich_stack(&revised, d, occupied_bands)
                    .is_ok_and(|next| !next.battery_below_bottom && next.collisions.is_empty())
                {
                    for f in &mut findings[first..] {
                        f.suggestion = Some(SandwichSpacerSuggestion {
                            layer_id: layers[i].id.clone(),
                            additional_mm,
                        });
                    }
                }
            }
        }
    }
    (zs[0], zs[layers.len()])
}

fn physical_band(cell: &MechanicalBattery, pose: Pose3) -> (f64, f64) {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    visit_cell_corners(cell, pose, |p| {
        lo = lo.min(p.z);
        hi = hi.max(p.z);
    });
    (lo, hi)
}

/// Whether a flat bottom (without typing/tenting tilt) supports carving an
/// interior battery floor pocket into the solid bottom slab.
pub fn supports_flat_floor_pocket(config: &MechanicalConfiguration) -> bool {
    !SlopedUnderside::has_underside_tilt(&config.exterior_profile)
        && supports_solid_battery_pocket(config)
}

/// Bottom slab thickness used when evaluating available flat-floor pocket
/// stock (including Gasket minimum fastener head + bearing thickness).
pub fn flat_floor_slab_thickness_mm(config: &MechanicalConfiguration) -> f64 {
    match GasketSpec::of(&config.architecture) {
        Some(spec) => {
            let settings = GasketSettings::resolve(spec);
            gasket_bottom_thickness(config, &settings)
        }
        None => config.bottom_thickness,
    }
}

/// Process-aware target remaining solid floor below a flat-floor battery
/// pocket so sculpted flat pockets clear DFM without warnings.
pub fn flat_floor_pocket_target_floor_mm(config: &MechanicalConfiguration) -> f64 {
    dfm::bottom_recommended_pocket_floor_mm(config)
}

/// Maximum vertical room (`mm`) reclaimable from a flat solid bottom slab while
/// preserving [`flat_floor_pocket_target_floor_mm`].
pub fn flat_floor_pocket_gain_mm(config: &MechanicalConfiguration) -> f64 {
    if !supports_flat_floor_pocket(config) {
        return 0.0;
    }
    let slab = flat_floor_slab_thickness_mm(config);
    if !slab.is_finite() {
        return 0.0;
    }
    (slab - flat_floor_pocket_target_floor_mm(config)).max(0.0)
}

pub const WEIGHT_FASTENER_INSET_MM: f64 = 4.0;
pub const WEIGHT_FASTENER_HOLE_DIAMETER_MM: f64 = 2.2;
pub const WEIGHT_FASTENER_CORNERS: [(f64, f64); 4] =
    [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];

#[derive(Clone, Debug, PartialEq)]
pub struct FlatFloorWeightConflict {
    pub weight_id: String,
    pub exposed: bool,
    pub fastener_overlap: bool,
    pub remaining_web_mm: f64,
    pub required_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlatFloorBadgeConflict {
    pub badge_id: String,
    pub remaining_web_mm: f64,
    pub required_mm: f64,
}

/// Shared XY centers `(corner_index, center)` for weight-bay fasteners,
/// filtering corners that fall outside `outer_contours` (matching `compile_weights`).
pub fn weight_fastener_centers(
    spec: &WeightBaySpec,
    frame_center: Vec2,
    outer_contours: &[Contour],
) -> Vec<(usize, Vec2)> {
    let center = Vec2 {
        x: frame_center.x + spec.offset.x,
        y: frame_center.y + spec.offset.y,
    };
    let inset_x = WEIGHT_FASTENER_INSET_MM.min(spec.width / 4.0);
    let inset_y = WEIGHT_FASTENER_INSET_MM.min(spec.depth / 4.0);
    WEIGHT_FASTENER_CORNERS
        .into_iter()
        .enumerate()
        .filter_map(|(corner, (sx, sy))| {
            let at = Vec2 {
                x: center.x + sx * (spec.width / 2.0 - inset_x),
                y: center.y + sy * (spec.depth / 2.0 - inset_y),
            };
            if outer_contours.is_empty() || inside_outline(at, outer_contours) {
                Some((corner, at))
            } else {
                None
            }
        })
        .collect()
}

/// Shared CNC-filleted battery pocket boundary used by solver validation,
/// flat/wedge sculpting, and weight-bay conflict checks.
pub fn build_battery_pocket_geometry(
    config: &MechanicalConfiguration,
    body_id: &str,
    outer_contours: &[Contour],
    battery: &MechanicalBattery,
    footprint_sloped: Option<&SlopedUnderside>,
    depth_mm: f64,
) -> (ExactRing, Vec<Vec2>) {
    let radius = dfm::cavity_corner_radius(config, body_id, depth_mm);
    let clearance = dfm::cavity_clearance(config.clearance, radius);
    let expanded = effective_battery_keepout(battery, footprint_sloped, clearance);
    if let Some(radius) = radius
        && let Some(outer) = outer_contours
            .iter()
            .filter(|contour| !contour.hole)
            .find(|contour| polygon_contains(&contour.points, battery.at))
            .or_else(|| outer_contours.iter().find(|contour| !contour.hole))
        && let Some(((_, sampled), (_, exact))) = crate::case::fillet_profile_with_arcs(
            &outer.points,
            std::slice::from_ref(&expanded),
            radius,
        )
        && let Some(points) = sampled.into_iter().next()
    {
        let ring = exact
            .into_iter()
            .next()
            .unwrap_or_else(|| ExactRing::from_polygon(&points));
        return (ring, points);
    }
    let ring = ExactRing::from_polygon(&expanded);
    (ring, expanded)
}

/// Returns `(ring, sampled_points, (battery_z, floor_z))` when `fit` produces a
/// CNC-filleted recessed pocket (`is_recessed()` and active `cavity_corner_radius`).
pub fn recessed_cnc_pocket_for_fit(
    config: &MechanicalConfiguration,
    outer_contours: &[Contour],
    battery: &MechanicalBattery,
    fit: &BatteryFitResult,
) -> Option<(ExactRing, Vec<Vec2>, (f64, f64))> {
    if !fit.is_recessed() || fit.floor_z <= fit.datums.battery_z + 1e-6 {
        return None;
    }
    let depth = fit.floor_z - fit.datums.battery_z;
    dfm::cavity_corner_radius(config, "bottom", depth)?;
    let slope = fit
        .sloped
        .then(|| {
            fit.resolved_underside_plane
                .as_ref()
                .or(fit.underside_tilt.as_ref())
        })
        .flatten();
    let (ring, points) =
        build_battery_pocket_geometry(config, "bottom", outer_contours, battery, slope, depth);
    Some((ring, points, (fit.datums.battery_z, fit.floor_z)))
}

/// Shared flat-bottom weight-bay conflict check used identically by
/// `solve_battery_fit` and `compilers::sculpting::apply_flat_floor_battery_pocket`.
pub fn flat_floor_weight_conflicts(
    config: &MechanicalConfiguration,
    datums: &EnclosureDatums,
    pocket_ring: &ExactRing,
    frame_center: Vec2,
    outer_contours: &[Contour],
    min_pocket_floor_mm: f64,
) -> Vec<FlatFloorWeightConflict> {
    if pocket_ring.segments.is_empty() || !frame_center.is_finite() {
        return Vec::new();
    }
    let min_bore_web = dfm::bottom_rules(config).map_or(0.0, |r| r.min_web.0);
    let bore_radius = WEIGHT_FASTENER_HOLE_DIAMETER_MM / 2.0;
    let fastener_threshold = if min_bore_web > 0.0 {
        bore_radius + min_bore_web - 1e-6
    } else {
        bore_radius + 1e-6
    };
    let mut conflicts = Vec::new();
    for spec in &config.attachments.weights {
        if ![spec.width, spec.depth, spec.thickness]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
            || !spec.offset.is_finite()
        {
            continue;
        }
        let weight: Vec<Vec2> = centered_rect(Vec2 {
            x: spec.width,
            y: spec.depth,
        })
        .into_iter()
        .map(|p| Vec2 {
            x: frame_center.x + spec.offset.x + p.x,
            y: frame_center.y + spec.offset.y + p.y,
        })
        .collect();
        let rect_overlaps = exact_ring_overlaps_polygon(pocket_ring, &weight);
        if !spec.exposed {
            if rect_overlaps {
                conflicts.push(FlatFloorWeightConflict {
                    weight_id: spec.id.clone(),
                    exposed: false,
                    fastener_overlap: false,
                    remaining_web_mm: 0.0,
                    required_mm: min_pocket_floor_mm,
                });
            }
            continue;
        }
        let fastener_overlap = weight_fastener_centers(spec, frame_center, outer_contours)
            .into_iter()
            .any(|(_, at)| {
                exact_ring_contains(pocket_ring, at)
                    || point_exact_ring_distance(at, pocket_ring) < fastener_threshold
            });
        let max_pocket_depth = (datums.bottom_thickness - 0.8).max(0.4);
        let weight_depth = spec.thickness.min(max_pocket_depth);
        let remaining_web_mm = datums.battery_z - (datums.bottom_z + weight_depth);
        let thin_web = rect_overlaps
            && (!remaining_web_mm.is_finite() || remaining_web_mm < min_pocket_floor_mm - 1e-6);
        if fastener_overlap || thin_web {
            conflicts.push(FlatFloorWeightConflict {
                weight_id: spec.id.clone(),
                exposed: true,
                fastener_overlap,
                remaining_web_mm: if rect_overlaps {
                    remaining_web_mm
                } else {
                    f64::INFINITY
                },
                required_mm: min_pocket_floor_mm,
            });
        }
    }
    conflicts
}

/// Shared flat-bottom underside badge conflict check used identically by
/// `solve_battery_fit` and `compilers::sculpting::apply_flat_floor_battery_pocket`.
pub fn flat_floor_badge_conflicts(
    config: &MechanicalConfiguration,
    datums: &EnclosureDatums,
    pocket_ring: &ExactRing,
    frame_center: Vec2,
    min_pocket_floor_mm: f64,
) -> Vec<FlatFloorBadgeConflict> {
    if pocket_ring.segments.is_empty() || !frame_center.is_finite() {
        return Vec::new();
    }
    let mut conflicts = Vec::new();
    for spec in &config.attachments.badges {
        if spec.side != AttachmentSide::Bottom
            || ![spec.width, spec.height, spec.thickness]
                .iter()
                .all(|v| v.is_finite() && *v > 0.0)
            || !spec.offset.is_finite()
        {
            continue;
        }
        let badge: Vec<Vec2> = centered_rect(Vec2 {
            x: spec.width,
            y: spec.height,
        })
        .into_iter()
        .map(|p| Vec2 {
            x: frame_center.x + spec.offset.x + p.x,
            y: frame_center.y + spec.offset.y + p.y,
        })
        .collect();
        if !exact_ring_overlaps_polygon(pocket_ring, &badge) {
            continue;
        }
        // Bottom badges cut upward from `bottom_z` across full `spec.thickness`.
        let remaining_web_mm = datums.battery_z - (datums.bottom_z + spec.thickness);
        if !remaining_web_mm.is_finite() || remaining_web_mm < min_pocket_floor_mm - 1e-6 {
            conflicts.push(FlatFloorBadgeConflict {
                badge_id: spec.id.clone(),
                remaining_web_mm,
                required_mm: min_pocket_floor_mm,
            });
        }
    }
    conflicts
}

/// Validates a recessed CNC cutter pocket boundary against enclosure boundaries and
/// mounts/closures using exact arc geometry so cutter expansion cannot bypass checks.
#[allow(clippy::too_many_arguments)]
pub fn check_recessed_pocket_access(
    pocket_ring: &ExactRing,
    pocket_pts: &[Vec2],
    board_contours: &[Contour],
    base_board_contours: Option<&[Contour]>,
    outer_contours: &[Contour],
    mounts: &[Mount],
    closure_mounts: &[Mount],
    gasket_mode: bool,
    findings: &mut Vec<BatteryFitFinding>,
) {
    if pocket_ring.segments.is_empty() || pocket_pts.len() < 3 {
        return;
    }
    let boundary_breach = !exact_ring_within_contours(pocket_ring, pocket_pts, board_contours)
        || (gasket_mode
            && base_board_contours
                .is_some_and(|base| !exact_ring_within_contours(pocket_ring, pocket_pts, base)))
        || (!outer_contours.is_empty()
            && !exact_ring_within_contours(pocket_ring, pocket_pts, outer_contours));
    if boundary_breach
        && !findings.iter().any(|f| {
            matches!(
                f.reason,
                BatteryBlockReason::CableContainment | BatteryBlockReason::PocketContainment
            )
        })
    {
        findings.push(BatteryBlockReason::PocketContainment.into());
    }
    for m in mounts.iter().chain(closure_mounts) {
        if mount_hits_exact_ring(pocket_ring, m)
            && !findings
                .iter()
                .any(|f| matches!(&f.reason, BatteryBlockReason::MountOverlap(id) if id == &m.id))
        {
            findings.push(BatteryBlockReason::MountOverlap(m.id.clone()).into());
        }
    }
}

// Use the same CNC cutter path as sculpting/wedge. A strict CNC fillet
// can change which point first meets the floor, even at identical cell yaw.
fn pocket_geometry(
    ctx: &BatteryFitContext<'_>,
    cell: &MechanicalBattery,
    d: &EnclosureDatums,
    plane: &SlopedUnderside,
) -> (ExactRing, Vec<Vec2>) {
    let slope = d.battery_sloped.then_some(plane);
    build_battery_pocket_geometry(
        ctx.config,
        "bottom",
        ctx.outer_contours,
        cell,
        slope,
        d.floor_z - d.battery_z,
    )
}

struct WedgeSolve {
    z_deepest: f64,
    pose: Option<Pose3>,
    pocket_floor_stock_mm: Option<f64>,
    plane: SlopedUnderside,
}

fn wedge(
    ctx: &BatteryFitContext<'_>,
    d: &EnclosureDatums,
    zero: SlopedUnderside,
    cell: Option<&MechanicalBattery>,
    findings: &mut Vec<BatteryFitFinding>,
) -> Option<WedgeSolve> {
    let pocket = cell
        .filter(|_| d.battery_recessed && d.floor_z > d.battery_z + 1e-6)
        .map(|b| (b, pocket_geometry(ctx, b, d, &zero)));
    let min = ctx.min_pocket_floor_mm;
    let ceiling = d.battery_z + d.battery_height;
    let limit = pocket.as_ref().map(|(b, (_, p))| {
        if d.battery_sloped {
            zero.max_origin_z_for_sloped_pocket(ceiling, d.floor_z, b, p, min)
        } else {
            d.battery_z - zero.max_height_under_polygon(p) - min / zero.cos
        }
    });
    let r = ResolvedUnderside::resolve(
        ctx.config,
        d,
        ctx.outer_contours,
        d.bottom_z,
        d.floor_z,
        limit,
        "bottom",
        &mut vec![],
    )?;
    let plane = r.plane;
    let mut pose = None;
    let mut pocket_floor_stock_mm = None;
    if let Some((b, (ring, p))) = pocket {
        if dfm::cavity_corner_radius(ctx.config, "bottom", d.floor_z - d.battery_z).is_some() {
            check_recessed_pocket_access(
                &ring,
                &p,
                ctx.board_contours,
                ctx.base_board_contours,
                ctx.outer_contours,
                ctx.mounts,
                ctx.closure_mounts,
                ctx.gasket_mode,
                findings,
            );
        }
        let stock = if d.battery_sloped {
            let cap =
                (ceiling - plane.sloped_battery_top_offset(b) - plane.height_at(b.at)) * plane.cos;
            let entry = (d.floor_z - 1e-3 - plane.max_height_under_polygon(&p)) * plane.cos;
            ctx.config.bottom_thickness.min(cap).min(entry)
        } else {
            plane.perpendicular_thickness(&p, d.battery_z)
        };
        if stock.is_finite() {
            pocket_floor_stock_mm = Some(stock);
        }
        if !stock.is_finite() || stock < min - 1e-6 {
            findings.push(
                BatteryBlockReason::PocketFloor {
                    stock_mm: stock,
                    required_mm: min,
                }
                .into(),
            );
        } else if d.battery_sloped {
            pose = Some(plane.battery_pose_on_floor(b, plane.height_at(b.at) + stock / plane.cos));
        }
    }
    Some(WedgeSolve {
        z_deepest: r.z_deepest,
        pose,
        pocket_floor_stock_mm,
        plane,
    })
}

fn check_access(
    ctx: &BatteryFitContext<'_>,
    b: &MechanicalBattery,
    body: &[Vec2],
    access: &[Vec2],
    findings: &mut Vec<BatteryFitFinding>,
) {
    use BatteryBlockReason::*;
    if !b.at.is_finite()
        || !b.cable_exit.is_finite()
        || !b.angle_deg.is_finite()
        || [b.size.x, b.size.y, b.size.z, b.cable_width.unwrap_or(2.)]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
    {
        findings.push(InvalidDimensions.into());
    }
    if !polygon_within_contours(body, ctx.board_contours) {
        findings.push(Containment.into());
    }
    if !inside_outline(b.cable_exit, ctx.board_contours) {
        findings.push(ExitContainment.into());
    }
    if !polygon_within_contours(access, ctx.board_contours)
        || (ctx.gasket_mode
            && ctx
                .base_board_contours
                .is_some_and(|base| !polygon_within_contours(access, base)))
    {
        findings.push(CableContainment.into());
    }
    for m in ctx.mounts.iter().chain(ctx.closure_mounts) {
        if mount_hits_battery_access(access, m) {
            findings.push(MountOverlap(m.id.clone()).into());
        }
    }
}

/// Pass None for the battery-free assembly. The candidate is independent of
/// the saved cell, so moving it never requires cloning the project.
pub fn solve_battery_fit(
    ctx: &BatteryFitContext<'_>,
    cell: Option<&MechanicalBattery>,
    query: &(impl BatteryObstacleQuery + ?Sized),
) -> BatteryFitResult {
    let c = ctx.config;
    let profile = &c.exterior_profile;
    let shell_tilt = SlopedUnderside::has_underside_tilt(profile)
        .then(|| {
            let (lo, hi) = contour_bounds(ctx.outer_contours);
            SlopedUnderside::from_tilt_angles(
                profile.typing_angle_deg,
                profile.tenting_angle_deg,
                lo,
                hi,
                0.,
            )
        })
        .flatten();
    let underside_tilt = ctx.frame_bounds.map_or(shell_tilt, |(lo, hi)| {
        SlopedUnderside::from_tilt_angles(
            profile.typing_angle_deg,
            profile.tenting_angle_deg,
            lo,
            hi,
            0.,
        )
    });
    let mut findings = vec![];
    let mut envelope_polygon = vec![];
    let mut keepout_polygon = vec![];
    let mut battery_ceiling_z = -c.pcb_thickness;
    let mut limiting_obstacles = vec![];
    let mut wedge_gain_mm = 0.;
    let mut battery_sloped = false;
    if let Some(b) = cell {
        let slope = sloped_plane_for_battery(c, b);
        envelope_polygon = effective_battery_envelope(b, slope.as_ref(), c.clearance);
        keepout_polygon = effective_battery_access_envelope(
            b,
            slope.as_ref(),
            envelope_polygon.clone(),
            b.cable_width.unwrap_or(2.),
            c.clearance,
        );
        check_access(ctx, b, &envelope_polygon, &keepout_polygon, &mut findings);
        (battery_ceiling_z, limiting_obstacles) = query.battery_ceiling_z(
            &keepout_polygon,
            points_bounds(&keepout_polygon),
            c.clearance,
        );
        if let Some(plane) = underside_tilt
            && b.recess_in_wedge
            && SlopedUnderside::supports_wedge_recess(c)
        {
            battery_sloped = b.follow_underside;
            wedge_gain_mm = if battery_sloped {
                plane.sloped_battery_wedge_gain(b, c.bottom_thickness)
            } else {
                plane.wedge_gain_for_polygon(&keepout_polygon, c.bottom_thickness)
            };
        } else if underside_tilt.is_none() && b.recess_in_floor && supports_flat_floor_pocket(c) {
            wedge_gain_mm = flat_floor_pocket_gain_mm(c);
        }
    }
    let mut d = EnclosureDatums::solve_for_candidate(
        DatumSolveInput {
            config: c,
            nominal_floor_z: ctx.nominal_floor_z,
            occupied_floor_z: ctx.occupied_floor_z,
            battery_top_z: battery_ceiling_z,
            battery_height: cell.map_or(0., |b| b.size.z),
            wedge_gain_mm,
            battery_sloped,
        },
        cell.is_some(),
    );
    if !d.is_valid() {
        findings.push(BatteryBlockReason::InvalidDatums.into());
    }
    let mut bottom = d.bottom_z;
    let mut top = d.resolved_shell_top_z(c);
    let mut can_wedge = true;
    if let EnclosureArchitecture::Sandwich { layers } = &c.architecture {
        (bottom, top) = stack_span(layers, &d, ctx.occupied_bands, &mut findings);
        can_wedge = layers
            .first()
            .is_some_and(|l| l.kind == StackLayerKind::ClosedPlate);
    } else if let Some(spec) = GasketSpec::of(&c.architecture) {
        let settings = GasketSettings::resolve(spec);
        let compressed = GasketFoam::resolve(spec, &[]).compressed_thickness();
        let (carrier_bottom, carrier_top) = match super::datums::effective_carrier(spec) {
            GasketCarrier::Plate => (d.plate_bottom, d.plate_top),
            GasketCarrier::Pcb => (d.pcb_bottom, d.pcb_top),
        };
        let mut occupied = ctx.occupied_floor_z.min(d.pcb_bottom).min(d.bottom_foam_z);
        if cell.is_some() && !d.battery_recessed && d.battery_gasket_clearance <= 1e-6 {
            occupied = occupied.min(d.battery_z);
        }
        match super::datums::gasket_vertical(
            c,
            &settings,
            spec,
            d.floor_z,
            occupied,
            carrier_top + compressed,
            carrier_bottom - compressed,
        ) {
            Ok(mut vertical) => {
                if cell.is_some() && d.battery_recessed && vertical.floor_z <= d.battery_z + 1e-6 {
                    d.battery_recessed = false;
                    d.battery_sloped = false;
                    if d.battery_gasket_clearance <= 1e-6 {
                        let reclassified_occupied = occupied.min(d.battery_z);
                        if reclassified_occupied < occupied - 1e-6 {
                            match super::datums::gasket_vertical(
                                c,
                                &settings,
                                spec,
                                vertical.floor_z,
                                reclassified_occupied,
                                carrier_top + compressed,
                                carrier_bottom - compressed,
                            ) {
                                Ok(v2) => vertical = v2,
                                Err(message) => {
                                    findings.push(BatteryBlockReason::ClosureReach(message).into());
                                }
                            }
                        }
                    }
                }
                top = vertical.parting + vertical.top_height;
                bottom = vertical.bottom_z;
                d.floor_z = vertical.floor_z;
                d.bottom_z = vertical.bottom_z;
            }
            Err(message) => findings.push(BatteryBlockReason::ClosureReach(message).into()),
        }
    }
    let mut pose = None;
    let mut pocket_floor_stock_mm = None;
    let mut resolved_underside_plane = None;
    if can_wedge
        && let Some(plane) = shell_tilt
        && let Some(solved) = wedge(ctx, &d, plane, cell, &mut findings)
    {
        bottom = solved.z_deepest;
        pose = solved.pose;
        pocket_floor_stock_mm = solved.pocket_floor_stock_mm;
        resolved_underside_plane = Some(solved.plane);
    } else if underside_tilt.is_none()
        && d.battery_recessed
        && let Some(b) = cell
        && b.recess_in_floor
        && supports_flat_floor_pocket(c)
        && d.floor_z > d.battery_z + 1e-6
    {
        let stock = d.battery_z - d.bottom_z;
        if stock.is_finite() {
            pocket_floor_stock_mm = Some(stock);
        }
        if !stock.is_finite() || stock < ctx.min_pocket_floor_mm - 1e-6 {
            findings.push(
                BatteryBlockReason::PocketFloor {
                    stock_mm: stock,
                    required_mm: ctx.min_pocket_floor_mm,
                }
                .into(),
            );
        }
        let needs_cnc_check =
            dfm::cavity_corner_radius(c, "bottom", d.floor_z - d.battery_z).is_some();
        if needs_cnc_check || !c.attachments.weights.is_empty() || !c.attachments.badges.is_empty()
        {
            let (pocket_ring, pocket_pts) = build_battery_pocket_geometry(
                c,
                "bottom",
                ctx.outer_contours,
                b,
                None,
                d.floor_z - d.battery_z,
            );
            if needs_cnc_check {
                check_recessed_pocket_access(
                    &pocket_ring,
                    &pocket_pts,
                    ctx.board_contours,
                    ctx.base_board_contours,
                    ctx.outer_contours,
                    ctx.mounts,
                    ctx.closure_mounts,
                    ctx.gasket_mode,
                    &mut findings,
                );
            }
            let (lo, hi) = ctx
                .frame_bounds
                .unwrap_or_else(|| contour_bounds(ctx.outer_contours));
            let frame_center = Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            };
            for conflict in flat_floor_weight_conflicts(
                c,
                &d,
                &pocket_ring,
                frame_center,
                ctx.outer_contours,
                ctx.min_pocket_floor_mm,
            ) {
                findings.push(
                    BatteryBlockReason::WeightOverlap {
                        weight_id: conflict.weight_id,
                        exposed: conflict.exposed,
                        fastener_overlap: conflict.fastener_overlap,
                        remaining_web_mm: conflict.remaining_web_mm,
                        required_mm: conflict.required_mm,
                    }
                    .into(),
                );
            }
            for conflict in flat_floor_badge_conflicts(
                c,
                &d,
                &pocket_ring,
                frame_center,
                ctx.min_pocket_floor_mm,
            ) {
                findings.push(
                    BatteryBlockReason::BadgeOverlap {
                        badge_id: conflict.badge_id,
                        remaining_web_mm: conflict.remaining_web_mm,
                        required_mm: conflict.required_mm,
                    }
                    .into(),
                );
            }
        }
    }
    let mut physical_z_band = (d.battery_z, d.battery_z + d.battery_height);
    if let Some(b) = cell
        && let Some(p) = pose
    {
        physical_z_band = physical_band(b, p);
    }
    let collision_z_band = (
        physical_z_band.0,
        physical_z_band.1 + d.battery_gasket_clearance,
    );
    if let Some(b) = cell {
        let keepout_bounds = points_bounds(&keepout_polygon);
        let gasket_clear = c.architecture.gasket_compression().map_or(0.0, |comp| {
            comp.downward_travel_mm.max(0.0) + comp.tolerance_mm.max(0.0)
        });
        let effective_h = b.size.z + gasket_clear;
        let under_pcb_lo = ctx
            .nominal_floor_z
            .min(ctx.occupied_floor_z)
            .min(-c.pcb_thickness - c.bottom_foam_thickness)
            - effective_h;
        let under_pcb_range = (under_pcb_lo, -c.pcb_thickness);
        for (owner_id, kind, reason) in query.unknown_obstacles_in_ranges(
            &keepout_polygon,
            keepout_bounds,
            &[under_pcb_range, collision_z_band],
        ) {
            findings.push(
                BatteryBlockReason::UnknownObstacle {
                    owner_id,
                    kind,
                    reason,
                }
                .into(),
            );
        }
        for hit in query.all_overlaps_excluding_battery(
            &keepout_polygon,
            keepout_bounds,
            collision_z_band.0,
            collision_z_band.1,
        ) {
            findings.push(BatteryBlockReason::ObstacleIntersection(hit).into());
        }
    }
    let enclosure_height_mm = top - bottom;
    if let Some(limit_mm) = c.exterior_profile.max_height_mm
        && enclosure_height_mm.is_finite()
        && enclosure_height_mm > limit_mm + 1e-6
    {
        findings.push(
            BatteryBlockReason::ExceedsMaxHeight {
                limit_mm,
                required_mm: enclosure_height_mm,
                limiting_half: None,
            }
            .into(),
        );
    }
    BatteryFitResult {
        pose,
        physical_z_band,
        collision_z_band,
        envelope_polygon,
        keepout_polygon,
        battery_ceiling_z,
        floor_z: d.floor_z,
        bottom_z: d.bottom_z,
        deepest_bottom_z: bottom,
        enclosure_top_z: top,
        enclosure_height_mm,
        recessed_in_wedge: d.battery_recessed && underside_tilt.is_some(),
        recessed_in_floor: d.battery_recessed && underside_tilt.is_none(),
        sloped: d.battery_sloped,
        gasket_clearance_mm: d.battery_gasket_clearance,
        limiting_obstacles,
        findings,
        datums: d,
        underside_tilt,
        pocket_floor_stock_mm,
        resolved_underside_plane,
    }
}

/// Solves the battery-free enclosure height for `ctx` without duplicating solver logic.
pub fn solve_battery_free_height_mm(
    ctx: &BatteryFitContext<'_>,
    obstacles: &(impl BatteryObstacleQuery + ?Sized),
) -> Option<f64> {
    let height = solve_battery_fit(ctx, None, obstacles).enclosure_height_mm;
    height.is_finite().then_some(height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{battery, framed_sandwich_layers, rectangle, rigid_configuration};
    fn context<'a>(
        config: &'a MechanicalConfiguration,
        board: &'a [Contour],
    ) -> BatteryFitContext<'a> {
        BatteryFitContext {
            config,
            nominal_floor_z: -2.,
            occupied_floor_z: -1.6,
            min_pocket_floor_mm: 1.,
            board_contours: board,
            base_board_contours: None,
            outer_contours: board,
            frame_bounds: None,
            mounts: &[],
            closure_mounts: &[],
            gasket_mode: false,
            occupied_bands: &[],
        }
    }
    #[test]
    fn switch_drop_restores_exactly_and_does_not_hide_cable_blocker() {
        let mut c = rigid_configuration("board");
        let board = [rectangle(0., 0., 140., 70.)];
        let mut b = battery();
        b.at = Vec2 { x: 30., y: 35. };
        b.cable_exit = Vec2 { x: 55., y: 35. };
        c.battery = Some(b.clone());
        let mut map = KeepoutMap::from_configuration(&c);
        for (id, kind, z) in [
            ("SW9", KeepoutKind::HotswapSocket, -4.),
            ("SW2", KeepoutKind::SwitchPin, -4.),
            ("SW1", KeepoutKind::SwitchPin, -3.),
        ] {
            map.add_with_z(id, kind, rectangle(73., 28., 87., 42.).points, (z, -1.6));
        }
        let ctx = context(&c, &board);
        let before = solve_battery_fit(&ctx, Some(&b), &map);
        assert!(before.findings.is_empty());
        assert_eq!(before.physical_z_band, (-7.6, -1.5999999999999996));
        let mut under = b.clone();
        under.at.x += 50.;
        under.cable_exit.x += 50.;
        let fit = solve_battery_fit(&ctx, Some(&under), &map);
        assert!(fit.findings.is_empty());
        assert_eq!(fit.battery_ceiling_z, -4.3);
        assert_eq!(fit.physical_z_band, (-10.3, -4.300000000000001));
        assert_eq!(fit.enclosure_height_mm, 18.3);
        assert_eq!(
            fit.limiting_obstacles
                .iter()
                .map(|o| o.owner_id.as_str())
                .collect::<Vec<_>>(),
            ["SW2", "SW9"]
        );
        map.add_with_z(
            "connector",
            KeepoutKind::ComponentBody,
            rectangle(102., 34., 104., 36.).points,
            (-7., -5.),
        );
        let blocked = solve_battery_fit(&ctx, Some(&under), &map);
        assert!(
            matches!(&blocked.findings[..],[BatteryFitFinding{reason:BatteryBlockReason::ObstacleIntersection(h),..}] if h.owner_id=="connector")
        );
        let restored = solve_battery_fit(&ctx, Some(&b), &map);
        assert_eq!(before.datums, restored.datums);
        assert!(restored.findings.is_empty());
    }

    #[test]
    fn unsupported_screw_reach_blocks_the_candidate() {
        let mut cfg = crate::test_support::rectangle_gasket_fixture()
            .0
            .mechanical
            .unwrap();
        let EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::Screws { hardware, .. },
            ..
        } = &mut cfg.architecture
        else {
            panic!("expected screws")
        };
        hardware.fixed_length = Some(500.);
        let board = [rectangle(0., 0., 100., 70.)];
        let mut b = battery();
        b.at = Vec2 { x: 50., y: 35. };
        b.cable_exit = b.at;
        let fit = solve_battery_fit(
            &context(&cfg, &board),
            Some(&b),
            &KeepoutMap::from_configuration(&cfg),
        );
        assert!(
            fit.findings
                .iter()
                .any(|f| matches!(f.reason, BatteryBlockReason::ClosureReach(_)))
        );
    }

    #[test]
    fn suggested_spacer_clears_revised_plate_anchored_stack() {
        let mut cfg = rigid_configuration("board");
        let mut b = battery();
        b.at = Vec2 { x: 50., y: 35. };
        b.cable_exit = b.at;
        cfg.battery = Some(b.clone());
        let board = [rectangle(0., 0., 100., 70.)];
        let mut layers = framed_sandwich_layers();
        cfg.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let solve = |c: &MechanicalConfiguration| {
            solve_battery_fit(
                &context(c, &board),
                Some(&b),
                &KeepoutMap::from_configuration(c),
            )
        };
        let blocked = solve(&cfg);
        let suggestion = blocked
            .findings
            .iter()
            .find_map(|f| f.suggestion.as_ref())
            .unwrap();
        assert_eq!(suggestion.layer_id, "mid");
        layers[1].thickness += suggestion.additional_mm;
        cfg.architecture = EnclosureArchitecture::Sandwich { layers };
        assert!(solve(&cfg).findings.is_empty());
    }

    #[test]
    fn sandwich_validates_occupied_bands_entirely_below_bottom_and_rounds_spacer_up() {
        let mut cfg = rigid_configuration("board");
        let mut b = battery();
        b.at = Vec2 { x: 50., y: 35. };
        b.cable_exit = b.at;
        b.size.z = 5.0;
        cfg.battery = Some(b.clone());
        let board = [rectangle(0., 0., 100., 70.)];

        // 1. Battery sitting completely below SwitchPlate-anchored bottom plate receives valid zs[i] - band.0 spacer.
        let mut layers = framed_sandwich_layers();
        layers[1].thickness = 6.0;
        cfg.architecture = EnclosureArchitecture::Sandwich {
            layers: layers.clone(),
        };
        let mut map = KeepoutMap::from_configuration(&cfg);
        map.add_with_z(
            "sw9",
            KeepoutKind::HotswapSocket,
            rectangle(40., 25., 60., 45.).points,
            (-10.0, -1.6),
        );
        let ctx = context(&cfg, &board);
        let below = solve_battery_fit(&ctx, Some(&b), &map);
        assert!(
            below
                .findings
                .iter()
                .any(|f| matches!(f.reason, BatteryBlockReason::BelowBottom))
        );
        let suggestion = below
            .findings
            .iter()
            .find_map(|f| f.suggestion.as_ref())
            .expect("spacer suggestion when cell sits entirely below bottom");
        layers[1].thickness += suggestion.additional_mm;
        cfg.architecture = EnclosureArchitecture::Sandwich { layers };
        let mut post_ctx = context(&cfg, &board);
        post_ctx.occupied_bands = &[(-1.6, 0.0)];
        assert!(
            solve_battery_fit(&post_ctx, Some(&b), &map)
                .findings
                .is_empty()
        );

        // 2. Rounding up 0.1 mm spacer suggestion for 0.14 mm and 0.004 mm shortfalls (L1).
        for (mid_thickness, cell_z, expected_add) in [(10.96, 6.0, 0.2), (11.096, 6.0, 0.1)] {
            let mut l = framed_sandwich_layers();
            l[1].thickness = mid_thickness;
            let mut c = rigid_configuration("board");
            let mut cell = b.clone();
            cell.size.z = cell_z;
            c.battery = Some(cell.clone());
            c.architecture = EnclosureArchitecture::Sandwich { layers: l.clone() };
            let fit = solve_battery_fit(
                &context(&c, &board),
                Some(&cell),
                &KeepoutMap::from_configuration(&c),
            );
            let sug = fit
                .findings
                .iter()
                .find_map(|f| f.suggestion.as_ref())
                .expect("spacer suggestion");
            assert!(
                (sug.additional_mm - expected_add).abs() < 1e-9,
                "mid={mid_thickness}, got {}, expected {expected_add}",
                sug.additional_mm
            );
            l[1].thickness += sug.additional_mm;
            let revised_ctx = BatteryFitContext {
                config: &c,
                ..context(&c, &board)
            };
            assert!(
                validate_sandwich_stack(&l, &fit.datums, revised_ctx.occupied_bands)
                    .is_ok_and(|v| !v.battery_below_bottom && v.collisions.is_empty())
            );
        }

        // 3. Bottom-anchored Sandwich: lowering battery shifts solid lid onto PCB/above-PCB component.
        let mut c3 = rigid_configuration("board");
        c3.bottom_thickness = 2.0;
        let solid_lid_layers = vec![
            StackLayerSpec {
                id: "base".into(),
                name: "Base".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 2.0,
                inset: None,
            },
            StackLayerSpec {
                id: "mid".into(),
                name: "Mid".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness: 4.5,
                inset: None,
            },
            StackLayerSpec {
                id: "lid".into(),
                name: "Lid".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 2.0,
                inset: None,
            },
        ];
        c3.architecture = EnclosureArchitecture::Sandwich {
            layers: solid_lid_layers,
        };
        let mut cell3 = b.clone();
        cell3.size.z = 5.0;
        c3.battery = Some(cell3.clone());
        let occupied = &[(-1.6, 0.0), (0.2, 2.2)];
        let ctx3 = BatteryFitContext {
            occupied_bands: occupied,
            ..context(&c3, &board)
        };
        let mut sw_map = KeepoutMap::from_configuration(&c3);
        sw_map.add_with_z(
            "sw9",
            KeepoutKind::HotswapSocket,
            rectangle(40., 25., 60., 45.).points,
            (-3.6, -1.6),
        );
        let fit3 = solve_battery_fit(&ctx3, Some(&cell3), &sw_map);
        assert!(
            fit3.findings
                .iter()
                .any(|f| matches!(&f.reason, BatteryBlockReason::SandwichLayer(id) if id == "lid")),
            "lowered bottom-anchored stack hitting battery must flag SandwichLayer(lid): {:?}",
            fit3.findings
        );

        // 3b. Bottom-anchored Sandwich: lowering battery shifts solid lid onto PCB/components only -> SandwichOccupiedLayer.
        let mut c3b = c3.clone();
        if let EnclosureArchitecture::Sandwich { ref mut layers } = c3b.architecture {
            layers[1].thickness = 8.0;
        }
        let ctx3b = BatteryFitContext {
            occupied_bands: occupied,
            ..context(&c3b, &board)
        };
        let fit3b = solve_battery_fit(&ctx3b, Some(&cell3), &sw_map);
        assert!(
            fit3b.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::SandwichOccupiedLayer(id) if id == "lid"
            )) && !fit3b.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::SandwichLayer(id) if id == "lid"
            )),
            "lowered bottom-anchored stack hitting PCB/component only must emit SandwichOccupiedLayer: {:?}",
            fit3b.findings
        );

        // 4. Spacer suggestion is withheld when an above-PCB occupied band blocks a solid upper layer.
        let mut blocked_lid = framed_sandwich_layers();
        blocked_lid.push(StackLayerSpec {
            id: "top_diffuser".into(),
            name: "Diffuser".into(),
            kind: StackLayerKind::ClosedPlate,
            thickness: 1.5,
            inset: None,
        });
        let mut c4 = rigid_configuration("board");
        c4.battery = Some(b.clone());
        c4.architecture = EnclosureArchitecture::Sandwich {
            layers: blocked_lid,
        };
        let above_pcb = &[(-1.6, 0.0), (8.2, 9.0)];
        let fit4 = solve_battery_fit(
            &BatteryFitContext {
                occupied_bands: above_pcb,
                ..context(&c4, &board)
            },
            Some(&b),
            &KeepoutMap::from_configuration(&c4),
        );
        assert!(
            fit4.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::SandwichOccupiedLayer(id) if id == "top_diffuser"
            )) && fit4.findings.iter().all(|f| f.suggestion.is_none()),
            "above-PCB collision must suppress invalid spacer suggestion: {:?}",
            fit4.findings
        );

        // 5. Simultaneous shallow component and deeper battery collisions compute the max required spacer
        // even when a thick base plate keeps `!battery_below_bottom`.
        let mut multi_layers = framed_sandwich_layers();
        multi_layers[0].thickness = 6.0;
        multi_layers[1].thickness = 6.0;
        let mut c5 = rigid_configuration("board");
        let mut cell5 = b.clone();
        cell5.size.z = 6.0;
        c5.battery = Some(cell5.clone());
        c5.architecture = EnclosureArchitecture::Sandwich {
            layers: multi_layers.clone(),
        };
        let shallow_first = &[(-5.0, -2.0), (-1.6, 0.0)];
        let fit5 = solve_battery_fit(
            &BatteryFitContext {
                occupied_bands: shallow_first,
                ..context(&c5, &board)
            },
            Some(&cell5),
            &KeepoutMap::from_configuration(&c5),
        );
        let initial_v = validate_sandwich_stack(&multi_layers, &fit5.datums, shallow_first)
            .expect("sandwich stack validation");
        assert!(
            !initial_v.battery_below_bottom,
            "thick 6 mm base (-8.5..-2.5) must contain 6 mm cell bottom (-7.6) without below-bottom trigger"
        );
        assert_eq!(initial_v.collisions.len(), 1);
        assert!((initial_v.collisions[0].occupied_band.0 - (-7.6)).abs() < 1e-9);
        assert!(initial_v.collisions[0].hits_battery);
        let sug5 = fit5
            .findings
            .iter()
            .find_map(|f| f.suggestion.as_ref())
            .expect("simultaneous shallow + deep battery collision must suggest full spacer delta");
        assert!(
            (sug5.additional_mm - 5.1).abs() < 1e-9,
            "spacer must clear deeper battery (-7.6) by exact 5.1 mm, got {sug5:?}"
        );
        multi_layers[1].thickness += sug5.additional_mm;
        assert!(
            validate_sandwich_stack(&multi_layers, &fit5.datums, shallow_first)
                .is_ok_and(|v| !v.battery_below_bottom && v.collisions.is_empty()),
            "suggested spacer must clear all simultaneous intersections"
        );
    }

    #[test]
    fn pcb_carrier_gasket_propagates_tower_floor_into_fit_result() {
        let mut cfg = crate::test_support::rectangle_gasket_fixture()
            .0
            .mechanical
            .unwrap();
        let (compressed, downward_travel_mm) = {
            let EnclosureArchitecture::Gasket {
                carrier,
                compression,
                ..
            } = &mut cfg.architecture
            else {
                panic!("expected gasket");
            };
            *carrier = GasketCarrier::Pcb;
            (
                compression.free_thickness_mm * (1.0 - compression.preload_ratio),
                compression.downward_travel_mm,
            )
        };
        let board = [rectangle(0., 0., 100., 70.)];
        let mut cell = battery();
        cell.size.z = 1.0;
        cell.at = Vec2 { x: 50., y: 35. };
        cell.cable_exit = cell.at;
        cfg.battery = Some(cell.clone());
        let nominal_floor_z = -cfg.pcb_thickness - 1.0;
        let occupied_floor_z = -cfg.pcb_thickness;
        let ctx = BatteryFitContext {
            config: &cfg,
            nominal_floor_z,
            occupied_floor_z,
            min_pocket_floor_mm: 1.0,
            board_contours: &board,
            base_board_contours: None,
            outer_contours: &board,
            frame_bounds: None,
            mounts: &[],
            closure_mounts: &[],
            gasket_mode: true,
            occupied_bands: &[(-cfg.pcb_thickness, 0.0)],
        };
        let settings = GasketSettings::resolve(GasketSpec::of(&cfg.architecture).unwrap());
        let fit = solve_battery_fit(&ctx, Some(&cell), &KeepoutMap::from_configuration(&cfg));
        let expected = super::super::datums::gasket_vertical(
            &cfg,
            &settings,
            GasketSpec::of(&cfg.architecture).unwrap(),
            fit.datums.floor_z,
            fit.datums.pcb_bottom,
            fit.datums.plate_top + compressed,
            fit.datums.pcb_bottom - compressed,
        )
        .expect("gasket vertical");
        assert!((fit.floor_z - expected.floor_z).abs() < 1e-9);
        assert!((fit.bottom_z - expected.bottom_z).abs() < 1e-9);
        assert!((fit.datums.floor_z - expected.floor_z).abs() < 1e-9);
        assert!(fit.floor_z < nominal_floor_z - downward_travel_mm);
    }

    #[test]
    fn purpose_driven_stackable_unknown_and_max_height_boundaries() {
        let mut c = rigid_configuration("board");
        let board = [rectangle(0., 0., 140., 70.)];
        let mut b = battery();
        b.at = Vec2 { x: 50., y: 35. };
        b.cable_exit = Vec2 { x: 65., y: 35. };
        c.battery = Some(b.clone());

        // 1. Stackable passive lowers cleanly; Unknown blocks before lowering.
        let mut map = KeepoutMap::from_configuration(&c);
        map.add_with_purpose(
            "R1",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Stackable,
            rectangle(40., 28., 60., 42.).points,
            (-4.0, -1.6),
        );
        let fit = solve_battery_fit(&context(&c, &board), Some(&b), &map);
        assert!(fit.findings.is_empty(), "{:?}", fit.findings);
        assert_eq!(fit.battery_ceiling_z, -4.3);
        assert_eq!(fit.enclosure_height_mm, 18.3);

        // Battery-free height helper matches None-cell solve.
        assert_eq!(
            solve_battery_free_height_mm(&context(&c, &board), &map),
            Some(solve_battery_fit(&context(&c, &board), None, &map).enclosure_height_mm)
        );

        // Unknown obstacle in under-PCB range blocks before lowering (never stackable).
        for reason in [
            UnknownObstacleReason::MissingGeometry,
            UnknownObstacleReason::AmbiguousPurpose,
            UnknownObstacleReason::UnverifiedAccess,
        ] {
            let mut u_map = KeepoutMap::from_configuration(&c);
            u_map.add_with_purpose(
                "U_unk",
                KeepoutKind::ComponentBody,
                ObstaclePurpose::Unknown(reason),
                rectangle(40., 28., 60., 42.).points,
                (-3.5, -1.6),
            );
            let blocked = solve_battery_fit(&context(&c, &board), Some(&b), &u_map);
            assert!(
                matches!(
                    &blocked.findings[..],
                    [BatteryFitFinding {
                        reason: BatteryBlockReason::UnknownObstacle {
                            owner_id,
                            kind: KeepoutKind::ComponentBody,
                            reason: actual_reason,
                        },
                        ..
                    }] if owner_id == "U_unk" && *actual_reason == reason
                ),
                "unexpected findings for {reason:?}: {:?}",
                blocked.findings
            );
            assert_eq!(blocked.battery_ceiling_z, -1.6);
        }

        // 2. max_height_mm exact boundary, inside tolerance, and just outside.
        let base_height = fit.enclosure_height_mm;
        for (limit, expect_blocked) in [
            (base_height, false),
            (base_height - 5e-7, false),
            (base_height - 2e-6, true),
        ] {
            let mut capped = c.clone();
            capped.exterior_profile.max_height_mm = Some(limit);
            let res = solve_battery_fit(&context(&capped, &board), Some(&b), &map);
            let has_limit_err = res.findings.iter().any(|f| {
                matches!(
                    f.reason,
                    BatteryBlockReason::ExceedsMaxHeight {
                        limit_mm,
                        required_mm,
                        limiting_half: None,
                    } if (limit_mm - limit).abs() < 1e-12 && (required_mm - base_height).abs() < 1e-12
                )
            });
            assert_eq!(
                has_limit_err, expect_blocked,
                "limit={limit}, base_height={base_height}, findings={:?}",
                res.findings
            );
        }

        // 3. violation_display_decimals distinguishes arbitrary violations down to 1e-6
        //    and all_overlaps_excluding_battery returns multiple protected hits without masking.
        assert_eq!(violation_display_decimals(20.9, 20.0), 1);
        assert_eq!(violation_display_decimals(20.101, 20.051), 2);
        assert_eq!(violation_display_decimals(20.02, 20.0), 2);
        assert_eq!(violation_display_decimals(20.002, 20.0), 3);
        assert_eq!(violation_display_decimals(18.000002, 18.0), 6);
        assert_eq!(
            format_mm_for_violation(18.000002, 18.000002, 18.0),
            "18.000002"
        );
        assert_eq!(format_mm_for_violation(18.0, 18.000002, 18.0), "18.000000");

        let mut multi_map = KeepoutMap::from_configuration(&c);
        multi_map.add_with_purpose(
            "stab1",
            KeepoutKind::Stabilizer,
            ObstaclePurpose::Protected,
            rectangle(40., 28., 60., 42.).points,
            (-3.0, 1.5),
        );
        multi_map.add_with_purpose(
            "enc1",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Protected,
            rectangle(40., 28., 60., 42.).points,
            (-2.0, -1.6),
        );
        let multi_hits = multi_map.all_overlaps_excluding_battery(
            &rectangle(45., 30., 55., 40.).points,
            points_bounds(&rectangle(45., 30., 55., 40.).points),
            -9.0,
            -3.0,
        );
        assert_eq!(multi_hits.len(), 2, "{multi_hits:?}");
        assert!(
            multi_hits
                .iter()
                .any(|h| h.owner_id == "stab1" && h.kind == KeepoutKind::Stabilizer)
        );
        assert!(
            multi_hits
                .iter()
                .any(|h| h.owner_id == "enc1" && h.kind == KeepoutKind::ComponentBody)
        );

        // 4. Shared tolerance and delta helpers stay exact without 0.1 mm inflation.
        assert!(!exceeds_height_limit(18.000001, 18.0));
        assert!(exceeds_height_limit(18.000002, 18.0));
        assert_eq!(violation_display_decimals(20.06, 20.0), 2);
        assert_eq!(format_mm_for_violation(0.06, 20.06, 20.0), "0.06");
        assert_eq!(format_mm_for_violation(20.06, 20.06, 20.0), "20.06");
        assert_eq!(format_mm_for_violation(20.0, 20.06, 20.0), "20.00");
        assert_eq!(format_excess_mm(0.06), "0.06");
        assert_eq!(format_excess_mm(0.05), "0.05");
        assert_eq!(format_excess_mm(0.9), "0.9");
        assert_eq!(format_excess_mm(0.000002), "0.000002");

        // 5. An obstacle of another kind named `"battery"` must never be excluded
        //    alongside the typed `KeepoutKind::BatteryAndCable` envelope.
        let mut collide_map = KeepoutMap::from_configuration(&c);
        collide_map.add_with_purpose(
            "battery",
            KeepoutKind::PortAccessCorridor,
            ObstaclePurpose::Protected,
            rectangle(45., 30., 55., 40.).points,
            (-3.0, -1.6),
        );
        collide_map.add_with_purpose(
            "battery",
            KeepoutKind::ComponentBody,
            ObstaclePurpose::Unknown(UnknownObstacleReason::MissingGeometry),
            rectangle(45., 30., 55., 40.).points,
            (-3.5, -1.6),
        );
        let probe_pts = rectangle(45., 30., 55., 40.).points;
        let probe_bounds = points_bounds(&probe_pts);
        assert!(collide_map.overlaps_protected_underside(&probe_pts, probe_bounds, -9.0));
        let collide_hits =
            collide_map.all_overlaps_excluding_battery(&probe_pts, probe_bounds, -9.0, -3.0);
        assert!(
            collide_hits
                .iter()
                .any(|h| h.owner_id == "battery" && h.kind == KeepoutKind::PortAccessCorridor),
            "expected PortAccessCorridor named battery to remain enforced: {collide_hits:?}"
        );
        assert!(
            !collide_hits
                .iter()
                .any(|h| h.kind == KeepoutKind::BatteryAndCable)
        );
        let collide_unknowns = collide_map.unknown_obstacles_in_ranges(
            &probe_pts,
            probe_bounds,
            &[(-9.0, -3.0), (-3.0, -1.6)],
        );
        assert!(collide_unknowns.iter().any(|(owner, kind, reason)| {
            owner == "battery"
                && *kind == KeepoutKind::ComponentBody
                && *reason == UnknownObstacleReason::MissingGeometry
        }));
        let collide_fit = solve_battery_fit(&context(&c, &board), Some(&b), &collide_map);
        assert!(collide_fit.findings.iter().any(|f| matches!(
            &f.reason,
            BatteryBlockReason::ObstacleIntersection(hit)
                if hit.owner_id == "battery" && hit.kind == KeepoutKind::PortAccessCorridor
        )));
        assert!(collide_fit.findings.iter().any(|f| matches!(
            &f.reason,
            BatteryBlockReason::UnknownObstacle { owner_id, kind, .. }
                if owner_id == "battery" && *kind == KeepoutKind::ComponentBody
        )));
    }

    #[test]
    fn flat_floor_pocket_reclaims_process_aware_stock_avoids_zero_stock_and_checks_weights() {
        let board = [rectangle(0.0, 0.0, 120.0, 70.0)];
        let mut cell = battery();
        cell.at = Vec2 { x: 60.0, y: 35.0 };
        cell.cable_exit = Vec2 { x: 75.0, y: 35.0 };
        cell.recess_in_floor = true;

        // 1. Default printed bottom (FDM): target floor = 1.2 mm; 3.0 mm slab -> 1.8 mm gain.
        let mut fdm_cfg = rigid_configuration("board");
        fdm_cfg.bottom_thickness = 3.0;
        let map = KeepoutMap::from_configuration(&fdm_cfg);
        let fdm_flat = solve_battery_fit(
            &context(&fdm_cfg, &board),
            Some(&MechanicalBattery {
                recess_in_floor: false,
                ..cell.clone()
            }),
            &map,
        );
        let fdm_recessed = solve_battery_fit(&context(&fdm_cfg, &board), Some(&cell), &map);
        assert!(!fdm_flat.recessed_in_floor && !fdm_flat.is_recessed());
        assert!(fdm_recessed.recessed_in_floor && !fdm_recessed.recessed_in_wedge);
        assert!(fdm_recessed.is_recessed());
        assert!(!fdm_recessed.sloped);
        assert!((fdm_recessed.pocket_floor_stock_mm.unwrap() - 1.2).abs() < 1e-6);
        assert!(
            ((fdm_flat.enclosure_height_mm - fdm_recessed.enclosure_height_mm) - 1.8).abs() < 1e-6,
            "expected 1.8 mm FDM height savings, got flat={} recessed={}",
            fdm_flat.enclosure_height_mm,
            fdm_recessed.enclosure_height_mm
        );
        assert!(
            fdm_recessed.findings.is_empty(),
            "{:?}",
            fdm_recessed.findings
        );

        // 2. Strict CNC Metal (1.0 mm target -> 2.0 mm gain) & CNC Plastic (1.5 mm target -> 1.5 mm gain).
        for (profile, expected_stock, expected_gain) in [
            (ManufacturingProcessProfile::JlcCncMetal, 1.0, 2.0),
            (ManufacturingProcessProfile::JlcCncPlastic, 1.5, 1.5),
        ] {
            let mut cnc_cfg = fdm_cfg.clone();
            cnc_cfg.method = PlateMethod::Cnc;
            let mut proc =
                super::super::profiles::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
            proc.profile = Some(profile);
            proc.material = profile.material_options()[0].into();
            cnc_cfg.part_processes = Some(vec![proc]);
            let base_h = solve_battery_fit(
                &context(&cnc_cfg, &board),
                Some(&MechanicalBattery {
                    recess_in_floor: false,
                    ..cell.clone()
                }),
                &map,
            )
            .enclosure_height_mm;
            let min_rule = super::dfm::bottom_rules(&cnc_cfg)
                .map_or(1.0, |r| r.min_pocket_floor.0)
                .max(1.0);
            let mut cnc_ctx = context(&cnc_cfg, &board);
            cnc_ctx.min_pocket_floor_mm = min_rule;
            let res = solve_battery_fit(&cnc_ctx, Some(&cell), &map);
            assert!(res.recessed_in_floor);
            assert!((res.pocket_floor_stock_mm.unwrap() - expected_stock).abs() < 1e-6);
            assert!(((base_h - res.enclosure_height_mm) - expected_gain).abs() < 1e-6);
            assert!(res.findings.is_empty(), "{:?}", res.findings);
        }

        // 3. Zero spare stock (bottom_thickness == 1.2 on FDM): never cuts pocket.
        let mut thin_slab = fdm_cfg.clone();
        thin_slab.bottom_thickness = 1.2;
        let zero_gain = solve_battery_fit(&context(&thin_slab, &board), Some(&cell), &map);
        assert!(!zero_gain.recessed_in_floor);
        assert!(zero_gain.pocket_floor_stock_mm.is_none());

        // 4. Gasket with deep occupied component + thin battery: never double-subtracts travel reserve.
        let mut gasket_cfg = crate::test_support::rectangle_gasket_fixture()
            .0
            .mechanical
            .unwrap();
        gasket_cfg.bottom_thickness = 3.0;
        let mut thin_cell = cell.clone();
        thin_cell.size.z = 2.0;
        let gasket_ctx = BatteryFitContext {
            config: &gasket_cfg,
            nominal_floor_z: -8.0,
            occupied_floor_z: -8.0,
            min_pocket_floor_mm: 1.2,
            board_contours: &board,
            base_board_contours: None,
            outer_contours: &board,
            frame_bounds: None,
            mounts: &[],
            closure_mounts: &[],
            gasket_mode: true,
            occupied_bands: &[(-8.0, -1.6)],
        };
        let gasket_no_recess = solve_battery_fit(
            &gasket_ctx,
            Some(&MechanicalBattery {
                recess_in_floor: false,
                ..thin_cell.clone()
            }),
            &KeepoutMap::from_configuration(&gasket_cfg),
        );
        let gasket_thin_recess = solve_battery_fit(
            &gasket_ctx,
            Some(&thin_cell),
            &KeepoutMap::from_configuration(&gasket_cfg),
        );
        assert!(!gasket_thin_recess.recessed_in_floor);
        assert!(
            (gasket_thin_recess.floor_z - gasket_no_recess.floor_z).abs() < 1e-9,
            "thin battery with recess_in_floor=true must not double-subtract gasket travel: {} vs {}",
            gasket_thin_recess.floor_z,
            gasket_no_recess.floor_z
        );

        // 5. Internal weight bay and thin-web exposed weight block; thick-web exposed weight passes.
        let mut internal_weight_cfg = fdm_cfg.clone();
        internal_weight_cfg.attachments.weights.push(WeightBaySpec {
            id: "w-int".into(),
            name: "Internal".into(),
            exposed: false,
            width: 24.0,
            depth: 16.0,
            thickness: 1.5,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let internal_hit =
            solve_battery_fit(&context(&internal_weight_cfg, &board), Some(&cell), &map);
        assert!(internal_hit.findings.iter().any(|f| matches!(
            &f.reason,
            BatteryBlockReason::WeightOverlap { weight_id, exposed: false, .. } if weight_id == "w-int"
        )));

        let mut thin_exposed_cfg = fdm_cfg.clone();
        thin_exposed_cfg.attachments.weights.push(WeightBaySpec {
            id: "w-exp-thin".into(),
            name: "Exposed Thin Web".into(),
            exposed: true,
            width: 24.0,
            depth: 16.0,
            thickness: 1.0, // leaves 1.2 - 1.0 = 0.2 mm < 1.0 mm required web
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let thin_exp_hit =
            solve_battery_fit(&context(&thin_exposed_cfg, &board), Some(&cell), &map);
        assert!(thin_exp_hit.findings.iter().any(|f| matches!(
            &f.reason,
            BatteryBlockReason::WeightOverlap { weight_id, exposed: true, remaining_web_mm, .. }
                if weight_id == "w-exp-thin" && (*remaining_web_mm - 0.2).abs() < 1e-6
        )));

        // Narrow exposed weight whose fasteners hit the pocket must fail even with thick web.
        let mut narrow_exposed_cfg = fdm_cfg.clone();
        narrow_exposed_cfg.bottom_thickness = 3.5;
        narrow_exposed_cfg.attachments.weights.push(WeightBaySpec {
            id: "w-exp-fastener".into(),
            name: "Exposed Fastener Hit".into(),
            exposed: true,
            width: 24.0,
            depth: 16.0,
            thickness: 0.8,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let mut partial_cell = cell.clone();
        partial_cell.size.z = 2.0;
        let fastener_hit = solve_battery_fit(
            &context(&narrow_exposed_cfg, &board),
            Some(&partial_cell),
            &map,
        );
        assert!(
            fastener_hit.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::WeightOverlap {
                    weight_id,
                    exposed: true,
                    fastener_overlap: true,
                    ..
                } if weight_id == "w-exp-fastener"
            )),
            "{:?}",
            fastener_hit.findings
        );

        // Wide exposed weight with corner fasteners outside the pocket and >= 1.0 mm web passes.
        let mut wide_exposed_cfg = fdm_cfg.clone();
        wide_exposed_cfg.bottom_thickness = 3.5;
        wide_exposed_cfg.attachments.weights.push(WeightBaySpec {
            id: "w-exp-ok".into(),
            name: "Exposed Thick Web Wide".into(),
            exposed: true,
            width: 60.0,
            depth: 40.0,
            thickness: 0.8,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        // `floor_z = -2.0`, `pcb_bottom = -1.6`, 2.0 mm cell -> `battery_z = -3.6`,
        // leaving 3.5 - 1.6 = 1.9 mm floor stock and 1.1 mm web over the 0.8 mm weight,
        // with corner fasteners at (34|86, 19|51) clear of the centered cell pocket.
        let ok_res = solve_battery_fit(
            &context(&wide_exposed_cfg, &board),
            Some(&partial_cell),
            &map,
        );
        assert!(ok_res.recessed_in_floor);
        assert!(ok_res.findings.is_empty(), "{:?}", ok_res.findings);

        // 6. Bottom badge breakthrough and thin-web conflict checks; sufficient-web, disjoint, and top badges pass.
        let mut break_badge_cfg = fdm_cfg.clone();
        break_badge_cfg.attachments.badges.push(BadgeSpec {
            id: "b-break".into(),
            name: "Bottom Breakthrough Badge".into(),
            side: AttachmentSide::Bottom,
            width: 24.0,
            height: 16.0,
            thickness: 1.5, // leaves 1.2 - 1.5 = -0.3 mm web
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let break_hit = solve_battery_fit(&context(&break_badge_cfg, &board), Some(&cell), &map);
        assert!(
            break_hit.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::BadgeOverlap {
                    badge_id,
                    remaining_web_mm,
                    ..
                } if badge_id == "b-break" && (*remaining_web_mm - (-0.3)).abs() < 1e-6
            )),
            "{:?}",
            break_hit.findings
        );

        let mut thin_badge_cfg = fdm_cfg.clone();
        thin_badge_cfg.attachments.badges.push(BadgeSpec {
            id: "b-thin".into(),
            name: "Bottom Thin-Web Badge".into(),
            side: AttachmentSide::Bottom,
            width: 24.0,
            height: 16.0,
            thickness: 0.6, // leaves 1.2 - 0.6 = 0.6 mm < 1.0 mm required
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let thin_hit = solve_battery_fit(&context(&thin_badge_cfg, &board), Some(&cell), &map);
        assert!(
            thin_hit.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::BadgeOverlap {
                    badge_id,
                    remaining_web_mm,
                    ..
                } if badge_id == "b-thin" && (*remaining_web_mm - 0.6).abs() < 1e-6
            )),
            "{:?}",
            thin_hit.findings
        );

        let mut ok_badge_cfg = fdm_cfg.clone();
        ok_badge_cfg.bottom_thickness = 3.5;
        ok_badge_cfg.attachments.badges.push(BadgeSpec {
            id: "b-ok".into(),
            name: "Bottom Thick-Web Badge".into(),
            side: AttachmentSide::Bottom,
            width: 24.0,
            height: 16.0,
            thickness: 0.5, // leaves 1.9 - 0.5 = 1.4 mm >= 1.0 mm
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        ok_badge_cfg.attachments.badges.push(BadgeSpec {
            id: "b-disjoint".into(),
            name: "Bottom Disjoint Badge".into(),
            side: AttachmentSide::Bottom,
            width: 10.0,
            height: 10.0,
            thickness: 1.5,
            offset: Vec2 { x: 45.0, y: 0.0 },
        });
        ok_badge_cfg.attachments.badges.push(BadgeSpec {
            id: "b-top".into(),
            name: "Top Overlapping Badge".into(),
            side: AttachmentSide::Top,
            width: 24.0,
            height: 16.0,
            thickness: 1.5,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
        let badge_ok_res =
            solve_battery_fit(&context(&ok_badge_cfg, &board), Some(&partial_cell), &map);
        assert!(
            badge_ok_res.findings.is_empty(),
            "{:?}",
            badge_ok_res.findings
        );

        // 7. Strict CNC cutter expansion validates mounts & boundaries on flat-floor and wedge pockets.
        let mut cnc_cell = cell.clone();
        cnc_cell.size = Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        };
        cnc_cell.at = Vec2 { x: 60.0, y: 35.0 };
        cnc_cell.cable_exit = Vec2 { x: 75.0, y: 35.0 };
        cnc_cell.recess_in_floor = true;
        cnc_cell.recess_in_wedge = true;

        let mut cnc_cfg = fdm_cfg.clone();
        cnc_cfg.method = PlateMethod::Cnc;
        let mut cnc_proc =
            super::super::profiles::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        cnc_proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        cnc_proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        cnc_cfg.part_processes = Some(vec![cnc_proc]);

        // Unexpanded edge y = 45.3; CNC expanded (r = 1.5 mm -> clearance ~0.7213 mm) y = 45.7213.
        // Mount at y = 47.0 with r = 1.5 mm reaches down to y = 45.5 -> misses keepout, hits CNC pocket.
        let annulus_mount = [Mount {
            id: "cnc-annulus".into(),
            at: Vec2 { x: 60.0, y: 47.0 },
            kind: MountKind::Hole,
            hole_diameter: 3.0,
            boss_diameter: None,
            height: None,
        }];
        let mut cnc_flat_ctx = context(&cnc_cfg, &board);
        cnc_flat_ctx.mounts = &annulus_mount;
        let cnc_flat_hit = solve_battery_fit(&cnc_flat_ctx, Some(&cnc_cell), &map);
        assert!(
            cnc_flat_hit.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::MountOverlap(id) if id == "cnc-annulus"
            )),
            "{:?}",
            cnc_flat_hit.findings
        );

        let mut cnc_wedge_cfg = cnc_cfg.clone();
        cnc_wedge_cfg.exterior_profile.typing_angle_deg = 6.0;
        let mut cnc_wedge_ctx = context(&cnc_wedge_cfg, &board);
        cnc_wedge_ctx.mounts = &annulus_mount;
        let cnc_wedge_hit = solve_battery_fit(&cnc_wedge_ctx, Some(&cnc_cell), &map);
        assert!(
            cnc_wedge_hit.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::MountOverlap(id) if id == "cnc-annulus"
            )),
            "{:?}",
            cnc_wedge_hit.findings
        );

        // Near-edge cell: keepout y_max = 59.5 + 10 + 0.3 = 69.8 <= 70.0 (valid unexpanded),
        // but CNC pocket y_max = 59.5 + 10 + 0.7213 = 70.2213 > 70.0 (breaches boundary).
        let mut edge_cell = cnc_cell.clone();
        edge_cell.at = Vec2 { x: 60.0, y: 59.5 };
        edge_cell.cable_exit = Vec2 { x: 75.0, y: 59.5 };
        let cnc_edge_hit = solve_battery_fit(&context(&cnc_cfg, &board), Some(&edge_cell), &map);
        assert!(
            cnc_edge_hit
                .findings
                .iter()
                .any(|f| matches!(&f.reason, BatteryBlockReason::PocketContainment)),
            "{:?}",
            cnc_edge_hit.findings
        );

        // 8. Sub-chord exact CNC fillet tests: a bottom badge corner or contour clip
        // between chord samples (between r=1.495376 and r=1.500 mm) must be caught.
        let (pocket_ring, pocket_sampled) =
            build_battery_pocket_geometry(&cnc_cfg, "bottom", &board, &cnc_cell, None, 2.0);
        let (arc_center, arc_r) = pocket_ring
            .segments
            .iter()
            .find_map(|seg| match *seg {
                RingSegment::Arc { end, center, .. } if center.x > 60.0 && center.y > 35.0 => {
                    Some((center, crate::geometry2d::distance(center, end)))
                }
                _ => None,
            })
            .expect("top-right CNC fillet arc");
        let mut arc_angles: Vec<f64> = pocket_sampled
            .iter()
            .filter(|&&p| {
                p.x >= arc_center.x - 1e-6
                    && p.y >= arc_center.y - 1e-6
                    && (crate::geometry2d::distance(arc_center, p) - arc_r).abs() < 1e-2
            })
            .map(|p| (p.y - arc_center.y).atan2(p.x - arc_center.x))
            .collect();
        arc_angles.sort_by(f64::total_cmp);
        assert!(arc_angles.len() >= 4, "{arc_angles:?}");
        let mid_idx = arc_angles.len() / 2 - 1;
        let mid_theta = 0.5 * (arc_angles[mid_idx] + arc_angles[mid_idx + 1]);
        let dir = Vec2 {
            x: mid_theta.cos(),
            y: mid_theta.sin(),
        };
        // `board` center is (60, 35); place 6x6 badge whose lower-left corner is at
        // `arc_center + d_mm * dir`.
        let make_corner_badge = |id: &str, d_mm: f64| -> (Vec<Vec2>, BadgeSpec) {
            let corner = Vec2 {
                x: arc_center.x + d_mm * dir.x,
                y: arc_center.y + d_mm * dir.y,
            };
            let rect = vec![
                corner,
                Vec2 {
                    x: corner.x + 6.0,
                    y: corner.y,
                },
                Vec2 {
                    x: corner.x + 6.0,
                    y: corner.y + 6.0,
                },
                Vec2 {
                    x: corner.x,
                    y: corner.y + 6.0,
                },
            ];
            let spec = BadgeSpec {
                id: id.into(),
                name: id.into(),
                side: AttachmentSide::Bottom,
                width: 6.0,
                height: 6.0,
                thickness: 1.5, // deeper than 1.0 mm floor stock -> breakthrough if overlapped
                offset: Vec2 {
                    x: corner.x + 3.0 - 60.0,
                    y: corner.y + 3.0 - 35.0,
                },
            };
            (rect, spec)
        };
        let (sub_chord_rect, sub_chord_spec) = make_corner_badge("b-subchord", arc_r - 0.002);
        assert!(
            !crate::geometry2d::overlaps(&pocket_sampled, &sub_chord_rect),
            "control premise: chord polygon misses r = {} mm badge corner",
            arc_r - 0.002
        );
        let mut sub_chord_cfg = cnc_cfg.clone();
        sub_chord_cfg.attachments.badges.push(sub_chord_spec);
        let sub_chord_hit =
            solve_battery_fit(&context(&sub_chord_cfg, &board), Some(&cnc_cell), &map);
        assert!(
            sub_chord_hit.findings.iter().any(|f| matches!(
                &f.reason,
                BatteryBlockReason::BadgeOverlap { badge_id, .. } if badge_id == "b-subchord"
            )),
            "exact arc must catch sub-chord badge breakthrough: {:?}",
            sub_chord_hit.findings
        );

        let (_, clear_spec) = make_corner_badge("b-clear", arc_r + 0.002);
        let mut clear_badge_cfg = cnc_cfg.clone();
        clear_badge_cfg.attachments.badges.push(clear_spec);
        let clear_res =
            solve_battery_fit(&context(&clear_badge_cfg, &board), Some(&cnc_cell), &map);
        assert!(clear_res.findings.is_empty(), "{:?}", clear_res.findings);

        // Sub-chord slanted contour edge perpendicular to `dir`: chords stay inside, exact arc bulges outside.
        let chamfer_board = |d_mm: f64| -> Vec<Contour> {
            let m = Vec2 {
                x: arc_center.x + d_mm * dir.x,
                y: arc_center.y + d_mm * dir.y,
            };
            let k = m.x * dir.x + m.y * dir.y;
            let x_top = (k - 70.0 * dir.y) / dir.x;
            let y_right = (k - 120.0 * dir.x) / dir.y;
            vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 120.0, y: 0.0 },
                    Vec2 {
                        x: 120.0,
                        y: y_right,
                    },
                    Vec2 { x: x_top, y: 70.0 },
                    Vec2 { x: 0.0, y: 70.0 },
                ],
                hole: false,
            }]
        };
        let bulge_board = chamfer_board(arc_r - 0.002);
        assert!(
            polygon_within_contours(&pocket_sampled, &bulge_board),
            "control premise: chord polygon fits inside slanted contour"
        );
        let bulge_hit = solve_battery_fit(&context(&cnc_cfg, &bulge_board), Some(&cnc_cell), &map);
        assert!(
            bulge_hit
                .findings
                .iter()
                .any(|f| matches!(&f.reason, BatteryBlockReason::PocketContainment)),
            "exact arc must catch sub-chord boundary breach: {:?}",
            bulge_hit.findings
        );
        let bulge_clear = solve_battery_fit(
            &context(&cnc_cfg, &chamfer_board(arc_r + 0.002)),
            Some(&cnc_cell),
            &map,
        );
        assert!(
            bulge_clear.findings.is_empty(),
            "{:?}",
            bulge_clear.findings
        );
    }

    #[test]
    fn owner_excluding_query_hides_only_the_part_and_its_colon_children() {
        let c = rigid_configuration("board");
        let mut map = KeepoutMap::from_configuration(&c);
        let area = rectangle(10., 10., 30., 30.).points;
        for owner in [
            "mcu",
            "mcu:housing:left:0",
            "mcu:pins:left:p0",
            "mcu2",
            "other",
        ] {
            map.add_with_z(owner, KeepoutKind::ComponentBody, area.clone(), (-4., -1.6));
        }
        // An excluded low stackable obstacle no longer drags the ceiling down.
        map.add_with_z("mcu", KeepoutKind::HotswapSocket, area.clone(), (-6., -1.6));
        let filtered = OwnerExcludingQuery {
            query: &map,
            owner_id: "mcu",
        };
        let mut seen = Vec::new();
        filtered.visit_overlaps(&area, points_bounds(&area), &mut |owner, _, _| {
            seen.push(owner.to_owned());
        });
        seen.sort();
        seen.dedup();
        // `mcu2` shares a prefix but no colon boundary, so it survives.
        assert_eq!(seen, ["mcu2", "other"]);
        let (ceiling, limits) =
            filtered.battery_ceiling_z(&area, points_bounds(&area), c.clearance);
        assert_eq!(ceiling, map.pcb_bottom());
        assert!(limits.is_empty());
        let (plain_ceiling, _) =
            BatteryObstacleQuery::battery_ceiling_z(&map, &area, points_bounds(&area), c.clearance);
        assert!(plain_ceiling < map.pcb_bottom());
    }
}
