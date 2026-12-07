use super::types::{DragTarget, LiveClearanceSnapshot, mount_top, sanitized};
use crate::geometry2d::*;
use crate::mechanical::keepouts::{mount_radius, mount_z_band};
use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalMountCollection;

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
    pub(super) wall_required: f64,
}

pub(super) fn valid_band(z: (f64, f64)) -> Option<(f64, f64)> {
    (z.0.is_finite() && z.1.is_finite() && z.1 > z.0).then_some(z)
}

fn shape(points: Vec<Vec2>, z_band: (f64, f64), required: f64) -> Option<LoweredShape> {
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

fn circle_shape(at: Vec2, radius: f64, z_band: (f64, f64), required: f64) -> Option<LoweredShape> {
    let mut lowered = shape(
        regular_polygon(at, radius, radius, 32, true),
        z_band,
        required,
    )?;
    lowered.circle = Some((at, radius));
    Some(lowered)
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
    let points = crate::mechanical::gasket::gasket_pad_footprint(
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
            wall_required: snapshot.minimum_wall,
        }),
        DragTarget::Mount { mount, collection } => {
            if !mount.at.is_finite() {
                return None;
            }
            let radius = mount_radius(mount)?;
            let band = mount_z_band(
                mount,
                mount_top(snapshot, mount, *collection),
                snapshot.stack_range,
            );
            let required = snapshot.clearance.max(0.2);
            let mut shapes = vec![circle_shape(mount.at, radius, band, required)?];
            // Tray standoffs also test the driver-access radius above the PCB,
            // mirroring `MountSearch::upper_clearance` (keycaps ignored there).
            if *collection == MechanicalMountCollection::Suspension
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
            // (`hole/2 + radial_wall`) and `outer` is the shell exterior, so
            // the wall only owes the placement setback beyond the boss edge —
            // requiring a further `radial_wall` double-counts it.
            Some(Lowered {
                target_id: mount.id.clone(),
                shapes,
                ignore_owners: vec![mount.id.clone()],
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
            wall_required: snapshot.clearance,
        }),
        DragTarget::Battery { battery } => {
            if !battery.at.is_finite()
                || !battery.cable_exit.is_finite()
                || ![battery.size.x, battery.size.y, battery.size.z]
                    .iter()
                    .all(|value| value.is_finite() && *value > 0.0)
            {
                return None;
            }
            // The keepout envelope already carries the clearance margin, so no
            // extra clearance is required against it (as in `placement::battery`).
            let points =
                crate::mechanical::part_geometry::battery_keepout(battery, snapshot.clearance);
            Some(Lowered {
                target_id: "battery".into(),
                shapes: vec![shape(
                    points,
                    (snapshot.pcb_bottom - battery.size.z, snapshot.pcb_bottom),
                    0.0,
                )?],
                ignore_owners: vec!["battery".into()],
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
            wall_required: snapshot.clearance,
        }),
    }
}
