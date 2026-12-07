//! Shared constants, disposition types, and document accessors for mechanical edits.

use crate::model::*;

pub(super) const GENERATED_PART_PREFIX: &str = "case-closure/";
pub(super) const GENERATED_DEFINITION_PREFIX: &str = "assembly-closure/definition/";
pub(super) const AUTO_CLOSURE_PREFIX: &str = "auto-closure/";

/// The disposition of a submitted mechanical edit against the accepted document.
///
/// The evaluator answers the settlement question the adapter asks before it
/// commits: does this edit change durable state, does it equal the accepted value,
/// or has its target gone so the queued intent must retire?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MechanicalEditDisposition {
    /// The edit changes durable state.
    Changed,
    /// The edit equals the accepted value and needs no initialization.
    Unchanged,
    /// The target has vanished or is ineligible, so the queued edit retires.
    Retire,
}

/// The document's physical halves, or an error when none are enabled.
pub(super) fn physical_hardware(doc: &ProjectDoc) -> Result<&HardwareConfiguration, String> {
    doc.hardware
        .as_ref()
        .ok_or_else(|| "Physical instances are unavailable".into())
}

/// The feature ids owned by one configuration for the given feature kind.
pub(super) fn feature_ids(
    configuration: &MechanicalConfiguration,
    kind: MechanicalFeatureKind,
) -> Vec<String> {
    match kind {
        MechanicalFeatureKind::Mount => configuration
            .mounts
            .iter()
            .map(|mount| mount.id.clone())
            .collect(),
        MechanicalFeatureKind::ClosureMount => configuration
            .closure_mounts
            .iter()
            .flatten()
            .map(|mount| mount.id.clone())
            .collect(),
        MechanicalFeatureKind::Opening => configuration
            .openings
            .iter()
            .flatten()
            .map(|opening| opening.id.clone())
            .collect(),
        MechanicalFeatureKind::GasketSupport => configuration
            .gasket_layout
            .iter()
            .flat_map(|layout| layout.supports.iter())
            .map(|anchor| anchor.id.clone())
            .collect(),
        MechanicalFeatureKind::MagneticRail => configuration
            .magnetic_rails
            .iter()
            .flatten()
            .map(|rail| rail.id.clone())
            .collect(),
    }
}

pub(super) fn physical_hardware_mut(
    doc: &mut ProjectDoc,
) -> Result<&mut HardwareConfiguration, String> {
    doc.hardware
        .as_mut()
        .ok_or_else(|| "Physical instances are unavailable".into())
}

pub(super) fn instance_configuration_mut<'a>(
    doc: &'a mut ProjectDoc,
    instance_id: &str,
) -> Result<&'a mut MechanicalConfiguration, String> {
    let hardware = physical_hardware_mut(doc)?;
    let instance = hardware
        .instances
        .iter_mut()
        .find(|instance| instance.id == instance_id)
        .ok_or_else(|| format!("Physical instance {instance_id:?} is unavailable."))?;
    instance.mechanical.as_mut().ok_or_else(|| {
        format!("Physical instance {instance_id:?} has no stored mechanical configuration.")
    })
}

pub(super) fn pair_at(doc: &ProjectDoc, index: usize) -> Result<&MechanicalMirrorPair, String> {
    doc.hardware
        .as_ref()
        .ok_or("Physical instances are unavailable")?
        .pairs
        .get(index)
        .ok_or_else(|| "The mechanical pair is unavailable".into())
}

pub(super) fn pair_index(doc: &ProjectDoc, instance_id: &str) -> Option<usize> {
    doc.hardware
        .as_ref()?
        .pairs
        .iter()
        .position(|pair| pair.members.iter().any(|member| member == instance_id))
}

pub(super) fn pair_owner_ids(doc: &ProjectDoc, pair_index: usize) -> Result<Vec<String>, String> {
    let pair = pair_at(doc, pair_index)?;
    let mut ids = vec![pair.id.clone()];
    ids.extend(pair.members.iter().cloned());
    Ok(ids)
}
