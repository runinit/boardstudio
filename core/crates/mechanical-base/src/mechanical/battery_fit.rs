//! Candidate evaluation in board coordinates. The caller owns the spatial index and draft peers.
use super::{
    battery::*,
    datums::{DatumSolveInput, EnclosureDatums},
    dfm,
    keepouts::{KeepoutKind, KeepoutMap},
    rules::{GasketFoam, GasketSettings, GasketSpec},
    tilt::{ResolvedUnderside, SlopedUnderside},
};
use crate::{
    geometry2d::{contour_bounds, inside_outline, points_bounds, polygon_within_contours},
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
    fn battery_ceiling_z(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        clearance: f64,
    ) -> (f64, Vec<LimitingObstacle>) {
        let pcb = self.pcb_bottom();
        let mut lowest = pcb;
        let mut limits = vec![];
        self.visit_overlaps(points, bounds, &mut |owner, kind, (z, _)| {
            if kind.is_switch_underside() && z < pcb - 1e-6 && z <= lowest {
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
    fn overlaps_excluding_battery(
        &self,
        points: &[Vec2],
        bounds: (Vec2, Vec2),
        z_min: f64,
        z_max: f64,
    ) -> Option<BatteryObstacleHit> {
        let mut hit: Option<BatteryObstacleHit> = None;
        self.visit_overlaps(points, bounds, &mut |owner, kind, z_range| {
            if owner != "battery"
                && kind != KeepoutKind::BatteryAndCable
                && z_range.0 < z_max - 1e-6
                && z_range.1 > z_min + 1e-6
                && hit.as_ref().is_none_or(|h| {
                    (owner, kind, z_range) < (h.owner_id.as_str(), h.kind, h.z_range)
                })
            {
                hit = Some(BatteryObstacleHit {
                    owner_id: owner.into(),
                    kind,
                    z_range,
                });
            }
        });
        hit
    }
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
    InvalidDimensions,
    MountOverlap(String),
    ObstacleIntersection(BatteryObstacleHit),
    PocketFloor { stock_mm: f64, required_mm: f64 },
    InvalidDatums,
    ClosureReach(String),
    SandwichLayer(String),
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
    pub envelope_polygon: Vec<Vec2>,
    pub keepout_polygon: Vec<Vec2>,
    pub battery_ceiling_z: f64,
    pub floor_z: f64,
    pub bottom_z: f64,
    pub deepest_bottom_z: f64,
    pub enclosure_top_z: f64,
    pub enclosure_height_mm: f64,
    pub recessed_in_wedge: bool,
    pub sloped: bool,
    pub gasket_clearance_mm: f64,
    pub limiting_obstacles: Vec<LimitingObstacle>,
    pub findings: Vec<BatteryFitFinding>,
}

pub fn sandwich_elevations(layers: &[StackLayerSpec], d: &EnclosureDatums) -> Vec<f64> {
    let anchor = layers
        .iter()
        .position(|l| l.kind == StackLayerKind::SwitchPlate);
    let mut elevations = vec![d.bottom_z; layers.len() + 1];
    let start = anchor.unwrap_or(0);
    if anchor.is_some() {
        elevations[start] = d.plate_bottom;
        for i in (0..start).rev() {
            elevations[i] = elevations[i + 1] - layers[i].thickness;
        }
    }
    for i in start..layers.len() {
        elevations[i + 1] = elevations[i] + layers[i].thickness;
    }
    elevations
}
pub fn solid_layer(l: &StackLayerSpec) -> bool {
    l.kind == StackLayerKind::ClosedPlate
        || (l.kind == StackLayerKind::Diffuser && l.inset.is_none())
}
pub fn layer_intersects(l: &StackLayerSpec, z: f64, (lo, hi): (f64, f64)) -> bool {
    z < hi - 1e-6 && z + l.thickness > lo + 1e-6
}

fn stack_span(
    layers: &[StackLayerSpec],
    d: &EnclosureDatums,
    occupied_floor: f64,
    findings: &mut Vec<BatteryFitFinding>,
) -> (f64, f64) {
    let zs = sandwich_elevations(layers, d);
    if layers.is_empty()
        || zs
            .windows(2)
            .any(|p| !p[0].is_finite() || !p[1].is_finite() || p[0] >= p[1])
    {
        findings.push(BatteryBlockReason::InvalidDatums.into());
        return (d.bottom_z, d.plate_top);
    }
    let band = (d.battery_z, d.battery_z + d.battery_height);
    if d.battery_height > 0. {
        let first = findings.len();
        if band.0 < zs[0] - 1e-6 {
            findings.push(BatteryBlockReason::BelowBottom.into());
        }
        for (l, &z) in layers.iter().zip(&zs) {
            if solid_layer(l) && layer_intersects(l, z, band) {
                findings.push(BatteryBlockReason::SandwichLayer(l.id.clone()).into());
            }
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
            let additional_mm = zs[i] - band.0.min(occupied_floor);
            let mut revised = layers.to_vec();
            revised[i].thickness += additional_mm;
            let next = sandwich_elevations(&revised, d);
            if additional_mm > 0.
                && additional_mm.is_finite()
                && next[0] <= band.0
                && next.windows(2).all(|p| p[0] < p[1] && p[1].is_finite())
                && revised.iter().zip(next).all(|(l, z)| {
                    !solid_layer(l)
                        || (!layer_intersects(l, z, band)
                            && !layer_intersects(l, z, (occupied_floor, d.pcb_top)))
                })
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

// Use the same sampled cutter path as sculpting/wedge. A strict CNC fillet
// can change which point first meets the floor, even at identical cell yaw.
fn pocket_points(
    ctx: &BatteryFitContext<'_>,
    cell: &MechanicalBattery,
    d: &EnclosureDatums,
    plane: &SlopedUnderside,
) -> Vec<Vec2> {
    let c = ctx.config;
    let slope = d.battery_sloped.then_some(plane);
    let radius = dfm::cavity_corner_radius(c, "bottom", d.floor_z - d.battery_z);
    let points = effective_battery_keepout(cell, slope, dfm::cavity_clearance(c.clearance, radius));
    if let Some(r) = radius
        && let Some(outer) = ctx
            .outer_contours
            .iter()
            .filter(|p| !p.hole)
            .find(|p| polygon_contains(&p.points, cell.at))
            .or_else(|| ctx.outer_contours.iter().find(|p| !p.hole))
        && let Some(((_, sampled), _)) =
            crate::case::fillet_profile_with_arcs(&outer.points, std::slice::from_ref(&points), r)
        && let Some(path) = sampled.into_iter().next()
    {
        return path;
    }
    points
}

fn wedge(
    ctx: &BatteryFitContext<'_>,
    d: &EnclosureDatums,
    zero: SlopedUnderside,
    cell: Option<&MechanicalBattery>,
    findings: &mut Vec<BatteryFitFinding>,
) -> Option<(f64, Option<Pose3>)> {
    let pocket = cell
        .filter(|_| d.battery_recessed && d.floor_z > d.battery_z + 1e-6)
        .map(|b| (b, pocket_points(ctx, b, d, &zero)));
    let min = ctx.min_pocket_floor_mm;
    let ceiling = d.battery_z + d.battery_height;
    let limit = pocket.as_ref().map(|(b, p)| {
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
    if let Some((b, p)) = pocket {
        let stock = if d.battery_sloped {
            let cap =
                (ceiling - plane.sloped_battery_top_offset(b) - plane.height_at(b.at)) * plane.cos;
            let entry = (d.floor_z - 1e-3 - plane.max_height_under_polygon(&p)) * plane.cos;
            ctx.config.bottom_thickness.min(cap).min(entry)
        } else {
            plane.perpendicular_thickness(&p, d.battery_z)
        };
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
    Some((r.z_deepest, pose))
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
    query: &impl BatteryObstacleQuery,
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
        }
    }
    let d = EnclosureDatums::solve_for_candidate(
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
    let mut top = d.enclosure_top_for_config(c).max(d.plate_top);
    let mut can_wedge = true;
    if let EnclosureArchitecture::Sandwich { layers } = &c.architecture {
        (bottom, top) = stack_span(layers, &d, ctx.occupied_floor_z, &mut findings);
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
        if cell.is_some() && !d.battery_recessed {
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
            Ok(vertical) => {
                top = vertical.parting + vertical.top_height;
                bottom = vertical.bottom_z;
            }
            Err(message) => findings.push(BatteryBlockReason::ClosureReach(message).into()),
        }
    }
    let mut pose = None;
    if can_wedge
        && let Some(plane) = shell_tilt
        && let Some((deep, p)) = wedge(ctx, &d, plane, cell, &mut findings)
    {
        bottom = deep;
        pose = p;
    }
    let mut physical_z_band = (d.battery_z, d.battery_z + d.battery_height);
    if let Some(b) = cell {
        if let Some(p) = pose {
            physical_z_band = physical_band(b, p);
        }
        if let Some(hit) = query.overlaps_excluding_battery(
            &keepout_polygon,
            points_bounds(&keepout_polygon),
            physical_z_band.0,
            physical_z_band.1 + d.battery_gasket_clearance,
        ) {
            findings.push(BatteryBlockReason::ObstacleIntersection(hit).into());
        }
    }
    BatteryFitResult {
        pose,
        physical_z_band,
        envelope_polygon,
        keepout_polygon,
        battery_ceiling_z,
        floor_z: d.floor_z,
        bottom_z: d.bottom_z,
        deepest_bottom_z: bottom,
        enclosure_top_z: top,
        enclosure_height_mm: top - bottom,
        recessed_in_wedge: d.battery_recessed,
        sloped: d.battery_sloped,
        gasket_clearance_mm: d.battery_gasket_clearance,
        limiting_obstacles,
        findings,
        datums: d,
        underside_tilt,
    }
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
}
