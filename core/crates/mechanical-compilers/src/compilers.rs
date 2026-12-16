//! Enclosure architecture dispatch and shared stage helpers.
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

pub(crate) fn compile(ctx: &CompileContext<'_>) -> CompiledEnclosure {
    match &ctx.config.architecture {
        EnclosureArchitecture::Tray { .. } => tray::compile(ctx),
        EnclosureArchitecture::Rigid { .. } => rigid::compile(ctx),
        EnclosureArchitecture::Gasket { .. } => {
            let Some(spec) = crate::mechanical::rules::GasketSpec::of(&ctx.config.architecture)
            else {
                unreachable!("matched a gasket architecture")
            };
            gasket::compile(ctx, spec)
        }
        EnclosureArchitecture::TopMount { two_piece } => {
            build_two_piece(ctx, two_piece, PlateMount::Top)
        }
        EnclosureArchitecture::BottomMount { two_piece } => {
            build_two_piece(ctx, two_piece, PlateMount::Bottom)
        }
        EnclosureArchitecture::IntegratedPlate { two_piece } => {
            build_two_piece(ctx, two_piece, PlateMount::Integrated)
        }
        EnclosureArchitecture::Sandwich { layers } => sandwich::compile(ctx, layers),
        EnclosureArchitecture::TwoPiece { spec } => {
            build_two_piece(ctx, spec, PlateMount::Separate)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::rectangle;
    use two_piece::tests::{compile, document, spec};

    pub(super) fn set_cnc_process(
        config: &mut MechanicalConfiguration,
        body: &str,
        thickness: f64,
        profile: ManufacturingProcessProfile,
    ) {
        config.method = PlateMethod::Cnc;
        let mut process =
            crate::mechanical::default_layer_process(body, PlateMethod::Cnc, thickness);
        process.profile = Some(profile);
        process.material = profile.material_options()[0].into();
        config.part_processes = Some(vec![process]);
    }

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
