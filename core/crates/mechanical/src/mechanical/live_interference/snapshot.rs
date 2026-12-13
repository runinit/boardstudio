use super::types::{GasketTower, LiveClearanceSnapshot, MagneticShell, SnapshotKeepout, sanitized};
use crate::mechanical::inputs::MechanicalInputs;
use crate::mechanical::keepouts::KeepoutKind;
use crate::mechanical::tilt::SlopedUnderside;
use crate::model::*;
use boardstudio_model::mechanical::change::MountCollection;

/// Cached clearance context from the compiler-emitted `LivePlacementContext`
/// on `assembly`. Bare fixtures without `live_placement` fall back to inputs.
pub(super) fn build_live_snapshot_impl(
    _document: &ProjectDoc,
    inputs: &MechanicalInputs,
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    let config = &inputs.configuration;
    let live = assembly.live_placement.as_ref();
    let base_rings = live
        .map(|c| c.effective_board_contours.clone())
        .unwrap_or_else(|| inputs.board_contours.clone());
    let outer = live
        .map(|c| c.outer_shell_contours.clone())
        .unwrap_or_else(|| base_rings.clone());
    let keepout_of = |owner: String,
                      kind: KeepoutKind,
                      points: Vec<Vec2>,
                      bounds: (Vec2, Vec2),
                      circle: Option<(Vec2, f64)>,
                      z_range: (f64, f64),
                      courtyard_only: bool| SnapshotKeepout {
        owner,
        kind,
        points,
        bounds,
        circle,
        z_range,
        courtyard_only,
    };
    let keepouts = live
        .map(|c| {
            c.keepouts
                .iter()
                .map(|e| {
                    keepout_of(
                        e.owner.clone(),
                        map_kind(e.kind),
                        e.points.clone(),
                        e.bounds,
                        e.circle,
                        e.z_range,
                        e.courtyard_only,
                    )
                })
                .collect()
        })
        .unwrap_or_else(|| {
            crate::mechanical::keepouts::KeepoutMap::from_configuration(config)
                .entries()
                .iter()
                .map(|e| {
                    keepout_of(
                        e.owner.clone(),
                        e.kind,
                        e.points.clone(),
                        e.bounds,
                        e.circle,
                        e.z_range,
                        e.courtyard_only,
                    )
                })
                .collect()
        });
    let mut holes: Vec<Vec<Vec2>> = Vec::new();
    for contour in base_rings.iter().chain(outer.iter()).filter(|c| c.hole) {
        if !holes.contains(&contour.points) {
            holes.push(contour.points.clone());
        }
    }
    let mut supports = assembly.gasket_supports.clone();
    for s in &inputs.gasket_supports {
        if !supports.iter().any(|k| k.id == s.id) {
            supports.push(s.clone());
        }
    }
    let mut magnetic_rails = assembly.magnetic_rails.clone();
    for r in &inputs.magnetic_rails {
        if !magnetic_rails.iter().any(|k| k.id == r.id) {
            magnetic_rails.push(r.clone());
        }
    }
    let gasket_ctx = live.and_then(|c| c.gasket.as_ref());
    let closure_spec = live.and_then(|c| c.closure_spec.clone()).or_else(|| {
        crate::mechanical::gasket::GasketSpec::of(&config.architecture).map(|s| s.closure.clone())
    });
    let mut mounts: Vec<(Mount, MountCollection)> = config
        .mounts
        .iter()
        .cloned()
        .map(|m| (m, MountCollection::Suspension))
        .collect();
    let effective_closures = config.effective_closure_mounts();
    let mut closure_mounts: Vec<ClosureMount> = effective_closures.clone().unwrap_or_default();
    if effective_closures.is_none() || gasket_ctx.is_some() {
        for closure in &assembly.suggested_mounts {
            if let Some(existing) = closure_mounts
                .iter_mut()
                .find(|e| e.mount.id == closure.mount.id)
            {
                existing.clone_from(closure);
            } else {
                closure_mounts.push(closure.clone());
            }
        }
    }
    let mut closure_regions = std::collections::BTreeMap::new();
    if !matches!(closure_spec, Some(CaseClosureSpec::MagneticRails { .. })) {
        for closure in closure_mounts {
            if let Some(region_id) = closure.region_id {
                closure_regions.insert(closure.mount.id.clone(), region_id);
            }
            mounts.push((closure.mount, MountCollection::Closure));
        }
    }
    let (
        pcb_bottom,
        plate_bottom,
        suspension_top,
        stack_range,
        minimum_wall,
        settings_tolerance,
        travel_down,
        travel_up,
        travel_tolerance,
        tray_driver_radius,
        clearance,
    ) = match live.map(|c| c.datums) {
        Some(d) => (
            d.pcb_bottom,
            d.plate_bottom,
            d.suspension_top,
            d.stack_range,
            sanitized(d.minimum_wall),
            sanitized(d.settings_tolerance),
            sanitized(d.travel_down),
            sanitized(d.travel_up),
            sanitized(d.travel_tolerance),
            d.tray_driver_radius,
            sanitized(d.clearance),
        ),
        None => {
            let map = crate::mechanical::keepouts::KeepoutMap::from_configuration(config);
            let (mw, tol) = crate::mechanical::gasket::GasketSpec::of(&config.architecture).map_or(
                (
                    GasketTuningSpec::default().minimum_wall_mm,
                    GasketCompressionSpec::poron_default().tolerance_mm,
                ),
                |s| (s.tuning.minimum_wall_mm, s.compression.tolerance_mm),
            );
            let (td, tu, tt) = crate::mechanical::gasket::GasketSpec::of(&config.architecture)
                .map_or((0.0, 0.0, 0.0), |s| {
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
            (
                map.pcb_bottom(),
                map.plate_bottom(),
                map.suspension_top(),
                map.stack_range(),
                sanitized(mw) + sanitized(tol),
                sanitized(tol),
                td,
                tu,
                tt,
                tray,
                sanitized(config.clearance),
            )
        }
    };
    let magnetic_shell = live
        .and_then(|c| c.magnetic_shell.as_ref())
        .map(|shell| MagneticShell {
            floor: shell.floor,
            seam: shell.seam,
            roof: shell.roof,
            step_interior: shell.step_interior.clone(),
            top_cutouts: shell.top_cutouts.clone(),
            gasket_tower: gasket_ctx.and_then(|g| g.tower).map(|t| GasketTower {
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
        });
    let battery_sloped_plane = live
        .and_then(|c| c.battery_underside_plane)
        .and_then(|spec| {
            SlopedUnderside::from_plane(spec.origin, spec.normal).map(|mut plane| {
                plane.origin.z += spec.floor_offset_mm / plane.cos;
                plane
            })
        });
    LiveClearanceSnapshot {
        keepouts,
        base_rings,
        outer,
        holes,
        supports,
        tracks: assembly.gasket_tracks.clone(),
        magnetic_rails,
        closure_spec,
        magnetic_shell,
        closure_sites: assembly.closure_sites.clone(),
        mounts,
        closure_regions,
        battery: config.battery.clone(),
        clearance,
        gasket_pad_inner: sanitized(gasket_ctx.map_or(0.0, |g| g.pad_inner)),
        gasket_upper_z: gasket_ctx.and_then(|g| g.upper_z_band),
        gasket_style: gasket_ctx.map(|g| g.style),
        gasket_tadpole_stem: gasket_ctx.and_then(|g| g.tadpole_stem),
        minimum_wall,
        settings_tolerance,
        pcb_bottom,
        plate_bottom,
        suspension_top,
        stack_range,
        travel_down,
        travel_up,
        travel_tolerance,
        tray_driver_radius,
        battery_sloped_plane,
    }
}

fn map_kind(kind: LiveKeepoutKind) -> KeepoutKind {
    match kind {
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
