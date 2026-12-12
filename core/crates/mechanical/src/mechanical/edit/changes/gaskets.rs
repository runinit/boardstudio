//! Gasket support placement and reset changes.
use super::super::validation::{
    upsert_item, validate_gasket_anchor_selection, validate_gasket_support_anchors,
};
use crate::model::*;
use boardstudio_model::mechanical::change::{GasketSupportChange, MechanicalChange};

fn upsert_gasket_anchors(
    configuration: &mut MechanicalConfiguration,
    support_id: &str,
    anchors: &[MechanicalGasketAnchor],
    mutate: impl Fn(&mut MechanicalGasketAnchor),
    changed: &mut Vec<String>,
) -> Result<(), String> {
    if !configuration.architecture.is_gasket() {
        return Err("The current configuration no longer contains gasket supports.".into());
    }
    for source in anchors {
        let mut anchor = source.clone();
        mutate(&mut anchor);
        anchor.placement = Some(GasketPlacement::User);
        upsert_item(&mut configuration.gasket_supports, anchor, |entry| {
            &entry.id
        });
    }
    changed.push(support_id.to_owned());
    Ok(())
}

/// Applies one change in this domain, or `None` when another domain owns it.
pub(super) fn try_apply(
    configuration: &mut MechanicalConfiguration,
    change: &MechanicalChange,
    changed: &mut Vec<String>,
) -> Result<Option<()>, String> {
    match change {
        MechanicalChange::GasketSupport(GasketSupportChange::SetLength {
            support_id,
            anchors,
            value,
        }) => {
            if !crate::mechanical::rules::is_standard_gasket_support_length(*value) {
                return Err("Cut length must be at least 20 mm in 10 mm increments.".into());
            }
            validate_gasket_anchor_selection(support_id, anchors, true)?;
            upsert_gasket_anchors(
                configuration,
                support_id,
                anchors,
                |anchor| {
                    anchor.length = Some(*value);
                },
                changed,
            )?;
        }
        MechanicalChange::GasketSupport(GasketSupportChange::SetWidth {
            support_id,
            anchors,
            value,
        }) => {
            if !value.is_finite() || *value < 0.5 {
                return Err("Pad width must be at least 0.5 mm.".into());
            }
            validate_gasket_anchor_selection(support_id, anchors, true)?;
            upsert_gasket_anchors(
                configuration,
                support_id,
                anchors,
                |anchor| {
                    anchor.width = Some(*value);
                },
                changed,
            )?;
        }
        MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
            support_id,
            anchors,
        }) => {
            validate_gasket_anchor_selection(support_id, anchors, false)?;
            validate_gasket_support_anchors(anchors)?;
            upsert_gasket_anchors(configuration, support_id, anchors, |_| {}, changed)?;
        }
        MechanicalChange::GasketSupport(GasketSupportChange::Unlink {
            support_id,
            pair_id,
            anchors,
        }) => {
            validate_gasket_anchor_selection(support_id, anchors, true)?;
            let pair_is_present = pair_id
                .as_ref()
                .is_some_and(|pair| anchors.iter().any(|anchor| anchor.id == *pair));
            if pair_id.as_deref() == Some(support_id.as_str())
                || pair_id.is_some() != pair_is_present
                || anchors.len() != if pair_id.is_some() { 2 } else { 1 }
            {
                return Err("The selected gasket support pair is no longer available.".into());
            }
            if anchors
                .iter()
                .find(|anchor| anchor.id == *support_id)
                .is_some_and(|anchor| anchor.unlinked)
            {
                return Err("The selected gasket support is already unlinked.".into());
            }
            upsert_gasket_anchors(
                configuration,
                support_id,
                anchors,
                |anchor| anchor.unlinked = true,
                changed,
            )?;
        }
        MechanicalChange::GasketSupport(GasketSupportChange::Reset) => {
            if !configuration.architecture.is_gasket() {
                return Err("The current configuration no longer contains gasket supports.".into());
            }
            configuration.gasket_supports.clear();
        }
        _ => return Ok(None),
    };
    Ok(Some(()))
}
