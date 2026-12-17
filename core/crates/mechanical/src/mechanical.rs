//! Stateless mechanical assembly resolution, typed editing, and live interference evaluation.
pub use boardstudio_core_mechanical_base::mechanical::{
    ClosureProposalCache, DEFAULT_BOTTOM_FOAM_THICKNESS, MechanicalChange, MechanicalEdit,
    MechanicalInputs, MechanicalTarget, SlopedUnderside, auto_port_candidates, battery_edge_exits,
    battery_keepout, battery_local_frame, builtin_profile, change, clearance,
    default_layer_process, default_material, default_plate_foam_thickness, default_plate_thickness,
    effective_battery_keepout, expanded_outline, features, halves, inside_outline, mounting_datum,
    pair, part_mounting_candidates, resized_battery_exit, rotated_battery_exit, rules,
    sloped_plane_for_battery,
};
pub use boardstudio_core_mechanical_base::mechanical::{
    battery_fit, battery_height_map, battery_search, datums, dfm, foam, joints, keepouts,
    outline_prep, part_geometry, placement, ports, profiles, stack, tilt, types,
};
pub use boardstudio_core_mechanical_compilers::gasket::magnetic_rail_disc_centers;
pub use boardstudio_core_mechanical_compilers::gasket::shared::{
    on_tracks, project_anchor_on_tracks,
};
pub use boardstudio_core_mechanical_compilers::{
    MechanicalStageTimings, compilers, effective_inputs, gasket, inputs, preview, resolve,
    resolve_accepted, resolve_accepted_timed,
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
                part_at("auto-cut", "auto-tall", 10.0, 20.0),
                part_at("across-cutout-edge", "undersized", 17.0, 20.0),
                part_at("outside-clipped-plate", "auto-tall", -1.0, 20.0),
                part_at("below-plate", "short", 30.0, 20.0),
            ],
            ["aperture", "auto-tall", "undersized", "short"]
                .map(|id| definition(id, "custom", None))
                .to_vec(),
        );
        let mut config = configuration("board");
        config.architecture = EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 2.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
                overlap: None,
            },
        };
        config.closure_mounts = Some(vec![]);
        config.plate_foam_thickness = 0.0;
        config.profiles = [
            ("aperture", 5.0),
            ("auto-tall", 5.0),
            ("undersized", 5.0),
            ("short", 3.5),
        ]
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
        // Explicit undersized aperture leaves outer edge of clearance volume intersecting plate.
        config.profiles[2].cutouts = vec![rectangle(-0.1, -0.1, 0.1, 0.1).points];
        document.mechanical = Some(config);

        let assembly = resolve(&document, &[rectangle(0.0, 0.0, 40.0, 40.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            !crate::geometry2d::inside_outline(Vec2 { x: 10.0, y: 20.0 }, &assembly.plate_contours),
            "un-profiled tall part must cut a plate aperture automatically"
        );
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
        config.architecture = EnclosureArchitecture::IntegratedPlate {
            two_piece: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 1.5,
                bezel_overhang: 0.0,
                parting_seam_z: Some(3.0),
                lip: None,
                blocker: None,
                overlap: None,
            },
        };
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

    #[test]
    fn mcu_and_tall_components_cut_apertures_in_plate_and_match_cad() {
        use crate::test_support::{catalogue_definition, part_full};

        let mut nano = catalogue_definition("ceoloide/mcu_nice_nano");
        nano.id = "nano".into();
        let mut encoder = catalogue_definition("ceoloide/rotary_encoder_ec11_ec12");
        encoder.id = "encoder".into();
        let mut trrs = catalogue_definition("ceoloide/trrs_pj320a");
        trrs.id = "trrs".into();
        let mut reset_side = catalogue_definition("ceoloide/reset_switch_smd_side");
        reset_side.id = "reset-side".into();
        let mut mx = catalogue_definition("ceoloide/switch_mx");
        mx.id = "mx".into();

        let mut socketed_mcu =
            part_full("mcu-socketed", "nano", "U2", 55.0, 35.0, 0.0, Side::Front);
        socketed_mcu.set_socket_kind(Some(SocketKind::Custom { height_mm: 5.0 }));

        let mut document = switch_document(
            vec![
                part_at("switch", "mx", 15.0, 35.0),
                part_at("mcu-direct", "nano", 32.0, 35.0),
                socketed_mcu,
                part_at("enc", "encoder", 80.0, 35.0),
                part_at("trrs", "trrs", 98.0, 35.0),
                part_at("reset-low", "reset-side", 112.0, 35.0),
            ],
            vec![mx, nano, encoder, trrs, reset_side],
        );
        let mut config = configuration("board");
        config.architecture = EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        };
        config.disabled_auto_ports = vec![
            "mcu-direct".into(),
            "mcu-socketed".into(),
            "trrs".into(),
            "reset-low".into(),
        ];
        config.plate_foam_thickness = 0.0;
        document.mechanical = Some(config);

        let assembly = resolve(&document, &[rectangle(0.0, 0.0, 125.0, 70.0)]);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        assert!(
            !assembly
                .diagnostics
                .iter()
                .any(|f| f.id.starts_with("mechanical:component-plate:")),
            "plate cutouts must eliminate component-plate warnings: {:?}",
            assembly.diagnostics
        );
        assert!(
            crate::case::prepare(&assembly.case).is_ok(),
            "prepared case with component plate cutouts must succeed"
        );
        for (label, at) in [
            ("direct MCU", Vec2 { x: 32.0, y: 35.0 }),
            ("custom-socket MCU", Vec2 { x: 55.0, y: 35.0 }),
            ("rotary encoder", Vec2 { x: 80.0, y: 35.0 }),
            ("TRRS jack", Vec2 { x: 98.0, y: 35.0 }),
        ] {
            assert!(
                !crate::geometry2d::inside_outline(at, &assembly.plate_contours),
                "{label} at {at:?} must cut an opening in plate_contours"
            );
        }
        assert!(
            crate::geometry2d::inside_outline(Vec2 { x: 112.0, y: 35.0 }, &assembly.plate_contours),
            "low-profile SMD reset switch (2.2 mm < 3.5 mm plate) must keep solid plate above it"
        );
    }
}
