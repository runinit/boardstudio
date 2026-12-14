use super::types::{
    LiveClearanceSnapshot, MagneticShell, SnapshotDatums, SnapshotKeepout, sanitized,
};
use crate::mechanical::inputs::MechanicalInputs;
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
    let base_rings = live.map_or_else(
        || inputs.board_contours.clone(),
        |c| c.effective_board_contours.clone(),
    );
    let outer = live.map_or_else(|| base_rings.clone(), |c| c.outer_shell_contours.clone());
    let keepouts: Vec<SnapshotKeepout> = live.map_or_else(
        || {
            crate::mechanical::keepouts::KeepoutMap::from_configuration(config)
                .entries()
                .iter()
                .map(SnapshotKeepout::from_entry)
                .collect()
        },
        |c| c.keepouts.iter().map(SnapshotKeepout::from_live).collect(),
    );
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
    let datums = live.map_or_else(
        || SnapshotDatums::from_config(config),
        |c| SnapshotDatums::from_live(c.datums),
    );
    let magnetic_shell = live
        .and_then(|c| c.magnetic_shell.as_ref())
        .map(|shell| MagneticShell::from_live(shell, gasket_ctx.and_then(|g| g.tower)));
    let battery_sloped_plane = live
        .and_then(|c| c.battery_underside_plane)
        .and_then(|spec| {
            SlopedUnderside::from_plane(spec.origin, spec.normal).map(|mut plane| {
                plane.origin.z += spec.floor_offset_mm / plane.cos;
                plane
            })
        });
    let battery_fit_context = live.and_then(|c| c.battery_fit.clone()).or_else(|| {
        let occupied_floor_z = keepouts
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    crate::mechanical::keepouts::KeepoutKind::ComponentBody
                        | crate::mechanical::keepouts::KeepoutKind::ModuleVolume
                )
            })
            .map(|e| e.z_range.0)
            .fold(-config.pcb_thickness, f64::min);
        let bottom_foam_z = -config.pcb_thickness - config.bottom_foam_thickness;
        let mut nominal_floor_z = bottom_foam_z.min(occupied_floor_z);
        if crate::mechanical::dfm::bottom_rules(config).is_some() {
            nominal_floor_z = nominal_floor_z.min(-config.pcb_thickness - 2.5);
        }
        for e in keepouts
            .iter()
            .filter(|e| e.kind == crate::mechanical::keepouts::KeepoutKind::PortAccessCorridor)
        {
            nominal_floor_z = nominal_floor_z.min(e.z_range.0);
        }
        let min_pocket_floor_mm = crate::mechanical::dfm::bottom_rules(config)
            .map_or(1.0, |r| r.min_pocket_floor.0)
            .max(1.0);
        let mut input = crate::mechanical::datums::DatumSolveInput::new(config, nominal_floor_z);
        input.occupied_floor_z = occupied_floor_z;
        input.battery_height = config.battery_height();
        let d = crate::mechanical::datums::EnclosureDatums::solve(input);
        let top_z = d.enclosure_top_for_config(config).max(d.plate_top);
        let frame_bounds =
            SlopedUnderside::has_underside_tilt(&config.exterior_profile).then(|| {
                let src = if outer.is_empty() {
                    &base_rings
                } else {
                    &outer
                };
                crate::geometry2d::contour_bounds(src)
            });
        Some(LiveBatteryFitContext {
            frame_bounds,
            nominal_floor_z,
            occupied_floor_z,
            min_pocket_floor_mm,
            accepted_enclosure_height_mm: assembly
                .enclosure_height_mm
                .unwrap_or(top_z - d.bottom_z),
            accepted_floor_z: d.floor_z,
            accepted_bottom_z: assembly.enclosure_z_span.map_or(d.bottom_z, |(lo, _)| lo),
            accepted_top_z: assembly.enclosure_z_span.map_or(top_z, |(_, hi)| hi),
            base_board_contours: None,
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
        clearance: datums.clearance,
        gasket_pad_inner: sanitized(gasket_ctx.map_or(0.0, |g| g.pad_inner)),
        gasket_upper_z: gasket_ctx.and_then(|g| g.upper_z_band),
        gasket_style: gasket_ctx.map(|g| g.style),
        gasket_tadpole_stem: gasket_ctx.and_then(|g| g.tadpole_stem),
        minimum_wall: datums.minimum_wall,
        settings_tolerance: datums.settings_tolerance,
        pcb_bottom: datums.pcb_bottom,
        plate_bottom: datums.plate_bottom,
        suspension_top: datums.suspension_top,
        stack_range: datums.stack_range,
        travel_down: datums.travel_down,
        travel_up: datums.travel_up,
        travel_tolerance: datums.travel_tolerance,
        tray_driver_radius: datums.tray_driver_radius,
        battery_sloped_plane,
        battery_fit_context,
        config: Some(config.clone()),
    }
}
