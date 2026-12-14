use super::placement_draft::{MagnetPocketGeometry, MagneticRailGeometry};
use super::types::{
    DragTarget, LiveClearanceSnapshot, is_magnet_mount, magnetic_min_wall,
    mount_z_band_for_snapshot, sanitized,
};
use crate::geometry2d::*;
use crate::mechanical::gasket::gasket_pad_footprint;
use crate::mechanical::keepouts::mount_radius;
use crate::model::*;
use boardstudio_model::mechanical::change::MountCollection;

/// One lowered footprint: polygon plus optional circle fast path over one Z band.
pub(super) struct LoweredShape {
    pub(super) points: Vec<Vec2>,
    pub(super) bounds: (Vec2, Vec2),
    pub(super) circle: Option<(Vec2, f64)>,
    pub(super) z_band: (f64, f64),
    pub(super) required: f64,
    pub(super) ignore_keycap: bool,
}

/// A `DragTarget` lowered to shared shapes plus ignore/wall parameters.
pub(super) struct Lowered {
    pub(super) target_id: String,
    pub(super) shapes: Vec<LoweredShape>,
    pub(super) ignore_owners: Vec<String>,
    pub(super) ignore_battery_keepout: bool,
    pub(super) wall_required: f64,
}

pub(super) fn valid_band(z: (f64, f64)) -> Option<(f64, f64)> {
    (z.0.is_finite() && z.1.is_finite() && z.1 > z.0).then_some(z)
}

pub(super) fn shape(points: Vec<Vec2>, z_band: (f64, f64), required: f64) -> Option<LoweredShape> {
    if !is_finite_polygon(&points) {
        return None;
    }
    Some(LoweredShape {
        bounds: points_bounds(&points),
        points,
        circle: None,
        z_band: valid_band(z_band)?,
        required: sanitized(required),
        ignore_keycap: false,
    })
}

pub(super) fn circle_shape(
    at: Vec2,
    radius: f64,
    z_band: (f64, f64),
    required: f64,
) -> Option<LoweredShape> {
    if !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let mut lowered = shape(
        regular_polygon(at, radius, radius, 32, true),
        z_band,
        required,
    )?;
    lowered.circle = Some((at, radius));
    Some(lowered)
}

pub(super) fn magnet_pocket_geometry(
    snapshot: &LiveClearanceSnapshot,
    mount: &Mount,
    board_id: &str,
) -> Option<MagnetPocketGeometry> {
    let Some(CaseClosureSpec::Magnets { depth_mm, .. }) = snapshot.closure_spec else {
        return None;
    };
    let shell = snapshot.magnetic_shell.as_ref()?;
    let pocket_radius = shell
        .magnet_pocket_radius
        .unwrap_or(mount.hole_diameter / 2.0);
    let land_radius = mount.boss_diameter.map_or_else(
        || pocket_radius + magnetic_min_wall(snapshot),
        |diameter| (diameter / 2.0).max(pocket_radius),
    );
    if !mount.at.is_finite()
        || !pocket_radius.is_finite()
        || pocket_radius <= 0.0
        || !land_radius.is_finite()
    {
        return None;
    }
    Some(MagnetPocketGeometry {
        mount_id: mount.id.clone(),
        board_id: board_id.to_owned(),
        at: mount.at,
        pocket_radius,
        land_radius,
        lower_z_band: valid_band(
            shell
                .lower_pocket
                .unwrap_or((shell.seam - depth_mm, shell.seam)),
        )?,
        upper_z_band: valid_band(
            shell
                .upper_pocket
                .unwrap_or((shell.seam, shell.seam + depth_mm)),
        )?,
        land_z_band: valid_band((shell.floor, shell.seam)),
    })
}

pub(super) fn magnetic_rail_geometry(
    snapshot: &LiveClearanceSnapshot,
    rail: &ResolvedMagneticRail,
    board_id: &str,
) -> Option<MagneticRailGeometry> {
    let shell = snapshot.magnetic_shell.as_ref()?;
    if ![rail.at, rail.tangent, rail.normal, rail.channel_center]
        .iter()
        .all(|point| point.is_finite())
        || ![
            rail.length,
            rail.channel_width,
            rail.land_width,
            rail.pocket_depth,
        ]
        .iter()
        .all(|dim| dim.is_finite() && *dim > 0.0)
        || (distance(rail.tangent, Vec2::default()) - 1.0).abs() > 1e-6
        || (distance(rail.normal, Vec2::default()) - 1.0).abs() > 1e-6
        || (rail.tangent.x * rail.normal.x + rail.tangent.y * rail.normal.y).abs() > 1e-6
    {
        return None;
    }
    let wall = magnetic_min_wall(snapshot);
    let inner = (rail.channel_center.x - rail.at.x) * rail.normal.x
        + (rail.channel_center.y - rail.at.y) * rail.normal.y
        - wall
        - rail.channel_width / 2.0;
    let land_footprint = gasket_pad_footprint(
        rail.at,
        rail.tangent,
        rail.normal,
        rail.length + 2.0 * wall,
        rail.land_width,
        inner,
    );
    let channel_footprint = rail_channel_footprint(rail, shell.lower_bar_rounded);
    if !is_finite_polygon(&channel_footprint) || !is_finite_polygon(&land_footprint) {
        return None;
    }
    Some(MagneticRailGeometry {
        rail_id: rail.id.clone(),
        board_id: board_id.to_owned(),
        profile: rail.profile,
        at: rail.at,
        channel_center: rail.channel_center,
        tangent: rail.tangent,
        normal: rail.normal,
        length: rail.length,
        channel_width: rail.channel_width,
        pocket_depth: rail.pocket_depth,
        land_width: rail.land_width,
        channel_footprint,
        upper_channel_footprint: (shell.lower_bar_rounded != shell.upper_bar_rounded)
            .then(|| rail_channel_footprint(rail, shell.upper_bar_rounded)),
        land_footprint,
        disc_centers: match rail.profile {
            MagneticRailProfile::DiscArray { .. } => rail.disc_centers.clone(),
            MagneticRailProfile::Bar { .. } => Vec::new(),
        },
        lower_z_band: valid_band(rail.lower_z_band)?,
        upper_z_band: valid_band(rail.upper_z_band)?,
        land_z_band: valid_band((shell.floor, shell.seam))?,
    })
}

pub(super) fn rail_channel_footprint(rail: &ResolvedMagneticRail, rounded: bool) -> Vec<Vec2> {
    let radius = rail.channel_width / 2.0;
    if rounded {
        // The stadium is the convex hull of its two end discs. Sample in the
        // rail frame so reflection preserves its cardinal extrema.
        let half_span = ((rail.length - rail.channel_width) / 2.0).max(0.0);
        let circle = regular_polygon(Vec2::default(), radius, radius, 32, true);
        return convex_hull(
            [-half_span, half_span]
                .into_iter()
                .flat_map(|end| {
                    circle.iter().map(move |point| {
                        add(
                            rail.channel_center,
                            add(
                                scale(rail.tangent, end + point.x),
                                scale(rail.normal, point.y),
                            ),
                        )
                    })
                })
                .collect(),
        );
    }
    gasket_pad_footprint(
        rail.channel_center,
        rail.tangent,
        rail.normal,
        rail.length,
        rail.channel_width,
        -radius,
    )
}

fn lower_magnet_mount(snapshot: &LiveClearanceSnapshot, mount: &Mount) -> Option<Lowered> {
    let pocket = magnet_pocket_geometry(snapshot, mount, "")?;
    Some(Lowered {
        target_id: mount.id.clone(),
        shapes: vec![
            circle_shape(
                pocket.at,
                pocket.land_radius,
                pocket.land_z_band.unwrap_or(pocket.lower_z_band),
                snapshot.clearance,
            )?,
            circle_shape(
                pocket.at,
                pocket.pocket_radius,
                pocket.upper_z_band,
                snapshot.clearance,
            )?,
        ],
        ignore_owners: vec![mount.id.clone()],
        ignore_battery_keepout: false,
        wall_required: 0.0,
    })
}

pub(super) fn lower_rail(
    snapshot: &LiveClearanceSnapshot,
    rail: &ResolvedMagneticRail,
) -> Option<Lowered> {
    let geometry = magnetic_rail_geometry(snapshot, rail, "")?;
    let mut shapes = vec![shape(
        geometry.land_footprint,
        geometry.land_z_band,
        snapshot.clearance,
    )?];
    match rail.profile {
        MagneticRailProfile::Bar { .. } => shapes.push(shape(
            geometry
                .upper_channel_footprint
                .unwrap_or(geometry.channel_footprint),
            geometry.upper_z_band,
            snapshot.clearance,
        )?),
        MagneticRailProfile::DiscArray { .. } => {
            shapes.extend(geometry.disc_centers.into_iter().filter_map(|at| {
                circle_shape(
                    at,
                    rail.channel_width / 2.0,
                    geometry.upper_z_band,
                    snapshot.clearance,
                )
            }))
        }
    }
    Some(Lowered {
        target_id: rail.id.clone(),
        shapes,
        ignore_owners: vec![rail.id.clone()],
        ignore_battery_keepout: false,
        wall_required: 0.0,
    })
}

/// Compiled gasket pad footprint (plan §3.3): spans
/// `[pad_inner, pad_inner + width]` outward along `normal` from `at`, via
/// the compiler's own `gasket_pad_footprint`; `None` for degenerate geometry.
pub(super) fn support_points(
    snapshot: &LiveClearanceSnapshot,
    support: &MechanicalGasketSupport,
) -> Option<Vec<Vec2>> {
    if !support.at.is_finite()
        || !support.tangent.is_finite()
        || !support.normal.is_finite()
        || !support.length.is_finite()
        || support.length <= 0.0
        || !support.width.is_finite()
        || support.width <= 0.0
        || !snapshot.gasket_pad_inner.is_finite()
        || snapshot.gasket_pad_inner < 0.0
        || distance(support.tangent, Vec2 { x: 0.0, y: 0.0 }) <= 1e-9
        || distance(support.normal, Vec2 { x: 0.0, y: 0.0 }) <= 1e-9
    {
        return None;
    }
    let points = gasket_pad_footprint(
        support.at,
        support.tangent,
        support.normal,
        support.length,
        support.width,
        snapshot.gasket_pad_inner,
    );
    is_finite_polygon(&points).then_some(points)
}

pub(super) fn tadpole_pin_geometry(
    snapshot: &LiveClearanceSnapshot,
    support: &MechanicalGasketSupport,
) -> Option<super::placement_draft::TadpolePinGeometry> {
    if snapshot.gasket_style != Some(GasketStyle::Tadpole)
        || !support.at.is_finite()
        || !support.normal.is_finite()
        || !support.width.is_finite()
        || support.width <= 0.0
        || !snapshot.gasket_pad_inner.is_finite()
        || snapshot.gasket_pad_inner < 0.0
        || distance(support.normal, Vec2 { x: 0.0, y: 0.0 }) <= 1e-9
    {
        return None;
    }
    let pin_at = add(
        support.at,
        scale(
            support.normal,
            snapshot.gasket_pad_inner + support.width / 2.0,
        ),
    );
    if !pin_at.is_finite() {
        return None;
    }
    let (bulb_radius, stem_radius) = crate::mechanical::gasket::tadpole_pin_radii(support.width);
    let (stem_z_band, stem_explosion_group) = match snapshot.gasket_tadpole_stem {
        Some((band, group)) => (Some(band), group),
        None => (None, ExplosionGroup::Plate),
    };
    Some(super::placement_draft::TadpolePinGeometry {
        pin_at,
        bulb_radius,
        stem_radius,
        stem_z_band,
        stem_explosion_group,
    })
}

pub(super) fn is_self_or_pair(
    target: &MechanicalGasketSupport,
    sibling: &MechanicalGasketSupport,
) -> bool {
    sibling.id == target.id
        || target.pair_id.as_deref() == Some(sibling.id.as_str())
        || sibling.pair_id.as_deref() == Some(target.id.as_str())
        || (target.pair_id.is_some() && target.pair_id == sibling.pair_id)
}

/// The support's compiled tower footprint follows the pad when it moves.
pub(super) fn gasket_tower_shape(
    snapshot: &LiveClearanceSnapshot,
    support: &MechanicalGasketSupport,
) -> Option<LoweredShape> {
    let tower = snapshot.magnetic_shell.as_ref()?.gasket_tower.as_ref()?;
    shape(
        gasket_pad_footprint(
            support.at,
            support.tangent,
            support.normal,
            support.length + tower.extra_length,
            tower.width,
            tower.inner,
        ),
        tower.z_band,
        snapshot.clearance,
    )
}

pub(super) fn battery_keepout_and_band(
    snapshot: &LiveClearanceSnapshot,
    battery: &MechanicalBattery,
) -> (
    Vec<Vec2>,
    (f64, f64),
    Option<crate::mechanical::battery_fit::BatteryFitResult>,
) {
    if let Some(fit) = snapshot.solve_battery_fit(battery) {
        let band = fit.collision_z_band;
        let points = fit.keepout_polygon.clone();
        (points, band, Some(fit))
    } else {
        let sloped = (battery.recess_in_wedge && battery.follow_underside)
            .then_some(snapshot.battery_sloped_plane.as_ref())
            .flatten();
        let points = crate::mechanical::part_geometry::effective_battery_keepout(
            battery,
            sloped,
            snapshot.clearance,
        );
        (
            points,
            (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom),
            None,
        )
    }
}

fn widened(snapshot: &LiveClearanceSnapshot, z: (f64, f64)) -> (f64, f64) {
    (
        z.0 - snapshot.travel_down - snapshot.travel_tolerance,
        z.1 + snapshot.travel_up + snapshot.travel_tolerance,
    )
}

pub(super) fn lower(snapshot: &LiveClearanceSnapshot, target: &DragTarget) -> Option<Lowered> {
    match target {
        DragTarget::GasketSupport { support } => {
            if !support.z.is_finite() || !support.thickness.is_finite() || support.thickness <= 0.0
            {
                return None;
            }
            // Group 4: gasket travel widens the Z band without sweeping XY.
            let z = widened(snapshot, (support.z, support.z + support.thickness));
            let required = snapshot.clearance.max(snapshot.settings_tolerance);
            let mut ignore_owners = vec![support.id.clone()];
            if let Some(pair) = snapshot
                .supports
                .iter()
                .find(|sibling| sibling.id != support.id && is_self_or_pair(support, sibling))
            {
                ignore_owners.push(pair.id.clone());
            }
            let shapes = if let Some(pin) = tadpole_pin_geometry(snapshot, support) {
                let mut parts = vec![circle_shape(pin.pin_at, pin.bulb_radius, z, required)?];
                if let Some(stem) = pin.stem_z_band
                    && let Some(stem_shape) =
                        circle_shape(pin.pin_at, pin.stem_radius, stem, required)
                {
                    parts.push(stem_shape);
                }
                if let Some(upper) = snapshot.gasket_upper_z
                    && let Some(upper_shape) = circle_shape(
                        pin.pin_at,
                        pin.bulb_radius,
                        widened(snapshot, upper),
                        required,
                    )
                {
                    parts.push(upper_shape);
                }
                parts
            } else {
                let points = support_points(snapshot, support)?;
                let mut parts = vec![shape(points.clone(), z, required)?];
                // The upper pad (when the style seats one) drags with the support
                // on the same footprint above the carrier.
                if let Some(upper) = snapshot.gasket_upper_z
                    && let Some(upper_shape) = shape(points, widened(snapshot, upper), required)
                {
                    parts.push(upper_shape);
                }
                parts
            };
            Some(Lowered {
                target_id: support.id.clone(),
                shapes,
                ignore_owners,
                ignore_battery_keepout: false,
                wall_required: snapshot.minimum_wall,
            })
        }
        DragTarget::GasketTab { tab_id, outline, z } => Some(Lowered {
            target_id: tab_id.clone(),
            shapes: vec![shape(
                outline.clone(),
                widened(snapshot, *z),
                snapshot.clearance,
            )?],
            ignore_owners: vec![tab_id.clone()],
            ignore_battery_keepout: false,
            wall_required: snapshot.minimum_wall,
        }),
        DragTarget::MagneticRail { rail } => lower_rail(snapshot, rail),
        DragTarget::Mount { mount, collection } if is_magnet_mount(snapshot, *collection) => {
            lower_magnet_mount(snapshot, mount)
        }
        DragTarget::Mount { mount, collection } => {
            if !mount.at.is_finite() {
                return None;
            }
            let radius = mount_radius(mount)?;
            let band = mount_z_band_for_snapshot(snapshot, mount, *collection);
            let required = snapshot.clearance.max(0.2);
            let mut shapes = vec![circle_shape(mount.at, radius, band, required)?];
            // Tray standoffs also test the driver-access radius above the PCB,
            // mirroring `MountSearch::upper_clearance` (keycaps ignored there).
            if *collection == MountCollection::Suspension
                && let Some(driver_radius) = snapshot.tray_driver_radius
                && let Some(mut upper) = circle_shape(
                    mount.at,
                    driver_radius,
                    (snapshot.pcb_bottom, snapshot.stack_range.1),
                    0.0,
                )
            {
                upper.ignore_keycap = true;
                shapes.push(upper);
            }
            // The boss radius already carries the radial wall around the hole
            // (`hole/2 + radial_wall`) and the wall boundary is the structural
            // skeleton, so the wall only owes the placement setback beyond the
            // boss edge — requiring a further `radial_wall` double-counts it.
            Some(Lowered {
                target_id: mount.id.clone(),
                shapes,
                ignore_owners: vec![mount.id.clone()],
                ignore_battery_keepout: false,
                wall_required: required,
            })
        }
        DragTarget::Port {
            opening_id,
            points,
            z,
        } => Some(Lowered {
            target_id: opening_id.clone(),
            shapes: vec![shape(points.clone(), *z, snapshot.clearance)?],
            ignore_owners: vec![opening_id.clone()],
            ignore_battery_keepout: false,
            wall_required: snapshot.clearance,
        }),
        DragTarget::Battery { battery } => {
            if !battery.at.is_finite()
                || !battery.cable_exit.is_finite()
                || !battery.angle_deg.is_finite()
                || ![battery.size.x, battery.size.y, battery.size.z]
                    .iter()
                    .all(|value| value.is_finite() && *value > 0.0)
            {
                return None;
            }
            // The keepout envelope already carries the clearance margin, so no
            // extra clearance is required against it (as in `placement::battery`).
            let (points, z_band, _) = battery_keepout_and_band(snapshot, battery);
            Some(Lowered {
                target_id: "battery".into(),
                shapes: vec![shape(points, z_band, 0.0)?],
                ignore_owners: Vec::new(),
                ignore_battery_keepout: true,
                wall_required: 0.0,
            })
        }
        DragTarget::Component {
            part_id,
            footprint,
            z,
        } => Some(Lowered {
            target_id: part_id.clone(),
            shapes: vec![shape(footprint.clone(), *z, snapshot.clearance)?],
            ignore_owners: vec![part_id.clone()],
            ignore_battery_keepout: false,
            wall_required: snapshot.clearance,
        }),
    }
}
