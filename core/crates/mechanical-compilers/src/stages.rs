//! Typed `resolve()` stage helpers: effective-config selection, the speculative
//! bezel-expansion probe, automatic battery resolution, and closure/suspension
//! seed mounting.
//!
//! Each helper takes explicit inputs and returns explicit outputs so the
//! orchestration in [`crate::resolve`] stays a readable stage pipeline.
//! Diagnostic content and ordering are unchanged: helpers push the same
//! findings the inline blocks produced.
use crate::compilers::shared as compilers;
use crate::construction;
use crate::mechanical::datums;
use crate::mechanical::inputs;
use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
use crate::mechanical::outline_prep::PlacementGeometry;
use crate::mechanical::placement;
use crate::mechanical::profiles::empty_assembly;
use crate::mechanical::stack::{frame_dimensions_are_valid, resolve_profiles};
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
/// winning assembly to `resolver.result` exactly as the inline probe did.
// Eight explicit stage inputs (the project-wide proposal cache rides along so
// repeated probe/seed searches hit it); bundling them would only obscure the
// pipeline.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_bezel_probe(
    resolver: &mut MechanicalResolver<'_>,
    board: &Board,
    contours: &[Contour],
    frame_contours: Vec<Contour>,
    mut placement: PlacementGeometry,
    base_board_contours: Option<&[Contour]>,
    base_diagnostics: Vec<Finding>,
    mut proposals: Option<&mut placement::ClosureProposalCache>,
) -> (Vec<Contour>, PlacementGeometry, f64) {
    let mut frame_contours = frame_contours;
    let mut floor_z = placement.floor_z;
    let precision_plate_mount = matches!(
        resolver.config.architecture,
        Some(EnclosureArchitecture::TopMount { .. } | EnclosureArchitecture::BottomMount { .. })
    );
    let gasket = compilers::is_gasket_architecture(resolver.config);
    let sheet = construction::uses_sheet_bottom(resolver.config);
    let monolithic_tray = compilers::is_monolithic_tray(resolver.config);
    // Note: keep auto bezel expansion before finalizing battery/closures if closure bezel needs space.
    if !gasket
        && !sheet
        && !monolithic_tray
        && !precision_plate_mount
        && resolver.config.effective_closure_mounts().is_none()
    {
        let switches = placement
            .keepouts
            .entries()
            .iter()
            .filter(|entry| entry.kind == KeepoutKind::SwitchHousing)
            .count();
        let initial = placement::closures_with_cache(
            resolver.config,
            contours,
            &resolver.result.plate_contours,
            &placement.keepouts,
            resolver.config.plate_to_pcb - floor_z,
            proposals.as_deref_mut(),
        );
        if switches >= 1
            && initial.len() < placement::target_count(contours)
            && frame_dimensions_are_valid(resolver.config)
        {
            // Expand only the case bezel outward so closure bosses can sit outside a snug PCB
            // without slicing into PCB corners.
            let closure_boss_r = 2.7 / 2.0 + placement::radial_wall(resolver.config);
            let extra = 2.0 * closure_boss_r + resolver.config.clearance.max(0.2) + 0.6;
            // The speculative probe below resets the plate outline; keep the
            // resolved plate (with switch cutouts) so a rejected expansion
            // leaves no side effects.
            let pre_probe_plate = resolver.result.plate_contours.clone();
            let expanded_frame = resolver.resolve_frame_contours_with_offset(contours, extra);
            // A recessed tray keeps its captive PCB-outline plate even when the
            // bezel grows; every other architecture plates the expanded frame.
            let expanded_plate = if let Some(base) = base_board_contours {
                base.to_vec()
            } else if compilers::is_monolithic_tray(resolver.config) {
                contours.to_vec()
            } else {
                expanded_frame.clone()
            };
            let mut expanded_resolver = MechanicalResolver {
                document: resolver.document,
                config: resolver.config,
                result: MechanicalAssembly {
                    diagnostics: base_diagnostics,
                    plate_contours: expanded_plate,
                    ..empty_assembly(resolver.document.revision, contours)
                },
            };
            let expanded_placement =
                expanded_resolver.prepare_placement(board, contours, &expanded_frame);
            let expanded_closures = placement::closures_with_cache(
                expanded_resolver.config,
                contours,
                &expanded_resolver.result.plate_contours,
                &expanded_placement.keepouts,
                expanded_resolver.config.plate_to_pcb - expanded_placement.floor_z,
                proposals,
            );
            if expanded_closures.len() > initial.len() {
                frame_contours = expanded_frame;
                placement = expanded_placement;
                floor_z = placement.floor_z;
                resolver.result = expanded_resolver.result;
            } else {
                resolver.result.plate_contours = pre_probe_plate;
            }
        }
    }
    (frame_contours, placement, floor_z)
}

/// Resolve the automatic wireless battery against the settled keepouts,
/// mirroring the inline battery block.
pub(super) fn apply_automatic_battery(
    document: &ProjectDoc,
    effective_config: &mut MechanicalConfiguration,
    contours: &[Contour],
    base: Option<&[Contour]>,
    keepouts: &mut KeepoutMap,
    diagnostics: &mut Vec<Finding>,
) {
    if effective_config.battery.is_none() && inputs::wants_wireless_battery(document) {
        effective_config.battery = placement::battery(effective_config, contours, base, keepouts);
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
    pub gasket: bool,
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
    let gasket = compilers::is_gasket_architecture(effective_config);
    let sheet = construction::uses_sheet_bottom(effective_config);
    let monolithic_tray = compilers::is_monolithic_tray(effective_config);
    let precision_plate_mount = matches!(
        effective_config.architecture,
        Some(EnclosureArchitecture::TopMount { .. } | EnclosureArchitecture::BottomMount { .. })
    );
    if !gasket && !monolithic_tray && !precision_plate_mount {
        result.suggested_mounts = placement::closures_with_cache(
            effective_config,
            contours,
            &result.plate_contours,
            keepouts,
            effective_config.plate_to_pcb - datums.floor_z,
            proposals,
        );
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
        && !monolithic_tray
        && !precision_plate_mount
    {
        for mount in &result.suggested_mounts {
            keepouts.add_mount(mount);
        }
        effective_config.closure_mounts = Some(result.suggested_mounts.clone());
    }
    if document.mechanical_auto
        && matches!(
            effective_config.mount,
            MechanicalMount::Tray | MechanicalMount::Rigid
        )
        && !sheet
        && !effective_config.integrated_plate_frame
        && !precision_plate_mount
        && effective_config.mounts.is_empty()
        && keepouts
            .entries()
            .iter()
            .any(|entry| entry.kind == KeepoutKind::SwitchHousing)
    {
        if effective_config.mount == MechanicalMount::Tray {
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
            mount.height = Some(if effective_config.mount == MechanicalMount::Tray {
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
        gasket,
        sheet,
        precision_plate_mount,
    }
}
