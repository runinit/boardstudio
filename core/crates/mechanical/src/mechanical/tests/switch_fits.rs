use super::*;
use crate::test_support::*;

#[test]
fn part_owned_profiles_supply_case_cutouts_without_case_assignment() {
    let mut doc = ProjectDoc::empty("profiles", "Profiles");
    let profile = builtin_profile(
        "custom-switch".into(),
        MechanicalBuiltinProfile::MxSwitch,
        3.5,
    )
    .unwrap();
    let mut custom = definition("custom-switch", "switch", None);
    custom.mechanical_profile = Some(profile);
    doc.definitions.push(custom);
    doc.parts.push(part_at("key", "custom-switch", 20.0, 20.0));
    doc.boards.push(board("board", vec!["key".into()], 1.2));
    doc.mechanical = Some(config());
    let outline = rectangle(0., 0., 40., 40.);
    let saved = doc.clone();
    let result = resolve(&doc, &[outline]);
    assert_eq!(
        doc, saved,
        "resolving must not copy inherited fits into the project"
    );
    assert_eq!(
        result
            .plate_contours
            .iter()
            .filter(|contour| contour.hole)
            .count(),
        1
    );
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|finding| finding.id.contains("profile-missing"))
    );
    assert_eq!(
        result
            .stack
            .iter()
            .find(|layer| layer.id == "pcb")
            .unwrap()
            .thickness,
        1.2
    );
}

#[test]
fn switch_profiles_drive_spacing_and_reject_incompatible_engagement() {
    let mut doc = ProjectDoc::empty("test", "test");
    doc.boards
        .push(board("board", vec!["key".into(), "key2".into()], 1.6));
    for (id, definition_id) in [("key", "switch"), ("key2", "switch2")] {
        doc.parts.push(part_at(id, definition_id, 20.0, 20.0));
        doc.definitions
            .push(definition(definition_id, "switch", None));
    }
    let mut c = config();
    c.plate_to_pcb = 5.0;
    c.profiles
        .push(builtin_profile("switch".into(), MechanicalBuiltinProfile::MxSwitch, 4.0).unwrap());
    c.profiles
        .push(builtin_profile("switch2".into(), MechanicalBuiltinProfile::MxSwitch, 4.0).unwrap());
    doc.mechanical = Some(c);
    let first = resolve(&doc, &[]);
    assert_eq!(
        first
            .stack
            .iter()
            .find(|layer| layer.id == "plate")
            .unwrap()
            .z,
        3.5
    );
    assert_eq!(doc.mechanical.as_ref().unwrap().plate_to_pcb, 5.0);
    doc.mechanical.as_mut().unwrap().profiles[1].switch_family =
        Some(MechanicalSwitchFamily::ChocV1);
    doc.mechanical.as_mut().unwrap().profiles[1].plate_to_pcb = 2.0;
    let second = resolve(&doc, &[]);
    assert!(
        second
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:switch-family"
                && finding.severity == Severity::Error)
    );
    assert!(second.generation_blocked);
}
#[test]
fn imported_stabilizers_use_the_mx_mounting_datum() {
    let catalogue: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../catalogue/parts/imported-parts.json"
    ))
    .unwrap();
    let stabilizers: Vec<_> = catalogue["parts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|part| {
            part["definition"]["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("kicad:marbastlib/STAB_MX_"))
        })
        .collect();
    assert_eq!(
        stabilizers.len(),
        2,
        "Both imported MX stabilizer sizes must retain datum coverage"
    );
    for imported in stabilizers {
        let definition: PartDefinition =
            serde_json::from_value(imported["definition"].clone()).unwrap();
        for (thickness, legacy) in [(1.4, false), (1.5, false), (1.6, false), (1.5, true)] {
            let mut doc = ProjectDoc::empty("test", "test");
            doc.boards
                .push(board("board", vec!["key".into(), "stab".into()], 1.6));
            doc.definitions.push(generator_definition(
                "switch",
                "ceoloide/switch_mx",
                serde_json::json!({}),
            ));
            doc.definitions.push(definition.clone());
            if legacy {
                let profile = doc.definitions[1].mechanical_profile.as_mut().unwrap();
                profile.switch_family = None;
                profile.plate_to_pcb = 5.0;
            }
            for (id, definition_id) in [("key", "switch"), ("stab", definition.id.as_str())] {
                doc.parts.push(part_at(id, definition_id, 70.0, 30.0));
            }
            let mut settings = config();
            settings.plate_thickness = thickness;
            doc.mechanical = Some(settings);
            let outline = rectangle(0.0, 0.0, 140.0, 60.0);
            let saved = doc.clone();
            let result = resolve(&doc, std::slice::from_ref(&outline));
            assert_eq!(doc, saved);
            assert!(!result.generation_blocked, "{:?}", result.diagnostics);
            assert!(
                !result
                    .diagnostics
                    .iter()
                    .any(|d| d.id.contains("engagement:")),
                "{} at {thickness}: {:?}",
                definition.id,
                result.diagnostics
            );
            assert_eq!(result.plate_contours.iter().filter(|c| c.hole).count(), 3);
            let plate = result
                .stack
                .iter()
                .find(|layer| layer.id == "plate")
                .unwrap();
            assert!((plate.z + plate.thickness - 5.0).abs() < 1e-9);

            // Unknown/custom engagement remains authoritative, even for a
            // profile that uses the same stabilizer cutout geometry.
            let profile = doc.definitions[1].mechanical_profile.as_mut().unwrap();
            profile.switch_family = None;
            profile.plate_to_pcb = 4.0;
            let invalid = resolve(&doc, std::slice::from_ref(&outline));
            assert!(invalid.generation_blocked);
            assert!(
                invalid
                    .diagnostics
                    .iter()
                    .any(|d| d.id == "mechanical:engagement:stab")
            );

            // A low-profile switch cannot share the MX stabilizer stack.
            doc.definitions[1] = definition.clone();
            doc.mechanical.as_mut().unwrap().profiles.push(
                builtin_profile("switch".into(), MechanicalBuiltinProfile::ChocV1Switch, 2.0)
                    .unwrap(),
            );
            let incompatible = resolve(&doc, &[outline]);
            assert!(incompatible.generation_blocked);
            assert!(
                incompatible
                    .diagnostics
                    .iter()
                    .any(|d| d.id == "mechanical:engagement:stab")
            );
        }
    }
}

#[test]
fn generator_switches_derive_their_fit_and_plate_gap() {
    for (source, parameters, plate_thickness, gap) in [
        ("ceoloide/switch_mx", serde_json::json!({}), 1.5, 3.5),
        (
            "ceoloide/switch_choc_v1_v2",
            serde_json::json!({"choc_v1_support":true,"choc_v2_support":false}),
            1.3,
            2.2,
        ),
        (
            "ceoloide/switch_choc_v1_v2",
            serde_json::json!({"choc_v1_support":{"value":false},"choc_v2_support":{"value":true}}),
            1.5,
            3.5,
        ),
    ] {
        let mut doc = ProjectDoc::empty("switch-fit", "switch-fit");
        doc.boards.push(board("board", vec!["switch".into()], 1.6));
        doc.parts.push(part_at("switch", "switch-def", 50.0, 50.0));
        doc.definitions
            .push(generator_definition("switch-def", source, parameters));
        let mut configuration = config();
        configuration.plate_thickness = plate_thickness;
        configuration.plate_to_pcb = gap;
        configuration.plate_foam_thickness = 0.0;
        doc.mechanical = Some(configuration);
        let outline = [rectangle(0.0, 0.0, 100.0, 100.0)];

        let assembly = resolve(&doc, &outline);
        assert!(
            !assembly.generation_blocked,
            "{source}: {:#?}",
            assembly.diagnostics
        );
        let plate = assembly
            .stack
            .iter()
            .find(|layer| layer.id == "plate")
            .unwrap();
        assert_eq!(plate.z, gap, "{source} mounting datum gap");
        assert_eq!(plate.thickness, plate_thickness, "{source} plate preset");
        let cutout = assembly
            .plate_contours
            .iter()
            .find(|contour| contour.hole)
            .unwrap();
        let min_x = cutout
            .points
            .iter()
            .map(|point| point.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = cutout
            .points
            .iter()
            .map(|point| point.x)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((max_x - min_x - 14.0).abs() < 0.01, "{source} cutout width");
    }
}

#[test]
fn a_provisional_cutout_can_be_replaced_with_a_qualified_fit() {
    let mut doc = ProjectDoc::empty("unknown-switch", "unknown-switch");
    doc.boards.push(board("board", vec!["switch".into()], 1.6));
    doc.parts.push(part_at("switch", "imported", 50.0, 50.0));
    doc.definitions.push(definition("imported", "switch", None));
    let configuration = config();
    doc.mechanical = Some(configuration);
    let outline = [rectangle(0.0, 0.0, 100.0, 100.0)];

    let unresolved = resolve(&doc, &outline);
    assert!(
        !unresolved.generation_blocked,
        "{:#?}",
        unresolved.diagnostics
    );
    assert!(unresolved.diagnostics.iter().any(|finding| finding.id
        == "mechanical:provisional-switch-cutout:switch"
        && finding.severity == Severity::Warning));

    let family = MechanicalSwitchFamily::ChocV1;
    let mut profile = builtin_profile(
        "imported".into(),
        family.builtin_profile(),
        switch_mounting_datum(family) - 1.3,
    )
    .unwrap();
    profile.switch_family = Some(family);
    let configuration = doc.mechanical.as_mut().unwrap();
    configuration.plate_thickness = 1.3;
    configuration.plate_to_pcb = 2.2;
    configuration.plate_foam_thickness = 2.0;
    configuration.profiles.push(profile);
    let selected = resolve(&doc, &outline);
    assert!(!selected.generation_blocked, "{:#?}", selected.diagnostics);
    assert_eq!(
        selected
            .stack
            .iter()
            .find(|layer| layer.id == "plate")
            .unwrap()
            .z,
        2.2
    );
}
#[test]
fn switch_family_inference_follows_the_generator_and_part_overrides() {
    use MechanicalSwitchFamily::{ChocV1, ChocV2, Mx};
    use serde_json::json;
    let choc = "ceoloide/switch_choc_v1_v2";
    for (source, definition_parameters, part_parameters, expected) in [
        ("ceoloide/switch_mx", json!({}), None, Some(Mx)),
        ("Ceoloide/Switch_MX", json!({}), None, Some(Mx)),
        ("someone/else", json!({}), None, None),
        (choc, json!({}), None, Some(ChocV1)),
        (
            choc,
            json!({"choc_v1_support":true,"choc_v2_support":false}),
            None,
            Some(ChocV1),
        ),
        (
            choc,
            json!({"choc_v1_support":{"value":false},"choc_v2_support":{"value":true}}),
            None,
            Some(ChocV2),
        ),
        (
            choc,
            json!({"choc_v1_support":false,"choc_v2_support":false}),
            None,
            None,
        ),
        // A part-level value replaces the definition's value for that key.
        (
            choc,
            json!({"choc_v1_support":true,"choc_v2_support":false}),
            Some(json!({"choc_v1_support":false,"choc_v2_support":true})),
            Some(ChocV2),
        ),
        // A part-level value that is not a boolean reads as the default (true) instead
        // of falling back to the definition's value.
        (
            choc,
            json!({"choc_v1_support":false,"choc_v2_support":true}),
            Some(json!({"choc_v1_support":"yes"})),
            Some(ChocV1),
        ),
    ] {
        let definition = generator_definition("def", source, definition_parameters);
        let part = switch_part("key", "def", part_parameters);
        assert_eq!(
            inferred_switch_family(&part, &definition),
            expected,
            "{source}"
        );
    }
}

#[test]
fn legacy_mx_stabilizer_profiles_are_recognized_only_by_reviewed_source_and_original_gap() {
    let two_u = include_str!("../../../../../tests/fixtures/mechanical/STAB_MX_2u.kicad_mod");
    let wide = include_str!("../../../../../tests/fixtures/mechanical/STAB_MX_6.25u.kicad_mod");
    for (text, gap, family, spacing) in [
        (Some(two_u), 5.0, Some(MechanicalSwitchFamily::Mx), 3.5),
        (Some(wide), 5.0, Some(MechanicalSwitchFamily::Mx), 3.5),
        (Some(two_u), 4.0, None, 4.0),
        (Some("custom"), 5.0, None, 5.0),
        (None, 5.0, None, 5.0),
    ] {
        let mut configuration = config();
        configuration.profiles.push(MechanicalPartProfile {
            source_geometry: text.map(|text| MechanicalProfileSource {
                text: text.into(),
                sha256: String::new(),
                mappings: vec![],
                source_ids: vec![],
            }),
            pcb_holes: None,
            clearance_volumes: None,
            openings: None,
            clearances: None,
            supported_thickness: None,
            switch_family: None,
            socket: None,
            socket_layout: None,
            underside_purpose: None,
            definition_id: "stab".into(),
            source: "test".into(),
            cutouts: vec![],
            plate_to_pcb: gap,
        });
        let doc = switch_document(
            vec![switch_part("key", "def", None)],
            vec![generator_definition(
                "def",
                "ceoloide/switch_mx",
                serde_json::json!({}),
            )],
        );
        let inputs = resolve_profiles(&doc, &configuration).unwrap();
        let stabilizer = inputs
            .config
            .profiles
            .iter()
            .find(|profile| profile.definition_id == "stab")
            .unwrap();
        assert_eq!(stabilizer.switch_family, family, "{gap}");
        assert_eq!(stabilizer.plate_to_pcb, spacing, "{gap}");
    }
}

#[test]
fn assigned_and_inferred_families_decide_compatibility_before_resolution() {
    use MechanicalSwitchFamily::{ChocV1, ChocV2, Mx};
    use serde_json::json;
    let assigned = |definition_id: &str, family: MechanicalSwitchFamily| {
        let mut profile = builtin_profile(
            definition_id.into(),
            family.builtin_profile(),
            switch_mounting_datum(family) - 1.5,
        )
        .unwrap();
        profile.switch_family = Some(family);
        profile
    };
    let mx = || generator_definition("def", "ceoloide/switch_mx", json!({}));
    let single = |definition: PartDefinition, profiles: Vec<MechanicalPartProfile>| {
        let mut configuration = config();
        configuration.plate_to_pcb = 4.2;
        configuration.profiles = profiles;
        let doc = switch_document(vec![switch_part("key", "def", None)], vec![definition]);
        resolve_profiles(&doc, &configuration).unwrap()
    };

    // An inferred family creates its profile and drives the plate spacing.
    let created = single(mx(), vec![]);
    assert!(created.incompatible_switches.is_empty());
    assert_eq!(created.config.profiles.len(), 1);
    assert_eq!(created.config.profiles[0].switch_family, Some(Mx));
    assert_eq!(created.config.plate_to_pcb, 3.5);

    // An assignment that disagrees with the generator is incompatible even at the same datum.
    let disagreeing = single(mx(), vec![assigned("def", ChocV2)]);
    assert_eq!(disagreeing.incompatible_switches, ["key"]);
    let agreeing = single(mx(), vec![assigned("def", Mx)]);
    assert!(agreeing.incompatible_switches.is_empty());

    // The explicit configuration profile takes precedence over the definition's fallback.
    let mut owned = mx();
    owned.mechanical_profile = Some(assigned("def", Mx));
    let overridden = single(owned, vec![assigned("def", ChocV2)]);
    assert_eq!(overridden.incompatible_switches, ["key"]);
    assert_eq!(overridden.config.profiles.len(), 1);
    assert_eq!(overridden.config.profiles[0].switch_family, Some(ChocV2));

    // An unknown family adds no profile and leaves the configured spacing alone.
    let unknown = single(definition("def", "switch", None), vec![]);
    assert!(unknown.incompatible_switches.is_empty());
    assert!(unknown.config.profiles.is_empty());
    assert_eq!(unknown.config.plate_to_pcb, 4.2);

    // Switches whose mounting datum differs from the first resolved family are listed.
    let doc = switch_document(
        vec![
            switch_part("a", "def-mx", None),
            switch_part("b", "def-choc", None),
        ],
        vec![
            generator_definition("def-mx", "ceoloide/switch_mx", json!({})),
            generator_definition(
                "def-choc",
                "ceoloide/switch_choc_v1_v2",
                json!({"choc_v1_support":true,"choc_v2_support":false}),
            ),
        ],
    );
    let mixed = resolve_profiles(&doc, &config()).unwrap();
    assert_eq!(mixed.incompatible_switches, ["b"]);
    assert_eq!(mixed.config.plate_to_pcb, 3.5);
    assert_eq!(
        mixed
            .config
            .profiles
            .iter()
            .find(|profile| profile.definition_id == "def-choc")
            .and_then(|profile| profile.switch_family),
        Some(ChocV1)
    );
}

#[test]
fn builtin_profiles_have_library_cutouts() {
    for source in [
        MechanicalBuiltinProfile::MxStab2u,
        MechanicalBuiltinProfile::MxStab625u,
    ] {
        let profile = builtin_profile("switch".into(), source, 3.5).unwrap();
        assert!(!profile.cutouts.is_empty());
        assert!(profile.cutouts.iter().all(|p| p.len() >= 3));
        assert!(profile.supported_thickness.is_none());
    }
    for (source, family) in [
        (
            MechanicalBuiltinProfile::MxSwitch,
            MechanicalSwitchFamily::Mx,
        ),
        (
            MechanicalBuiltinProfile::ChocV1Switch,
            MechanicalSwitchFamily::ChocV1,
        ),
        (
            MechanicalBuiltinProfile::ChocV2Switch,
            MechanicalSwitchFamily::ChocV2,
        ),
        (
            MechanicalBuiltinProfile::GateronLowProfileSwitch,
            MechanicalSwitchFamily::GateronLowProfile,
        ),
    ] {
        let profile = builtin_profile("switch".into(), source, 2.0).unwrap();
        assert_eq!(profile.switch_family, Some(family));
        assert!(
            !profile.source.is_empty(),
            "{family:?} keeps its provenance"
        );
        let min_x = profile.cutouts[0]
            .iter()
            .map(|point| point.x)
            .fold(f64::INFINITY, f64::min);
        let max_x = profile.cutouts[0]
            .iter()
            .map(|point| point.x)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!((max_x - min_x - 14.0).abs() < 0.001);
        assert!(profile.supported_thickness.is_some());
    }
}
