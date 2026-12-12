//! Default configurations and application of one typed mechanical change.
use boardstudio_model::mechanical::change::{
    MechanicalChange, MechanicalDimension, MechanicalTarget, ProcessChange, ProfileChange,
};

use super::identity::IdentityFloor;
use super::metadata::change_metadata;
use super::processes::{initial_switch_family, normalize_processes, profile_family};
pub use crate::mechanical::profiles::default_configuration;
use crate::model::*;

pub(super) mod battery;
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
    let handled = battery::try_apply(configuration, change, document, board_contours, target)?
        .is_some()
        || construction::try_apply(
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
    if change_metadata(change).normalizes_processes {
        normalize_processes(configuration, change);
    }
    Ok(())
}

/// Whether the change can create, move or remove generated clearance geometry.
pub fn requires_projection(change: &MechanicalChange) -> bool {
    change_metadata(change).requires_projection
}

/// Whether the change invalidates the outline cache.
pub fn affects_outline(change: &MechanicalChange) -> bool {
    change_metadata(change).affects_outline
}
