//! Stateless mechanical assembly resolution, typed editing, and live interference evaluation.
pub use boardstudio_core_mechanical_base::mechanical::{
    ClosureProposalCache, DEFAULT_BOTTOM_FOAM_THICKNESS, MechanicalChange, MechanicalEdit,
    MechanicalInputs, MechanicalTarget, auto_port_candidates, battery_keepout, builtin_profile,
    change, clearance, default_gasket_layout, default_internal_gasket, default_layer_process,
    default_material, default_plate_foam_thickness, default_plate_thickness, expanded_outline,
    features, halves, inside_outline, magnetic_rail_disc_centers, mounting_datum, pair,
    part_mounting_candidates, resized_battery_exit, rules,
};
pub use boardstudio_core_mechanical_base::mechanical::{
    datums, dfm, exact_lowering, foam, gasket, joints, keepouts, outline_prep, part_geometry,
    placement, ports, profiles, stack, types,
};
pub use boardstudio_core_mechanical_compilers::{
    MechanicalStageTimings, compilers, effective_inputs, inputs, resolve, resolve_accepted,
    resolve_accepted_timed,
};

pub mod edit;
pub mod live_interference;

pub use edit::{MechanicalEditDisposition, evaluate_edit};
pub use live_interference::{
    DragTarget, LiveBlockerKind, LiveClearanceSnapshot, LiveInterference, MAX_LIVE_HITS,
    MarkerPose, build_live_snapshot, evaluate_drag,
};

#[cfg(test)]
use crate::geometry2d::same_ring;
#[cfg(test)]
use crate::model::*;
#[cfg(test)]
use boardstudio_core_mechanical_base::mechanical::foam::fallback_foam_geometry;
pub use boardstudio_core_mechanical_base::mechanical::profiles::generator_switch_family;
#[cfg(test)]
use boardstudio_core_mechanical_base::mechanical::profiles::{
    empty_assembly, normalized_processes, plate_case_ir, switch_mounting_datum,
};
pub(crate) use boardstudio_core_mechanical_base::mechanical::profiles::{
    inferred_switch_family, is_switch_position, material_is_valid, normalize_process_profile,
};
#[cfg(test)]
use boardstudio_core_mechanical_base::mechanical::stack::resolve_profiles;
#[cfg(test)]
use boardstudio_core_mechanical_base::mechanical::types::MechanicalResolver;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod plate_clearance_tests {
    use super::*;
    use crate::test_support::{
        configuration, definition, part_at, profile, rectangle, switch_document,
    };

    #[test]
    fn component_plate_warning_requires_overlap_with_clipped_material_in_xy_and_z() {
        let mut document = switch_document(
            vec![
                part_at("in-cutout", "aperture", 20.0, 20.0),
                part_at("across-cutout-edge", "tall", 17.0, 20.0),
                part_at("outside-clipped-plate", "tall", -1.0, 20.0),
                part_at("below-plate", "short", 30.0, 20.0),
            ],
            ["aperture", "tall", "short"]
                .map(|id| definition(id, "custom", None))
                .to_vec(),
        );
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        });
        config.closure_mounts = Some(vec![]);
        config.plate_foam_thickness = 0.0;
        config.profiles = [("aperture", 5.0), ("tall", 5.0), ("short", 3.5)]
            .map(|(id, height)| {
                let mut profile = profile(id);
                profile.clearance_volumes = Some(vec![CaseOpening {
                    points: rectangle(-0.5, -0.5, 0.5, 0.5).points,
                    z: 0.0,
                    height,
                }]);
                profile
            })
            .to_vec();
        config.profiles[0].cutouts = vec![rectangle(-3.0, -3.0, 3.0, 3.0).points];
        document.mechanical = Some(config);

        let assembly = resolve(&document, &[rectangle(0.0, 0.0, 40.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let warnings: Vec<_> = assembly
            .diagnostics
            .iter()
            .filter(|finding| finding.id.starts_with("mechanical:component-plate:"))
            .collect();
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(warnings[0].severity, Severity::Warning);
        assert_eq!(warnings[0].target_ids, ["across-cutout-edge", "plate"]);
    }

    #[test]
    fn integrated_plate_preserves_component_plate_interference_warning() {
        let mut document = switch_document(
            vec![part_at("tall-part", "tall", 20.0, 20.0)],
            vec![definition("tall", "connector", None)],
        );
        let mut config = configuration("board");
        config.mount = MechanicalMount::Rigid;
        config.architecture = Some(EnclosureArchitecture::IntegratedPlate {
            two_piece: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 1.5,
                parting_seam_z: Some(3.0),
                lip: None,
                blocker: None,
            },
        });
        let mut tall_profile = profile("tall");
        tall_profile.clearance_volumes = Some(vec![CaseOpening {
            points: rectangle(-1.0, -1.0, 1.0, 1.0).points,
            z: 0.0,
            height: 5.0,
        }]);
        config.profiles = vec![tall_profile];
        document.mechanical = Some(config);

        let assembly = resolve(&document, &[rectangle(0.0, 0.0, 40.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            assembly
                .diagnostics
                .iter()
                .any(|f| f.id == "mechanical:component-plate:tall-part"
                    && f.severity == Severity::Warning),
            "integrated plate must warn on tall component intersecting switch web: {:?}",
            assembly.diagnostics
        );
    }
}
