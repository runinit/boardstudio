//! Continuous magnetic rail placement and reset changes.
use super::super::validation::upsert_item;
use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalChange;

const RAILS_UNAVAILABLE: &str = "The current configuration no longer uses magnetic rail closures.";

fn has_magnetic_rail_closure(configuration: &MechanicalConfiguration) -> bool {
    matches!(
        configuration.architecture,
        Some(EnclosureArchitecture::Gasket {
            closure: Some(CaseClosureSpec::MagneticRails { .. }),
            ..
        })
    )
}

/// Rejects empty or duplicate identities, a missing outline association, a
/// perimeter anchor outside `[0, 1]` and a non-positive or non-finite length.
fn validate_rail_anchors(rails: &[MagneticRailAnchor]) -> Result<(), String> {
    let mut ids = std::collections::HashSet::new();
    let invalid = rails.is_empty()
        || rails.iter().any(|rail| {
            rail.id.is_empty()
                || !ids.insert(rail.id.as_str())
                || rail.region_id.is_empty()
                || rail.outline_key.is_empty()
                || !rail.anchor.is_finite()
                || !(0.0..=1.0).contains(&rail.anchor)
                || rail
                    .length
                    .is_some_and(|length| !length.is_finite() || length <= 0.0)
        });
    if invalid {
        return Err("The magnetic rail placement is invalid.".into());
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
        MechanicalChange::SetMagneticRailPlacement { rails } => {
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
        MechanicalChange::ResetMagneticRailPlacement => {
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
