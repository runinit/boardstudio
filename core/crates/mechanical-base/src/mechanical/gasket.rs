//! Discrete plate supports and their matching case/retainer geometry.
use crate::model::*;
pub mod internal;
pub mod shared;
pub use internal::{GasketInputs, magnet_closure_sites, reconcile_installation};
pub use shared::*;

pub fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    spec: GasketSpec<'_>,
    result: &mut MechanicalAssembly,
    inputs: GasketInputs<'_>,
) -> Result<(), String> {
    let default_settings = super::profiles::default_internal_gasket();
    let settings = config.internal_gasket.as_ref().unwrap_or(&default_settings);
    internal::generate(document, config, settings, spec, result, inputs)
}
