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
        Some(EnclosureArchitecture::Tray) => Box::new(tray::TrayCompiler),
        Some(EnclosureArchitecture::Rigid { .. }) => Box::new(rigid::RigidCompiler {}),
        Some(EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            two_piece,
        }) => Box::new(gasket::GasketCompiler {
            style: *style,
            carrier: *carrier,
            plate_mode: *plate_mode,
            compression: compression.clone(),
            closure: closure.clone(),
            two_piece: two_piece.clone(),
        }),
        Some(EnclosureArchitecture::TopMount { two_piece }) => Box::new(TopMountCompiler {
            two_piece: two_piece.clone(),
        }),
        Some(EnclosureArchitecture::BottomMount { two_piece }) => Box::new(BottomMountCompiler {
            two_piece: two_piece.clone(),
        }),
        Some(EnclosureArchitecture::IntegratedPlate { two_piece }) => {
            Box::new(IntegratedPlateCompiler {
                two_piece: two_piece.clone(),
            })
        }
        Some(EnclosureArchitecture::Sandwich { layers }) => Box::new(sandwich::SandwichCompiler {
            layers: layers.clone(),
        }),
        Some(EnclosureArchitecture::TwoPiece { spec }) => {
            Box::new(two_piece::TwoPieceCompiler { spec: spec.clone() })
        }
        None => match config.mount {
            MechanicalMount::Tray => Box::new(tray::TrayCompiler),
            MechanicalMount::Rigid => Box::new(rigid::RigidCompiler {}),
            MechanicalMount::Gasket => Box::new(gasket::GasketCompiler {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: None,
                closure: None,
                two_piece: None,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::*;

    #[test]
    fn select_compiler_prefers_architecture_over_legacy_mount_and_falls_back_when_none() {
        let mut cfg = config();
        cfg.mount = MechanicalMount::Rigid;
        cfg.architecture = None;
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.mount = MechanicalMount::Tray;
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.mount = MechanicalMount::Gasket;
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        // Explicit architecture overrides legacy mount.
        cfg.mount = MechanicalMount::Rigid;
        cfg.architecture = Some(EnclosureArchitecture::Tray);
        assert_eq!(select_compiler(&cfg).name(), "tray");

        cfg.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: None,
            two_piece: None,
        });
        assert_eq!(select_compiler(&cfg).name(), "gasket");

        cfg.mount = MechanicalMount::Tray;
        cfg.architecture = Some(EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: None,
            middle_frame: false,
        });
        assert_eq!(select_compiler(&cfg).name(), "rigid");

        cfg.architecture = Some(EnclosureArchitecture::TopMount {
            two_piece: TwoPieceSpec {
                bezel_top_height: 5.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        });
        assert_eq!(select_compiler(&cfg).name(), "top-mount");
    }
}
