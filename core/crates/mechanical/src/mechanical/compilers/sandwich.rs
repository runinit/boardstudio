//! Arbitrary N-layer Sandwich / Stacked case compiler with full-stack through-bolts.
use super::{ArchitectureCompiler, CompileContext, CompiledEnclosure, rigid};
use crate::model::StackLayerSpec;

pub(super) struct SandwichCompiler {
    #[allow(dead_code)]
    pub(super) layers: Vec<StackLayerSpec>,
}

impl ArchitectureCompiler for SandwichCompiler {
    fn name(&self) -> &'static str {
        "sandwich"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        rigid::RigidCompiler {
            pending_architecture: Some("sandwich"),
        }
        .compile(ctx)
    }
}
