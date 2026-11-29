//! Top-Mount, Bottom-Mount, and Integrated-Plate two-piece enclosure compilers.
use super::{ArchitectureCompiler, CompileContext, CompiledEnclosure, rigid};
use crate::model::TwoPieceSpec;

pub(super) struct TopMountCompiler {
    #[allow(dead_code)]
    pub(super) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for TopMountCompiler {
    fn name(&self) -> &'static str {
        "top-mount"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        rigid::RigidCompiler {
            pending_architecture: Some("top-mount"),
        }
        .compile(ctx)
    }
}

pub(super) struct BottomMountCompiler {
    #[allow(dead_code)]
    pub(super) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for BottomMountCompiler {
    fn name(&self) -> &'static str {
        "bottom-mount"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        rigid::RigidCompiler {
            pending_architecture: Some("bottom-mount"),
        }
        .compile(ctx)
    }
}

pub(super) struct IntegratedPlateCompiler {
    #[allow(dead_code)]
    pub(super) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for IntegratedPlateCompiler {
    fn name(&self) -> &'static str {
        "integrated-plate"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        rigid::RigidCompiler {
            pending_architecture: Some("integrated-plate"),
        }
        .compile(ctx)
    }
}
