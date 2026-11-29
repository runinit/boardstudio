//! Two-piece top + bottom enclosure compiler (bezel margins, blocker top frames,
//! stepped alignment lips/rabbets, and configurable parting seam Z).
use super::{ArchitectureCompiler, CompileContext, CompiledEnclosure, rigid};
use crate::model::TwoPieceSpec;

pub(super) struct TwoPieceCompiler {
    #[allow(dead_code)]
    pub(super) spec: TwoPieceSpec,
}

impl ArchitectureCompiler for TwoPieceCompiler {
    fn name(&self) -> &'static str {
        "two-piece"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        rigid::RigidCompiler {
            pending_architecture: Some("two-piece"),
        }
        .compile(ctx)
    }
}
