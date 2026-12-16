use super::types::{LiveClearanceSnapshot, fallback_datums, keepout_from_live, sanitized};
use crate::mechanical::inputs::MechanicalInputs;
use crate::mechanical::tilt::SlopedUnderside;
use crate::model::*;
use boardstudio_model::mechanical::change::MountCollection;

/// Cached clearance context from the compiler-emitted `LivePlacementContext`
/// on `assembly`. Bare fixtures without `live_placement` fall back to inputs.
pub(super) fn build_live_snapshot_impl(
    document: &ProjectDoc,
    inputs: &MechanicalInputs,
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    let config = &inputs.configuration;
    // Pre-resolve evaluated under-controller mounts once (same target/board
    // checks and `evaluated_part` contacts as committed resolve) so draft fit
    // blocks cross-board targets and filters same-board hardware identically.
    let under_controller_mounts =
        boardstudio_core_mechanical_base::mechanical::battery_under_controller::resolve_board_under_controller_mounts(
            document,
            &config.board_id,
            config.pcb_thickness,
        );
    let live = assembly.live_placement.as_ref();
    let base_rings = live.map_or_else(
        || inputs.board_contours.clone(),
        |c| c.effective_board_contours.clone(),
    );
    let outer = live.map_or_else(|| base_rings.clone(), |c| c.outer_shell_contours.clone());
    // Structural skeleton preserved directly by the compiler; bare fixtures
    // without it fall back to the exterior (flush behavior).
    let structural = live.map_or_else(
        || outer.clone(),
        |c| {
            if c.structural_shell_contours.is_empty() {
                outer.clone()
            } else {
                c.structural_shell_contours.clone()
            }
        },
    );
    let (keepouts, datums) = if let Some(context) = live {
        let mut datums = context.datums;
        datums.minimum_wall = sanitized(datums.minimum_wall);
        (
            context.keepouts.iter().map(keepout_from_live).collect(),
            datums,
        )
    } else {
        let map = crate::mechanical::keepouts::KeepoutMap::from_configuration(config);
        (map.entries().to_vec(), fallback_datums(config, &map))
    };
    let mut holes: Vec<Vec<Vec2>> = Vec::new();
    for contour in base_rings
        .iter()
        .chain(structural.iter())
        .chain(outer.iter())
        .filter(|c| c.hole)
    {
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
    let mut closure_mounts: Vec<_> = config.active_closure_mounts().collect();
    if !config.has_authored_closure_mounts() || gasket_ctx.is_some() {
        for closure in &assembly.suggested_mounts {
            if let Some(existing) = closure_mounts
                .iter_mut()
                .find(|e| e.mount.id == closure.mount.id)
            {
                *existing = closure;
            } else {
                closure_mounts.push(closure);
            }
        }
    }
    let mut closure_regions = std::collections::BTreeMap::new();
    if !matches!(closure_spec, Some(CaseClosureSpec::MagneticRails { .. })) {
        for closure in closure_mounts {
            if let Some(region_id) = &closure.region_id {
                closure_regions.insert(closure.mount.id.clone(), region_id.clone());
            }
            mounts.push((closure.mount.clone(), MountCollection::Closure));
        }
    }
    let magnetic_shell = live.and_then(|c| c.magnetic_shell.clone());
    let gasket_tower = magnetic_shell
        .as_ref()
        .and(gasket_ctx)
        .and_then(|g| g.tower);
    let battery_sloped_plane = live
        .and_then(|c| c.battery_underside_plane)
        .and_then(|spec| {
            SlopedUnderside::from_plane(spec.origin, spec.normal).map(|mut plane| {
                plane.origin.z += spec.floor_offset_mm / plane.cos;
                plane
            })
        });
    let battery_fit_context = live.and_then(|c| c.battery_fit.clone());
    LiveClearanceSnapshot {
        keepouts,
        base_rings,
        outer,
        structural,
        holes,
        supports,
        tracks: assembly.gasket_tracks.clone(),
        magnetic_rails,
        closure_spec,
        magnetic_shell,
        gasket_tower,
        closure_sites: assembly.closure_sites.clone(),
        mounts,
        closure_regions,
        battery: config.battery.clone(),
        clearance: sanitized(datums.clearance),
        gasket_pad_inner: sanitized(gasket_ctx.map_or(0.0, |g| g.pad_inner)),
        gasket_upper_z: gasket_ctx.and_then(|g| g.upper_z_band),
        gasket_style: gasket_ctx.map(|g| g.style),
        gasket_tadpole_stem: gasket_ctx.and_then(|g| g.tadpole_stem),
        minimum_wall: datums.minimum_wall,
        settings_tolerance: sanitized(datums.settings_tolerance),
        pcb_bottom: datums.pcb_bottom,
        plate_bottom: datums.plate_bottom,
        suspension_top: datums.suspension_top,
        stack_range: datums.stack_range,
        travel_down: sanitized(datums.travel_down),
        travel_up: sanitized(datums.travel_up),
        travel_tolerance: sanitized(datums.travel_tolerance),
        tray_driver_radius: datums.tray_driver_radius,
        battery_sloped_plane,
        battery_fit_context,
        active_floor_z: None,
        materialize_closure_span: false,
        config: Some(config.clone()),
        under_controller_mounts,
    }
}
