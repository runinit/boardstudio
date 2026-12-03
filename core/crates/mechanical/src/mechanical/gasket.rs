//! Discrete plate supports and their matching case/retainer geometry.
use crate::model::*;
mod internal;
pub(in crate::mechanical) mod shared;
pub(super) use internal::reconcile_installation;
pub(crate) use shared::gasket_pad_footprint;
pub(super) use shared::*;

pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    spec: GasketSpec<'_>,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &super::keepouts::KeepoutMap,
    accepted_contours: &[Contour],
) -> Result<(), String> {
    let default_settings = super::profiles::default_internal_gasket();
    let settings = config.internal_gasket.as_ref().unwrap_or(&default_settings);
    internal::generate(
        document,
        config,
        settings,
        spec,
        result,
        internal::GasketInputs {
            component_volumes,
            keepouts,
            accepted_contours,
        },
    )
}

#[cfg(test)]
mod tests;
