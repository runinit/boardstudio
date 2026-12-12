//! Default configurations and application of one typed mechanical change.
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalTarget, ProcessChange, ProfileChange,
};

use super::identity::IdentityFloor;
use super::processes::{initial_switch_family, normalize_processes, profile_family};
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
        MechanicalChange::Process(ProcessChange::SetThickness { part_id, thickness })
            if part_id == "plate" =>
        {
            Some(*thickness)
        }
        MechanicalChange::Profile(ProfileChange::SetSwitchFamily { .. }) => {
            Some(configuration.plate_thickness)
        }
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
    use boardstudio_model::mechanical::change::{
        GasketSupportChange, MagneticRailChange, MountChange, OpeningChange, PairChange,
        ProcessChange, ProfileChange,
    };
    match change {
        MechanicalChange::Opening(OpeningChange::Add)
        | MechanicalChange::Opening(OpeningChange::Remove { .. })
        | MechanicalChange::Opening(OpeningChange::AddVertex { .. })
        | MechanicalChange::Opening(OpeningChange::RemoveVertex { .. })
        | MechanicalChange::Opening(OpeningChange::SetVertexPosition { .. })
        | MechanicalChange::Opening(OpeningChange::SetBottomZ { .. })
        | MechanicalChange::Opening(OpeningChange::SetHeight { .. })
        | MechanicalChange::Mount(MountChange::SetPosition { .. })
        | MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement { .. })
        | MechanicalChange::GasketSupport(GasketSupportChange::Reset)
        | MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { .. })
        | MechanicalChange::MagneticRail(MagneticRailChange::Remove { .. })
        | MechanicalChange::MagneticRail(MagneticRailChange::Reset) => (false, true),
        MechanicalChange::SetMethod(_)
        | MechanicalChange::SetArchitecture(_)
        | MechanicalChange::SetAttachments(_)
        | MechanicalChange::SetExteriorProfile(_)
        | MechanicalChange::GasketSupport(GasketSupportChange::SetLength { .. })
        | MechanicalChange::GasketSupport(GasketSupportChange::SetWidth { .. })
        | MechanicalChange::GasketSupport(GasketSupportChange::Unlink { .. })
        | MechanicalChange::Process(ProcessChange::AddOverride { .. })
        | MechanicalChange::Process(ProcessChange::RemoveOverride { .. })
        | MechanicalChange::Process(ProcessChange::SetMethod { .. })
        | MechanicalChange::Process(ProcessChange::SetMaterial { .. })
        | MechanicalChange::Process(ProcessChange::SetPreset { .. })
        | MechanicalChange::Process(ProcessChange::SetThickness { .. }) => (true, false),
        MechanicalChange::Enable
        | MechanicalChange::Disable
        | MechanicalChange::ResetToDefaults
        | MechanicalChange::InitializeClosures
        | MechanicalChange::Mount(MountChange::Add { .. })
        | MechanicalChange::Mount(MountChange::AddSuggestedClosures(_))
        | MechanicalChange::Mount(MountChange::SetSuspensionMounts(_))
        | MechanicalChange::Mount(MountChange::SetClosureMounts(_))
        | MechanicalChange::Mount(MountChange::SetMountCollection { .. })
        | MechanicalChange::Mount(MountChange::AdoptClosurePositions(_))
        | MechanicalChange::Mount(MountChange::SetHoleDiameter { .. })
        | MechanicalChange::Mount(MountChange::SetBossDiameter { .. })
        | MechanicalChange::Mount(MountChange::SetBossHeight { .. })
        | MechanicalChange::Mount(MountChange::SetKind { .. })
        | MechanicalChange::Mount(MountChange::Remove { .. })
        | MechanicalChange::Profile(ProfileChange::AssignSwitch { .. })
        | MechanicalChange::Profile(ProfileChange::AssignStabilizer { .. })
        | MechanicalChange::Profile(ProfileChange::AssignImportedGeometry { .. })
        | MechanicalChange::Profile(ProfileChange::Update(_))
        | MechanicalChange::Profile(ProfileChange::Remove { .. })
        | MechanicalChange::Profile(ProfileChange::SetSwitchFamily { .. })
        | MechanicalChange::Pair(PairChange::Link { .. })
        | MechanicalChange::Pair(PairChange::Unlink { .. })
        | MechanicalChange::Pair(PairChange::RemovePhysicalInstance)
        | MechanicalChange::Pair(PairChange::MakeFeatureLocal { .. })
        | MechanicalChange::Pair(PairChange::OmitFeatureMember { .. })
        | MechanicalChange::Pair(PairChange::RejoinFeatureMember { .. }) => (true, true),
        MechanicalChange::Battery(_)
        | MechanicalChange::Hardware(_)
        | MechanicalChange::PartMounting(_)
        | MechanicalChange::Mount(MountChange::SetClosurePins(_))
        | MechanicalChange::CriticalFit(_)
        | MechanicalChange::SetStabilizerKind(_) => (false, false),
        MechanicalChange::SetDimension { field, .. } => {
            (true, matches!(field, MechanicalDimension::Clearance))
        }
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
