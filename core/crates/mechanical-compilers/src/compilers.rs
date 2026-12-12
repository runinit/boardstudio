//! Pure Enclosure Architecture Compiler trait, dispatch, and shared stage helpers.
use crate::model::*;
use two_piece::build_two_piece;

pub mod attachments;
pub use boardstudio_core_mechanical_base::mechanical::exact_lowering;
mod gasket;
mod mounts;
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
    use crate::test_support::*;

    #[test]
    fn select_compiler_dispatches_on_the_architecture() {
        let mut cfg = config();
        cfg.architecture = EnclosureArchitecture::default();
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: CaseClosureSpec::default_screws(),
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        cfg.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        };
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.architecture = EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_top_height: 5.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        };
        assert_eq!(select_compiler(&cfg).name(), "top-mount");
    }
}
