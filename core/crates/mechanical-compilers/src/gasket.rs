//! Discrete plate supports and their matching case/retainer geometry.
use crate::model::*;
pub mod internal;
pub mod shared;
pub use internal::{GasketInputs, reconcile_installation};
pub use shared::*;

pub fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    spec: GasketSpec<'_>,
    out: &mut crate::compilers::shared::CompiledEnclosure,
    inputs: GasketInputs<'_>,
) -> Result<(), String> {
    internal::generate(document, config, spec, out, inputs)
}
