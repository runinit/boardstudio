//! Pure Enclosure Architecture Compiler trait, dispatch, and shared stage helpers.
use crate::model::*;
use two_piece::build_two_piece;

pub mod attachments;
pub(crate) mod gasket;
mod mounts;
pub mod overlap;
mod rigid;
mod sandwich;
pub mod sculpting;
pub mod shared;
pub mod top_windows;
mod tray;
pub mod two_piece;

pub use shared::is_monolithic_tray;
pub use shared::*;

pub(crate) struct TopMountCompiler {
    pub(crate) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for TopMountCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "top-mount"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.two_piece, PlateMount::Top)
    }
}

pub(crate) struct BottomMountCompiler {
    pub(crate) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for BottomMountCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "bottom-mount"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.two_piece, PlateMount::Bottom)
    }
}

pub(crate) struct IntegratedPlateCompiler {
    pub(crate) two_piece: TwoPieceSpec,
}

impl ArchitectureCompiler for IntegratedPlateCompiler {
    #[cfg(test)]
    fn name(&self) -> &'static str {
        "integrated-plate"
    }

    fn compile(&self, ctx: &CompileContext<'_>) -> CompiledEnclosure {
        build_two_piece(ctx, &self.two_piece, PlateMount::Integrated)
    }
}

pub(crate) fn select_compiler(config: &MechanicalConfiguration) -> Box<dyn ArchitectureCompiler> {
    match &config.architecture {
        EnclosureArchitecture::Tray { .. } => Box::new(tray::TrayCompiler),
        EnclosureArchitecture::Rigid { .. } => Box::new(rigid::RigidCompiler {}),
        EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            tuning,
            pad,
            two_piece,
        } => Box::new(gasket::GasketCompiler {
            style: *style,
            carrier: *carrier,
            plate_mode: *plate_mode,
            compression: compression.clone(),
            closure: closure.clone(),
            tuning: tuning.clone(),
            pad: pad.clone(),
            two_piece: two_piece.clone(),
        }),
        EnclosureArchitecture::TopMount { two_piece } => Box::new(TopMountCompiler {
            two_piece: two_piece.clone(),
        }),
        EnclosureArchitecture::BottomMount { two_piece } => Box::new(BottomMountCompiler {
            two_piece: two_piece.clone(),
        }),
        EnclosureArchitecture::IntegratedPlate { two_piece } => Box::new(IntegratedPlateCompiler {
            two_piece: two_piece.clone(),
        }),
        EnclosureArchitecture::Sandwich { layers } => Box::new(sandwich::SandwichCompiler {
            layers: layers.clone(),
        }),
        EnclosureArchitecture::TwoPiece { spec } => {
            Box::new(two_piece::TwoPieceCompiler { spec: spec.clone() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rectangle;
    use two_piece::tests::{compile, document, spec};

    #[test]
    fn select_compiler_dispatches_on_the_architecture() {
        let pcb = [rectangle(0.0, 0.0, 60.0, 40.0)];
        let run = |arch| compile(&document(arch), &pcb);
        let tray = run(EnclosureArchitecture::default());
        assert!(
            tray.diagnostics
                .iter()
                .any(|d| d.id == "mechanical:tray-closure-mounts")
        );

        let gasket = run(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_screws(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        });
        assert!(gasket.gasket_outputs.is_some());

        let rigid = run(EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        });
        assert!(rigid.gasket_outputs.is_none());
        assert!(rigid.joints.iter().any(|j| j.id == "case-screw"
            && j.kind == crate::mechanical::joints::JointKind::ClosureScrew));

        let top = run(EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_top_height: 5.0,
                ..spec()
            },
        });
        assert!(
            top.diagnostics
                .iter()
                .any(|d| d.id == "mechanical:plate-mount-receiver")
        );
    }
}
