//! Battery envelope changes.
use super::super::validation::coordinate_is_valid;
use crate::mechanical::inputs::fit_battery;
use crate::mechanical::part_geometry::{resized_battery_exit, rotated_battery_exit};
use crate::mechanical::placement::BatteryFit;
use crate::model::*;
use boardstudio_core_mechanical_base::mechanical::battery_under_controller as under_controller;
use boardstudio_model::mechanical::change::{BatteryChange, MechanicalChange, MechanicalTarget};

/// Validates an under-controller battery target: identity, controller kind,
/// and same-board ownership. Manual batteries always pass.
fn validate_under_controller_target(
    configuration: &MechanicalConfiguration,
    document: &ProjectDoc,
) -> Result<(), String> {
    let Some(battery) = configuration.battery.as_ref() else {
        return Ok(());
    };
    let BatteryPlacement::UnderController { part_id } = &battery.placement else {
        return Ok(());
    };
    under_controller::resolve_under_controller_target(document, &configuration.board_id, part_id)
        .map(|_| ())
        .map_err(|error| error.message())
}

/// Auto-seats an under-controller cell template at its socket corridor
/// center, or explains why the cell cannot seat there.
fn auto_seat_under_controller(
    battery: &MechanicalBattery,
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    configuration: &MechanicalConfiguration,
) -> Result<MechanicalBattery, String> {
    let BatteryPlacement::UnderController { part_id } = &battery.placement else {
        return Err(
            "Auto-place reached under-controller seating without a controller target.".into(),
        );
    };
    let resolved_target = under_controller::resolve_under_controller_target(
        document,
        &configuration.board_id,
        part_id,
    )
    .map_err(|error| error.message())?;
    let resolved = under_controller::resolve_under_controller_mount(
        document,
        &configuration.board_id,
        resolved_target.part,
        resolved_target.definition,
        configuration.pcb_thickness,
    );
    if let Some(diagnostic) = under_controller::mount_diagnostic(
        part_id,
        resolved.mount_error.as_ref(),
        resolved.no_corridor.as_ref(),
    ) {
        return Err(diagnostic.message);
    }
    let (Some(mount), Some(corridor)) = (resolved.mount.as_ref(), resolved.corridor.as_ref())
    else {
        return Err(format!(
            "Controller {part_id:?} has no socket corridor to seat the battery in."
        ));
    };
    let contours = crate::mechanical::inputs::effective_document_with_contours(
        document,
        target,
        board_contours,
    )
    .map(|(_, contours)| contours)?;
    let closures: Vec<Mount> = configuration
        .active_closure_mounts()
        .map(|mount| mount.mount.clone())
        .collect();
    match under_controller::auto_seat_under_controller(
        battery,
        mount,
        corridor,
        configuration,
        &contours,
        &configuration.mounts,
        &closures,
    ) {
        Ok(seated) => Ok(seated),
        Err(diagnostic) => {
            // Geometric center + off-center grid failed: fall back to the
            // exact off-center grid search (dimension swap + keepout-aware
            // exact solves) before explaining. Uses configuration-level
            // keepouts (mounts/openings); switch-aware placement needs full
            // resolve context via `search_best_under_controller_placement`.
            if let Some(seated) = grid_fallback_under_controller(
                battery,
                part_id,
                mount,
                corridor,
                configuration,
                &contours,
                &closures,
            ) {
                return Ok(seated);
            }
            Err(diagnostic.message)
        }
    }
}

/// Exact off-center grid fallback for under-controller auto-place: runs
/// `search_best_under_controller_placement` (bounded corridor grid,
/// dimension swap, owner-filtered exact solves) with configuration-level
/// keepouts. Returns the best feasible seat, or `None` when nothing fits.
fn grid_fallback_under_controller(
    battery: &MechanicalBattery,
    part_id: &str,
    mount: &boardstudio_core_mechanical_base::mechanical::part_mount::ResolvedPartMount,
    corridor: &boardstudio_core_mechanical_base::mechanical::part_mount::UnderMcuCorridor,
    configuration: &MechanicalConfiguration,
    contours: &[Contour],
    closures: &[Mount],
) -> Option<MechanicalBattery> {
    use boardstudio_core_mechanical_base::mechanical::battery_fit::BatteryFitContext;
    use boardstudio_core_mechanical_base::mechanical::battery_search::{
        BatterySearchOptions, UnderControllerSearchTarget, search_best_under_controller_placement,
    };
    use boardstudio_core_mechanical_base::mechanical::keepouts::KeepoutMap;

    let map = KeepoutMap::from_configuration(configuration);
    let floor = map.pcb_bottom() - 2.0;
    let min_pocket_floor_mm =
        boardstudio_core_mechanical_base::mechanical::dfm::bottom_rules(configuration)
            .map_or(1.0, |rules| rules.min_pocket_floor.0)
            .max(1.0);
    let occupied_bands: Vec<(f64, f64)> = Vec::new();
    let ctx = BatteryFitContext {
        config: configuration,
        nominal_floor_z: floor,
        occupied_floor_z: floor,
        min_pocket_floor_mm,
        board_contours: contours,
        base_board_contours: None,
        frame_bounds: None,
        outer_contours: contours,
        mounts: &configuration.mounts,
        closure_mounts: closures,
        gasket_mode: boardstudio_core_mechanical_base::mechanical::rules::GasketSpec::of(
            &configuration.architecture,
        )
        .is_some(),
        occupied_bands: &occupied_bands,
    };
    let options = BatterySearchOptions {
        size: battery.size,
        cable_width: battery.cable_width,
        reference_pose: None,
        allowed_angles_deg: None,
        locked_local_exit: None,
        recess_in_wedge: battery.recess_in_wedge,
        follow_underside: battery.follow_underside,
        recess_in_floor: battery.recess_in_floor,
        search_margin_mm: configuration.clearance.max(0.5),
        preset: battery.preset.clone(),
        allow_dimension_swap: true,
    };
    let target = UnderControllerSearchTarget {
        part_id,
        mount,
        corridor,
    };
    search_best_under_controller_placement(&ctx, &map, &options, &target, None)
        .best
        .map(|ranked| ranked.battery)
}

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<Option<()>, String> {
    try_apply_battery(configuration, change, document, board_contours, target)
}

fn try_apply_battery(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::Battery(BatteryChange::SetEnabled(enabled)) => {
            if document
                .hardware
                .as_ref()
                .is_some_and(|hardware| hardware.transport == HardwareTransport::Wireless)
            {
                return Err(
                    "Wireless battery envelopes are managed by the wireless configuration.".into(),
                );
            }
            if *enabled {
                if configuration.battery.is_some() {
                    return Err("A battery envelope is already configured.".into());
                }
                let battery = crate::mechanical::inputs::manual_battery(
                    document,
                    board_contours,
                    target,
                    configuration,
                )?;
                configuration.battery = Some(battery);
            } else {
                if configuration.battery.is_none() {
                    return Err("There is no battery envelope to remove.".into());
                }
                configuration.battery = None;
            }
        }
        MechanicalChange::Battery(BatteryChange::SetPreset(preset)) => {
            let mut battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before choosing its size.")?;
            if let Some(id) = preset {
                let preset =
                    battery_preset(id).ok_or_else(|| format!("Unknown battery size {id:?}."))?;
                let fit = BatteryFit {
                    size: preset.size,
                    cable_width: battery.cable_width,
                    near: Some(battery.at),
                    preferred_angle_deg: Some(battery.angle_deg),
                    recess_in_wedge: battery.recess_in_wedge,
                    follow_underside: battery.follow_underside,
                    recess_in_floor: battery.recess_in_floor,
                };
                let recess_in_wedge = battery.recess_in_wedge;
                let follow_underside = battery.follow_underside;
                let recess_in_floor = battery.recess_in_floor;
                // A size that fits nowhere stays where it was, resized in place, so
                // the user can still drag it; resolution reports the conflict.
                battery = fit_battery(document, board_contours, target, configuration, &fit)?
                    .map(|fitted| MechanicalBattery {
                        recess_in_wedge,
                        follow_underside,
                        recess_in_floor,
                        placement: battery.placement.clone(),
                        ..fitted
                    })
                    .unwrap_or_else(|| MechanicalBattery {
                        cable_exit: resized_battery_exit(&battery, preset.size),
                        size: preset.size,
                        ..battery
                    });
            }
            battery.preset = preset.clone();
            configuration.battery = Some(battery);
        }
        MechanicalChange::Battery(BatteryChange::SetPlacement {
            at,
            cable_exit,
            angle_deg,
        }) => {
            for value in [at.x, at.y, cable_exit.x, cable_exit.y] {
                if !coordinate_is_valid(value) {
                    return Err("Battery positions must be finite and within ±1,000,000 mm.".into());
                }
            }
            if let Some(angle) = angle_deg
                && !(-360.0..=360.0).contains(angle)
            {
                return Err(
                    "Battery angle must be finite and between -360 and 360 degrees.".into(),
                );
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this move.")?;
            battery.at = *at;
            battery.cable_exit = *cable_exit;
            if let Some(angle) = angle_deg {
                battery.angle_deg = boardstudio_model::model::normalize_battery_angle_deg(*angle);
            }
        }
        MechanicalChange::Battery(BatteryChange::SetRecessInWedge(recess_in_wedge)) => {
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("Add a battery envelope before changing its wedge recess.")?;
            battery.recess_in_wedge = *recess_in_wedge;
        }
        MechanicalChange::Battery(BatteryChange::SetRecessInFloor(recess_in_floor)) => {
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("Add a battery envelope before changing its flat-floor recess.")?;
            battery.recess_in_floor = *recess_in_floor;
        }
        MechanicalChange::Battery(BatteryChange::SetFollowUnderside(follow_underside)) => {
            let mut battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before changing its sloped bay setting.")?;
            battery.follow_underside = *follow_underside;
            if *follow_underside
                && let Some(sloped) = crate::mechanical::part_geometry::sloped_plane_for_battery(
                    configuration,
                    &battery,
                )
            {
                let contours = crate::mechanical::inputs::effective_document_with_contours(
                    document,
                    target,
                    board_contours,
                )
                .map(|(_, contours)| contours)?;
                let envelope = crate::mechanical::part_geometry::effective_battery_keepout(
                    &battery,
                    Some(&sloped),
                    configuration.clearance,
                );
                let fits_here = crate::geometry2d::polygon_within_contours(&envelope, &contours)
                    && crate::geometry2d::inside_outline(battery.cable_exit, &contours);
                if !fits_here {
                    let fit = BatteryFit {
                        size: battery.size,
                        cable_width: battery.cable_width,
                        near: Some(battery.at),
                        preferred_angle_deg: Some(battery.angle_deg),
                        recess_in_wedge: battery.recess_in_wedge,
                        follow_underside: true,
                        recess_in_floor: battery.recess_in_floor,
                    };
                    if let Some(nudged) =
                        fit_battery(document, board_contours, target, configuration, &fit)?
                    {
                        battery = MechanicalBattery {
                            preset: battery.preset,
                            recess_in_wedge: battery.recess_in_wedge,
                            follow_underside: true,
                            recess_in_floor: battery.recess_in_floor,
                            placement: battery.placement.clone(),
                            ..nudged
                        };
                    }
                }
            }
            configuration.battery = Some(battery);
        }
        MechanicalChange::Battery(BatteryChange::SetSize(size)) => {
            for value in [size.x, size.y, size.z] {
                if !value.is_finite() || value < 0.1 {
                    return Err(
                        "Battery dimensions and cable width must be at least 0.1 mm.".into(),
                    );
                }
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            // A resized cell becomes a custom size and keeps its exit on the same edge.
            battery.cable_exit = resized_battery_exit(battery, *size);
            battery.size = *size;
            battery.preset = None;
        }
        MechanicalChange::Battery(BatteryChange::SetCableWidth(width)) => {
            if !width.is_finite() || *width < 0.1 {
                return Err("Battery dimensions and cable width must be at least 0.1 mm.".into());
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            battery.cable_width = Some(*width);
        }
        MechanicalChange::Battery(BatteryChange::SetPosition(at)) => {
            for value in [at.x, at.y] {
                if !coordinate_is_valid(value) {
                    return Err(
                        "Battery positions and cable exits must be finite and within ±1,000,000 mm."
                            .into(),
                    );
                }
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            // Moving the cell carries its cable exit along.
            battery.cable_exit.x += at.x - battery.at.x;
            battery.cable_exit.y += at.y - battery.at.y;
            battery.at = *at;
        }
        MechanicalChange::Battery(BatteryChange::SetCableExit(cable_exit)) => {
            for value in [cable_exit.x, cable_exit.y] {
                if !coordinate_is_valid(value) {
                    return Err(
                        "Battery positions and cable exits must be finite and within ±1,000,000 mm."
                            .into(),
                    );
                }
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            battery.cable_exit = *cable_exit;
        }
        MechanicalChange::Battery(BatteryChange::SetAngle(angle)) => {
            if !angle.is_finite() || !(-360.0..=360.0).contains(angle) {
                return Err(
                    "Battery angle must be finite and between -360 and 360 degrees.".into(),
                );
            }
            let battery = configuration
                .battery
                .as_mut()
                .ok_or("The battery envelope was removed before this field update.")?;
            // Rotating the cell carries its cable exit around the cell's own origin.
            let next = boardstudio_model::model::normalize_battery_angle_deg(*angle);
            battery.cable_exit = rotated_battery_exit(battery, next);
            battery.angle_deg = next;
        }
        MechanicalChange::Battery(BatteryChange::SetPlacementMode(mode)) => {
            configuration
                .battery
                .as_mut()
                .ok_or("Add a battery before selecting its mounting position.")?
                .placement = mode.clone();
        }
        MechanicalChange::Battery(BatteryChange::AutoPlace) => {
            let battery = configuration
                .battery
                .clone()
                .ok_or("Add a battery envelope before auto-placing it.")?;
            if matches!(battery.placement, BatteryPlacement::UnderController { .. }) {
                // Under-controller cells seat at their socket corridor, not
                // the open underside.
                let seated = auto_seat_under_controller(
                    &battery,
                    document,
                    board_contours,
                    target,
                    configuration,
                )?;
                configuration.battery = Some(seated);
            } else {
                let fit = BatteryFit {
                    size: battery.size,
                    cable_width: battery.cable_width,
                    near: None,
                    preferred_angle_deg: None,
                    recess_in_wedge: battery.recess_in_wedge,
                    follow_underside: battery.follow_underside,
                    recess_in_floor: battery.recess_in_floor,
                };
                let placed = fit_battery(document, board_contours, target, configuration, &fit)?
                    .ok_or_else(|| {
                        format!(
                            "No clear underside fits a {} × {} mm battery on this board.",
                            battery.size.x, battery.size.y
                        )
                    })?;
                configuration.battery = Some(MechanicalBattery {
                    preset: battery.preset,
                    recess_in_wedge: battery.recess_in_wedge,
                    follow_underside: battery.follow_underside,
                    recess_in_floor: battery.recess_in_floor,
                    placement: battery.placement.clone(),
                    ..placed
                });
            }
        }
        _ => return Ok(None),
    }
    validate_under_controller_target(configuration, document)?;
    Ok(Some(()))
}
