//! Default configurations and application of one typed mechanical change.
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalTarget,
};

use super::identity::IdentityFloor;
use super::processes::{initial_switch_family, normalize_processes, profile_family};
use super::validation::dimension_skips_process_normalization;
pub use crate::mechanical::profiles::default_configuration;
use crate::model::*;

pub(super) mod construction;
pub(super) mod gaskets;
pub(super) mod magnetic_rails;
pub(super) mod mounts;
pub(super) mod openings;
pub(super) mod profiles;
pub(super) mod types;

/// Reference defaults for a board that has no stored configuration.
///
/// Ports the adapter's `case_settings::initial_settings` family selection, plate
/// and foam derivation, board thickness and standard process overrides onto the
/// Core-owned default helpers.
pub(super) fn apply_change(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    document: &mut ProjectDoc,
    board_contours: &[BoardContours],
    target: &MechanicalTarget,
    identity_floor: IdentityFloor,
    changed: &mut Vec<String>,
) -> Result<(), String> {
    let board_id = &super::projection::target_board_id(document, target)?;
    let previous = configuration.clone();
    // Each domain owns its variants; exactly one handles the change. Anything
    // else is a lifecycle change, which the staged apply routes elsewhere.
    // Construction alone mutates the document (gasket-tab auto-placement and
    // part socket/stack mounting properties).
    let handled = construction::try_apply(
        configuration,
        change,
        &mut *document,
        board_contours,
        target,
        board_id,
        changed,
    )?
    .is_some()
        || mounts::try_apply(configuration, change, document, identity_floor, changed)?.is_some()
        || openings::try_apply(configuration, change, identity_floor, changed)?.is_some()
        || gaskets::try_apply(configuration, change, changed)?.is_some()
        || magnetic_rails::try_apply(configuration, change, changed)?.is_some()
        || profiles::try_apply(configuration, change, document, board_id, changed)?.is_some();
    if !handled {
        return Err("This change is handled by the mechanical edit lifecycle.".into());
    }

    let family =
        profile_family(configuration).or_else(|| initial_switch_family(document, board_id));
    let new_plate_thickness = match change {
        MechanicalChange::SetDimension {
            field: MechanicalDimension::PlateThickness,
            value,
        } => Some(*value),
        MechanicalChange::SetProcessThickness { part_id, thickness } if part_id == "plate" => {
            Some(*thickness)
        }
        MechanicalChange::SetSwitchFamily { .. } => Some(configuration.plate_thickness),
        _ => None,
    };
    if let Some(new_plate_thickness) = new_plate_thickness
        && let Some(family) = family
    {
        let previous_gap =
            crate::mechanical::profiles::mounting_datum(family) - previous.plate_thickness;
        configuration.plate_to_pcb =
            crate::mechanical::profiles::mounting_datum(family) - new_plate_thickness;
        for profile in &mut configuration.profiles {
            if profile.switch_family == Some(family) {
                profile.plate_to_pcb = configuration.plate_to_pcb;
            }
        }
        if previous.plate_foam_thickness > 0.0
            && (previous.plate_foam_thickness
                - crate::mechanical::profiles::default_plate_foam_thickness(previous_gap))
            .abs()
                < 0.001
        {
            configuration.plate_foam_thickness =
                crate::mechanical::profiles::default_plate_foam_thickness(
                    configuration.plate_to_pcb,
                );
        }
    }
    // A change that leaves the effective configuration untouched is a no-op, so the
    // process normalization side effect must not materialize an empty override list.
    if *configuration == previous {
        return Ok(());
    }
    if !skip_process_normalization(change) {
        normalize_processes(configuration, change);
    }
    Ok(())
}

/// What one mechanical change does to derived state: whether it normalizes
/// the layer processes afterwards, and whether it can create, move or remove
/// generated clearance geometry.
///
/// Process normalization and generated-closure projection classify the same
/// variants along different axes: most settings edits normalize the layer
/// processes without moving generated holes, while geometry edits move holes
/// without touching processes. One table answers both so the two
/// classifications cannot drift apart. (Outline-cache invalidation follows the
/// projection arm with one exception - `SetArchitecture` transitions place or
/// remove outline-relevant gasket-tab parts - handled in `affects_outline`.)
///
/// Only the clearance dimension changes a generated closure-hole diameter, so
/// it is the one `SetDimension` field that projects; battery, opening and
/// closure-hardware dimensions never do. The pair lifecycle always projects:
/// linking, unlinking and the per-feature localize/omit/rejoin actions move
/// mounts, closure mounts, openings and gasket supports into and out of each
/// half's ordinary configuration, so the generated holes the projection
/// derives can appear, disappear or move.
pub(super) fn change_effects(change: &MechanicalChange) -> (bool, bool) {
    match change {
        // Geometry that projects but never normalizes: openings, mount
        // repositioning, gasket placement and reset.
        MechanicalChange::AddOpening
        | MechanicalChange::RemoveOpening { .. }
        | MechanicalChange::AddOpeningVertex { .. }
        | MechanicalChange::RemoveOpeningVertex { .. }
        | MechanicalChange::SetOpeningDimension { .. }
        | MechanicalChange::SetMountPosition { .. }
        | MechanicalChange::SetGasketSupportPlacement { .. }
        | MechanicalChange::ResetGasketPlacement
        | MechanicalChange::SetMagneticRailPlacement { .. }
        | MechanicalChange::RemoveMagneticRailPlacement { .. }
        | MechanicalChange::ResetMagneticRailPlacement => (false, true),
        // Pure settings that normalize without moving generated holes.
        MechanicalChange::SetMethod(_)
        | MechanicalChange::SetMount(_)
        | MechanicalChange::SetBottomStyle(_)
        | MechanicalChange::SetMiddleFrame(_)
        | MechanicalChange::SetIntegratedPlateFrame(_)
        | MechanicalChange::SetTrayProfile(_)
        | MechanicalChange::SetTrayRimHeight(_)
        | MechanicalChange::SetArchitecture(_)
        | MechanicalChange::SetAttachments(_)
        | MechanicalChange::SetExteriorProfile(_)
        | MechanicalChange::SetGasketSupportDimension { .. }
        | MechanicalChange::SetGasketSupportUnlinked { .. }
        | MechanicalChange::AddProcessOverride { .. }
        | MechanicalChange::RemoveProcessOverride { .. }
        | MechanicalChange::SetProcessMethod { .. }
        | MechanicalChange::SetProcessMaterial { .. }
        | MechanicalChange::SetManufacturingPreset { .. }
        | MechanicalChange::SetProcessThickness { .. } => (true, false),
        // Geometry that does both: mounts, closure mounts, profiles and the pair
        // lifecycle (whose normalization arm is unreachable but kept normalizing).
        MechanicalChange::Enable
        | MechanicalChange::Disable
        | MechanicalChange::ResetToDefaults
        | MechanicalChange::InitializeClosures
        | MechanicalChange::AddMount { .. }
        | MechanicalChange::AddSuggestedClosureMounts(_)
        | MechanicalChange::SetMountCollection { .. }
        | MechanicalChange::AdoptClosurePositions(_)
        | MechanicalChange::SetMountDimension { .. }
        | MechanicalChange::SetMountKind { .. }
        | MechanicalChange::RemoveMount { .. }
        | MechanicalChange::AssignSwitchProfile { .. }
        | MechanicalChange::AssignStabilizerProfile { .. }
        | MechanicalChange::AssignImportedGeometryProfile { .. }
        | MechanicalChange::UpdateProfile(_)
        | MechanicalChange::RemoveProfile { .. }
        | MechanicalChange::SetSwitchFamily { .. }
        | MechanicalChange::LinkMirrorPair { .. }
        | MechanicalChange::UnlinkMirrorPair { .. }
        | MechanicalChange::RemovePhysicalInstance
        | MechanicalChange::MakeFeatureLocal { .. }
        | MechanicalChange::OmitFeatureMember { .. }
        | MechanicalChange::RejoinFeatureMember { .. } => (true, true),
        // Pure settings that do neither: battery, closure hardware, critical
        // fits, hardware items, part mounting and stabilizers.
        MechanicalChange::SetAutoPortEnabled { .. }
        | MechanicalChange::SetPartSocket { .. }
        | MechanicalChange::SetPartStackedOn { .. }
        | MechanicalChange::SetBatteryEnabled(_)
        | MechanicalChange::SetBatteryPreset(_)
        | MechanicalChange::SetBatteryPlacement { .. }
        | MechanicalChange::SetBatteryRecessInWedge(_)
        | MechanicalChange::SetBatteryFollowUnderside(_)
        | MechanicalChange::AutoPlaceBattery
        | MechanicalChange::SetClosureInsertPreset(_)
        | MechanicalChange::SetClosureDrive(_)
        | MechanicalChange::SetClosureInstallation(_)
        | MechanicalChange::SetClosureFixedLength(_)
        | MechanicalChange::SetClosureThread(_)
        | MechanicalChange::SetClosureScrewLengths(_)
        | MechanicalChange::SetClosureHeadProfile(_)
        | MechanicalChange::SetClosureLengthDatum(_)
        | MechanicalChange::SetClosureMountPins { .. }
        | MechanicalChange::AddCriticalFit { .. }
        | MechanicalChange::RemoveCriticalFit { .. }
        | MechanicalChange::SetCriticalFitText { .. }
        | MechanicalChange::SetCriticalFitPart { .. }
        | MechanicalChange::SetCriticalFitPoint { .. }
        | MechanicalChange::AddHardware { .. }
        | MechanicalChange::RemoveHardware { .. }
        | MechanicalChange::SetHardwareMount { .. }
        | MechanicalChange::SetHardwareText { .. }
        | MechanicalChange::SetHardwareDimension { .. }
        | MechanicalChange::SetStabilizerKind(_) => (false, false),
        MechanicalChange::SetDimension { field, .. } => (
            !dimension_skips_process_normalization(*field),
            matches!(field, MechanicalDimension::Clearance),
        ),
    }
}

pub(super) fn skip_process_normalization(change: &MechanicalChange) -> bool {
    !change_effects(change).0
}

pub fn requires_projection(change: &MechanicalChange) -> bool {
    change_effects(change).1
}

pub fn affects_outline(change: &MechanicalChange) -> bool {
    // Any architecture edit can place (entering PCB gasket) or remove
    // (leaving it, Decision 1) outline-relevant gasket-tab parts. The
    // direction needs the before-configuration, which this classifier does
    // not see, so every `SetArchitecture` invalidates the outline cache.
    requires_projection(change) || matches!(change, MechanicalChange::SetArchitecture(_))
}
