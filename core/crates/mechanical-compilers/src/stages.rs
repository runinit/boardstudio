//! Typed `resolve()` stage helpers: effective-config selection, the speculative
//! bezel-expansion probe, automatic battery resolution, and closure/suspension
//! seed mounting.
//!
//! Each helper takes explicit inputs and returns explicit outputs so the
//! orchestration in [`crate::resolve`] stays a readable stage pipeline.
//! Diagnostic content and ordering are unchanged: helpers push the same
//! findings the inline blocks produced.
use crate::construction;
use crate::mechanical::datums;
use crate::mechanical::inputs;
use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
use crate::mechanical::outline_prep::{self, BaseKeepouts, PlacementGeometry};
use crate::mechanical::placement;
use crate::mechanical::stack::resolve_profiles;
use crate::mechanical::types::MechanicalResolver;
use crate::model::*;

/// Resolve the effective configuration from authored part profiles,
/// returning the config plus any incompatible-switch family reports.
pub(super) fn select_effective_config(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> (MechanicalConfiguration, Vec<String>) {
    let profile_stage = resolve_profiles(document, config);
    profile_stage
        .map(|stage| (stage.config, stage.incompatible_switches))
        .unwrap_or_else(|| (config.clone(), Vec::new()))
}

/// Speculative bezel-expansion probe: when automatic closures do not fit the
/// resolved frame, retry placement against a wider frame grown for closure
/// bosses and keep whichever layout fits more closures.
///
/// Returns the winning `(frame_contours, placement, floor_z)`, applying the
/// winning assembly to `resolver.result` via [`outline_prep::probe_winning_bezel_frame`].
#[allow(clippy::too_many_arguments)]
pub(super) fn run_bezel_probe(
    resolver: &mut MechanicalResolver<'_>,
    contours: &[Contour],
    frame_contours: Vec<Contour>,
    placement: PlacementGeometry,
    base_keepouts: &BaseKeepouts,
    base_board_contours: Option<&[Contour]>,
    base_diagnostics: Vec<Finding>,
    proposals: Option<&mut placement::ClosureProposalCache>,
) -> (Vec<Contour>, PlacementGeometry, f64) {
    outline_prep::probe_winning_bezel_frame(
        resolver.document,
        resolver.config,
        contours,
        frame_contours,
        placement,
        base_keepouts,
        base_board_contours,
        &mut resolver.result.plate_contours,
        &mut resolver.result.diagnostics,
        resolver.result.generation_blocked,
        base_diagnostics,
        proposals,
    )
}

/// Resolve the automatic wireless battery against the settled keepouts,
/// using compiler-prepared canonical height inputs so tight `max_height_mm`
/// caps match final assembly resolution.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_automatic_battery(
    document: &ProjectDoc,
    effective_config: &mut MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    frame_contours: &[Contour],
    nominal_floor_z: f64,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &mut KeepoutMap,
    diagnostics: &mut Vec<Finding>,
) {
    if effective_config.battery.is_none() && inputs::wants_wireless_battery(document) {
        let (occupied_floor_z, occupied_bands) =
            outline_prep::occupied_bands_and_floor(effective_config, component_volumes);
        effective_config.battery = placement::battery_with_height_inputs(
            effective_config,
            contours,
            base,
            keepouts,
            Some(placement::BatterySearchHeightInputs {
                nominal_floor_z,
                occupied_floor_z,
                outer_contours: frame_contours,
                occupied_bands: &occupied_bands,
            }),
        );
        if let Some(battery) = &effective_config.battery {
            let sloped = crate::mechanical::part_geometry::sloped_plane_for_battery(
                effective_config,
                battery,
            );
            keepouts.add_battery_sloped(battery, sloped.as_ref(), effective_config.clearance);
        } else {
            diagnostics.push(inputs::battery_omitted_finding(&effective_config.board_id));
        }
    }
}

/// Architecture flags consumed by `resolve()` stages after seeding.
/// Computed once inside [`seed_closure_and_suspension_mounts`] so the
/// pipeline cannot drift from the seeding decisions.
pub(super) struct ClosureSeedFlags {
    pub sheet: bool,
    pub precision_plate_mount: bool,
}

/// Seed suggested closure mounts and automatic suspension mounts from the
/// settled keepouts. Replicates [`MechanicalResolver::issue`] output for the
/// `closure-count` warning inline (warnings never flip `generation_blocked`).
pub(super) fn seed_closure_and_suspension_mounts(
    document: &ProjectDoc,
    effective_config: &mut MechanicalConfiguration,
    result: &mut MechanicalAssembly,
    keepouts: &mut KeepoutMap,
    contours: &[Contour],
    datums: &datums::EnclosureDatums,
    proposals: Option<&mut placement::ClosureProposalCache>,
) -> ClosureSeedFlags {
    let gasket = effective_config.architecture.is_gasket();
    let sheet = construction::uses_sheet_bottom(effective_config);
    let tray = effective_config.architecture.is_tray();
    let precision_plate_mount = matches!(
        effective_config.architecture,
        EnclosureArchitecture::TopMount { .. } | EnclosureArchitecture::BottomMount { .. }
    );
    if !gasket && !tray && !precision_plate_mount {
        result.suggested_mounts = placement::closures_with_cache(
            effective_config,
            contours,
            &result.plate_contours,
            keepouts,
            effective_config.plate_to_pcb - datums.floor_z,
            proposals,
        )
        .into_iter()
        .map(|mount| ClosureMount::new(ClosureMountKind::Screw, mount))
        .collect();
        if effective_config.effective_closure_mounts().is_none() && !sheet {
            let switches = keepouts
                .entries()
                .iter()
                .filter(|entry| entry.kind == KeepoutKind::SwitchHousing)
                .count();
            if switches > 1 && result.suggested_mounts.len() < 4 {
                result.diagnostics.push(Finding {
                    id: "mechanical:closure-count".into(),
                    severity: Severity::Warning,
                    scope: Scope::Case,
                    message: "Fewer than four clear closure locations fit on this board.".into(),
                    target_ids: vec![],
                });
            }
        }
    }
    if effective_config.effective_closure_mounts().is_none()
        && !gasket
        && !sheet
        && !tray
        && !precision_plate_mount
    {
        for closure in &result.suggested_mounts {
            keepouts.add_mount(&closure.mount);
        }
        effective_config.closure_mounts = Some(result.suggested_mounts.clone());
    }
    if document.mechanical_auto
        && !gasket
        && !sheet
        && !crate::mechanical::rules::integrated_plate_frame(effective_config)
        && !precision_plate_mount
        && effective_config.mounts.is_empty()
        && keepouts
            .entries()
            .iter()
            .any(|entry| entry.kind == KeepoutKind::SwitchHousing)
    {
        if tray {
            effective_config.mounts =
                placement::tray_suspension_mounts(effective_config, contours, keepouts);
        } else {
            let hole = 2.2;
            let search = placement::MountSearch {
                material: contours,
                pcb: None,
                keepouts,
                clearance: effective_config.clearance,
                rim_margin: effective_config.clearance.max(0.2),
                upper_clearance: None,
            };
            effective_config.mounts = search.mounts(
                hole,
                hole / 2.0 + placement::radial_wall(effective_config),
                placement::target_count(contours).min(4),
                placement::AUTO_SUSPENSION_PREFIX,
            );
        }
        for mount in &mut effective_config.mounts {
            mount.kind = MountKind::Boss;
            mount.height = Some(if tray {
                datums.pcb_bottom - datums.floor_z
            } else {
                effective_config.plate_to_pcb - datums.floor_z
            });
        }
        result
            .suggested_suspension_mounts
            .clone_from(&effective_config.mounts);
    }
    ClosureSeedFlags {
        sheet,
        precision_plate_mount,
    }
}
