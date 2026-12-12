//! Continuous magnetic rail placement and reset changes.
use super::super::validation::upsert_item;
use crate::model::*;
use boardstudio_model::mechanical::change::{MagneticRailChange, MechanicalChange};

const RAILS_UNAVAILABLE: &str = "The current configuration no longer uses magnetic rail closures.";

fn has_magnetic_rail_closure(configuration: &MechanicalConfiguration) -> bool {
    matches!(
        configuration.architecture,
        EnclosureArchitecture::Gasket {
            closure: CaseClosureSpec::MagneticRails { .. },
            ..
        }
    )
}

/// Rejects empty or duplicate identities, a missing outline association, a
/// perimeter anchor outside `[0, 1]` and a non-positive or non-finite length.
fn validate_rail_anchors(rails: &[MagneticRailAnchor]) -> Result<(), String> {
    if rails.is_empty() {
        return Err("At least one magnetic rail placement is required.".into());
    }
    let mut ids = std::collections::HashSet::new();
    for rail in rails {
        if rail.id.is_empty() {
            return Err("The magnetic rail id must not be empty.".into());
        }
        if !ids.insert(rail.id.as_str()) {
            return Err(format!("Duplicate magnetic rail id {:?}.", rail.id));
        }
        if rail.region_id.trim().is_empty() {
            return Err(format!(
                "Magnetic rail {:?} needs a non-empty region association.",
                rail.id
            ));
        }
        if rail.outline_key.trim().is_empty() {
            return Err(format!(
                "Magnetic rail {:?} needs a non-empty outline association.",
                rail.id
            ));
        }
        if !rail.anchor.is_finite() {
            return Err(format!(
                "Magnetic rail {:?} anchor must be finite (got {}).",
                rail.id, rail.anchor
            ));
        }
        if !(0.0..=1.0).contains(&rail.anchor) {
            return Err(format!(
                "Magnetic rail {:?} anchor ({}) must be within [0, 1].",
                rail.id, rail.anchor
            ));
        }
        if let Some(length) = rail.length
            && (!length.is_finite() || length <= 0.0)
        {
            return Err(format!(
                "Magnetic rail {:?} length ({length}) must be finite and positive.",
                rail.id
            ));
        }
    }
    Ok(())
}

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails }) => {
            if !has_magnetic_rail_closure(configuration) {
                return Err(RAILS_UNAVAILABLE.into());
            }
            validate_rail_anchors(rails)?;
            let stored = configuration.magnetic_rails.get_or_insert_with(Vec::new);
            for source in rails {
                let mut rail = source.clone();
                rail.placement = Some(GasketPlacement::User);
                changed.push(rail.id.clone());
                upsert_item(stored, rail, |entry| &entry.id);
            }
        }
        MechanicalChange::MagneticRail(MagneticRailChange::Remove { rail_id }) => {
            if !has_magnetic_rail_closure(configuration) {
                return Err(RAILS_UNAVAILABLE.into());
            }
            if rail_id.is_empty() {
                return Err("The selected magnetic rail placement is no longer available.".into());
            }
            let removed = super::types::remove_item(
                configuration.magnetic_rails.as_mut(),
                |entry| entry.id == *rail_id,
                "The selected magnetic rail placement is no longer available.",
            )?;
            if configuration
                .magnetic_rails
                .as_ref()
                .is_some_and(Vec::is_empty)
            {
                configuration.magnetic_rails = None;
            }
            changed.push(removed.id);
        }
        MechanicalChange::MagneticRail(MagneticRailChange::Reset) => {
            if !has_magnetic_rail_closure(configuration) {
                return Err(RAILS_UNAVAILABLE.into());
            }
            // Clearing every authored anchor hands each straight run back to
            // the automatic planner.
            changed.extend(
                configuration
                    .magnetic_rails
                    .take()
                    .into_iter()
                    .flatten()
                    .map(|rail| rail.id),
            );
        }
        _ => return Ok(None),
    }
    Ok(Some(()))
}
