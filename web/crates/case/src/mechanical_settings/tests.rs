use super::*;

#[test]
fn gasket_layers_are_the_group_or_a_known_support_side() {
    assert_eq!(gasket_support_id("gasket:s1:lower"), Some("s1"));
    assert_eq!(gasket_support_id("gasket:s1:middle"), None);
    assert_eq!(gasket_support_id("plate"), None);
    assert_eq!(gasket_group::<u8>(&[]), None);
    assert_eq!(gasket_group(&["s1"]), Some("gaskets"));
    let supports = ["s1".to_owned(), "s2".to_owned()];
    assert!(is_gasket_layer("gaskets", &supports, String::as_str));
    assert!(is_gasket_layer(
        "gasket:s2:upper",
        &supports,
        String::as_str
    ));
    assert!(!is_gasket_layer(
        "gasket:s3:upper",
        &supports,
        String::as_str
    ));
    assert!(!is_gasket_layer("gaskets", &[], String::as_str));
}

#[test]
fn a_saved_gasket_anchor_is_user_placed_with_its_measured_size() {
    use boardstudio_model::model::Vec2;
    let support = MechanicalGasketSupport {
        id: "s1".into(),
        fit_error: None,
        placement: None,
        region_id: "plate".into(),
        outline_key: "outer".into(),
        anchor: 0.25,
        at: Vec2 { x: 1.0, y: 2.0 },
        tangent: Vec2 { x: 1.0, y: 0.0 },
        normal: Vec2 { x: 0.0, y: 1.0 },
        length: 6.0,
        width: 2.0,
        z: 0.0,
        thickness: 1.0,
        pair_id: None,
        mirror_axis: None,
        unlinked: true,
    };
    let anchor = gasket_anchor(&support);
    assert_eq!(
        (
            anchor.id.as_str(),
            anchor.anchor,
            anchor.length,
            anchor.width
        ),
        ("s1", 0.25, Some(6.0), Some(2.0))
    );
    assert_eq!(anchor.placement, Some(GasketPlacement::User));
    assert!(anchor.unlinked);
}

#[test]
fn architecture_kind_switching_preserves_nested_specs() {
    use super::architecture::*;
    use super::gasket::with_gasket_style;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
        PlateMode, StackLayerKind,
    };
    for kind in [
        ArchitectureKind::Tray,
        ArchitectureKind::Rigid,
        ArchitectureKind::Gasket,
        ArchitectureKind::TopMount,
        ArchitectureKind::BottomMount,
        ArchitectureKind::IntegratedPlate,
        ArchitectureKind::Sandwich,
        ArchitectureKind::TwoPiece,
    ] {
        let architecture = default_architecture(kind);
        assert_eq!(architecture_kind(&architecture), kind);
        architecture.validate().expect("valid default");
    }
    let custom = EnclosureArchitecture::Gasket {
        style: GasketStyle::Tadpole,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    assert_eq!(
        switch_architecture_kind(&custom, ArchitectureKind::Gasket),
        custom.clone(),
        "same-kind switches keep nested specs"
    );
    assert_eq!(
        switch_architecture_kind(&custom, ArchitectureKind::Tray),
        default_architecture(ArchitectureKind::Tray),
        "cross-kind switches reset to defaults"
    );
    let two_piece = default_architecture(ArchitectureKind::TwoPiece);
    let mut spec = two_piece_of(&two_piece).unwrap();
    spec.bezel_margin = 3.0;
    let edited = with_two_piece(&two_piece, spec);
    assert_eq!(two_piece_of(&edited).unwrap().bezel_margin, 3.0);
    // Margin and overhang accept any typed value verbatim; geometry clamps
    // the *effective* overhang and reports it, the stored number is kept.
    let mut wide = two_piece_of(&two_piece).unwrap();
    wide.bezel_margin = 25.0;
    wide.bezel_overhang = 42.0;
    let wide_edited = with_two_piece(&two_piece, wide);
    let stored = two_piece_of(&wide_edited).unwrap();
    assert_eq!((stored.bezel_margin, stored.bezel_overhang), (25.0, 42.0));
    stored
        .validate()
        .expect("wide margin and overhang are valid");
    assert_eq!(two_piece_of(&custom), None);
    let restyled = with_gasket_style(&custom, GasketStyle::ORing);
    assert!(matches!(
        restyled,
        EnclosureArchitecture::Gasket {
            style: GasketStyle::ORing,
            ..
        }
    ));
    let sandwich = default_architecture(ArchitectureKind::Sandwich);
    let EnclosureArchitecture::Sandwich { layers } = &sandwich else {
        panic!("sandwich default carries layers");
    };
    assert_eq!(next_indexed_id("layer", layers, |l| &l.id), "layer-5");
    let moved = moved_layer(
        &[
            default_stack_layer("layer-1".into()),
            default_stack_layer("layer-2".into()),
            default_stack_layer("layer-3".into()),
        ],
        1,
        true,
    );
    assert_eq!(moved[0].id, "layer-2");
    assert_eq!(moved[1].id, "layer-1");
    let mut relayered = layers.clone();
    relayered[0].kind = StackLayerKind::Diffuser;
    let EnclosureArchitecture::Sandwich { layers: back } = &with_stack_layers(&sandwich, relayered)
    else {
        panic!("sandwich keeps its kind");
    };
    assert_eq!(back[0].kind, StackLayerKind::Diffuser);
}

#[test]
fn attachment_helpers_add_valid_entries_and_keep_ids_unique() {
    use super::attachments::*;
    use boardstudio_model::model::{DaughterboardPreset, ModularAttachments};
    let empty = ModularAttachments::default();

    let one = add_weight(&empty);
    let two = add_weight(&one);
    assert_ne!(two.weights[0].id, two.weights[1].id);
    two.validate().expect("valid weights");
    let removed = remove_weight(&two, &two.weights[0].id.clone());
    assert_eq!(removed.weights.len(), 1);

    let badged = add_badge(&empty);
    badged.validate().expect("valid badge");
    let unbadged = remove_badge(&badged, &badged.badges[0].id.clone());
    assert!(unbadged.badges.is_empty());

    let none = set_daughterboard_preset(&empty, None);
    assert!(none.daughterboard.is_none());
    let unified = set_daughterboard_preset(&none, Some(DaughterboardPreset::UnifiedC3));
    unified.validate().expect("valid daughterboard");
    let mut tweaked = unified.clone();
    tweaked.daughterboard.as_mut().unwrap().width = 42.0;
    let custom = set_daughterboard_preset(&tweaked, Some(DaughterboardPreset::Custom));
    assert_eq!(custom.daughterboard.as_ref().unwrap().width, 42.0);
    assert_eq!(
        custom.daughterboard.as_ref().unwrap().preset,
        DaughterboardPreset::Custom
    );

    let inserted = add_port_insert(&empty, "mcu".into());
    inserted.validate().expect("valid insert");
    let cleared = remove_port_insert(&inserted, &inserted.port_inserts[0].id.clone());
    assert!(cleared.port_inserts.is_empty());

    let paneled = add_side_panel(&empty);
    paneled.validate().expect("valid panel");
    let unpaneled = remove_side_panel(&paneled, &paneled.side_panels[0].id.clone());
    assert!(unpaneled.side_panels.is_empty());

    assert_eq!(attachment_count(&two), 2);
    assert_eq!(attachment_count(&unified), 1);
}

#[test]
fn exterior_profile_helpers_toggle_valid_features_and_count_them() {
    use super::exterior_profile::*;
    use boardstudio_model::model::ExteriorProfileSpec;
    let empty = ExteriorProfileSpec::default();
    assert_eq!(active_feature_count(&empty), 0);

    let lipped = with_cherry_lip(&empty, true);
    lipped.validate().expect("valid cherry lip default");
    assert_eq!(active_feature_count(&lipped), 1);
    let unlipped = with_cherry_lip(&lipped, false);
    assert!(unlipped.cherry_lip.is_none());

    // Re-enabling around tuned dimensions keeps them.
    let mut tuned = lipped.clone();
    tuned.cherry_lip.as_mut().unwrap().angle_deg = 30.0;
    let kept = with_cherry_lip(&tuned, true);
    assert_eq!(kept.cherry_lip.as_ref().unwrap().angle_deg, 30.0);
    kept.validate().expect("valid tuned lip");

    let chinned = with_front_chin(&empty, true);
    chinned.validate().expect("valid chin default");
    assert_eq!(active_feature_count(&chinned), 1);
    assert!(
        with_front_chin(&chinned, false)
            .front_chin_height_mm
            .is_none()
    );

    let mut full = chinned.clone();
    full.typing_angle_deg = 6.0;
    full.top_chamfer_mm = 0.8;
    full.bottom_chamfer_mm = 1.2;
    full.cherry_lip = lipped.cherry_lip.clone();
    full.validate().expect("valid combined profile");
    assert_eq!(active_feature_count(&full), 5);

    full.max_height_mm = Some(21.5);
    full.validate()
        .expect("valid combined profile with max_height_mm");
    assert_eq!(active_feature_count(&full), 6);
}

#[test]
fn attachment_port_options_list_part_ports_and_the_daughterboard_corridor() {
    let rows = vec![AutoPortRow {
        part_id: "mcu".into(),
        label: "USB-C".into(),
        enabled: true,
    }];
    assert_eq!(
        attachment_port_options(&rows, Some("db1")),
        vec![
            ("mcu".to_owned(), "USB-C · mcu".to_owned()),
            ("db1:usb-c".to_owned(), "Daughterboard USB-C".to_owned()),
        ]
    );
    assert!(attachment_port_options(&[], None).is_empty());
}

#[test]
fn gasket_selectors_filter_and_coerce_unsupported_combinations() {
    use super::gasket::*;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
        PlateMode,
    };
    let pcb_styles: Vec<_> = gasket_options(GasketCarrier::Pcb)
        .into_iter()
        .map(|(style, _)| style)
        .collect();
    assert!(!pcb_styles.contains(&GasketStyle::Tadpole));
    assert!(!pcb_styles.contains(&GasketStyle::LeafSpring));
    assert!(pcb_styles.contains(&GasketStyle::PoronStrip));

    let plate_poron_modes: Vec<_> =
        plate_mode_options(GasketCarrier::Plate, GasketStyle::PoronStrip)
            .into_iter()
            .map(|(mode, _)| mode)
            .collect();
    assert_eq!(plate_poron_modes, vec![PlateMode::Plated]);

    let plate_oring_modes: Vec<_> = plate_mode_options(GasketCarrier::Plate, GasketStyle::ORing)
        .into_iter()
        .map(|(mode, _)| mode)
        .collect();
    assert_eq!(
        plate_oring_modes,
        vec![PlateMode::Plated, PlateMode::Plateless]
    );

    // Switching from Plate+Tadpole to PCB coerces style to PoronStrip.
    let plate_tadpole = EnclosureArchitecture::Gasket {
        style: GasketStyle::Tadpole,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let EnclosureArchitecture::Gasket { style, carrier, .. } =
        with_carrier(&plate_tadpole, GasketCarrier::Pcb)
    else {
        panic!("expected gasket");
    };
    assert_eq!(
        (carrier, style),
        (GasketCarrier::Pcb, GasketStyle::PoronStrip)
    );

    // Switching from PCB+Plateless to Plate coerces plate_mode to Plated.
    let pcb_plateless = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plateless,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let EnclosureArchitecture::Gasket {
        carrier,
        plate_mode,
        ..
    } = with_carrier(&pcb_plateless, GasketCarrier::Plate)
    else {
        panic!("expected gasket");
    };
    assert_eq!(
        (carrier, plate_mode),
        (GasketCarrier::Plate, PlateMode::Plated)
    );
}

#[test]
fn gasket_axis_edits_keep_the_untouched_axes_stable() {
    use super::architecture::default_tray;
    use super::gasket::*;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec, GasketStyle,
        PlateMode,
    };
    let start = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    // Carrier flips Plate <-> Pcb without touching style, plate mode, or closure.
    let pcb = with_carrier(&start, GasketCarrier::Pcb);
    let EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression,
        closure,
        ..
    } = &pcb
    else {
        panic!("carrier edit keeps the gasket kind");
    };
    assert_eq!(
        (*style, *carrier, *plate_mode),
        (
            GasketStyle::PoronStrip,
            GasketCarrier::Pcb,
            PlateMode::Plated
        )
    );
    assert_eq!(compression, &GasketCompressionSpec::poron_default());
    assert_eq!(closure, &CaseClosureSpec::default_screws());
    let back = with_carrier(&pcb, GasketCarrier::Plate);
    assert_eq!(back, start);
    // Plate mode and style transitions are equally orthogonal.
    let plateless = with_plate_mode(&start, PlateMode::Plateless);
    assert!(matches!(
        plateless,
        EnclosureArchitecture::Gasket {
            plate_mode: PlateMode::Plateless,
            carrier: GasketCarrier::Plate,
            ..
        }
    ));
    let sock = with_gasket_style(&start, GasketStyle::GasketSock);
    assert!(matches!(
        sock,
        EnclosureArchitecture::Gasket {
            style: GasketStyle::GasketSock,
            carrier: GasketCarrier::Plate,
            ..
        }
    ));
    // Non-gasket architectures pass through untouched.
    assert_eq!(
        with_carrier(&default_tray(), GasketCarrier::Pcb),
        default_tray()
    );
    // Compression edits preserve the other axes too.
    let mut thickened = GasketCompressionSpec::poron_default();
    thickened.free_thickness_mm = 3.0;
    let edited = with_compression(&start, thickened.clone());
    assert!(matches!(
        edited,
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Plate,
            ..
        }
    ));
    let EnclosureArchitecture::Gasket { compression, .. } = &edited else {
        panic!("expected gasket");
    };
    assert_eq!(compression, &thickened);
}

#[test]
fn gasket_closure_kinds_keep_tuned_dimensions() {
    use super::gasket::*;
    use boardstudio_model::model::CaseClosureSpec;
    // Snap closures read as the outboard-screw path the compiler builds.
    assert_eq!(
        closure_kind(&CaseClosureSpec::Snap {
            clip_width_mm: 6.0,
            undercut_mm: 0.6,
        }),
        ClosureKind::Screws
    );
    assert_eq!(
        closure_kind(&CaseClosureSpec::default_screws()),
        ClosureKind::Screws
    );
    let magnets = default_magnets();
    assert_eq!(closure_kind(&magnets), ClosureKind::Magnets);
    // Re-selecting a kind keeps tuned values; switching applies curated defaults.
    let tuned = CaseClosureSpec::Magnets {
        diameter_mm: 4.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 6,
    };
    assert_eq!(closure_for_kind(&tuned, ClosureKind::Magnets), tuned);
    assert_eq!(
        closure_for_kind(&tuned, ClosureKind::Screws),
        CaseClosureSpec::default_screws()
    );
}

#[test]
fn magnetic_rail_closure_kinds_keep_tuned_dimensions() {
    use super::gasket::*;
    use boardstudio_model::model::{CaseClosureSpec, MagneticRailEndCap, MagneticRailProfile};
    let rails = CaseClosureSpec::default_magnetic_rails();
    assert_eq!(closure_kind(&rails), ClosureKind::MagneticRails);
    // Re-selecting Magnetic rails keeps every tuned field, including profile.
    let tuned = CaseClosureSpec::MagneticRails {
        strip_width_mm: 5.0,
        strip_depth_mm: 2.0,
        recess_clearance_mm: 0.12,
        min_wall_mm: 1.2,
        min_segment_length_mm: 20.0,
        step_height_mm: 3.5,
        radial_clearance_mm: 0.25,
        profile: MagneticRailProfile::DiscArray { spacing_mm: 7.5 },
    };
    assert_eq!(closure_for_kind(&tuned, ClosureKind::MagneticRails), tuned);
    let bar = CaseClosureSpec::MagneticRails {
        strip_width_mm: 3.0,
        strip_depth_mm: 2.1,
        recess_clearance_mm: 0.10,
        min_wall_mm: 1.0,
        min_segment_length_mm: 15.0,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.20,
        profile: MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        },
    };
    assert_eq!(closure_for_kind(&bar, ClosureKind::MagneticRails), bar);
    // Switching between magnetic closures preserves the shared pocket depth and step lip,
    // while switching from Screws starts from the curated defaults.
    let CaseClosureSpec::Magnets {
        diameter_mm,
        depth_mm,
        step_height_mm,
        radial_clearance_mm,
        min_per_half,
    } = closure_for_kind(&tuned, ClosureKind::Magnets)
    else {
        panic!("expected Magnets");
    };
    assert_eq!(
        (
            diameter_mm,
            depth_mm,
            step_height_mm,
            radial_clearance_mm,
            min_per_half
        ),
        (3.0, 2.0, 3.5, 0.25, 4)
    );
    assert_eq!(
        closure_for_kind(&tuned, ClosureKind::Screws),
        CaseClosureSpec::default_screws()
    );
    let CaseClosureSpec::MagneticRails {
        strip_depth_mm,
        step_height_mm,
        radial_clearance_mm,
        ..
    } = closure_for_kind(&default_magnets(), ClosureKind::MagneticRails)
    else {
        panic!("expected MagneticRails");
    };
    assert_eq!(
        (strip_depth_mm, step_height_mm, radial_clearance_mm),
        (2.1, 3.0, 0.15)
    );
    // The curated rail default is a Bar strip with Auto end caps.
    let CaseClosureSpec::MagneticRails {
        strip_width_mm,
        strip_depth_mm,
        profile,
        ..
    } = CaseClosureSpec::default_magnetic_rails()
    else {
        panic!("rail default is MagneticRails");
    };
    assert_eq!((strip_width_mm, strip_depth_mm), (3.0, 2.1));
    assert_eq!(
        profile,
        MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Auto
        }
    );
}

#[cfg(not(target_arch = "wasm32"))]
mod render_tests {
    use super::*;
    use crate::cad_presentation::test_support::{attribute_values, contains_rendered_text};
    use boardstudio_core_mechanical::mechanical::change::{
        BatteryChange, MountChange, PartMountingChange, ProcessChange,
    };
    use boardstudio_model::model::{BodyRole, HardwareConfiguration, PartDescriptor, Pose3, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};
    use dioxus::core::{AttributeValue, Mutation};
    use std::cell::Cell;

    fn settings_host() -> Element {
        let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
        let ready = use_context::<Rc<Cell<Option<bool>>>>();
        use_hook(move || store.workspace.set(Workspace::Case));
        let case_state = crate::workspace::use_case_workspace_state();
        let on_finding = use_callback(|_: String| {});
        let state = use_mechanical_settings(case_state, on_finding);
        assert!(state.status.as_ref().is_some_and(|status| status.editable));
        ready.set(Some(state.generation_ready));
        if let Some(hole_loaded) = try_use_context::<Rc<Cell<bool>>>() {
            hole_loaded.set(
                state
                    .source
                    .as_ref()
                    .is_some_and(|source| source.hole_loaded),
            );
        }
        let slot = use_reactive_slot(state);
        use_context_provider(|| MechanicalSettingsSlot(slot));
        let basics_only = try_use_context::<bool>().unwrap_or(true);
        use_context_provider(|| store.instance_selection);
        boardstudio_web_ui_model::state::use_test_case_generation_state();
        let actions = crate::cad_presentation::compute_case_actions(ready.get().unwrap());
        let actions_slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(actions);
        use_context_provider(|| crate::cad_presentation::CaseActionsSlot(actions_slot));
        rsx! {
            MechanicalSettings { basics_only }
            if !basics_only {
                crate::cad_presentation::CaseBuildReadinessCard {}
                crate::cad_presentation::CasePanel { show_inline_controls: true }
            }
        }
    }

    fn mount_settings(transport: HardwareTransport, blocked: bool) -> (bool, Vec<Mutation>) {
        let mut configuration = default_mech_config("board");
        configuration.closure_mounts = Some(vec![]);
        configuration.opening_allowance = blocked.then_some(2.0);
        let document = TestDoc::new("mechanical-settings")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|document| {
                document.hardware = Some(HardwareConfiguration {
                    transport,
                    ..HardwareConfiguration::default()
                });
                document.mechanical = Some(configuration);
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime
            .open_project(document)
            .expect("the settings fixture opens");
        let (assembly, _) = runtime
            .resolve_accepted_mechanical_settings(
                runtime.model().accepted.unwrap(),
                runtime.scope().unwrap(),
            )
            .unwrap();
        assert_eq!(
            assembly.generation_blocked, blocked,
            "{:?}",
            assembly.diagnostics
        );
        let ready = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new(settings_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(ready.clone());
        let changes = dom.rebuild_to_vec();
        (
            ready.get().expect("settings state was projected"),
            changes.edits,
        )
    }

    #[test]
    fn mounting_hole_load_leaves_the_accepted_resolution_memo_warm() {
        let document = TestDoc::new("hole-load")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|document| document.mechanical = Some(default_mech_config("board")))
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let hole_loaded = Rc::new(Cell::new(false));
        let mut dom = VirtualDom::new(settings_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(hole_loaded.clone());
        dom.provide_root_context(Rc::new(Cell::new(None::<bool>)));

        let before = SETTINGS_RESOLVES.with(Cell::get);
        dom.rebuild_to_vec();
        assert!(!hole_loaded.get());
        assert_eq!(SETTINGS_RESOLVES.with(Cell::get) - before, 1);
        for _ in 0..4 {
            dom.render_immediate_to_vec();
            if hole_loaded.get() {
                break;
            }
        }
        assert!(hole_loaded.get(), "the real mounting-hole loader completed");
        assert_eq!(SETTINGS_RESOLVES.with(Cell::get) - before, 1);
    }

    #[test]
    fn auto_matrix_mounts_the_inspector_and_live_case_panel_without_a_hole_template() {
        let document = TestDoc::new("auto-matrix")
            .board("board", &["switch"])
            .part("switch", 20., 20.)
            .with(|doc| {
                doc.definitions[0].courtyard = vec![
                    Vec2 { x: -8., y: -8. },
                    Vec2 { x: 8., y: -8. },
                    Vec2 { x: 8., y: 8. },
                    Vec2 { x: -8., y: 8. },
                ];
                doc.matrices.push(serde_json::from_value(serde_json::json!({
                    "id": "matrix", "rows": 1, "columns": 1,
                    "pitch": {"x": 19., "y": 19.}, "origin": {"x": 20., "y": 20.},
                    "definitionId": doc.definitions[0].id, "boardId": "board", "partIds": ["switch"]
                })).unwrap());
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let before = runtime.model().accepted.unwrap();
        assert!(!before.scene.readiness.pcb);
        assert!(runtime.cad_scene().is_none());
        let ready = Rc::new(Cell::new(None));
        let mut dom = VirtualDom::new(settings_host);
        dom.provide_root_context(runtime.clone());
        dom.provide_root_context(ready.clone());
        dom.provide_root_context(false);
        dom.rebuild_to_vec();
        assert_eq!(ready.get(), Some(true));
        let rendered = |text| contains_rendered_text(&dom, text);
        for required in [
            "Automatic defaults. Any edit saves them to the project.",
            "Needs build",
            "JLC3DP STLs",
            "JLCCNC STEPs",
        ] {
            assert!(rendered(required), "missing {required:?}");
        }
        assert!(!rendered("Linked halves"));
        assert!(!rendered("Configuration management"));
        assert!(!rendered("Disable mechanical stack"));
        assert!(!rendered("Configure mechanical stack"));
        assert_eq!(runtime.model().accepted.unwrap().token, before.token);
        assert!(
            runtime
                .model()
                .accepted
                .unwrap()
                .document
                .mechanical
                .is_none()
        );
    }

    #[test]
    fn preset_and_port_requests_share_undo_and_preserve_auto_until_the_first_edit() {
        use boardstudio_application::{Scope, SnapshotToken};
        use boardstudio_model::model::{ManufacturingProcessProfile, PartGenerator, PartKind};
        let document = TestDoc::new("edit-auto")
            .board("board", &["mcu"])
            .part("mcu", 20., 20.)
            .with(|doc| {
                doc.definitions[0].kind = PartKind::Controller;
                doc.definitions[0].generator = Some(PartGenerator {
                    source: "ceoloide/mcu_nice_nano".into(),
                    version: "1".into(),
                    parameters: Default::default(),
                });
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let apply = |edit| {
            let accepted = runtime.model().accepted.unwrap();
            let scope: Scope = runtime.scope().unwrap();
            let token: SnapshotToken = accepted.token;
            let request = MechanicalSettingsRequest {
                identity: ScopedOwner::new(scope, token, accepted.document.revision),
                request_id: 1,
                field_id: "test".into(),
                edit: MechanicalSettingsEdit::Change(edit),
            };
            runtime
                .commit(
                    "mechanical-settings",
                    plan_patch(&request, None, &accepted).unwrap(),
                )
                .unwrap()
        };
        let preset = apply(MechanicalSettingsPatch::Process(ProcessChange::SetPreset {
            part_id: "plate".into(),
            profile: ManufacturingProcessProfile::Jlc3dpSla,
        }));
        let config = preset.document.mechanical.as_ref().unwrap();
        let plate = config
            .part_processes
            .as_ref()
            .unwrap()
            .iter()
            .find(|process| process.part_id == "plate")
            .unwrap();
        assert_eq!(
            (&plate.method, plate.material.as_str(), plate.profile),
            (
                &PlateMethod::Printed,
                "Resin",
                Some(ManufacturingProcessProfile::Jlc3dpSla)
            )
        );

        let port = apply(MechanicalSettingsPatch::PartMounting(
            PartMountingChange::SetAutoPortEnabled {
                part_id: "mcu".into(),
                enabled: false,
            },
        ));
        let disabled = port.document.mechanical.as_ref().unwrap();
        assert_eq!(disabled.disabled_auto_ports, ["mcu"]);
        assert!(disabled.closure_mounts.is_none());
        assert_eq!(
            runtime.undo().unwrap().document.mechanical.as_ref(),
            Some(config)
        );
        assert!(runtime.undo().unwrap().document.mechanical.is_none());
        assert_eq!(
            runtime.redo().unwrap().document.mechanical.as_ref(),
            Some(config)
        );
        assert_eq!(
            runtime.redo().unwrap().document.mechanical.as_ref(),
            Some(disabled)
        );
    }

    #[test]
    fn wireless_disables_the_battery_toggle_on_an_editable_inspector() {
        for (transport, expected_disabled) in [
            (HardwareTransport::Wired, false),
            (HardwareTransport::Wireless, true),
        ] {
            let (_, edits) = mount_settings(transport, false);
            let checkbox = edits
                .iter()
                .find_map(|edit| match edit {
                    Mutation::SetAttribute {
                        name: "aria-label",
                        value: AttributeValue::Text(label),
                        id,
                        ..
                    } if label == "Include a battery" => Some(id),
                    _ => None,
                })
                .expect("the named battery toggle is rendered");
            assert_eq!(edits.iter().any(|edit| matches!(edit,
                Mutation::SetAttribute { name: "disabled", value: AttributeValue::Bool(true), id, .. }
                    if id == checkbox
            )), expected_disabled, "{transport:?}");
        }
    }

    #[test]
    fn battery_inspector_shows_the_angle_unit_and_conditional_sloped_underside_toggles() {
        use crate::cad_presentation::test_support::contains_rendered_text;
        use boardstudio_model::model::{MechanicalBattery, Vec2, Vec3};
        use boardstudio_web_ui_model::{
            state::use_reactive_slot, store::use_app_store_test_provider,
        };

        fn render(
            typing_angle_deg: f64,
            tenting_angle_deg: f64,
            recess_in_wedge: bool,
            follow_underside: bool,
        ) -> VirtualDom {
            let mut mech = default_mech_config("board");
            mech.battery = Some(MechanicalBattery {
                cable_width: Some(2.0),
                size: Vec3 {
                    x: 30.0,
                    y: 20.0,
                    z: 6.0,
                },
                at: Vec2 { x: 20.0, y: 15.0 },
                cable_exit: Vec2 { x: 37.0, y: 15.0 },
                angle_deg: 0.0,
                recess_in_wedge,
                follow_underside,
                recess_in_floor: false,
                preset: None,
                placement: boardstudio_model::model::BatteryPlacement::Manual,
            });
            mech.exterior_profile.typing_angle_deg = typing_angle_deg;
            mech.exterior_profile.tenting_angle_deg = tenting_angle_deg;
            let document = TestDoc::new("battery-inspector")
                .board("board", &[])
                .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
                .with(|doc| doc.mechanical = Some(mech))
                .build();
            let runtime = Runtime::new().unwrap();
            runtime.open_project(document).unwrap();

            fn host() -> Element {
                let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
                use_hook(move || store.workspace.set(Workspace::Case));
                let case_state = crate::workspace::use_case_workspace_state();
                let on_finding = use_callback(|_: String| {});
                let state = use_mechanical_settings(case_state, on_finding);
                let slot = use_reactive_slot(state);
                use_context_provider(|| MechanicalSettingsSlot(slot));
                use_context_provider(|| store.instance_selection);
                boardstudio_web_ui_model::state::use_test_case_generation_state();
                let actions = crate::cad_presentation::compute_case_actions(true);
                let actions_slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(actions);
                use_context_provider(|| crate::cad_presentation::CaseActionsSlot(actions_slot));
                rsx! { MechanicalSettings { basics_only: false } }
            }

            let mut dom = VirtualDom::new(host);
            dom.provide_root_context(runtime);
            dom.rebuild_to_vec();
            dom
        }

        let recess = "Recess into sloped underside";
        let follow = "Follow underside slope";

        // The exterior profile always exposes the tenting field and presets.
        let angled = render(6.0, 0.0, true, false);
        assert!(contains_rendered_text(&angled, "Angle"));
        assert!(contains_rendered_text(&angled, "°"));
        assert!(contains_rendered_text(&angled, "Tenting angle"));
        assert!(contains_rendered_text(&angled, "-10°"));
        assert!(contains_rendered_text(&angled, "+10°"));
        assert!(contains_rendered_text(&angled, recess));
        // The follow toggle shows whenever the cell is recessed into a tilt.
        assert!(contains_rendered_text(&angled, follow));

        // Typing-only, tenting-only (both signs), and compound all expose both.
        for (typing, tenting) in [(6.0, 0.0), (0.0, 10.0), (0.0, -10.0), (6.0, 10.0)] {
            let dom = render(typing, tenting, true, false);
            assert!(
                contains_rendered_text(&dom, recess),
                "recess toggle missing for typing {typing} tenting {tenting}"
            );
            assert!(
                contains_rendered_text(&dom, follow),
                "follow toggle missing for typing {typing} tenting {tenting}"
            );
        }

        // A flat case hides wedge toggles, and exposes flat-floor recess on solid bottoms with spare-stock hint.
        let flat = render(0.0, 0.0, true, false);
        assert!(contains_rendered_text(&flat, "Angle"));
        assert!(contains_rendered_text(&flat, "°"));
        assert!(!contains_rendered_text(&flat, recess));
        assert!(!contains_rendered_text(&flat, follow));
        assert!(contains_rendered_text(
            &flat,
            "Recess into flat bottom floor"
        ));
        assert!(contains_rendered_text(
            &flat,
            "Carves a local interior pocket down to 1.2 mm remaining solid floor (up to 1.8 mm thinner case, flat outer bottom)."
        ));

        // Zero spare floor stock explains the target floor threshold.
        {
            let mut thin_mech = default_mech_config("board");
            thin_mech.bottom_thickness = 1.2;
            thin_mech.battery = Some(MechanicalBattery {
                cable_width: Some(2.0),
                size: Vec3 {
                    x: 30.0,
                    y: 20.0,
                    z: 6.0,
                },
                at: Vec2 { x: 20.0, y: 15.0 },
                cable_exit: Vec2 { x: 37.0, y: 15.0 },
                angle_deg: 0.0,
                recess_in_wedge: false,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: boardstudio_model::model::BatteryPlacement::Manual,
            });
            let thin_doc = TestDoc::new("flat-thin")
                .board("board", &[])
                .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
                .with(|doc| doc.mechanical = Some(thin_mech))
                .build();
            let runtime = Runtime::new().unwrap();
            runtime.open_project(thin_doc).unwrap();
            fn thin_host() -> Element {
                let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
                use_hook(move || store.workspace.set(Workspace::Case));
                let case_state = crate::workspace::use_case_workspace_state();
                let on_finding = use_callback(|_: String| {});
                let state = use_mechanical_settings(case_state, on_finding);
                let slot = use_reactive_slot(state);
                use_context_provider(|| MechanicalSettingsSlot(slot));
                use_context_provider(|| store.instance_selection);
                boardstudio_web_ui_model::state::use_test_case_generation_state();
                let actions = crate::cad_presentation::compute_case_actions(true);
                let actions_slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(actions);
                use_context_provider(|| crate::cad_presentation::CaseActionsSlot(actions_slot));
                rsx! { MechanicalSettings { basics_only: false } }
            }
            let mut dom = VirtualDom::new(thin_host);
            dom.provide_root_context(runtime);
            dom.rebuild_to_vec();
            assert!(contains_rendered_text(
                &dom,
                "Recess into flat bottom floor"
            ));
            assert!(contains_rendered_text(
                &dom,
                "Bottom floor thickness (1.2 mm) is already at or below the 1.2 mm target pocket floor; increase Bottom thickness to reclaim height."
            ));

            // Unsupported flat bottom (Sandwich): hidden when false, stays toggleable with warning hint when true.
            for (enabled, expect_toggle) in [(false, false), (true, true)] {
                let mut sw_mech = default_mech_config("board");
                sw_mech.architecture =
                    crate::mechanical_settings::architecture::default_architecture(
                        crate::mechanical_settings::architecture::ArchitectureKind::Sandwich,
                    );
                sw_mech.battery = Some(MechanicalBattery {
                    cable_width: Some(2.0),
                    size: Vec3 {
                        x: 30.0,
                        y: 20.0,
                        z: 6.0,
                    },
                    at: Vec2 { x: 20.0, y: 15.0 },
                    cable_exit: Vec2 { x: 37.0, y: 15.0 },
                    angle_deg: 0.0,
                    recess_in_wedge: false,
                    follow_underside: false,
                    recess_in_floor: enabled,
                    preset: None,
                    placement: boardstudio_model::model::BatteryPlacement::Manual,
                });
                let sw_doc = TestDoc::new("flat-sandwich")
                    .board("board", &[])
                    .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
                    .with(|doc| doc.mechanical = Some(sw_mech))
                    .build();
                let sw_rt = Runtime::new().unwrap();
                sw_rt.open_project(sw_doc).unwrap();
                let mut sw_dom = VirtualDom::new(thin_host);
                sw_dom.provide_root_context(sw_rt);
                sw_dom.rebuild_to_vec();
                assert_eq!(
                    contains_rendered_text(&sw_dom, "Recess into flat bottom floor"),
                    expect_toggle
                );
                if enabled {
                    assert!(contains_rendered_text(
                        &sw_dom,
                        "This bottom architecture cannot carry an interior floor pocket; turn this off or switch to a solid bottom."
                    ));
                }
            }
        }

        // Without a recess the follow toggle stays hidden even with a tilt.
        let not_recessed = render(6.0, 10.0, false, false);
        assert!(contains_rendered_text(&not_recessed, recess));
        assert!(!contains_rendered_text(&not_recessed, follow));
        assert!(!contains_rendered_text(
            &not_recessed,
            "Recess into flat bottom floor"
        ));
    }

    #[test]
    fn follow_underside_patch_reports_its_variant_name() {
        assert_eq!(
            MechanicalSettingsPatchExt::field_id(&MechanicalSettingsPatch::Battery(
                BatteryChange::SetFollowUnderside(true)
            )),
            "Battery.SetFollowUnderside"
        );
    }

    #[test]
    fn blocked_mechanical_resolution_keeps_generation_unready() {
        assert!(mount_settings(HardwareTransport::Wired, false).0);
        assert!(!mount_settings(HardwareTransport::Wired, true).0);
    }

    #[test]
    fn ordinary_settings_edits_omit_the_mounting_hole_template() {
        use boardstudio_application::Scope;

        let document = TestDoc::new("hole-gating")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| {
                doc.mechanical = Some(default_mech_config("board"));
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let scope: Scope = runtime.scope().unwrap();
        let hole = boardstudio_web_runtime::test_support::block_on(
            crate::parts::load_mounting_hole_definition(),
        )
        .unwrap();
        let submitted_hole = |change: MechanicalSettingsPatch| {
            let request = MechanicalSettingsRequest {
                identity: ScopedOwner::new(
                    scope.clone(),
                    accepted.token,
                    accepted.document.revision,
                ),
                request_id: 1,
                field_id: "test".into(),
                edit: MechanicalSettingsEdit::Change(change),
            };
            let resolution = plan_patch(&request, Some(hole.clone()), &accepted)
                .unwrap()
                .resolve(&accepted);
            match resolution {
                boardstudio_application::Resolution::Submit(command) => match command.operation {
                    boardstudio_model::model::EditOperation::ApplyMechanicalEdit { edit } => {
                        edit.mounting_hole.is_some()
                    }
                    _ => panic!("expected a mechanical edit submission"),
                },
                _ => panic!("expected a submitted command"),
            }
        };
        assert!(
            !submitted_hole(MechanicalSettingsPatch::Battery(BatteryChange::SetEnabled(
                true
            ))),
            "an ordinary settings edit never adopts PCB holes as a side effect"
        );
        assert!(
            submitted_hole(MechanicalSettingsPatch::Mount(MountChange::Add {
                collection: MountCollection::Suspension,
            })),
            "an edit Core projects into generated holes carries the template"
        );
    }

    fn preview_host() -> Element {
        let configuration = use_context::<Rc<MechanicalConfiguration>>();
        let assembly = use_context::<Option<Rc<MechanicalAssembly>>>();
        rsx! { crate::mechanical_layers::StackupPreview { configuration, assembly } }
    }

    fn preview_descriptor(
        id: &str,
        label: &str,
        role: BodyRole,
        z_min: f64,
        z_max: f64,
        thickness: f64,
    ) -> PartDescriptor {
        PartDescriptor {
            id: id.into(),
            label: label.into(),
            role,
            z_min,
            z_max,
            thickness,
            pose: Pose3::IDENTITY,
            process_configurable: true,
            preset_configurable: !role.is_soft_element(),
            thickness_configurable: true,
            editable_fields: Vec::new(),
        }
    }

    #[test]
    fn stackup_preview_renders_descriptor_rows_sorted_with_role_attributes() {
        let configuration: Rc<MechanicalConfiguration> = Rc::new(default_mech_config("board"));
        let descriptors = vec![
            preview_descriptor(
                "weight-1",
                "Brass weight",
                BodyRole::Weight,
                -9.0,
                -5.0,
                3.0,
            ),
            preview_descriptor("layer-1", "Sandwich 1", BodyRole::MidLayer, 0.5, 1.5, 1.0),
            preview_descriptor("plate", "Plate", BodyRole::Plate, 3.5, 5.0, 1.5),
            preview_descriptor(
                "bottom",
                "Bottom case",
                BodyRole::BottomCase,
                -6.0,
                -3.0,
                3.0,
            ),
            preview_descriptor(
                "side-left",
                "Side panel",
                BodyRole::SidePanel,
                -3.0,
                -1.0,
                2.0,
            ),
            preview_descriptor("plate-foam", "Plate foam", BodyRole::Foam, 0.0, 3.0, 3.0),
            preview_descriptor("layer-2", "Sandwich 2", BodyRole::MidLayer, 1.5, 2.5, 1.0),
            preview_descriptor("top-case", "Top case", BodyRole::TopCase, 5.0, 12.0, 2.0),
        ];
        let mut assembly: MechanicalAssembly = serde_json::from_value(serde_json::json!({
            "revision": 1, "case": { "revision": 1, "bodies": [] },
            "stack": [], "suggestedMounts": [], "nominalPlateContours": [],
            "plateContours": [], "diagnostics": []
        }))
        .unwrap();
        assembly.part_descriptors = descriptors;
        let mut dom = VirtualDom::new(preview_host);
        dom.provide_root_context(configuration);
        dom.provide_root_context(Some(Rc::new(assembly)));
        let edits = dom.rebuild_to_vec().edits;
        assert_eq!(
            attribute_values(&edits, "data-layer"),
            [
                "Top case",
                "Plate",
                "Plate foam",
                "Sandwich 2",
                "Sandwich 1",
                "PCB",
                "Side panel",
                "Bottom case",
                "Brass weight",
            ]
        );
        assert_eq!(
            attribute_values(&edits, "data-role"),
            [
                "top-case",
                "plate",
                "foam",
                "mid-layer",
                "mid-layer",
                "pcb",
                "side-panel",
                "bottom-case",
                "weight",
            ]
        );
        assert_eq!(attribute_values(&edits, "viewBox"), ["0 0 240 228"]);
    }

    #[test]
    fn stackup_preview_falls_back_to_configuration_dimensions() {
        let configuration: Rc<MechanicalConfiguration> = Rc::new(default_mech_config("board"));
        let mut dom = VirtualDom::new(preview_host);
        dom.provide_root_context(configuration);
        dom.provide_root_context(None::<Rc<MechanicalAssembly>>);
        let edits = dom.rebuild_to_vec().edits;
        let layers = attribute_values(&edits, "data-layer");
        assert!(layers.contains(&"Plate".to_owned()));
        assert!(layers.contains(&"PCB".to_owned()));
        assert!(attribute_values(&edits, "data-role").is_empty());
    }

    fn findings_host() -> Element {
        let identity = use_signal(|| {
            ScopedOwner::new(
                Scope {
                    session_epoch: boardstudio_application::SessionEpoch(0),
                    scope_epoch: 0,
                    document_id: "doc".into(),
                    board_id: "board".into(),
                    instance_id: None,
                },
                SnapshotToken(0),
                1,
            )
        });
        let sequence = use_hook(|| CopyValue::new(0_u64));
        let on_request = use_callback(|_: MechanicalSettingsRequest| {});
        let send = Sender {
            identity: identity.into(),
            sequence,
            on_request,
        };
        let on_show = use_callback(|_: String| {});
        let findings = vec![Finding {
            id: "mechanical:dfm:wall:bottom".into(),
            severity: Severity::Error,
            scope: boardstudio_model::model::Scope::Case,
            message: "Wall is too thin.".into(),
            target_ids: Vec::new(),
        }];
        let quick_fixes: Rc<[DfmQuickFix]> = vec![
            DfmQuickFix {
                finding_id: "mechanical:dfm:wall:bottom".into(),
                part_id: "bottom".into(),
                field: MechanicalDimension::WallThickness,
                value: 1.2,
                label: "Set wall thickness to 1.20 mm".into(),
            },
            DfmQuickFix {
                finding_id: "mechanical:dfm:floor:plate".into(),
                part_id: "plate".into(),
                field: MechanicalDimension::PlateThickness,
                value: 2.0,
                label: "Set thickness to 2.00 mm".into(),
            },
        ]
        .into();
        rsx! {
            ManufacturingFindings { findings, quick_fixes, editable: true, send, on_show_finding: on_show }
        }
    }

    #[test]
    fn dfm_quick_fixes_render_typed_fix_buttons_only_for_their_finding() {
        let mut dom = VirtualDom::new(findings_host);
        dom.rebuild_to_vec();
        let rendered = |text| contains_rendered_text(&dom, text);
        assert!(rendered("Set wall thickness to 1.20 mm"));
        assert!(!rendered("Set thickness to 2.00 mm"));
    }

    fn stub_sender_host() -> Element {
        let rows = use_context::<Rc<[super::super::part_mounting::PartMountingRow]>>();
        let identity = use_signal(|| {
            ScopedOwner::new(
                Scope {
                    session_epoch: boardstudio_application::SessionEpoch(0),
                    scope_epoch: 0,
                    document_id: "doc".into(),
                    board_id: "board".into(),
                    instance_id: None,
                },
                SnapshotToken(0),
                1,
            )
        });
        let sequence = use_hook(|| CopyValue::new(0_u64));
        let on_request = use_callback(|_: MechanicalSettingsRequest| {});
        let send = Sender {
            identity: identity.into(),
            sequence,
            on_request,
        };
        rsx! {
            super::super::part_mounting::ui::PartMountingSection { rows, send }
        }
    }

    #[test]
    fn wave3g_mount_joint_and_sandwich_sections_render() {
        use super::super::sandwich_top::ui::SandwichTopSection;
        use super::super::shell_joint::{default_overlap, ui::ExteriorJointSection};
        use boardstudio_model::model::EnclosureArchitecture;
        let (doc, mut config) = super::socketed_mount_doc();
        let rows: Rc<[super::super::part_mounting::PartMountingRow]> =
            super::super::part_mounting::part_mounting_rows(&doc, "board", &config).into();
        assert_eq!(rows.len(), 3);

        // Mount cards resolve and render every readout.
        let mut mount_dom = VirtualDom::new(stub_sender_host);
        mount_dom.provide_root_context(rows.clone());
        mount_dom.rebuild_to_vec();
        for text in [
            "Seating height",
            "Socket groups",
            "Populated pins",
            "Under-MCU clearance",
            "USB-C center Z",
            "Stacked on",
            "Stack offset",
        ] {
            assert!(
                contains_rendered_text(&mount_dom, text),
                "missing mount readout: {text}"
            );
        }

        // The shared joint editor renders sliders plus the seam gasket.
        fn joint_host() -> Element {
            let on_commit =
                use_callback(|_: Option<boardstudio_model::model::ShellOverlapSpec>| {});
            rsx! {
                ExteriorJointSection {
                    overlap: Some(default_overlap()),
                    on_commit,
                }
            }
        }
        let mut joint_dom = VirtualDom::new(joint_host);
        joint_dom.rebuild_to_vec();
        for text in [
            "Skirt drop",
            "Skirt thickness",
            "Radial clearance",
            "Seam gasket",
        ] {
            assert!(
                contains_rendered_text(&joint_dom, text),
                "missing joint control: {text}"
            );
        }

        // The Sandwich top section renders the slider, readouts and the USB
        // raise assistance (the 9.91 mm swept corridor breaches the 8 mm top).
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: super::super::architecture::default_sandwich_layers(),
        };
        config.plate_to_pcb = 3.5;
        config.plate_thickness = 1.5;
        let config: Rc<boardstudio_model::model::MechanicalConfiguration> = Rc::new(config);
        fn sandwich_host() -> Element {
            let config = use_context::<Rc<boardstudio_model::model::MechanicalConfiguration>>();
            let mounts = use_context::<Rc<[super::super::part_mounting::PartMountingRow]>>();
            let identity = use_signal(|| {
                ScopedOwner::new(
                    Scope {
                        session_epoch: boardstudio_application::SessionEpoch(0),
                        scope_epoch: 0,
                        document_id: "doc".into(),
                        board_id: "board".into(),
                        instance_id: None,
                    },
                    SnapshotToken(0),
                    1,
                )
            });
            let sequence = use_hook(|| CopyValue::new(0_u64));
            let on_request = use_callback(|_: MechanicalSettingsRequest| {});
            let send = Sender {
                identity: identity.into(),
                sequence,
                on_request,
            };
            rsx! {
                SandwichTopSection { config, mounts, send }
            }
        }
        let mut sandwich_dom = VirtualDom::new(sandwich_host);
        sandwich_dom.provide_root_context(config);
        sandwich_dom.provide_root_context(rows);
        sandwich_dom.rebuild_to_vec();
        for text in [
            "Top case height",
            "Top case elevation",
            "USB-C clearance",
            "Minimum recommended height",
            "Raise top case to fit",
            "Fit to components",
        ] {
            assert!(
                contains_rendered_text(&sandwich_dom, text),
                "missing sandwich control: {text}"
            );
        }
    }
}

#[test]
fn part_mounting_rows_cover_controllers_top_interfaces_and_mounted_parts() {
    use super::part_mounting::*;
    use boardstudio_model::model::{Board, ProjectDoc, SocketKind};
    use serde_json::json;
    let mut doc = ProjectDoc::empty("d", "d");
    doc.definitions = vec![
        serde_json::from_value(json!({
            "id": "nano", "name": "nice!nano", "kind": "controller",
            "courtyard": [], "pads": [],
            "generator": {"source": "ceoloide/mcu_nice_nano", "version": "1", "parameters": {}},
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "view", "name": "nice!view", "kind": "custom",
            "courtyard": [], "pads": [],
            "topInterfaces": [{
                "id": "display", "label": "Display",
                "body": [{"x": 0.0, "y": 0.0}, {"x": 10.0, "y": 5.0}],
                "zBottom": 0.0, "height": 2.0,
            }],
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "sw", "name": "Switch", "kind": "switch", "courtyard": [], "pads": [],
        }))
        .unwrap(),
    ];
    doc.parts = vec![
        serde_json::from_value(json!({
            "id": "mcu", "definitionId": "nano", "reference": "U2",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "display", "definitionId": "view", "reference": "U1",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "socketed", "definitionId": "sw", "reference": "SW9",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "plain", "definitionId": "sw", "reference": "SW1",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
        }))
        .unwrap(),
    ];
    doc.parts
        .iter_mut()
        .find(|part| part.id == "socketed")
        .unwrap()
        .set_socket_kind(Some(SocketKind::MillMaxLow));
    doc.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec![
            "mcu".into(),
            "display".into(),
            "socketed".into(),
            "plain".into(),
        ],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    let config = boardstudio_web_runtime::test_support::default_mech_config("board");
    let rows = part_mounting_rows(&doc, "board", &config);
    use boardstudio_model::model::BatteryPlacement;
    assert_eq!(
        super::sections::battery_placement_options(&rows),
        vec![
            (BatteryPlacement::Manual, "Manual".to_owned()),
            (
                BatteryPlacement::UnderController {
                    part_id: "mcu".into()
                },
                "Under U2 · nice!nano".to_owned()
            ),
        ]
    );
    // Sorted by reference, then id; the plain switch is ineligible.
    assert_eq!(
        rows.iter()
            .map(|row| row.part_id.as_str())
            .collect::<Vec<_>>(),
        ["socketed", "display", "mcu"]
    );
    assert_eq!(rows[1].label, "U1 · nice!view");
    assert_eq!(rows[0].socket, Some(SocketKind::MillMaxLow));
    assert!(rows[1].socket.is_none() && rows[1].stacked_on.is_none());
    // Legacy standoffs resolve exactly; library defaults ride along for the
    // inherit selector label.
    assert_eq!(rows[0].summary.standoff_mm, 2.5);
    assert_eq!(rows[1].summary.standoff_mm, 0.0);
    assert!(rows[0].definition_default.is_none());
    assert!(part_mounting_rows(&doc, "ghost", &config).is_empty());
}

#[test]
fn socket_choice_and_patch_round_trip_presets_assemblies_and_custom() {
    use super::part_mounting::*;
    use SocketKindChoice::*;
    use boardstudio_model::model::{McuPinPreset, PcbSocketPreset, SocketKind};
    let assembly = |pcb| {
        Some(SocketKind::Assembly {
            pcb,
            mcu_pin: McuPinPreset::SquareHeaderPin,
        })
    };
    for (socket, expected) in [
        (None, Inherit),
        (Some(SocketKind::Direct), Direct),
        (Some(SocketKind::MillMaxLow), MillMaxLow),
        (Some(SocketKind::PinHeader), PinHeader),
        (Some(SocketKind::Custom { height_mm: 3.5 }), Custom),
        (assembly(PcbSocketPreset::MillMax315), AssemblyMillMax315),
        (
            assembly(PcbSocketPreset::LowProfile45),
            AssemblyLowProfile45,
        ),
        (
            assembly(PcbSocketPreset::FemaleHeader254),
            AssemblyFemaleHeader,
        ),
        (
            assembly(PcbSocketPreset::Custom {
                housing_height_mm: 2.0,
                seating_datum_mm: 3.0,
            }),
            AssemblyCustom,
        ),
    ] {
        assert_eq!(socket_choice(socket).0, expected);
    }
    // `Inherit` clears the part override; explicit `Direct` overrides a
    // socketed library default down to 0 mm without hardware.
    let (_, draft) = socket_choice(None);
    assert_eq!(socket_patch(Inherit, draft), None);
    assert_eq!(socket_patch(Direct, draft), Some(SocketKind::Direct));
    // Drafts seed from the accepted socket so switching choices never jumps
    // the resolved height or drops the pin preset.
    let (_, custom) = socket_choice(Some(SocketKind::Custom { height_mm: 3.5 }));
    assert_eq!(custom.height_mm, 3.5);
    assert_eq!(
        socket_patch(Custom, custom),
        Some(SocketKind::Custom { height_mm: 3.5 })
    );
    let (_, seeded) = socket_choice(assembly(PcbSocketPreset::Custom {
        housing_height_mm: 2.0,
        seating_datum_mm: 3.0,
    }));
    assert_eq!(seeded.pin, McuPinPreset::SquareHeaderPin);
    assert_eq!((seeded.housing_mm, seeded.datum_mm), (2.0, 3.0));
    assert_eq!(
        socket_patch(AssemblyCustom, seeded),
        assembly(PcbSocketPreset::Custom {
            housing_height_mm: 2.0,
            seating_datum_mm: 3.0,
        })
    );
    for socket in [
        None,
        Some(SocketKind::Direct),
        Some(SocketKind::MillMaxLow),
        Some(SocketKind::PinHeader),
        Some(SocketKind::Custom { height_mm: 3.5 }),
        assembly(PcbSocketPreset::MillMax315),
        assembly(PcbSocketPreset::LowProfile45),
        assembly(PcbSocketPreset::FemaleHeader254),
        assembly(PcbSocketPreset::Custom {
            housing_height_mm: 2.0,
            seating_datum_mm: 3.0,
        }),
    ] {
        let (choice, draft) = socket_choice(socket);
        assert_eq!(socket_patch(choice, draft), socket);
    }
    assert!(socket_choice_is_assembly(AssemblyMillMax315));
    assert!(!socket_choice_is_assembly(Custom));
}

#[test]
fn stack_parent_options_offer_the_surface_and_other_eligible_parts() {
    use super::part_mounting::*;
    use boardstudio_model::model::PartStackSpec;
    let row = |part_id: &str, label: &str| PartMountingRow {
        is_controller: true,
        part_id: part_id.into(),
        label: label.into(),
        socket: None,
        stacked_on: None,
        definition_default: None,
        summary: MountSummary::unresolved(
            boardstudio_model::model::SocketKind::Direct,
            "test".into(),
        ),
    };
    let rows = vec![
        row("mcu", "U2 · nice!nano"),
        row("display", "U1 · nice!view"),
    ];
    let options = stack_parent_options(&rows, "display");
    assert_eq!(
        options,
        vec![
            (String::new(), "PCB surface".to_owned()),
            ("mcu".to_owned(), "U2 · nice!nano".to_owned()),
        ]
    );
    assert!(
        !stack_parent_options(&rows, "mcu")
            .iter()
            .any(|(id, _)| id == "mcu"),
        "a part is never its own stack parent"
    );
    assert_eq!(stack_patch("", 1.0), None);
    assert_eq!(
        stack_patch("mcu", 1.0),
        Some(PartStackSpec {
            parent_part_id: "mcu".into(),
            clearance_z_mm: 1.0,
        })
    );
}

#[test]
fn foam_toggles_omit_the_layer_off_and_restore_the_default_on() {
    // MX gap (3.5 mm) derives the 3.0 mm plate-foam default; a low-profile
    // gap (2.2 mm) derives 2.0 mm. Off always omits the layer with `0.0`.
    for (gap, restored) in [(3.5, 3.0), (2.2, 2.0)] {
        assert_eq!(
            plate_foam_toggle_patch(true, gap),
            MechanicalSettingsPatch::SetDimension {
                field: MechanicalDimension::PlateFoamThickness,
                value: restored,
            }
        );
        assert_eq!(
            plate_foam_toggle_patch(false, gap),
            MechanicalSettingsPatch::SetDimension {
                field: MechanicalDimension::PlateFoamThickness,
                value: 0.0,
            }
        );
    }
    assert_eq!(
        bottom_foam_toggle_patch(true),
        MechanicalSettingsPatch::SetDimension {
            field: MechanicalDimension::BottomFoamThickness,
            value: 1.5,
        }
    );
    assert_eq!(
        bottom_foam_toggle_patch(false),
        MechanicalSettingsPatch::SetDimension {
            field: MechanicalDimension::BottomFoamThickness,
            value: 0.0,
        }
    );
}

#[test]
fn construction_axes_and_transitions_cover_all_five_recipes_and_variants() {
    use super::architecture::*;
    use super::gasket::with_carrier;
    use boardstudio_model::model::{
        EnclosureArchitecture, GasketCarrier, GasketStyle, MechanicalBottomStyle, PlateMode,
    };
    use boardstudio_web_runtime::test_support::default_mech_config;

    // The default board config is a recessed tray.
    let config = default_mech_config("board");
    let tray = config.architecture.clone();
    assert_eq!(tray, default_tray());
    assert_eq!(
        construction_axes(&tray),
        (CaseStyle::Tray, MountStyle::Tray, PlateDesign::Separate)
    );

    // 5 construction recipes round-trip through Case style, Mounting style, Plate design & sub-axes:
    // 1) Recessed Tray
    assert_eq!(
        with_case_style(
            &EnclosureArchitecture::TopMount {
                two_piece: default_two_piece()
            },
            CaseStyle::Tray
        ),
        default_tray()
    );
    // 2) Top Mount
    let top = with_mount_style(&tray, MountStyle::TopMount);
    assert_eq!(
        construction_axes(&top),
        (
            CaseStyle::TwoPiece,
            MountStyle::TopMount,
            PlateDesign::Separate
        )
    );
    // 3) Plate-Tab Gasket & 4) Floating-PCB Gasket
    let plate_gasket = with_mount_style(&tray, MountStyle::Gasket);
    assert!(matches!(
        plate_gasket,
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            ..
        }
    ));
    let pcb_gasket = with_carrier(&plate_gasket, GasketCarrier::Pcb);
    assert!(matches!(
        pcb_gasket,
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            ..
        }
    ));
    // 5) Sandwich (Framed)
    let sandwich = with_case_style(&tray, CaseStyle::Sandwich);
    assert_eq!(
        construction_axes(&sandwich),
        (
            CaseStyle::Sandwich,
            MountStyle::Sandwich,
            PlateDesign::Separate
        )
    );

    // Plate design transitions: Integrated & Plateless
    let integrated_two_piece = with_plate_design(&top, PlateDesign::Integrated);
    assert!(matches!(
        integrated_two_piece,
        EnclosureArchitecture::IntegratedPlate { .. }
    ));
    assert_eq!(
        construction_axes(&integrated_two_piece),
        (
            CaseStyle::TwoPiece,
            MountStyle::TopMount,
            PlateDesign::Integrated
        )
    );
    assert!(matches!(
        with_plate_design(&integrated_two_piece, PlateDesign::Separate),
        EnclosureArchitecture::TopMount { .. }
    ));

    let rigid = EnclosureArchitecture::Rigid {
        integrated_plate_frame: false,
        bottom_style: MechanicalBottomStyle::Shell,
        middle_frame: false,
    };
    let rigid_integrated = with_plate_design(&rigid, PlateDesign::Integrated);
    assert_eq!(
        construction_axes(&rigid_integrated),
        (CaseStyle::Shell, MountStyle::Rigid, PlateDesign::Integrated)
    );

    let plateless = with_plate_design(&plate_gasket, PlateDesign::Plateless);
    assert!(matches!(
        plateless,
        EnclosureArchitecture::Gasket {
            carrier: GasketCarrier::Pcb,
            style: GasketStyle::PoronStrip,
            plate_mode: PlateMode::Plateless,
            ..
        }
    ));
    assert_eq!(
        construction_axes(&plateless),
        (
            CaseStyle::TwoPiece,
            MountStyle::Gasket,
            PlateDesign::Plateless
        )
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn unified_construction_editor_and_lazy_accordions_mount_in_setup_and_case() {
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};
    use dioxus::core::{AttributeValue, Mutation};
    use std::cell::Cell;

    fn mount_with(basics_only: bool) -> (VirtualDom, Vec<Mutation>) {
        fn host() -> Element {
            let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
            use_hook(move || store.workspace.set(Workspace::Case));
            let case_state = crate::workspace::use_case_workspace_state();
            let on_finding = use_callback(|_: String| {});
            let state = use_mechanical_settings(case_state, on_finding);
            let slot = use_reactive_slot(state);
            use_context_provider(|| MechanicalSettingsSlot(slot));
            let basics_only = use_context::<bool>();
            use_context_provider(|| store.instance_selection);
            boardstudio_web_ui_model::state::use_test_case_generation_state();
            let actions = crate::cad_presentation::compute_case_actions(true);
            let actions_slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(actions);
            use_context_provider(|| crate::cad_presentation::CaseActionsSlot(actions_slot));
            rsx! {
                MechanicalSettings { basics_only }
                if !basics_only {
                    MechanicalDiagnosticsPopup { on_show_finding: on_finding }
                }
            }
        }

        let mut config = default_mech_config("board");
        config.closure_mounts = Some(vec![]);
        let document = TestDoc::new("unified-case")
            .board("board", &[])
            .rect_outline(
                "board",
                boardstudio_model::model::Vec2::default(),
                boardstudio_model::model::Vec2 { x: 80.0, y: 60.0 },
            )
            .with(|doc| doc.mechanical = Some(config))
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(basics_only);
        dom.provide_root_context(Rc::new(Cell::new(None::<bool>)));
        let edits = dom.rebuild_to_vec().edits;
        (dom, edits)
    }

    for basics_only in [true, false] {
        let (dom, edits) = mount_with(basics_only);
        use dioxus::core::{DynamicNode, TemplateAttribute, TemplateNode, VNode};
        fn has_static_attr(
            dom: &VirtualDom,
            node: &VNode,
            roots: &[TemplateNode],
            attr: &str,
            expected: &str,
        ) -> bool {
            roots.iter().any(|root| match root {
                TemplateNode::Element { attrs, children, .. } => {
                    attrs.iter().any(|a| matches!(a, TemplateAttribute::Static { name, value, .. } if *name == attr && *value == expected))
                        || has_static_attr(dom, node, children, attr, expected)
                }
                TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                    DynamicNode::Fragment(nodes) => nodes
                        .iter()
                        .any(|c| has_static_attr(dom, c, c.template.roots, attr, expected)),
                    DynamicNode::Component(child) => child.mounted_scope(*id, node, dom).is_some_and(|scope| {
                        let r = scope.root_node();
                        has_static_attr(dom, r, r.template.roots, attr, expected)
                    }),
                    _ => false,
                },
                TemplateNode::Text { .. } => false,
            })
        }
        let has_attr = |attr: &str, expected: &str| {
            edits.iter().any(|edit| {
                matches!(
                    edit,
                    Mutation::SetAttribute {
                        name,
                        value: AttributeValue::Text(v),
                        ..
                    } if *name == attr && v == expected
                )
            }) || has_static_attr(
                &dom,
                dom.base_scope().root_node(),
                dom.base_scope().root_node().template.roots,
                attr,
                expected,
            )
        };
        assert!(has_attr("aria-label", "Case construction"));
        assert!(has_attr("aria-label", "Case style"));
        assert!(has_attr("aria-label", "Mounting style"));
        assert!(has_attr("aria-label", "Plate design"));
        assert!(
            !crate::cad_presentation::test_support::contains_rendered_text(
                &dom,
                "Apply Recessed Tray preset"
            )
        );
        if !basics_only {
            // Diagnostics uses PanelAccordion (with lazy Callout body when empty)
            // and Process & manufacturing defers LazyManufacturingSection.
            assert!(
                crate::cad_presentation::test_support::contains_rendered_text(
                    &dom,
                    "Mechanical diagnostics"
                )
            );
            assert!(
                !crate::cad_presentation::test_support::contains_rendered_text(
                    &dom,
                    "Per-part process overrides"
                )
            );
            assert!(
                !crate::cad_presentation::test_support::contains_rendered_text(
                    &dom,
                    "No current mechanical findings."
                )
            );
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn construction_draft_detects_dependent_side_effects_and_commits_one_patch() {
    use super::architecture::*;
    use super::gasket::with_carrier;
    use super::tray::tray_with_profile;
    use boardstudio_application::{Scope, SnapshotToken};
    use boardstudio_core_mechanical::mechanical::change::{MechanicalEdit, MechanicalTarget};
    use boardstudio_core_mechanical::mechanical::edit::preview_edits;
    use boardstudio_model::model::{EnclosureArchitecture, GasketCarrier, TrayProfile, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

    let mut config = default_mech_config("board");
    config.architecture = EnclosureArchitecture::Tray {
        profile: TrayProfile::LowProfile,
        rim_height_mm: Some(6.0),
    };
    let document = TestDoc::new("draft-preview")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|doc| doc.mechanical = Some(config.clone()))
        .build();
    let runtime = Runtime::new().unwrap();
    runtime.open_project(document).unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let scope: Scope = runtime.scope().unwrap();
    let token: SnapshotToken = accepted.token;

    // Switching profile clears the custom rim height; helper flags side effects.
    let reset_draft = ConstructionDraft {
        base_revision: accepted.document.revision,
        architecture: tray_with_profile(TrayProfile::Recessed),
    };
    assert_eq!(
        reset_draft.architecture,
        EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: None,
        }
    );
    let reset_patches: Vec<_> = draft_patch(&config, &reset_draft).into_iter().collect();
    assert_eq!(reset_patches.len(), 1);
    let reset_edits: Vec<_> = reset_patches
        .iter()
        .cloned()
        .map(|change| MechanicalEdit {
            target: MechanicalTarget::Board {
                board_id: scope.board_id.clone(),
            },
            change,
            mounting_hole: None,
        })
        .collect();
    let reset_preview = preview_edits(
        &accepted.document,
        &accepted.scene.board_contours,
        accepted.document.revision,
        &reset_edits,
    )
    .unwrap();
    assert!(has_dependent_side_effects(&reset_preview));
    assert!(reset_preview.dependent_changes.iter().any(|c| {
        dependent_change_summary(c, &reset_draft.architecture).contains("tray rim height")
    }));

    // Switching from Tray -> Floating-PCB Gasket auto-places tabs or changes mount.
    let gasket_arch = with_carrier(
        &with_mount_style(&default_tray(), MountStyle::Gasket),
        GasketCarrier::Pcb,
    );
    let gasket_draft = ConstructionDraft {
        base_revision: accepted.document.revision,
        architecture: gasket_arch.clone(),
    };
    assert!(matches!(
        draft_patch(&config, &gasket_draft),
        Some(MechanicalSettingsPatch::SetArchitecture(next)) if next == gasket_arch
    ));

    // Single-patch commit applies the Tray transition cleanly.
    let mut current_identity = ScopedOwner::new(scope, token, accepted.document.revision);
    for patch in reset_patches {
        let req = MechanicalSettingsRequest {
            identity: current_identity.clone(),
            request_id: 1,
            field_id: patch.field_id(),
            edit: MechanicalSettingsEdit::Change(patch),
        };
        let next = runtime
            .commit(
                "mechanical-settings",
                plan_patch(&req, None, &runtime.model().accepted.unwrap()).unwrap(),
            )
            .unwrap();
        current_identity =
            ScopedOwner::new(current_identity.scope, next.token, next.document.revision);
    }
    let updated_model = runtime.model();
    let updated = updated_model
        .accepted
        .as_ref()
        .unwrap()
        .document
        .mechanical
        .as_ref()
        .unwrap();
    assert_eq!(
        updated.architecture,
        EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: None,
        }
    );
}

#[test]
fn gasket_tab_preview_summary_formats_mirrored_single_and_multi_region_counts() {
    use super::architecture::{dependent_change_summary, has_dependent_side_effects};
    use boardstudio_core_mechanical::mechanical::MechanicalEditDisposition;
    use boardstudio_core_mechanical::mechanical::edit::{
        GasketTabRegionSummary, MechanicalDependentChange, MechanicalEditPreview,
    };
    use boardstudio_model::model::EnclosureArchitecture;

    let pcb_arch = EnclosureArchitecture::floating_pcb_gasket_default();
    let plate_arch = EnclosureArchitecture::plate_tab_gasket_default();
    let eight_ids: Vec<String> = (0..8).map(|i| format!("tab-{i}")).collect();
    let four_ids: Vec<String> = (0..4).map(|i| format!("tab-{i}")).collect();
    let mirrored_regions = vec![
        GasketTabRegionSummary {
            region_id: "left".into(),
            label: "Left".into(),
            authored_count: 4,
            mirrored_count: 0,
            mirrored_from: None,
        },
        GasketTabRegionSummary {
            region_id: "right".into(),
            label: "Right".into(),
            authored_count: 0,
            mirrored_count: 4,
            mirrored_from: Some("left".into()),
        },
    ];
    let single_regions = vec![GasketTabRegionSummary {
        region_id: "layout".into(),
        label: "Main".into(),
        authored_count: 4,
        mirrored_count: 0,
        mirrored_from: None,
    }];
    let multi_regions = vec![
        GasketTabRegionSummary {
            region_id: "outline-0".into(),
            label: "outline-0".into(),
            authored_count: 4,
            mirrored_count: 0,
            mirrored_from: None,
        },
        GasketTabRegionSummary {
            region_id: "outline-1".into(),
            label: "outline-1".into(),
            authored_count: 4,
            mirrored_count: 0,
            mirrored_from: None,
        },
    ];

    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::AutoPlacedGasketTabs {
                part_ids: eight_ids.clone(),
                regions: mirrored_regions.clone(),
            },
            &pcb_arch,
        ),
        "Auto-places 8 PCB gasket tabs (4 on Left, 4 mirrored on Right) on board edges"
    );
    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::RemovedAutoGasketTabs {
                part_ids: eight_ids.clone(),
                regions: mirrored_regions,
            },
            &plate_arch,
        ),
        "Removes 8 auto-placed PCB gasket tabs (4 on Left, 4 mirrored on Right); hand-placed tabs are kept."
    );

    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::AutoPlacedGasketTabs {
                part_ids: four_ids.clone(),
                regions: single_regions.clone(),
            },
            &pcb_arch,
        ),
        "Auto-places 4 PCB gasket tabs (4 on Main) on board edges"
    );
    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::RemovedAutoGasketTabs {
                part_ids: four_ids,
                regions: single_regions,
            },
            &plate_arch,
        ),
        "Removes 4 auto-placed PCB gasket tabs (4 on Main); hand-placed tabs are kept."
    );

    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::AutoPlacedGasketTabs {
                part_ids: eight_ids.clone(),
                regions: multi_regions.clone(),
            },
            &pcb_arch,
        ),
        "Auto-places 8 PCB gasket tabs (4 on outline-0, 4 on outline-1) on board edges"
    );
    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::RemovedAutoGasketTabs {
                part_ids: eight_ids,
                regions: multi_regions,
            },
            &plate_arch,
        ),
        "Removes 8 auto-placed PCB gasket tabs (4 on outline-0, 4 on outline-1); hand-placed tabs are kept."
    );

    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::AutoPlacedGasketTabs {
                part_ids: vec!["tab-0".into()],
                regions: Vec::new(),
            },
            &pcb_arch,
        ),
        "Auto-places 1 PCB gasket tab on board edges"
    );
    assert_eq!(
        dependent_change_summary(
            &MechanicalDependentChange::RemovedAutoGasketTabs {
                part_ids: vec!["tab-0".into()],
                regions: Vec::new(),
            },
            &plate_arch,
        ),
        "Removes 1 auto-placed PCB gasket tab; hand-placed tabs are kept."
    );

    let removed_only_preview = MechanicalEditPreview {
        base_revision: 1,
        disposition: MechanicalEditDisposition::Changed,
        changed_ids: vec!["board".into()],
        dependent_changes: vec![MechanicalDependentChange::RemovedAutoGasketTabs {
            part_ids: vec!["tab-0".into()],
            regions: Vec::new(),
        }],
    };
    assert!(has_dependent_side_effects(&removed_only_preview));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn gasket_tab_preview_reports_per_half_summaries_and_opens_preview_for_removal() {
    use super::architecture::{
        ConstructionDraft, dependent_change_summary, draft_patch, has_dependent_side_effects,
    };
    use boardstudio_core_mechanical::mechanical::change::{MechanicalEdit, MechanicalTarget};
    use boardstudio_core_mechanical::mechanical::edit::preview_edits;
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};
    use boardstudio_model::model::{
        EnclosureArchitecture, Layout, Matrix, Operation, OutlineFeature, Pose2, ProjectDoc, Vec2,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

    fn single_cell_matrix(id: &str, origin: Vec2) -> Matrix {
        Matrix {
            id: id.into(),
            name: None,
            rows: 1,
            columns: 1,
            pitch: Vec2 { x: 19.05, y: 19.05 },
            origin,
            definition_id: "switch:base".into(),
            part_ids: Vec::new(),
            board_id: Some("board".into()),
            mirror: None,
            rotation: None,
            edge_gap: None,
            diode_direction: None,
            column_layout: Vec::new(),
            row_layout: Vec::new(),
            anchor: None,
            cells: Vec::new(),
        }
    }

    fn rect_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
        vec![
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ]
    }

    fn open_checked(runtime: &Rc<Runtime>, doc: ProjectDoc) {
        let outcome = runtime.open_project(doc).expect("open_project starts");
        assert!(
            runtime.model().accepted.is_some(),
            "open_project failed: outcome={:?}, last_error={:?}",
            outcome.borrow(),
            runtime.model().last_error
        );
    }

    fn preview_and_commit_arch(
        runtime: &Rc<Runtime>,
        next_arch: EnclosureArchitecture,
    ) -> (Vec<String>, bool) {
        let model = runtime.model();
        let accepted = model.accepted.unwrap_or_else(|| {
            panic!(
                "expected accepted snapshot, last_error={:?}",
                model.last_error
            )
        });
        let scope = runtime.scope().unwrap();
        let config = accepted.document.mechanical.clone().unwrap();
        let draft = ConstructionDraft {
            base_revision: accepted.document.revision,
            architecture: next_arch.clone(),
        };
        let patches: Vec<_> = draft_patch(&config, &draft).into_iter().collect();
        assert!(!patches.is_empty());
        let edits: Vec<MechanicalEdit> = patches
            .iter()
            .cloned()
            .map(|change| MechanicalEdit {
                target: MechanicalTarget::Board {
                    board_id: scope.board_id.clone(),
                },
                change,
                mounting_hole: None,
            })
            .collect();
        let preview = preview_edits(
            &accepted.document,
            &accepted.scene.board_contours,
            accepted.document.revision,
            &edits,
        )
        .unwrap();
        let side_effects = has_dependent_side_effects(&preview);
        let summaries: Vec<String> = preview
            .dependent_changes
            .iter()
            .map(|change| dependent_change_summary(change, &next_arch))
            .collect();

        let mut current_identity =
            ScopedOwner::new(scope, accepted.token, accepted.document.revision);
        for patch in patches {
            let req = MechanicalSettingsRequest {
                identity: current_identity.clone(),
                request_id: 1,
                field_id: patch.field_id(),
                edit: MechanicalSettingsEdit::Change(patch),
            };
            let next = runtime
                .commit(
                    "mechanical-settings",
                    plan_patch(&req, None, &runtime.model().accepted.unwrap()).unwrap(),
                )
                .unwrap();
            current_identity =
                ScopedOwner::new(current_identity.scope, next.token, next.document.revision);
        }
        (summaries, side_effects)
    }

    // 1. Mirrored split board (Split 42 style: Left authored + Right mirrored).
    let mut mirrored_config = default_mech_config("board");
    mirrored_config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let mirrored_doc = TestDoc::new("mirrored-split-preview")
        .board("board", &["a"])
        .part("a", 30.0, 20.0)
        .with(|doc| {
            doc.matrices
                .push(single_cell_matrix("left-matrix", Vec2 { x: 30.0, y: 20.0 }));
            doc.outline = vec![
                OutlineFeature::Polygon {
                    id: "left".into(),
                    points: rect_points(0.0, 0.0, 60.0, 40.0),
                    operation: Operation::Add,
                    anchor_part_id: None,
                },
                OutlineFeature::Polygon {
                    id: "right".into(),
                    points: rect_points(70.0, 0.0, 130.0, 40.0),
                    operation: Operation::Add,
                    anchor_part_id: None,
                },
            ];
            doc.boards[0].outline_ids = vec!["left".into(), "right".into()];
            doc.layouts = vec![
                Layout {
                    id: "left".into(),
                    name: "Left".into(),
                    board_id: "board".into(),
                    matrix_ids: vec!["left-matrix".into()],
                    part_ids: vec!["a".into()],
                    mirror_link: None,
                },
                Layout {
                    id: "right".into(),
                    name: "Right".into(),
                    board_id: "board".into(),
                    matrix_ids: Vec::new(),
                    part_ids: Vec::new(),
                    mirror_link: None,
                },
            ];
            doc.mirrored_pairs.push(MirroredPair {
                id: "right".into(),
                source: MirrorDestination::SameBoardLayout("left".into()),
                destination: MirrorDestination::SameBoardLayout("right".into()),
                mapping: Pose2 {
                    at: Vec2 { x: 130.0, y: 0.0 },
                    rotation: 0.0,
                },
                overrides: Vec::new(),
            });
            doc.mechanical = Some(mirrored_config);
        })
        .build();
    let mirrored_rt = Runtime::new().unwrap();
    open_checked(&mirrored_rt, mirrored_doc);

    let (place_summaries, place_side_effects) = preview_and_commit_arch(
        &mirrored_rt,
        EnclosureArchitecture::floating_pcb_gasket_default(),
    );
    assert!(place_side_effects);
    assert!(
        place_summaries.iter().any(|s| {
            s == "Auto-places 8 PCB gasket tabs (4 on Left, 4 mirrored on Right) on board edges"
        }),
        "expected per-half mirrored placement summary, got {place_summaries:?}"
    );

    let (remove_summaries, remove_side_effects) = preview_and_commit_arch(
        &mirrored_rt,
        EnclosureArchitecture::plate_tab_gasket_default(),
    );
    assert!(
        remove_side_effects,
        "removal of auto-placed tabs must open the preview card before commit"
    );
    assert!(
        remove_summaries.iter().any(|s| {
            s == "Removes 8 auto-placed PCB gasket tabs (4 on Left, 4 mirrored on Right); hand-placed tabs are kept."
        }),
        "expected per-half mirrored removal summary, got {remove_summaries:?}"
    );

    // 2. Non-mirrored single-region board (Main layout).
    let mut single_config = default_mech_config("board");
    single_config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let single_doc = TestDoc::new("single-region-preview")
        .board("board", &["a"])
        .part("a", 0.0, 0.0)
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|doc| {
            doc.matrices
                .push(single_cell_matrix("main-matrix", Vec2::default()));
            doc.layouts = vec![Layout {
                id: "outline-0".into(),
                name: "Main".into(),
                board_id: "board".into(),
                matrix_ids: vec!["main-matrix".into()],
                part_ids: vec!["a".into()],
                mirror_link: None,
            }];
            doc.mechanical = Some(single_config);
        })
        .build();
    let single_rt = Runtime::new().unwrap();
    open_checked(&single_rt, single_doc);

    let (single_place, single_place_fx) = preview_and_commit_arch(
        &single_rt,
        EnclosureArchitecture::floating_pcb_gasket_default(),
    );
    assert!(single_place_fx);
    assert!(
        single_place
            .iter()
            .any(|s| s == "Auto-places 4 PCB gasket tabs (4 on Main) on board edges"),
        "expected single-region placement summary, got {single_place:?}"
    );

    let (single_remove, single_remove_fx) = preview_and_commit_arch(
        &single_rt,
        EnclosureArchitecture::plate_tab_gasket_default(),
    );
    assert!(single_remove_fx);
    assert!(
        single_remove.iter().any(|s| s
            == "Removes 4 auto-placed PCB gasket tabs (4 on Main); hand-placed tabs are kept."),
        "expected single-region removal summary, got {single_remove:?}"
    );

    // 3. Non-mirrored multi-region board (two independent polygons, no MirroredPair).
    let mut multi_config = default_mech_config("board");
    multi_config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
    let multi_doc = TestDoc::new("multi-region-preview")
        .board("board", &[])
        .switch_definition()
        .part("a", 30.0, 20.0)
        .part("b", 100.0, 20.0)
        .with(|doc| {
            doc.outline = vec![
                OutlineFeature::Polygon {
                    id: "left".into(),
                    points: rect_points(0.0, 0.0, 60.0, 40.0),
                    operation: Operation::Add,
                    anchor_part_id: None,
                },
                OutlineFeature::Polygon {
                    id: "right".into(),
                    points: rect_points(70.0, 0.0, 130.0, 40.0),
                    operation: Operation::Add,
                    anchor_part_id: None,
                },
            ];
            doc.boards[0].outline_ids = vec!["left".into(), "right".into()];
            doc.mechanical = Some(multi_config);
        })
        .build();
    let multi_rt = Runtime::new().unwrap();
    open_checked(&multi_rt, multi_doc);

    let (multi_place, multi_place_fx) = preview_and_commit_arch(
        &multi_rt,
        EnclosureArchitecture::floating_pcb_gasket_default(),
    );
    assert!(multi_place_fx);
    assert!(
        multi_place.iter().any(|s| {
            s == "Auto-places 8 PCB gasket tabs (4 on outline-0, 4 on outline-1) on board edges"
        }),
        "expected non-mirrored multi-region placement summary, got {multi_place:?}"
    );

    let (multi_remove, multi_remove_fx) =
        preview_and_commit_arch(&multi_rt, EnclosureArchitecture::plate_tab_gasket_default());
    assert!(multi_remove_fx);
    assert!(
        multi_remove.iter().any(|s| {
            s == "Removes 8 auto-placed PCB gasket tabs (4 on outline-0, 4 on outline-1); hand-placed tabs are kept."
        }),
        "expected non-mirrored multi-region removal summary, got {multi_remove:?}"
    );
}

// Wave UI-4b lane D3b: hardware placement drafts in the Case settings context.
// The Case placement tool edits a session-only [`PlacementDraft`] seeded from
// the accepted configuration and applies it as one atomic
// `EditOperation::ApplyMechanicalEdits` batch: one revision, one Undo step.
#[cfg(not(target_arch = "wasm32"))]
mod placement_draft_case {
    use super::super::architecture::{MountStyle, construction_axes, with_mount_style};
    use super::super::state::{MechanicalSettingsEdit, MechanicalSettingsRequest, plan_patch};
    use super::*;
    use boardstudio_application::{EditResolver, Resolution};
    use boardstudio_core_mechanical::mechanical::edit::MechanicalIdentityLedger;
    use boardstudio_core_mechanical::mechanical::effective_inputs;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        PlacementDraft, PlacementEvaluator, PlacementItem, commit_placement_draft,
    };
    use boardstudio_model::model::{ClosureMount, ClosureMountKind, Mount, MountKind, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

    fn boss_mount(id: &str, x: f64, y: f64) -> Mount {
        Mount {
            id: id.into(),
            at: Vec2 { x, y },
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.0),
            height: None,
        }
    }

    fn suspension_item(id: &str, x: f64, y: f64) -> PlacementItem {
        PlacementItem::Mount {
            mount: boss_mount(id, x, y),
            collection: MountCollection::Suspension,
        }
    }

    fn closure_item(id: &str, x: f64, y: f64) -> PlacementItem {
        PlacementItem::Mount {
            mount: boss_mount(id, x, y),
            collection: MountCollection::Closure,
        }
    }

    fn board_target() -> MechanicalTarget {
        MechanicalTarget::Board {
            board_id: "board".into(),
        }
    }

    /// Case fixture with authored suspension and closure mounts on an empty
    /// 80x60 board, plus the accepted snapshot's resolved configuration and
    /// assembly the placement tool seeds its draft from.
    fn placement_case_fixture(
        id: &str,
    ) -> (
        Rc<Runtime>,
        MechanicalConfiguration,
        std::rc::Rc<MechanicalAssembly>,
    ) {
        let mut config = default_mech_config("board");
        config.mounts = vec![boss_mount("s1", 20.0, 20.0), boss_mount("s2", 60.0, 40.0)];
        config.closure_mounts = Some(vec![ClosureMount::new(
            ClosureMountKind::Screw,
            boss_mount("c1", 60.0, 10.0),
        )]);
        let document = TestDoc::new(id)
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| doc.mechanical = Some(config))
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let (assembly, configuration) = runtime
            .resolve_accepted_mechanical_settings(
                runtime.model().accepted.unwrap(),
                runtime.scope().unwrap(),
            )
            .expect("the placement fixture resolves");
        (runtime, configuration, assembly)
    }

    fn evaluator_for(runtime: &Rc<Runtime>, assembly: &MechanicalAssembly) -> PlacementEvaluator {
        let accepted = runtime.model().accepted.unwrap();
        let inputs = effective_inputs(
            &accepted.document,
            &accepted.scene.board_contours,
            &board_target(),
        )
        .expect("the placement fixture has mechanical inputs");
        PlacementEvaluator::new(&accepted.document, &inputs, assembly)
    }

    /// The placement tool's construction fingerprint: the architecture axes
    /// the accepted configuration resolves to. A construction change (mount
    /// style, case style, plate design) moves the fingerprint even when the
    /// mounts themselves are untouched, so a recorded draft goes stale.
    fn construction_fingerprint(config: &MechanicalConfiguration) -> String {
        format!("{:?}", construction_axes(&config.architecture))
    }

    #[test]
    fn regeneration_preserves_pinned_locations_and_stays_session_only() {
        let (runtime, configuration, assembly) = placement_case_fixture("placement-pins");
        let revision = runtime.model().accepted.unwrap().document.revision;
        let evaluator = evaluator_for(&runtime, &assembly);

        // The draft seeds from the accepted mounts; nothing starts pinned.
        let mut base = PlacementDraft::from_accepted(&configuration, &assembly);
        for id in ["s1", "s2", "c1"] {
            let candidate = base
                .get(id)
                .unwrap_or_else(|| panic!("{id} seeds the draft"));
            assert!(!candidate.pinned, "{id} starts unpinned");
        }

        // Session-only pinning: moving an item pins it without touching the doc.
        base.place(suspension_item("s1", 21.0, 20.0));
        assert!(base.get("s1").unwrap().pinned);
        base.set_pinned("s2", true);
        assert!(base.set_pinned("s2", true));
        assert!(!base.set_pinned("missing", true));
        let pinned_s1 = base.get("s1").cloned().expect("pinned s1");
        let pinned_s2 = base.get("s2").cloned().expect("pinned s2");

        // Regenerating drops the suggestion that reuses a pinned id and the
        // one whose full-size bore overlaps the pinned bore, and keeps the
        // clear suggestion as a fresh unpinned candidate.
        let regenerated = base.regenerate_unpinned(
            &evaluator,
            [
                suspension_item("s2", 70.0, 50.0),
                suspension_item("s-near", 22.0, 20.0),
                suspension_item("s-far", 70.0, 50.0),
            ],
        );
        assert_eq!(regenerated.get("s1"), Some(&pinned_s1));
        assert_eq!(regenerated.get("s2"), Some(&pinned_s2));
        assert!(
            regenerated.get("s-near").is_none(),
            "the overlapping suggestion loses to the pinned bore"
        );
        let far = regenerated.get("s-far").expect("clear suggestion is kept");
        assert!(!far.pinned);
        assert_eq!(
            runtime.model().accepted.unwrap().document.revision,
            revision,
            "pinning and regenerating never write the document"
        );
    }

    #[test]
    fn apply_is_blocked_once_the_accepted_snapshot_moves() {
        let (runtime, configuration, assembly) = placement_case_fixture("placement-stale");
        let accepted = runtime.model().accepted.unwrap();
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        let mut next = base.clone();
        next.place(suspension_item("s1", 24.0, 22.0));
        let edits = next
            .commit_edits(&base, &board_target(), None)
            .expect("placement edits");
        assert!(!edits.is_empty());

        // A stale expected revision refuses without mutating the document.
        let mut document = accepted.document.as_ref().clone();
        let snapshot_before = document.clone();
        let error = commit_placement_draft(
            &mut document,
            &accepted.scene.board_contours,
            accepted.document.revision + 1,
            &edits,
            &MechanicalIdentityLedger::default(),
        )
        .expect_err("a moved revision must block the Apply");
        assert!(
            error.contains("does not match expected revision"),
            "{error}"
        );
        assert_eq!(document, snapshot_before);

        // The settings Sequence guard (the same ApplyMechanicalEdits path the
        // placement tool submits through `plan_patch`) refuses a
        // snapshot-moved identity instead of silently applying.
        let scope = runtime.scope().unwrap();
        let stale_identity =
            ScopedOwner::new(scope.clone(), accepted.token, accepted.document.revision);
        let renamed = runtime
            .commit(
                "placement-stale-bump",
                EditResolver::rename_project("placement-stale-bump", "placement-moved".to_string()),
            )
            .expect("an unrelated edit moves the snapshot");
        assert_ne!(
            renamed.document.revision, accepted.document.revision,
            "the bump really moved the snapshot"
        );
        let request = MechanicalSettingsRequest {
            identity: stale_identity,
            request_id: 1,
            field_id: "placement-apply".into(),
            edit: MechanicalSettingsEdit::Sequence(
                edits.iter().map(|edit| edit.change.clone()).collect(),
            ),
        };
        let error = plan_patch(&request, None, &renamed).expect_err("stale Apply is refused");
        assert_eq!(
            error,
            "The keyboard changed; review the settings and try again."
        );
    }

    #[test]
    fn construction_changes_move_the_draft_fingerprint() {
        let (_runtime, configuration, _assembly) = placement_case_fixture("placement-print");
        let before = construction_fingerprint(&configuration);
        // The recorded fingerprint round-trips with no false staleness.
        assert_eq!(before, construction_fingerprint(&configuration));

        let current = configuration.architecture.clone();
        let switched = if construction_axes(&current).1 == MountStyle::Gasket {
            with_mount_style(&current, MountStyle::Tray)
        } else {
            with_mount_style(&current, MountStyle::Gasket)
        };
        let after = format!("{:?}", construction_axes(&switched));
        assert_ne!(
            before, after,
            "switching the mount style moves the recorded construction fingerprint, \
             so a draft opened before the switch must be treated as stale"
        );
    }

    #[test]
    fn apply_commits_atomically_and_reverts_with_a_single_undo() {
        let (runtime, configuration, assembly) = placement_case_fixture("placement-apply");
        let accepted = runtime.model().accepted.unwrap();
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        let mut next = base.clone();
        next.place(suspension_item("s1", 24.0, 22.0));
        next.place(suspension_item("s3", 40.0, 20.0));
        next.place(closure_item("c1", 62.0, 12.0));
        // Closure projection needs the normalized mounting-hole template,
        // loaded here through the same bundled catalogue path the Case
        // settings use when the hole definition arrives.
        let template = boardstudio_web_catalogue::catalogue::load_generator_definition(
            "ceoloide/mounting_hole_npth",
            false,
        )
        .expect("the bundled mounting-hole template loads");
        let edits = next
            .commit_edits(&base, &board_target(), Some(&template))
            .expect("placement edits");
        assert_eq!(
            edits.len(),
            2,
            "one typed collection command per changed collection: {edits:?}"
        );

        let revision = accepted.document.revision;
        let board_id = "board".to_string();
        let applied = runtime
            .commit(
                "placement-apply",
                EditResolver::new("placement-apply", move |_| {
                    Resolution::submit(
                        vec![board_id.clone()],
                        EditOperation::ApplyMechanicalEdits {
                            edits: edits.clone(),
                        },
                    )
                }),
            )
            .expect("the placement batch applies");
        assert_eq!(
            applied.document.revision,
            revision + 1,
            "the whole batch lands as a single revision"
        );
        let stored = applied
            .document
            .mechanical
            .as_ref()
            .expect("mechanical survives");
        let at = |mounts: &[Mount], id: &str| {
            mounts
                .iter()
                .find(|mount| mount.id == id)
                .unwrap_or_else(|| panic!("{id} survives the Apply"))
                .at
        };
        assert_eq!(at(&stored.mounts, "s1"), Vec2 { x: 24.0, y: 22.0 });
        assert_eq!(at(&stored.mounts, "s3"), Vec2 { x: 40.0, y: 20.0 });
        let stored_closures: Vec<Mount> = stored
            .closure_mounts
            .as_deref()
            .expect("closure mounts survive")
            .iter()
            .map(|entry| entry.mount.clone())
            .collect();
        assert_eq!(at(&stored_closures, "c1"), Vec2 { x: 62.0, y: 12.0 });

        // One Undo reverts every placement edit together: both collections
        // return to the exact pre-Apply mounts in a single step.
        let undone = runtime.undo().expect("single Undo reverts the Apply");
        let restored = undone
            .document
            .mechanical
            .as_ref()
            .expect("mechanical survives");
        assert_eq!(
            restored.mounts,
            accepted.document.mechanical.as_ref().unwrap().mounts,
            "suspension mounts revert together"
        );
        assert_eq!(
            restored.closure_mounts,
            accepted
                .document
                .mechanical
                .as_ref()
                .unwrap()
                .closure_mounts,
            "closure mounts revert in the same Undo step"
        );
    }
}

// Wave CMR-2: magnetic rail and discrete-magnet placement contracts, plus
// end-to-end controller + HardwarePlacementPanel bindings verified in Pass XD.
mod magnetic_rail_placement_case {
    use super::sections::hardware_placement::placement_blocker_rows;
    use super::*;
    use boardstudio_application::{EditResolver, Resolution};
    use boardstudio_core_mechanical::mechanical::change::{
        MagneticRailChange, MechanicalChange, MountChange,
    };
    use boardstudio_core_mechanical::mechanical::effective_inputs;
    use boardstudio_core_mechanical::mechanical::live_interference::MarkerPose;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        PlacementDraft, PlacementEvaluation, PlacementEvaluator, PlacementItem, PlacementObstacle,
        PlacementObstacleKind, commit_placement_draft,
    };
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketCompressionSpec,
        GasketPlacement, GasketStyle, MagneticRailProfile, Mount, PlateMode, ResolvedMagneticRail,
        Vec2,
    };
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

    fn rail_case_fixture(
        id: &str,
        closure: CaseClosureSpec,
    ) -> (
        Rc<Runtime>,
        MechanicalConfiguration,
        std::rc::Rc<MechanicalAssembly>,
    ) {
        let mut config = default_mech_config("board");
        config.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure,
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        let document = TestDoc::new(id)
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|doc| doc.mechanical = Some(config))
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();
        let (assembly, configuration) = runtime
            .resolve_accepted_mechanical_settings(
                runtime.model().accepted.unwrap(),
                runtime.scope().unwrap(),
            )
            .expect("the magnetic fixture resolves");
        (runtime, configuration, assembly)
    }

    fn evaluator_for(runtime: &Rc<Runtime>, assembly: &MechanicalAssembly) -> PlacementEvaluator {
        let accepted = runtime.model().accepted.unwrap();
        let inputs = effective_inputs(
            &accepted.document,
            &accepted.scene.board_contours,
            &MechanicalTarget::Board {
                board_id: "board".into(),
            },
        )
        .expect("the magnetic fixture has mechanical inputs");
        PlacementEvaluator::new(&accepted.document, &inputs, assembly)
    }

    fn board_target() -> MechanicalTarget {
        MechanicalTarget::Board {
            board_id: "board".into(),
        }
    }

    fn rail_item(rail: &ResolvedMagneticRail) -> PlacementItem {
        PlacementItem::MagneticRail { rail: rail.clone() }
    }

    fn slid(rail: &ResolvedMagneticRail, along_mm: f64) -> PlacementItem {
        let mut moved = rail.clone();
        let shift = Vec2 {
            x: rail.tangent.x * along_mm,
            y: rail.tangent.y * along_mm,
        };
        moved.at = Vec2 {
            x: rail.at.x + shift.x,
            y: rail.at.y + shift.y,
        };
        moved.channel_center = Vec2 {
            x: rail.channel_center.x + shift.x,
            y: rail.channel_center.y + shift.y,
        };
        moved.disc_centers = rail
            .disc_centers
            .iter()
            .map(|at| Vec2 {
                x: at.x + shift.x,
                y: at.y + shift.y,
            })
            .collect();
        rail_item(&moved)
    }

    #[test]
    fn rail_draft_seeds_resolved_rails_and_slide_pins_session_only() {
        let (runtime, configuration, assembly) =
            rail_case_fixture("rail-seed", CaseClosureSpec::default_magnetic_rails());
        assert!(
            !assembly.magnetic_rails.is_empty(),
            "fixture resolves rails: {:?}",
            assembly.diagnostics
        );
        let revision = runtime.model().accepted.unwrap().document.revision;
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        for rail in &assembly.magnetic_rails {
            assert!(base.get(&rail.id).is_some(), "rail {} seeds", rail.id);
        }
        let seed = assembly.magnetic_rails[0].clone();
        let mut draft = base.clone();
        draft.place(slid(&seed, 2.0));
        let placed = draft.get(&seed.id).expect("slid rail");
        assert!(placed.pinned, "sliding pins the rail");
        let PlacementItem::MagneticRail { rail } = &placed.item else {
            panic!("rail item kind");
        };
        assert_eq!(rail.at.x, seed.at.x + seed.tangent.x * 2.0);
        let diff = PlacementDiffSummary::between(&base, &draft);
        assert_eq!(
            diff.moved.len(),
            1,
            "the slide counts as one move: {diff:?}"
        );
        assert_eq!(
            runtime.model().accepted.unwrap().document.revision,
            revision,
            "sliding never writes the document"
        );
    }

    #[test]
    fn rail_length_edit_and_remove_lower_to_single_anchor_batch() {
        let (_runtime, configuration, assembly) =
            rail_case_fixture("rail-length", CaseClosureSpec::default_magnetic_rails());
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        let seed = assembly.magnetic_rails[0].clone();

        // Length edit: same centre, longer channel, still one pinned anchor.
        let mut longer = seed.clone();
        longer.length = seed.length + 5.0;
        let mut draft = base.clone();
        draft.place(rail_item(&longer));
        let edits = draft
            .commit_edits(&base, &board_target(), None)
            .expect("placement edits");
        assert_eq!(edits.len(), 1, "one rail batch: {edits:?}");
        let MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails }) =
            &edits[0].change
        else {
            panic!("length edit lowers to a magnetic-rail SetPlacement: {edits:?}");
        };
        assert_eq!(rails.len(), 1);
        assert_eq!(rails[0].id, seed.id);
        assert_eq!(rails[0].length, Some(seed.length + 5.0));
        assert_eq!(rails[0].placement, Some(GasketPlacement::User));

        // Remove: the draft drops the rail and the batch suppresses auto-fill.
        let mut removed = base.clone();
        assert!(removed.remove(&seed.id));
        assert!(removed.get(&seed.id).is_none());
        assert!(!removed.remove("missing-rail"));
        let edits = removed
            .commit_edits(&base, &board_target(), None)
            .expect("placement edits");
        assert!(
            edits.iter().any(|edit| matches!(
                &edit.change,
                MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails })
                    if rails.iter().any(|rail| rail.id == seed.id && rail.suppressed)
            )),
            "remove suppresses the run: {edits:?}"
        );
    }

    #[test]
    fn rail_pin_survives_regeneration_and_unpin_lowers_removal() {
        let (runtime, configuration, assembly) =
            rail_case_fixture("rail-regen", CaseClosureSpec::default_magnetic_rails());
        let evaluator = evaluator_for(&runtime, &assembly);
        let revision = runtime.model().accepted.unwrap().document.revision;
        let mut base = PlacementDraft::from_accepted(&configuration, &assembly);
        let seed = assembly.magnetic_rails[0].clone();
        base.place(slid(&seed, 1.0));
        let pinned = base.get(&seed.id).cloned().expect("pinned rail");
        let other = assembly.magnetic_rails[1].clone();
        let regenerated =
            base.regenerate_unpinned(&evaluator, [rail_item(&seed), slid(&other, 30.0)]);
        assert_eq!(regenerated.get(&seed.id), Some(&pinned));
        assert_eq!(
            runtime.model().accepted.unwrap().document.revision,
            revision,
            "regeneration stays session-only"
        );

        // Unpinning a previously pinned rail lowers a removal edit.
        let mut unpinned = base.clone();
        assert!(unpinned.set_pinned(&seed.id, false));
        let edits = unpinned
            .commit_edits(&base, &board_target(), None)
            .expect("placement edits");
        assert!(
            edits.iter().any(|edit| matches!(
                &edit.change,
                MechanicalChange::MagneticRail(MagneticRailChange::Remove { rail_id }) if rail_id == &seed.id
            )),
            "unpin lowers removal: {edits:?}"
        );
    }

    #[test]
    fn rail_apply_is_single_revision_single_undo_and_stale_is_blocked() {
        let (runtime, configuration, assembly) =
            rail_case_fixture("rail-apply", CaseClosureSpec::default_magnetic_rails());
        let accepted = runtime.model().accepted.unwrap();
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        let seed = assembly.magnetic_rails[0].clone();
        let mut draft = base.clone();
        draft.place(slid(&seed, 2.0));
        let edits = draft
            .commit_edits(&base, &board_target(), None)
            .expect("placement edits");
        assert!(!edits.is_empty());

        // Stale expected revision refuses without mutating the document.
        let mut document = accepted.document.as_ref().clone();
        let before = document.clone();
        let error = commit_placement_draft(
            &mut document,
            &accepted.scene.board_contours,
            accepted.document.revision + 1,
            &edits,
            &boardstudio_core_mechanical::mechanical::edit::MechanicalIdentityLedger::default(),
        )
        .expect_err("stale Apply is blocked");
        assert!(
            error.contains("does not match expected revision"),
            "{error}"
        );
        assert_eq!(document, before);

        let revision = accepted.document.revision;
        let board_id = "board".to_string();
        let applied = runtime
            .commit(
                "rail-apply",
                EditResolver::new("rail-apply", move |_| {
                    Resolution::submit(
                        vec![board_id.clone()],
                        EditOperation::ApplyMechanicalEdits {
                            edits: edits.clone(),
                        },
                    )
                }),
            )
            .expect("rail batch applies");
        assert_eq!(applied.document.revision, revision + 1, "single revision");
        let stored = applied
            .document
            .mechanical
            .as_ref()
            .and_then(|config| config.magnetic_rails.as_ref())
            .expect("rail anchors stored");
        assert!(
            stored.iter().any(|rail| rail.id == seed.id),
            "applied rail anchor stored: {stored:?}"
        );
        let undone = runtime.undo().expect("single Undo");
        assert_eq!(
            undone
                .document
                .mechanical
                .as_ref()
                .and_then(|config| config.magnetic_rails.as_ref()),
            accepted
                .document
                .mechanical
                .as_ref()
                .and_then(|config| config.magnetic_rails.as_ref()),
            "one Undo restores the pre-Apply anchors"
        );
    }

    #[test]
    fn disc_array_rail_slide_keeps_disc_pitch() {
        let (_runtime, configuration, assembly) = rail_case_fixture(
            "rail-disc",
            CaseClosureSpec::MagneticRails {
                strip_width_mm: 5.0,
                strip_depth_mm: 2.0,
                recess_clearance_mm: 0.10,
                min_wall_mm: 1.0,
                min_segment_length_mm: 15.0,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.20,
                profile: MagneticRailProfile::DiscArray { spacing_mm: 8.0 },
            },
        );
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        let seed = assembly.magnetic_rails[0].clone();
        assert!(!seed.disc_centers.is_empty());
        let mut draft = base.clone();
        draft.place(slid(&seed, 2.0));
        let PlacementItem::MagneticRail { rail } = &draft.get(&seed.id).unwrap().item else {
            panic!("rail item kind");
        };
        for pair in rail.disc_centers.windows(2) {
            let pitch = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
            assert!((pitch - 8.0).abs() < 1e-6, "pitch survives slide");
        }
    }

    #[test]
    fn discrete_magnet_placement_pins_and_lowers_closure_batch() {
        let (runtime, configuration, assembly) = rail_case_fixture(
            "magnet-place",
            CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 4,
            },
        );
        assert!(assembly.magnetic_rails.is_empty());
        let revision = runtime.model().accepted.unwrap().document.revision;
        let base = PlacementDraft::from_accepted(&configuration, &assembly);
        let closure_ids: Vec<String> = base
            .candidates
            .iter()
            .filter_map(|candidate| match &candidate.item {
                PlacementItem::Mount {
                    mount,
                    collection: MountCollection::Closure,
                } => Some(mount.id.clone()),
                _ => None,
            })
            .collect();
        assert!(
            closure_ids.len() >= 4,
            "discrete magnets seed closure sites: {closure_ids:?}"
        );
        let target = closure_ids[0].clone();
        let PlacementItem::Mount { mount, .. } =
            base.get(&target).expect("seeded magnet").item.clone()
        else {
            panic!("magnet item kind");
        };
        let mut draft = base.clone();
        draft.place(PlacementItem::Mount {
            mount: Mount {
                at: Vec2 {
                    x: mount.at.x + 1.0,
                    y: mount.at.y,
                },
                ..mount.clone()
            },
            collection: MountCollection::Closure,
        });
        assert!(draft.get(&target).unwrap().pinned);
        let edits = draft
            .commit_edits(&base, &board_target(), None)
            .expect("placement edits");
        assert!(
            edits.iter().any(|edit| matches!(
                &edit.change,
                MechanicalChange::Mount(MountChange::SetClosureMounts(closures))
                    if closures.iter().all(|closure| closure.kind
                        == boardstudio_model::model::ClosureMountKind::Magnet)
            )),
            "magnet move lowers closure collection: {edits:?}"
        );
        assert!(
            edits.iter().any(|edit| matches!(
                &edit.change,
                MechanicalChange::Mount(MountChange::SetClosurePins(pinned_ids))
                    if pinned_ids.contains(&target)
            )),
            "magnet pin is tracked: {edits:?}"
        );
        assert_eq!(
            runtime.model().accepted.unwrap().document.revision,
            revision,
            "magnet placement stays session-only until Apply"
        );
    }

    #[test]
    fn rail_and_magnet_blocker_rows_use_locked_wording() {
        let (_runtime, configuration, assembly) =
            rail_case_fixture("rail-blocker", CaseClosureSpec::default_magnetic_rails());
        let draft = PlacementDraft::from_accepted(&configuration, &assembly);
        let rail = assembly.magnetic_rails[0].clone();
        let evaluations = vec![PlacementEvaluation {
            item_id: rail.id.clone(),
            geometry: None,
            obstacles: vec![PlacementObstacle {
                blocker_id: "usb".into(),
                kind: PlacementObstacleKind::PortOpening,
                label: "USB-C opening".into(),
                deficit_mm: 0.42,
                near: false,
                qualitative: false,
                marker_pose: MarkerPose {
                    at: rail.at,
                    z: 0.0,
                },
            }],
            mirrored: None,
            battery_fit: None,
        }];
        let rows = placement_blocker_rows(&draft, &evaluations, |_| PlacementHalf::Left);
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0]
                .summary()
                .starts_with("Left half · Magnetic rail at "),
            "locked rail wording: {}",
            rows[0].summary()
        );
        assert!(rows[0].summary().ends_with("· USB-C opening"));
        assert!(rows[0].blocked);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn rail_controller_bounds_resize_fill_and_remove_bind_to_panel() {
        use super::sections::hardware_placement::{
            HardwarePlacementPanel, HardwarePlacementView, PlacementRailSelection,
            PlacementSelection,
        };
        use crate::cad_presentation::test_support::attribute_values;
        use crate::case_viewport::{PlacementDraftController, use_placement_draft_controller};
        use std::cell::RefCell;

        let (runtime, _config, assembly) = rail_case_fixture(
            "rail-xd-controller",
            CaseClosureSpec::default_magnetic_rails(),
        );
        assert!(!assembly.magnetic_rails.is_empty());
        let scope = runtime.scope().unwrap();

        fn controller_host() -> Element {
            let slot = use_context::<Rc<RefCell<Option<PlacementDraftController>>>>();
            *slot.borrow_mut() = Some(use_placement_draft_controller());
            rsx! {}
        }

        let slot: Rc<RefCell<Option<PlacementDraftController>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(controller_host);
        dom.provide_root_context(slot.clone());
        dom.rebuild_to_vec();
        let controller = (*slot.borrow()).unwrap();

        controller
            .enter(&runtime, &scope, 1, None, None, None)
            .expect("enter magnetic rail placement");
        let rail = controller
            .candidates()
            .into_iter()
            .find_map(|candidate| match candidate.item {
                PlacementItem::MagneticRail { rail } => Some(rail),
                _ => None,
            })
            .expect("seeded rail");
        let rail_id = rail.id.clone();
        let (min_mm, max_mm, current_mm) = controller
            .rail_length_bounds(&rail_id)
            .expect("rail length bounds");
        assert!((current_mm - rail.length).abs() < 1e-6);
        assert!(max_mm >= min_mm);

        let initial_selection = PlacementRailSelection::for_item(
            &PlacementItem::MagneticRail { rail: rail.clone() },
            Some((min_mm, max_mm, current_mm)),
            None,
        )
        .expect("rail selection");
        assert_eq!(initial_selection.min_mm, Some(min_mm));
        assert_eq!(initial_selection.max_mm, Some(max_mm));

        // Out-of-range length clamps cleanly inside [min_mm, max_mm].
        controller
            .set_rail_length(&rail_id, min_mm - 5.0)
            .expect("set rail length");
        let shortened = match controller.candidate(&rail_id).unwrap().item {
            PlacementItem::MagneticRail { rail } => rail,
            _ => panic!("expected rail"),
        };
        assert!((shortened.length - min_mm).abs() < 1e-6);

        // `fill_rail_run` restores the clear span up to max_mm.
        controller.fill_rail_run(&rail_id).expect("fill rail run");
        let filled = match controller.candidate(&rail_id).unwrap().item {
            PlacementItem::MagneticRail { rail } => rail,
            _ => panic!("expected rail"),
        };
        assert!((filled.length - max_mm).abs() < 1e-3);

        // Panel renders all locked rail widgets for the controller-backed selection.
        let selected_at = filled.at;
        let view = HardwarePlacementView {
            selected: Some(PlacementSelection {
                item_id: rail_id.clone(),
                at: selected_at,
                pinned: true,
                rail: PlacementRailSelection::for_item(
                    &PlacementItem::MagneticRail { rail: filled },
                    controller.rail_length_bounds(&rail_id),
                    controller.rail_length_error(&rail_id),
                ),
                gasket: None,
            }),
            ..Default::default()
        };
        let mut panel_dom = VirtualDom::new_with_props(
            |view: HardwarePlacementView| {
                rsx! {
                    HardwarePlacementPanel {
                        view,
                        on_select: |_| {},
                        on_set_position: |_| {},
                        on_nudge: |_| {},
                        on_toggle_pin: |_| {},
                    }
                }
            },
            view,
        );
        let edits = panel_dom.rebuild_to_vec().edits;
        let test_ids = attribute_values(&edits, "data-testid");
        for id in [
            "placement-rail-length",
            "placement-rail-fill-run",
            "placement-rail-remove",
        ] {
            assert!(test_ids.iter().any(|value| value == id), "missing {id}");
        }

        // `remove_rail` deletes the candidate from the session draft.
        controller.remove_rail(&rail_id).expect("remove rail");
        assert!(controller.candidate(&rail_id).is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn gasket_controller_length_edit_unlink_and_validation_bind_to_panel() {
        use super::sections::hardware_placement::{
            HardwarePlacementPanel, HardwarePlacementView, PlacementGasketSelection,
            PlacementSelection,
        };
        use crate::cad_presentation::test_support::{attribute_values, contains_rendered_text};
        use crate::case_viewport::{PlacementDraftController, use_placement_draft_controller};
        use std::cell::RefCell;

        let (runtime, _config, assembly) = rail_case_fixture(
            "gasket-controller-panel",
            CaseClosureSpec::default_magnetic_rails(),
        );
        assert!(!assembly.gasket_supports.is_empty());
        let scope = runtime.scope().unwrap();

        fn controller_host() -> Element {
            let slot = use_context::<Rc<RefCell<Option<PlacementDraftController>>>>();
            *slot.borrow_mut() = Some(use_placement_draft_controller());
            rsx! {}
        }

        let slot: Rc<RefCell<Option<PlacementDraftController>>> = Rc::new(RefCell::new(None));
        let mut dom = VirtualDom::new(controller_host);
        dom.provide_root_context(slot.clone());
        dom.rebuild_to_vec();
        let controller = (*slot.borrow()).unwrap();

        controller
            .enter(&runtime, &scope, 0, None, None, None)
            .expect("enter gasket placement");
        let support = controller
            .candidates()
            .into_iter()
            .find_map(|candidate| match candidate.item {
                PlacementItem::GasketSupport { support } => Some(support),
                _ => None,
            })
            .expect("seeded gasket support");
        let support_id = support.id.clone();

        // Invalid length is rejected without modifying draft or pinning, and stores a per-item error.
        assert!(
            controller
                .set_gasket_support_length(&support_id, 25.0)
                .is_err()
        );
        assert!(controller.gasket_length_error(&support_id).is_some());
        let untouched = match controller.candidate(&support_id).unwrap().item {
            PlacementItem::GasketSupport { support } => support,
            _ => panic!("expected gasket support"),
        };
        assert!((untouched.length - support.length).abs() < 1e-6);

        // Valid length updates support, clears error, and binds cleanly to HardwarePlacementPanel.
        let target_len = if (support.length - 40.0).abs() > 1e-6 {
            40.0
        } else {
            20.0
        };
        controller
            .set_gasket_support_length(&support_id, target_len)
            .expect("valid cut length");
        assert!(controller.gasket_length_error(&support_id).is_none());
        let updated = controller.candidate(&support_id).unwrap();
        assert!(updated.pinned);
        let PlacementItem::GasketSupport { support: resized } = &updated.item else {
            panic!("expected gasket support");
        };
        assert!((resized.length - target_len).abs() < 1e-6);

        let view = HardwarePlacementView {
            selected: Some(PlacementSelection {
                item_id: support_id.clone(),
                at: resized.at,
                pinned: updated.pinned,
                rail: None,
                gasket: PlacementGasketSelection::for_item(
                    &updated.item,
                    false,
                    controller.gasket_length_error(&support_id),
                ),
            }),
            ..Default::default()
        };
        let mut panel_dom = VirtualDom::new_with_props(
            |view: HardwarePlacementView| {
                rsx! {
                    HardwarePlacementPanel {
                        view,
                        on_select: |_| {},
                        on_set_position: |_| {},
                        on_nudge: |_| {},
                        on_toggle_pin: |_| {},
                    }
                }
            },
            view,
        );
        let edits = panel_dom.rebuild_to_vec().edits;
        assert!(contains_rendered_text(&panel_dom, "Cut length"));
        let test_ids = attribute_values(&edits, "data-testid");
        assert!(
            test_ids
                .iter()
                .any(|value| value == "placement-gasket-length")
        );
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn inspector_closure_bounds_and_visibility_match_core_closure_kind() {
    use crate::cad_presentation::test_support::{attribute_values, contains_rendered_text};
    use boardstudio_model::model::{
        CaseClosureSpec, ClosureMount, ClosureMountKind, EnclosureArchitecture, GasketCarrier,
        GasketCompressionSpec, GasketStyle, Mount, MountKind, PlateMode, Vec2,
    };
    use boardstudio_model::model::{MIN_CLOSURE_STEP_HEIGHT_MM, MIN_GASKET_DOWNWARD_TRAVEL_MM};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};

    fn render_gasket_inspector(
        closure: CaseClosureSpec,
        with_closure_mount: bool,
    ) -> (VirtualDom, Vec<dioxus::core::Mutation>) {
        let mut mech = boardstudio_web_runtime::test_support::default_mech_config("board");
        mech.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure,
            tuning: Default::default(),
            pad: Default::default(),
            two_piece: None,
        };
        if with_closure_mount {
            mech.closure_mounts = Some(vec![ClosureMount::new(
                ClosureMountKind::Magnet,
                Mount {
                    id: "magnet:outline-0:0".into(),
                    at: Vec2 { x: 20.0, y: 5.0 },
                    kind: MountKind::Hole,
                    hole_diameter: 3.3,
                    boss_diameter: None,
                    height: None,
                },
            )]);
        }
        let document = boardstudio_web_runtime::test_support::TestDoc::new("inspector-closure")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| doc.mechanical = Some(mech))
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(document).unwrap();

        fn host() -> Element {
            let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
            use_hook(move || store.workspace.set(Workspace::Case));
            let case_state = crate::workspace::use_case_workspace_state();
            let on_finding = use_callback(|_: String| {});
            let state = use_mechanical_settings(case_state, on_finding);
            let slot = use_reactive_slot(state.clone());
            use_context_provider(|| MechanicalSettingsSlot(slot));
            use_context_provider(|| store.instance_selection);
            boardstudio_web_ui_model::state::use_test_case_generation_state();
            let actions = crate::cad_presentation::compute_case_actions(true);
            let actions_slot = boardstudio_web_ui_model::state::use_reactive_slot_eq(actions);
            use_context_provider(|| crate::cad_presentation::CaseActionsSlot(actions_slot));
            let (Some(status), Some(source), Some(scene)) = (
                state.status.clone(),
                state.source.clone(),
                state.scene.clone(),
            ) else {
                return rsx! {};
            };
            let config = source.configuration.clone().unwrap();
            let identity = use_memo(use_reactive((&status.identity,), |(identity,)| identity));
            let send = Sender {
                identity: identity.into(),
                sequence: status.request_sequence,
                on_request: status.on_request,
            };
            rsx! {
                MechanicalSettings { basics_only: false }
                OpeningsHardwareSection {
                    config,
                    auto_ports: source.auto_ports,
                    mechanical_state: source.mechanical_state,
                    hole_loaded: source.hole_loaded,
                    closure_init_available: false,
                    suggested: scene.suggested_mounts,
                    suggested_suspension_mounts: scene.suggested_suspension_mounts,
                    gasket_supports: scene.gasket_supports,
                    fit_parts: scene.fit_parts,
                    fit_parts_resolved: scene.fit_parts_resolved,
                    hardware_mounts: scene.hardware_mounts,
                    part_mounting: source.part_mounting.clone(),
                    on_select_layer: state.on_select_layer,
                    wireless_battery: None,
                    editable: status.editable,
                    send,
                }
            }
        }

        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(runtime);
        let edits = dom.rebuild_to_vec().edits;
        (dom, edits)
    }

    // 1. Magnets: Downward travel min 0.05, Step height min 0.1, screw hardware hidden,
    // closure mounts labeled "Magnet pockets" / "Magnet pocket 1" without screw-only fields.
    let (magnets_dom, magnets_edits) = render_gasket_inspector(
        CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        true,
    );
    let mins = attribute_values(&magnets_edits, "min");
    assert!(
        mins.iter()
            .any(|m| m == &MIN_GASKET_DOWNWARD_TRAVEL_MM.to_string()),
        "missing {} min: {mins:?}",
        MIN_GASKET_DOWNWARD_TRAVEL_MM
    );
    assert!(
        mins.iter()
            .any(|m| m == &MIN_CLOSURE_STEP_HEIGHT_MM.to_string()),
        "missing {} min: {mins:?}",
        MIN_CLOSURE_STEP_HEIGHT_MM
    );
    // Core accepts the exact inspector minimums.
    let mut compression = GasketCompressionSpec::poron_default();
    compression.downward_travel_mm = MIN_GASKET_DOWNWARD_TRAVEL_MM;
    compression.validate().unwrap();
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: MIN_CLOSURE_STEP_HEIGHT_MM,
        radial_clearance_mm: 0.15,
        min_per_half: 4,
    }
    .validate()
    .unwrap();
    let mut rails = CaseClosureSpec::default_magnetic_rails();
    if let CaseClosureSpec::MagneticRails { step_height_mm, .. } = &mut rails {
        *step_height_mm = MIN_CLOSURE_STEP_HEIGHT_MM;
    }
    rails.validate().unwrap();
    assert!(contains_rendered_text(&magnets_dom, "Magnet pockets"));
    assert!(contains_rendered_text(&magnets_dom, "Magnet pocket 1"));
    assert!(!contains_rendered_text(&magnets_dom, "Closure screws"));
    assert!(!contains_rendered_text(
        &magnets_dom,
        "Closure hardware · M2 × 0.4"
    ));
    assert!(!contains_rendered_text(&magnets_dom, "Mount type"));

    // 2. MagneticRails: Step height min 0.1, screw hardware and closure MountSection both hidden.
    let (rails_dom, rails_edits) =
        render_gasket_inspector(CaseClosureSpec::default_magnetic_rails(), false);
    let rail_mins = attribute_values(&rails_edits, "min");
    assert!(
        rail_mins
            .iter()
            .any(|m| m == &MIN_CLOSURE_STEP_HEIGHT_MM.to_string()),
        "missing {} min for MagneticRails: {rail_mins:?}",
        MIN_CLOSURE_STEP_HEIGHT_MM
    );
    assert!(
        rail_mins
            .iter()
            .any(|m| m == &MIN_GASKET_DOWNWARD_TRAVEL_MM.to_string()),
        "missing {} downward min for MagneticRails: {rail_mins:?}",
        MIN_GASKET_DOWNWARD_TRAVEL_MM
    );
    assert!(!contains_rendered_text(&rails_dom, "Closure screws"));
    assert!(!contains_rendered_text(&rails_dom, "Magnet pockets"));
    assert!(!contains_rendered_text(
        &rails_dom,
        "Closure hardware · M2 × 0.4"
    ));

    // 3. Screws: Closure screws and Closure hardware remain visible; gasket
    // closures are added by saving automatic sites, never free-form.
    let (screws_dom, _) = render_gasket_inspector(CaseClosureSpec::default_screws(), false);
    assert!(contains_rendered_text(&screws_dom, "Closure screws"));
    assert!(contains_rendered_text(
        &screws_dom,
        "Closure hardware · M2 × 0.4"
    ));
    assert!(!contains_rendered_text(&screws_dom, "Add closure screw"));
    assert!(!contains_rendered_text(&magnets_dom, "Add magnet pocket"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn hardware_placement_dock_panel_reports_scope_mismatch_errors_on_suggest_and_apply() {
    use crate::cad_presentation::test_support::{attribute_values, contains_rendered_text};
    use crate::case_viewport::{PlacementDraftController, use_placement_draft_controller};
    use boardstudio_model::model::Vec2;
    use std::cell::RefCell;

    let mut mech = boardstudio_web_runtime::test_support::default_mech_config("board");
    mech.mounts = vec![Mount {
        id: "m1".into(),
        at: Vec2 { x: 20.0, y: 20.0 },
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.5),
        height: Some(3.0),
    }];
    let doc = boardstudio_web_runtime::test_support::TestDoc::new("dock-scope-mismatch")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|doc| doc.mechanical = Some(mech))
        .build();
    let runtime = Runtime::new().unwrap();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();

    fn dock_host() -> Element {
        let slot = use_context::<Rc<RefCell<Option<PlacementDraftController>>>>();
        let placement = use_placement_draft_controller();
        use_context_provider(|| placement);
        use_placement_view_provider(placement);
        *slot.borrow_mut() = Some(placement);
        rsx! { HardwarePlacementDockPanel {} }
    }

    let slot: Rc<RefCell<Option<PlacementDraftController>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(dock_host);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(slot.clone());
    dom.rebuild_to_vec();

    let placement = slot.borrow().unwrap();
    let accepted = runtime.model().accepted.unwrap();
    placement
        .enter_from_snapshot(&accepted, &scope, 1, None)
        .expect("enter placement session");
    dom.render_immediate_to_vec();

    let wrong_scope = boardstudio_application::Scope {
        board_id: "other-board".into(),
        ..scope.clone()
    };
    dock_suggest(placement, &runtime, Some(&wrong_scope));
    let suggest_err = placement.error().expect("suggest scope mismatch error");
    let edits = dom.render_immediate_to_vec().edits;
    assert!(contains_rendered_text(&dom, &suggest_err));
    assert!(
        attribute_values(&edits, "data-testid")
            .iter()
            .any(|id| id == "placement-error-banner")
    );

    placement.clear_error();
    dom.render_immediate_to_vec();
    dock_apply(placement, &runtime, Some(&wrong_scope), None, None, None);
    let apply_err = placement.error().expect("apply scope mismatch error");
    let edits = dom.render_immediate_to_vec().edits;
    assert!(contains_rendered_text(&dom, &apply_err));
    assert!(
        attribute_values(&edits, "data-testid")
            .iter()
            .any(|id| id == "placement-error-banner")
    );

    placement.clear_error();
    dock_suggest(placement, &runtime, None);
    assert!(placement.error().is_some());
    placement.clear_error();
    dock_apply(placement, &runtime, None, None, None, None);
    assert!(placement.error().is_some());
}

#[test]
fn default_sandwich_clears_pcb_and_has_upper_bezel() {
    use super::architecture::{ArchitectureKind, default_architecture};
    use boardstudio_model::model::{EnclosureArchitecture, StackLayerKind};

    let EnclosureArchitecture::Sandwich { layers } =
        default_architecture(ArchitectureKind::Sandwich)
    else {
        panic!("expected sandwich preset");
    };
    assert_eq!(layers.len(), 4);
    assert_eq!(layers[0].kind, StackLayerKind::ClosedPlate);
    assert_eq!(layers[1].kind, StackLayerKind::OpenMidFrame);
    assert_eq!(layers[2].kind, StackLayerKind::SwitchPlate);
    assert_eq!(layers[3].kind, StackLayerKind::OpenMidFrame);
    let floor = 3.5 - layers[1].thickness;
    assert!((floor - -4.6).abs() < 1e-9);
    assert!(floor < -1.6);
    assert_eq!(layers[0].thickness, 3.0);
    assert_eq!(layers[2].thickness, 1.5);
    assert_eq!(layers[3].thickness, 3.0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn inspector_height_uses_enclosure_height_mm_and_labels_divergent_stack_thickness() {
    use crate::cad_presentation::test_support::contains_rendered_text;
    use boardstudio_model::model::{BodyRole, HardwareConfiguration, ProjectDoc, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};

    fn render_with_height(enclosure_height_mm: Option<f64>) -> VirtualDom {
        let mech = default_mech_config("board");
        let doc: ProjectDoc = TestDoc::new("height-divergence")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|d| {
                d.hardware = Some(HardwareConfiguration::default());
                d.mechanical = Some(mech.clone());
            })
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        let scope = runtime.scope().unwrap();
        let accepted = runtime.model().accepted.unwrap();
        let (base_assembly, _) = runtime
            .resolve_accepted_mechanical_settings(accepted, scope.clone())
            .unwrap();
        let mut patched = (*base_assembly).clone();
        patched.enclosure_height_mm = enclosure_height_mm;

        #[derive(Clone)]
        struct BaseAssembly(Rc<boardstudio_model::model::MechanicalAssembly>);

        fn host() -> Element {
            let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
            use_hook(move || store.workspace.set(Workspace::Case));
            let runtime = use_context::<Rc<Runtime>>();
            let scope = runtime.scope().unwrap();
            let accepted = runtime.model().accepted.unwrap();
            let assembly = use_context::<BaseAssembly>().0;
            let config = Rc::new(default_mech_config("board"));
            let layers: Rc<[MechanicalLayerRow]> = Rc::from([
                MechanicalLayerRow {
                    id: "bottom".into(),
                    label: "Bottom".into(),
                    z: -8.0,
                    thickness: 8.0,
                    resolved_body_thickness: None,
                    is_previous: false,
                    role: Some(BodyRole::BottomCase),
                    editable_fields: Vec::new(),
                    process_configurable: false,
                    preset_configurable: false,
                    thickness_configurable: false,
                },
                MechanicalLayerRow {
                    id: "top".into(),
                    label: "Top".into(),
                    z: 0.0,
                    thickness: 10.0,
                    resolved_body_thickness: None,
                    is_previous: false,
                    role: Some(BodyRole::TopCase),
                    editable_fields: Vec::new(),
                    process_configurable: false,
                    preset_configurable: false,
                    thickness_configurable: false,
                },
            ]);
            let status = MechanicalEditStatus {
                identity: ScopedOwner::new(scope, accepted.token, accepted.document.revision),
                editable: true,
                disabled_reason: None,
                mismatch: None,
                transport: HardwareTransport::Wired,
                request_sequence: use_hook(|| CopyValue::new(0u64)),
                on_request: use_callback(|_| {}),
            };
            let source = Source {
                configuration: Some(config),
                preview: None,
                mechanical_state: MechanicalState::Authored,
                hole_loaded: true,
                auto_ports: Rc::from([]),
                switch_access_mm: 0.0,
                part_mounting: Rc::from([]),
            };
            let scene = MechanicalSceneData {
                layers,
                gasket_supports: Rc::from([]),
                fit_parts: Rc::from([]),
                fit_parts_resolved: true,
                hardware_mounts: Rc::from([]),
                suggested_mounts: Rc::from([]),
                suggested_suspension_mounts: Rc::from([]),
                findings: Rc::from([]),
                assembly: Some(assembly),
                quick_fixes: Rc::from([]),
            };
            let state = MechanicalSettingsState {
                generation_ready: true,
                status: Some(status),
                source: Some(source),
                extract_profile: None,
                scene: Some(scene),
                feedback: use_signal(|| Rc::from([])),
                hole_error: None,
                retry_hole: use_callback(|()| {}),
                resolution_settled: true,
                hole: None,
                on_select_layer: use_callback(|_| {}),
                on_show_finding: use_callback(|_| {}),
            };
            let slot = use_reactive_slot(state);
            use_context_provider(|| MechanicalSettingsSlot(slot));
            use_context_provider(|| store.instance_selection);
            rsx! { MechanicalSettings { basics_only: false } }
        }

        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(BaseAssembly(Rc::new(patched)));
        dom.rebuild_to_vec();
        dom
    }

    // Divergent tilted/wedged enclosure height vs stack layer sum (> 0.05 mm difference).
    let divergent = render_with_height(Some(21.4));
    assert!(contains_rendered_text(&divergent, "Case height 21.4 mm"));
    assert!(contains_rendered_text(
        &divergent,
        "Stack thickness 18.0 mm"
    ));
    assert!(!contains_rendered_text(&divergent, "Total 18.0 mm"));

    // Matching height within 0.05 mm keeps "Total" label and canonical enclosure height.
    let matching = render_with_height(Some(18.03));
    assert!(contains_rendered_text(&matching, "Case height 18.0 mm"));
    assert!(contains_rendered_text(&matching, "Total 18.0 mm"));
    assert!(!contains_rendered_text(
        &matching,
        "Stack thickness 18.0 mm"
    ));

    // Fallback when assembly lacks enclosure_height_mm.
    let fallback = render_with_height(None);
    assert!(contains_rendered_text(&fallback, "Case height 18.0 mm"));
    assert!(contains_rendered_text(&fallback, "Total 18.0 mm"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn exterior_profile_and_summary_render_max_height_states_including_near_boundary() {
    use super::exterior_profile::ExteriorProfileSection;
    use super::sections::CaseBuildSummary;
    use crate::cad_presentation::test_support::contains_rendered_text;
    use boardstudio_model::model::{ExteriorProfileSpec, HardwareTransport, ProjectDoc, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{
        ScopedOwner, state::use_reactive_slot, store::use_app_store_test_provider,
    };

    #[derive(Clone)]
    struct RenderCfg {
        max_height_mm: Option<f64>,
        resolved_height_mm: Option<f64>,
    }

    fn render_case(max_height_mm: Option<f64>, resolved_height_mm: Option<f64>) -> VirtualDom {
        let mut mech = default_mech_config("board");
        mech.exterior_profile.max_height_mm = max_height_mm;
        let doc: ProjectDoc = TestDoc::new("max-height-ui")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
            .with(|d| d.mechanical = Some(mech.clone()))
            .build();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();

        fn host() -> Element {
            let cfg_ctx = use_context::<RenderCfg>();
            let runtime = use_context::<Rc<Runtime>>();
            let _store = use_app_store_test_provider(runtime.clone());
            let scope = runtime.scope().unwrap();
            let accepted = runtime.model().accepted.unwrap();
            let mut config = default_mech_config("board");
            config.exterior_profile = ExteriorProfileSpec {
                max_height_mm: cfg_ctx.max_height_mm,
                ..ExteriorProfileSpec::default()
            };
            let identity = use_memo(move || {
                ScopedOwner::new(scope.clone(), accepted.token, accepted.document.revision)
            });
            let sequence = use_hook(|| CopyValue::new(0u64));
            let on_request = use_callback(|_| {});
            let send = Sender {
                identity: identity.into(),
                sequence,
                on_request,
            };
            let _ = HardwareTransport::Wired;
            let _ = use_reactive_slot(());
            rsx! {
                CaseBuildSummary {
                    config: Rc::new(config.clone()),
                    case_height: cfg_ctx.resolved_height_mm,
                }
                ExteriorProfileSection {
                    profile: config.exterior_profile,
                    resolved_height_mm: cfg_ctx.resolved_height_mm,
                    editable: true,
                    send,
                }
            }
        }

        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(RenderCfg {
            max_height_mm,
            resolved_height_mm,
        });
        dom.rebuild_to_vec();
        dom
    }

    // 1. Automatic (no max_height_mm).
    let auto_dom = render_case(None, Some(18.0));
    assert!(contains_rendered_text(&auto_dom, "Case height 18.0 mm"));
    assert!(contains_rendered_text(&auto_dom, "Limit maximum height"));
    assert!(contains_rendered_text(
        &auto_dom,
        "Resolved total: 18.0 mm · Automatic"
    ));

    // 2. Compliant cap shows limit in summary, accordion summary, and hint.
    let compliant_dom = render_case(Some(20.0), Some(18.0));
    assert!(contains_rendered_text(
        &compliant_dom,
        "Case height 18.0 mm · max 20.0 mm"
    ));
    assert!(contains_rendered_text(&compliant_dom, "Maximum height"));
    assert!(contains_rendered_text(
        &compliant_dom,
        "Resolved total: 18.0 mm · within 20 mm limit"
    ));

    // 3. Imported over-limit state (0.02 mm excess) preserves 2-decimal precision in summary and destructive alert.
    let over_dom = render_case(Some(18.0), Some(18.02));
    assert!(contains_rendered_text(
        &over_dom,
        "Case height 18.02 mm · max 18.00 mm"
    ));
    assert!(contains_rendered_text(
        &over_dom,
        "Exceeds limit by 0.02 mm · needs 18.02 mm"
    ));
    assert!(contains_rendered_text(
        &over_dom,
        "Move the battery or raise the maximum height limit."
    ));

    // 4. Exact 1e-6 tolerance boundary matches compiler acceptance (no false UI violation).
    let tol_dom = render_case(Some(18.0), Some(18.000001));
    assert!(contains_rendered_text(
        &tol_dom,
        "Case height 18.0 mm · max 18.0 mm"
    ));
    assert!(contains_rendered_text(
        &tol_dom,
        "0° typing angle · max 18.0 mm"
    ));
    assert!(contains_rendered_text(
        &tol_dom,
        "Resolved total: 18.0 mm · within 18 mm limit"
    ));
    assert!(!contains_rendered_text(
        &tol_dom,
        "Move the battery or raise the maximum height limit."
    ));

    // 5. Tiny over-limit state (2e-6 mm excess) upgrades precision up to 6 decimals across summary, accordion, and alert.
    let tiny_dom = render_case(Some(18.0), Some(18.000002));
    assert!(contains_rendered_text(
        &tiny_dom,
        "Case height 18.000002 mm · max 18.000000 mm"
    ));
    assert!(contains_rendered_text(
        &tiny_dom,
        "0° typing angle · max 18.000000 mm · over limit"
    ));
    assert!(contains_rendered_text(
        &tiny_dom,
        "Exceeds limit by 0.000002 mm · needs 18.000002 mm"
    ));

    // 6. Compliant 6-decimal cap preserves full precision without rounding to 1 or 2 decimals.
    let fine_cap_dom = render_case(Some(18.000002), Some(18.0));
    assert!(contains_rendered_text(
        &fine_cap_dom,
        "Case height 18.0 mm · max 18.000002 mm"
    ));
    assert!(contains_rendered_text(
        &fine_cap_dom,
        "0° typing angle · max 18.000002 mm"
    ));
    assert!(contains_rendered_text(
        &fine_cap_dom,
        "Resolved total: 18.0 mm · within 18.000002 mm limit"
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn battery_placement_summary_covers_all_plan_09_1d_states_and_preserves_sandwich_layers() {
    use super::architecture::{ArchitectureKind, default_architecture};
    use crate::placement_types::{
        BatteryPlacementSummary, PlacementDiffSummary, PlacementStaleReason,
    };
    use boardstudio_core_mechanical::mechanical::battery_fit::{
        BatteryBlockReason, BatteryFitFinding, BatteryFitResult, BatteryObstacleHit,
        LimitingObstacle, SandwichSpacerSuggestion,
    };
    use boardstudio_core_mechanical::mechanical::datums::{DatumSolveInput, EnclosureDatums};
    use boardstudio_core_mechanical::mechanical::keepouts::KeepoutKind;
    use boardstudio_core_mechanical::mechanical::live_interference::MarkerPose;
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        BATTERY_ITEM_ID, PlacementCandidate, PlacementDraft, PlacementEvaluation, PlacementItem,
        PlacementObstacle, PlacementObstacleKind,
    };
    use boardstudio_model::model::{EnclosureArchitecture, MechanicalBattery, Vec2, Vec3};
    use boardstudio_web_runtime::test_support::default_mech_config;
    use boardstudio_web_ui_shared::inspector_primitives::StatusBadgeTone;
    use std::collections::BTreeMap;

    let battery = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: Vec2 { x: 40.0, y: 30.0 },
        cable_exit: Vec2 { x: 52.0, y: 30.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    };
    let draft = PlacementDraft::from_candidates(vec![PlacementCandidate {
        item: PlacementItem::Battery { battery },
        pinned: false,
    }]);
    let base_config = default_mech_config("board");
    let base_fit = BatteryFitResult {
        datums: EnclosureDatums::solve(DatumSolveInput::new(&base_config, -2.0)),
        underside_tilt: None,
        pose: None,
        physical_z_band: (-7.6, -1.6),
        collision_z_band: (-7.6, -1.3),
        envelope_polygon: Vec::new(),
        keepout_polygon: Vec::new(),
        battery_ceiling_z: -1.6,
        floor_z: -8.0,
        bottom_z: -9.5,
        deepest_bottom_z: -9.5,
        enclosure_top_z: 8.9,
        enclosure_height_mm: 18.4,
        recessed_in_wedge: false,
        recessed_in_floor: false,
        sloped: false,
        gasket_clearance_mm: 0.3,
        limiting_obstacles: Vec::new(),
        findings: Vec::new(),
        pocket_floor_stock_mm: None,
        resolved_underside_plane: None,
    };
    let eval_with = |fit: Option<BatteryFitResult>, obstacles: Vec<PlacementObstacle>| {
        vec![PlacementEvaluation {
            item_id: BATTERY_ITEM_ID.into(),
            geometry: None,
            obstacles,
            mirrored: None,
            battery_fit: fit,
        }]
    };
    let refs = BTreeMap::from([
        ("sw9".into(), "SW9".into()),
        ("sw2".into(), "SW2".into()),
        ("u1".into(), "U1".into()),
    ]);
    let rigid = default_architecture(ArchitectureKind::Rigid);
    let sw9_limit = LimitingObstacle {
        owner_id: "sw9".into(),
        kind: KeepoutKind::HotswapSocket,
        z_bottom_mm: -4.0,
    };

    // 1. Fits without growth
    let fits = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(base_fit.clone()), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(fits.status_label, "Fits · 18.4 mm case");
    assert_eq!(fits.tone, StatusBadgeTone::Ready);
    assert!(!fits.blocked && !fits.incomplete);

    // 2. Fits using wedge recess (with deterministic multi-obstacle sorting)
    let mut wedge_fit = base_fit.clone();
    wedge_fit.recessed_in_wedge = true;
    wedge_fit.limiting_obstacles = vec![
        sw9_limit.clone(),
        LimitingObstacle {
            owner_id: "sw2".into(),
            kind: KeepoutKind::SwitchPin,
            z_bottom_mm: -4.0,
        },
    ];
    let wedge = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(wedge_fit), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(
        wedge.status_label,
        "Below SW2, SW9 · fits in wedge · 18.4 mm"
    );
    assert_eq!(wedge.tone, StatusBadgeTone::Ready);

    // 2b. Fits using flat-floor pocket
    let mut floor_fit = base_fit.clone();
    floor_fit.recessed_in_floor = true;
    floor_fit.pocket_floor_stock_mm = Some(1.2);
    let floor_summary = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(floor_fit), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(
        floor_summary.status_label,
        "Fits · fits in floor pocket · 18.4 mm"
    );
    assert!(
        floor_summary
            .detail_lines
            .iter()
            .any(|l| l == "Remaining solid pocket floor: 1.20 mm (flat outer bottom)."),
        "{:?}",
        floor_summary.detail_lines
    );

    // 3. Taller, thinner, and sub-0.05 mm extra-precision delta
    let mut taller_fit = base_fit.clone();
    taller_fit.enclosure_height_mm = 20.9;
    taller_fit.limiting_obstacles = vec![sw9_limit.clone()];
    let taller = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(taller_fit), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(taller.status_label, "Below SW9 · +2.5 mm · 20.9 mm case");
    assert_eq!(taller.tone, StatusBadgeTone::Warn);

    let mut thinner_fit = base_fit.clone();
    thinner_fit.enclosure_height_mm = 17.2;
    let thinner = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(thinner_fit), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(thinner.status_label, "-1.2 mm · 17.2 mm case");
    assert_eq!(thinner.tone, StatusBadgeTone::Ready);

    let mut fine_fit = base_fit.clone();
    fine_fit.enclosure_height_mm = 18.43;
    let fine = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(fine_fit), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(fine.status_label, "+0.03 mm · 18.43 mm case");

    let mut boundary_fit = base_fit.clone();
    boundary_fit.enclosure_height_mm = 18.399;
    let boundary = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(boundary_fit), vec![]),
        Some(18.449),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(boundary.status_label, "-0.05 mm · 18.40 mm case");

    // 4. Structural conflicts
    for (reason, expected_label) in [
        (
            BatteryBlockReason::MountOverlap("M3".into()),
            "Mount M3 blocks cell · move battery",
        ),
        (
            BatteryBlockReason::ObstacleIntersection(BatteryObstacleHit {
                owner_id: "part-x".into(),
                kind: KeepoutKind::ComponentBody,
                z_range: (-5.0, -2.0),
            }),
            "Component intersects cell",
        ),
        (
            BatteryBlockReason::ObstacleIntersection(BatteryObstacleHit {
                owner_id: "u1".into(),
                kind: KeepoutKind::ComponentBody,
                z_range: (-5.0, -2.0),
            }),
            "U1 intersects cell",
        ),
        (
            BatteryBlockReason::ObstacleIntersection(BatteryObstacleHit {
                owner_id: "usb".into(),
                kind: KeepoutKind::PortAccessCorridor,
                z_range: (-5.0, -2.0),
            }),
            "Cable corridor blocked",
        ),
        (
            BatteryBlockReason::PocketFloor {
                stock_mm: 0.4,
                required_mm: 1.0,
            },
            "Pocket floor too thin",
        ),
        (
            BatteryBlockReason::ClosureReach("screws too short".into()),
            "Closure screws cannot reach",
        ),
        (
            BatteryBlockReason::WeightOverlap {
                weight_id: "brass".into(),
                exposed: false,
                fastener_overlap: false,
                remaining_web_mm: 0.0,
                required_mm: 1.0,
            },
            "Weight bay brass overlaps pocket · move battery",
        ),
        (
            BatteryBlockReason::WeightOverlap {
                weight_id: "brass-exp".into(),
                exposed: true,
                fastener_overlap: false,
                remaining_web_mm: 0.4,
                required_mm: 1.0,
            },
            "Weight bay brass-exp web too thin · move battery",
        ),
        (
            BatteryBlockReason::WeightOverlap {
                weight_id: "brass-bolt".into(),
                exposed: true,
                fastener_overlap: true,
                remaining_web_mm: 1.4,
                required_mm: 1.0,
            },
            "Weight bay brass-bolt fasteners hit pocket · move battery",
        ),
        (
            BatteryBlockReason::BadgeOverlap {
                badge_id: "emblem-deep".into(),
                remaining_web_mm: -0.3,
                required_mm: 1.2,
            },
            "Bottom badge emblem-deep breaks into pocket · move battery",
        ),
        (
            BatteryBlockReason::BadgeOverlap {
                badge_id: "emblem-thin".into(),
                remaining_web_mm: 0.4,
                required_mm: 1.2,
            },
            "Bottom badge emblem-thin web too thin · move battery",
        ),
        (
            BatteryBlockReason::CableContainment,
            "Cable corridor blocked",
        ),
        (
            BatteryBlockReason::PocketContainment,
            "CNC pocket outside cavity · move battery",
        ),
    ] {
        let mut fit = base_fit.clone();
        fit.findings = vec![reason.into()];
        let summary = BatteryPlacementSummary::project(
            &draft,
            &eval_with(Some(fit), vec![]),
            Some(18.4),
            &refs,
            &rigid,
            None,
        )
        .unwrap();
        assert_eq!(summary.status_label, expected_label);
        assert!(summary.blocked);
        assert_eq!(summary.tone, StatusBadgeTone::Blocked);
    }

    // 5. Sandwich fixed-stack conflict with verified spacer suggestion (never mutates layers)
    let sandwich = default_architecture(ArchitectureKind::Sandwich);
    let sandwich_before = sandwich.clone();
    let mut sandwich_fit = base_fit.clone();
    sandwich_fit.findings = vec![BatteryFitFinding {
        reason: BatteryBlockReason::SandwichLayer("bottom".into()),
        suggestion: Some(SandwichSpacerSuggestion {
            layer_id: "mid".into(),
            additional_mm: 2.0,
        }),
    }];
    let sandwich_summary = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(sandwich_fit), vec![]),
        Some(15.6),
        &refs,
        &sandwich,
        None,
    )
    .unwrap();
    assert_eq!(
        sandwich_summary.status_label,
        "Bottom plate intersects cell · review spacer"
    );
    assert!(
        sandwich_summary
            .detail_lines
            .iter()
            .any(|l| { l == "Increase spacer 'Mid frame' by +2.0 mm (to 10.1 mm)" })
    );
    assert!(sandwich_summary.blocked);
    assert_eq!(sandwich, sandwich_before);
    let EnclosureArchitecture::Sandwich { layers } = &sandwich else {
        panic!("expected sandwich");
    };
    assert_eq!(layers[1].thickness, 8.1);

    // 6. Incomplete (`battery_fit == None`) and stale states withhold Apply when battery is touched
    let checking = BatteryPlacementSummary::project(
        &draft,
        &eval_with(None, vec![]),
        Some(18.4),
        &refs,
        &rigid,
        None,
    )
    .unwrap();
    assert_eq!(checking.status_label, "Checking fit");
    assert!(checking.incomplete);

    let stale = PlacementStaleReason {
        message: "stale".into(),
        base_revision: 1,
        current_revision: 2,
        construction_changed: true,
    };
    let reopen = BatteryPlacementSummary::project(
        &draft,
        &eval_with(Some(base_fit), vec![]),
        Some(18.4),
        &refs,
        &rigid,
        Some(&stale),
    )
    .unwrap();
    assert_eq!(reopen.status_label, "Reopen placement");
    assert!(reopen.incomplete);

    // Unrelated blocked row + untouched blocked battery still allows Apply for mount edit `m1`
    let view_unrelated = super::sections::hardware_placement::HardwarePlacementView {
        battery_summary: Some(sandwich_summary),
        diff: PlacementDiffSummary {
            moved: vec!["m1".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(view_unrelated.can_apply());
    let _ = MarkerPose {
        at: Vec2::default(),
        z: 0.0,
    };
    let _ = PlacementObstacle {
        blocker_id: String::new(),
        kind: PlacementObstacleKind::Switch,
        label: String::new(),
        deficit_mm: 0.0,
        near: false,
        qualitative: false,
        marker_pose: MarkerPose {
            at: Vec2::default(),
            z: 0.0,
        },
    };
}

#[test]
fn sandwich_spacer_summary_rounds_up_to_nearest_tenth_mm() {
    use super::architecture::{ArchitectureKind, default_architecture};
    use crate::placement_types::BatteryPlacementSummary;
    use boardstudio_core_mechanical::mechanical::battery_fit::{
        BatteryBlockReason, BatteryFitFinding, BatteryFitResult, SandwichSpacerSuggestion,
    };
    use boardstudio_core_mechanical::mechanical::datums::{DatumSolveInput, EnclosureDatums};
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::{
        BATTERY_ITEM_ID, PlacementCandidate, PlacementDraft, PlacementEvaluation, PlacementItem,
    };
    use boardstudio_model::model::{EnclosureArchitecture, MechanicalBattery, Vec2, Vec3};
    use boardstudio_web_runtime::test_support::default_mech_config;
    use std::collections::BTreeMap;

    let battery = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: Vec2 { x: 40.0, y: 30.0 },
        cable_exit: Vec2 { x: 52.0, y: 30.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    };
    let draft = PlacementDraft::from_candidates(vec![PlacementCandidate {
        item: PlacementItem::Battery { battery },
        pinned: false,
    }]);
    let base_config = default_mech_config("board");
    let sandwich = default_architecture(ArchitectureKind::Sandwich);
    let refs = BTreeMap::new();

    for (raw_add, expected_add, unexpected_add) in
        [(0.14, "+0.2 mm", "+0.1 mm"), (0.004, "+0.1 mm", "+0.0 mm")]
    {
        let fit = BatteryFitResult {
            datums: EnclosureDatums::solve(DatumSolveInput::new(&base_config, -2.0)),
            underside_tilt: None,
            pose: None,
            physical_z_band: (-7.6, -1.6),
            collision_z_band: (-7.6, -1.6),
            envelope_polygon: Vec::new(),
            keepout_polygon: Vec::new(),
            battery_ceiling_z: -1.6,
            floor_z: -8.0,
            bottom_z: -9.5,
            deepest_bottom_z: -9.5,
            enclosure_top_z: 8.9,
            enclosure_height_mm: 18.4,
            recessed_in_wedge: false,
            recessed_in_floor: false,
            sloped: false,
            gasket_clearance_mm: 0.0,
            limiting_obstacles: Vec::new(),
            findings: vec![BatteryFitFinding {
                reason: BatteryBlockReason::SandwichLayer("bottom".into()),
                suggestion: Some(SandwichSpacerSuggestion {
                    layer_id: "mid".into(),
                    additional_mm: raw_add,
                }),
            }],
            pocket_floor_stock_mm: None,
            resolved_underside_plane: None,
        };
        let evals = vec![PlacementEvaluation {
            item_id: BATTERY_ITEM_ID.into(),
            geometry: None,
            obstacles: Vec::new(),
            mirrored: None,
            battery_fit: Some(fit),
        }];
        let summary =
            BatteryPlacementSummary::project(&draft, &evals, Some(15.6), &refs, &sandwich, None)
                .expect("sandwich summary");
        assert!(
            summary
                .detail_lines
                .iter()
                .any(|line| line.contains(expected_add) && !line.contains(unexpected_add)),
            "expected {expected_add} without {unexpected_add} for {raw_add} in {:?}",
            summary.detail_lines
        );
    }

    // L1 target thickness precision: 11.04 + 0.1 = 11.14 must never round down to 11.1 mm.
    let mut precision_sandwich = default_architecture(ArchitectureKind::Sandwich);
    let EnclosureArchitecture::Sandwich { layers } = &mut precision_sandwich else {
        panic!("expected sandwich");
    };
    layers[1].thickness = 11.04;
    let base_fit = BatteryFitResult {
        datums: EnclosureDatums::solve(DatumSolveInput::new(&base_config, -2.0)),
        underside_tilt: None,
        pose: None,
        physical_z_band: (-7.6, -1.6),
        collision_z_band: (-7.6, -1.6),
        envelope_polygon: Vec::new(),
        keepout_polygon: Vec::new(),
        battery_ceiling_z: -1.6,
        floor_z: -8.0,
        bottom_z: -9.5,
        deepest_bottom_z: -9.5,
        enclosure_top_z: 8.9,
        enclosure_height_mm: 18.4,
        recessed_in_wedge: false,
        recessed_in_floor: false,
        sloped: false,
        gasket_clearance_mm: 0.0,
        limiting_obstacles: Vec::new(),
        findings: vec![BatteryFitFinding {
            reason: BatteryBlockReason::SandwichOccupiedLayer("bottom".into()),
            suggestion: Some(SandwichSpacerSuggestion {
                layer_id: "mid".into(),
                additional_mm: 0.1,
            }),
        }],
        pocket_floor_stock_mm: None,
        resolved_underside_plane: None,
    };
    let occ_evals = vec![PlacementEvaluation {
        item_id: BATTERY_ITEM_ID.into(),
        geometry: None,
        obstacles: Vec::new(),
        mirrored: None,
        battery_fit: Some(base_fit.clone()),
    }];
    let occ_summary = BatteryPlacementSummary::project(
        &draft,
        &occ_evals,
        Some(15.6),
        &refs,
        &precision_sandwich,
        None,
    )
    .expect("occupied summary");
    assert!(
        occ_summary
            .status_label
            .contains("intersects PCB/components"),
        "{}",
        occ_summary.status_label
    );
    assert!(
        occ_summary
            .detail_lines
            .iter()
            .any(|l| l.contains("to 11.14 mm")),
        "{:?}",
        occ_summary.detail_lines
    );

    let mut below_fit = base_fit;
    below_fit.findings = vec![BatteryFitFinding {
        reason: BatteryBlockReason::BelowBottom,
        suggestion: Some(SandwichSpacerSuggestion {
            layer_id: "mid".into(),
            additional_mm: 0.5,
        }),
    }];
    let below_evals = vec![PlacementEvaluation {
        item_id: BATTERY_ITEM_ID.into(),
        geometry: None,
        obstacles: Vec::new(),
        mirrored: None,
        battery_fit: Some(below_fit),
    }];
    let below_summary = BatteryPlacementSummary::project(
        &draft,
        &below_evals,
        Some(15.6),
        &refs,
        &precision_sandwich,
        None,
    )
    .expect("below bottom summary");
    assert_eq!(
        below_summary.status_label,
        "Cell extends below bottom · review spacer"
    );
    assert!(
        !below_summary
            .status_label
            .contains("Bottom plate intersects cell")
    );

    // L1 midpoint tie: 11.05 + 0.2 = 11.25 mm must not display as 11.2 mm.
    let mut midpoint_sandwich = default_architecture(ArchitectureKind::Sandwich);
    let EnclosureArchitecture::Sandwich { layers } = &mut midpoint_sandwich else {
        panic!("expected sandwich");
    };
    layers[1].thickness = 11.05;
    let mut midpoint_fit = below_evals[0].battery_fit.as_ref().unwrap().clone();
    midpoint_fit.findings = vec![BatteryFitFinding {
        reason: BatteryBlockReason::BelowBottom,
        suggestion: Some(SandwichSpacerSuggestion {
            layer_id: "mid".into(),
            additional_mm: 0.2,
        }),
    }];
    let midpoint_evals = vec![PlacementEvaluation {
        item_id: BATTERY_ITEM_ID.into(),
        geometry: None,
        obstacles: Vec::new(),
        mirrored: None,
        battery_fit: Some(midpoint_fit),
    }];
    let midpoint_summary = BatteryPlacementSummary::project(
        &draft,
        &midpoint_evals,
        Some(15.6),
        &refs,
        &midpoint_sandwich,
        None,
    )
    .expect("midpoint summary");
    assert!(
        midpoint_summary
            .detail_lines
            .iter()
            .any(|l| l.contains("to 11.25 mm"))
            && midpoint_summary
                .detail_lines
                .iter()
                .all(|l| !l.contains("to 11.2 mm")),
        "{:?}",
        midpoint_summary.detail_lines
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn live_battery_placement_session_updates_panel_and_toolbar_together() {
    use crate::cad_presentation::{
        CasePlacementToolbarControls, CaseTransientView,
        test_support::{attribute_values, contains_rendered_text},
    };
    use crate::case_viewport::{PlacementDraftController, use_placement_draft_controller};
    use crate::shared_viewer::TransientView;
    use boardstudio_model::model::{MechanicalBattery, PartGenerator, PartKind, Vec2, Vec3};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, new_native_runtime};
    use boardstudio_web_ui_shared::tool_dock::ToolDock;
    use dioxus::core::AttributeValue;
    use std::cell::RefCell;

    let mut mech = default_mech_config("board");
    mech.mounts = vec![Mount {
        id: "M3".into(),
        at: Vec2 { x: 20.0, y: 50.0 },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: None,
        height: None,
    }];
    mech.battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: Vec2 { x: 30.0, y: 20.0 },
        cable_exit: Vec2 { x: 45.0, y: 20.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });

    let doc = TestDoc::new("live-battery-ui")
        .board("board", &["sw9"])
        .rect_outline(
            "board",
            Vec2 { x: 70.0, y: 35.0 },
            Vec2 { x: 140.0, y: 70.0 },
        )
        .part("sw9", 95.0, 35.0)
        .with(|d| {
            d.definitions[0].kind = PartKind::Switch;
            d.definitions[0].generator = Some(PartGenerator {
                source: "ceoloide/switch_mx".into(),
                version: "1".into(),
                parameters: Default::default(),
            });
            d.parts[0].generator_parameters = Some(std::collections::BTreeMap::from([(
                "hotswap".to_owned(),
                serde_json::json!(true),
            )]));
            d.mechanical = Some(mech);
        })
        .build();

    let runtime = new_native_runtime();
    runtime.open_project(doc).unwrap();
    let scope = runtime.scope().unwrap();

    fn app() -> Element {
        let slot = use_context::<Rc<RefCell<Option<PlacementDraftController>>>>();
        let placement = use_placement_draft_controller();
        use_context_provider(|| placement);
        use_placement_view_provider(placement);
        let transient = use_signal(TransientView::default);
        use_context_provider(|| CaseTransientView(transient));
        *slot.borrow_mut() = Some(placement);
        rsx! {
            ToolDock { CasePlacementToolbarControls {} }
            HardwarePlacementDockPanel {}
        }
    }

    let slot: Rc<RefCell<Option<PlacementDraftController>>> = Rc::new(RefCell::new(None));
    let mut dom = VirtualDom::new(app);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(slot.clone());
    dom.rebuild_to_vec();

    let controller = slot.borrow().unwrap();
    controller
        .enter(&runtime, &scope, 2, None, None, None)
        .expect("enter battery placement");
    dom.render_immediate_to_vec();

    fn find_attr_in_tree<T>(
        dom: &VirtualDom,
        visit: &mut impl FnMut(&dioxus::core::VNode, &[dioxus::core::TemplateAttribute]) -> Option<T>,
    ) -> Option<T> {
        use dioxus::core::{DynamicNode, TemplateNode, VNode};
        fn walk<T>(
            dom: &VirtualDom,
            node: &VNode,
            roots: &[TemplateNode],
            visit: &mut impl FnMut(&VNode, &[dioxus::core::TemplateAttribute]) -> Option<T>,
        ) -> Option<T> {
            for root in roots {
                let found = match root {
                    TemplateNode::Element {
                        attrs, children, ..
                    } => visit(node, attrs).or_else(|| walk(dom, node, children, visit)),
                    TemplateNode::Dynamic { id } => match &node.dynamic_nodes[*id] {
                        DynamicNode::Component(child) => {
                            child.mounted_scope(*id, node, dom).and_then(|scope| {
                                let root = scope.root_node();
                                walk(dom, root, root.template.roots, visit)
                            })
                        }
                        DynamicNode::Fragment(nodes) => nodes
                            .iter()
                            .find_map(|n| walk(dom, n, n.template.roots, visit)),
                        _ => None,
                    },
                    TemplateNode::Text { .. } => None,
                };
                if found.is_some() {
                    return found;
                }
            }
            None
        }
        let root = dom.base_scope().root_node();
        walk(dom, root, root.template.roots, visit)
    }

    let has_attr = |dom: &VirtualDom, name: &str, expected: &str| {
        use crate::cad_presentation::test_support::element_attr;
        find_attr_in_tree(dom, &mut |node, attrs| {
            (element_attr(node, attrs, name).as_deref() == Some(expected)).then_some(())
        })
        .is_some()
    };
    let apply_disabled = |dom: &VirtualDom| {
        use crate::cad_presentation::test_support::element_attr;
        use dioxus::core::TemplateAttribute;
        find_attr_in_tree(dom, &mut |node, attrs| {
            (element_attr(node, attrs, "data-testid").as_deref() == Some("placement-apply")).then(
                || {
                    attrs.iter().any(|attr| match attr {
                        TemplateAttribute::Static { name, .. } => *name == "disabled",
                        TemplateAttribute::Dynamic { id } => {
                            node.dynamic_attrs.get(*id).is_some_and(|list| {
                                list.iter().any(|a| {
                                    a.name == "disabled"
                                        && matches!(a.value, AttributeValue::Bool(true))
                                })
                            })
                        }
                    })
                },
            )
        })
        .expect("placement-apply button rendered")
    };

    let rendered_texts = |dom: &VirtualDom| {
        let mut texts = Vec::new();
        let root = dom.base_scope().root_node();
        crate::cad_presentation::test_support::collect_texts(
            dom,
            root,
            root.template.roots,
            &mut texts,
        );
        texts
    };

    let _ = &attribute_values;
    let initial_texts = rendered_texts(&dom);
    assert!(
        initial_texts.iter().any(|t| t.starts_with("Fits · ")),
        "expected initial 'Fits · ...' in {initial_texts:?}"
    );
    assert!(!initial_texts.iter().any(|t| t.contains("Below SW9")));
    assert!(has_attr(&dom, "data-battery-status", "true"));
    assert!(has_attr(&dom, "data-testid", "battery-fit-summary"));

    // Move battery under SW9 (95, 35): panel & toolbar update together and Apply stays enabled.
    controller
        .set_item_position("battery", Vec2 { x: 95.0, y: 35.0 })
        .expect("move under sw9");
    dom.render_immediate_to_vec();
    let sw9_texts = rendered_texts(&dom);
    assert!(
        sw9_texts.iter().any(|t| t.starts_with("Below SW9 · ")),
        "expected 'Below SW9 · ...' in {sw9_texts:?}"
    );
    assert!(
        !apply_disabled(&dom),
        "valid under-SW9 move should allow Apply"
    );
    assert!(has_attr(&dom, "data-battery-status", "true"));
    assert!(has_attr(&dom, "data-testid", "battery-fit-summary"));

    // Move battery onto mount M3 at (20, 50): conflict surfaces and Apply is disabled.
    controller
        .set_item_position("battery", Vec2 { x: 20.0, y: 50.0 })
        .expect("move onto mount M3");
    dom.render_immediate_to_vec();
    assert!(contains_rendered_text(
        &dom,
        "Mount M3 blocks cell · move battery"
    ));
    assert!(
        apply_disabled(&dom),
        "blocked battery move must disable Apply"
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn max_height_cap_create_modify_remove_and_pair_seeding_support_undo_redo() {
    use boardstudio_application::{Scope, SnapshotToken};
    use boardstudio_core_mechanical::mechanical::features;
    use boardstudio_model::model::{
        ExteriorProfileSpec, HardwareConfiguration, HardwareTopology, HardwareTransport,
        MechanicalBattery, MechanicalConstructionOwnership, MechanicalMirrorPair,
        PhysicalBoardInstance, Pose2, ProjectDoc, SharedEnclosureSpec, Vec2, Vec3,
    };
    use boardstudio_web_runtime::captured_case::resolved_mechanical_cached;
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

    let commit_profile =
        |runtime: &Rc<Runtime>, scope: &Scope, profile: ExteriorProfileSpec| -> Result<_, String> {
            let accepted = runtime.model().accepted.unwrap();
            let token: SnapshotToken = accepted.token;
            let request = MechanicalSettingsRequest {
                identity: ScopedOwner::new(scope.clone(), token, accepted.document.revision),
                request_id: 1,
                field_id: "exterior-profile".into(),
                edit: MechanicalSettingsEdit::Change(MechanicalSettingsPatch::SetExteriorProfile(
                    profile,
                )),
            };
            let op = plan_patch(&request, None, &accepted)?;
            runtime.commit("mechanical-settings", op)
        };

    // 1. Single-board create -> modify -> remove with full Undo/Redo round-trip.
    let single_doc: ProjectDoc = TestDoc::new("max-height-undo-redo")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .build();
    let single_rt = Runtime::new().unwrap();
    single_rt.open_project(single_doc).unwrap();
    let single_scope = single_rt.scope().unwrap();
    let single_accepted = single_rt.model().accepted.unwrap();
    let base_h = resolved_mechanical_cached(&single_accepted, &single_scope)
        .unwrap()
        .0
        .enclosure_height_mm
        .expect("single-board height");
    let cap = super::exterior_profile::default_max_height_mm(Some(base_h)) + 1.0;

    let created = commit_profile(
        &single_rt,
        &single_scope,
        ExteriorProfileSpec {
            max_height_mm: Some(cap),
            ..ExteriorProfileSpec::default()
        },
    )
    .expect("create cap");
    assert_eq!(
        created
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(cap)
    );

    let modified = commit_profile(
        &single_rt,
        &single_scope,
        ExteriorProfileSpec {
            max_height_mm: Some(cap + 2.0),
            ..ExteriorProfileSpec::default()
        },
    )
    .expect("modify cap");
    assert_eq!(
        modified
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(cap + 2.0)
    );

    let removed = commit_profile(&single_rt, &single_scope, ExteriorProfileSpec::default())
        .expect("remove cap");
    assert_eq!(
        removed
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        None
    );

    // 3x Undo -> Some(cap + 2.0) -> Some(cap) -> None.
    assert_eq!(
        single_rt
            .undo()
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(cap + 2.0)
    );
    assert_eq!(
        single_rt
            .undo()
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(cap)
    );
    assert_eq!(
        single_rt
            .undo()
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .and_then(|m| m.exterior_profile.max_height_mm),
        None
    );

    // 3x Redo -> Some(cap) -> Some(cap + 2.0) -> None.
    assert_eq!(
        single_rt
            .redo()
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(cap)
    );
    assert_eq!(
        single_rt
            .redo()
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        Some(cap + 2.0)
    );
    assert_eq!(
        single_rt
            .redo()
            .unwrap()
            .document
            .mechanical
            .as_ref()
            .unwrap()
            .exterior_profile
            .max_height_mm,
        None
    );

    // 2. Asymmetric Pair split seeding + Undo/Redo when shorter half enables cap.
    let shared_template = default_mech_config("left-board");
    let mut left_mech = shared_template.clone();
    left_mech.battery = Some(MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: 20.0,
            y: 20.0,
            z: 8.0,
        },
        at: Vec2::default(),
        cable_exit: Vec2 { x: 10.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });
    let mut right_mech = default_mech_config("right-board");
    right_mech.battery = Some(MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: 20.0,
            y: 20.0,
            z: 3.0,
        },
        at: Vec2::default(),
        cable_exit: Vec2 { x: 10.0, y: 0.0 },
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    });
    let mut pair_doc: ProjectDoc = TestDoc::new("max-height-pair-seeding")
        .board("left-board", &[])
        .rect_outline("left-board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .board("right-board", &[])
        .rect_outline("right-board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .build();
    pair_doc.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::Wireless,
        instances: vec![
            PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "left-board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
            PhysicalBoardInstance {
                id: "right".into(),
                name: "Right".into(),
                board_id: "right-board".into(),
                half: "right".into(),
                role: String::new(),
                flipped: true,
                controller_part_id: None,
                mechanical: Some(right_mech),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            },
        ],
        pairs: vec![MechanicalMirrorPair {
            id: "pair".into(),
            members: ["left".into(), "right".into()],
            mapping: Pose2 {
                at: Vec2 { x: 120.0, y: 0.0 },
                rotation: 0.0,
            },
            construction: SharedEnclosureSpec::from_configuration(&shared_template),
            construction_source: "left".into(),
            halves: None,
            features: Vec::new(),
        }],
        ..Default::default()
    });
    features::validate(&pair_doc).expect("valid asymmetric pair doc");

    let pair_rt = Runtime::new().unwrap();
    pair_rt.open_project(pair_doc).unwrap();
    let pair_accepted = pair_rt.model().accepted.unwrap();
    let base_scope = pair_rt.scope().unwrap();
    let left_scope = Scope {
        board_id: "left-board".into(),
        instance_id: Some("left".into()),
        ..base_scope.clone()
    };
    let right_scope = Scope {
        board_id: "right-board".into(),
        instance_id: Some("right".into()),
        ..base_scope
    };
    let left_h = resolved_mechanical_cached(&pair_accepted, &left_scope)
        .unwrap()
        .0
        .enclosure_height_mm
        .expect("left height");
    let right_h = resolved_mechanical_cached(&pair_accepted, &right_scope)
        .unwrap()
        .0
        .enclosure_height_mm
        .expect("right height");
    assert!(
        left_h > right_h + 1.0,
        "expected Left ({left_h}) to be taller than Right ({right_h})"
    );

    let shared_seed = super::exterior_profile::shared_cap_seed_height_mm(
        &pair_accepted,
        &right_scope,
        Some(right_h),
    )
    .expect("shared seed height");
    assert!(
        (shared_seed - left_h).abs() <= 1e-6,
        "seeding from shorter Right half must adopt taller Left height {left_h}, got {shared_seed}"
    );

    let right_only_cap = super::exterior_profile::default_max_height_mm(Some(right_h));
    let rejected = commit_profile(
        &pair_rt,
        &right_scope,
        ExteriorProfileSpec {
            max_height_mm: Some(right_only_cap),
            ..ExteriorProfileSpec::default()
        },
    )
    .expect_err("right-only cap must fail against taller Left half");
    assert!(
        rejected.to_ascii_lowercase().contains("left"),
        "expected limiting half 'Left' in error: {rejected}"
    );

    let shared_cap = super::exterior_profile::default_max_height_mm(Some(shared_seed));
    let pair_committed = commit_profile(
        &pair_rt,
        &right_scope,
        ExteriorProfileSpec {
            max_height_mm: Some(shared_cap),
            ..ExteriorProfileSpec::default()
        },
    )
    .expect("shared seed cap from Right must apply cleanly");
    assert_eq!(
        pair_committed.document.hardware.as_ref().unwrap().pairs[0]
            .construction
            .exterior_profile
            .max_height_mm,
        Some(shared_cap)
    );
    assert_eq!(
        pair_rt
            .undo()
            .unwrap()
            .document
            .hardware
            .as_ref()
            .unwrap()
            .pairs[0]
            .construction
            .exterior_profile
            .max_height_mm,
        None
    );
    assert_eq!(
        pair_rt
            .redo()
            .unwrap()
            .document
            .hardware
            .as_ref()
            .unwrap()
            .pairs[0]
            .construction
            .exterior_profile
            .max_height_mm,
        Some(shared_cap)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn exterior_profile_toggle_keeps_max_height_editable_when_commit_is_rejected() {
    use super::exterior_profile::ExteriorProfileSection;
    use crate::cad_presentation::test_support::contains_rendered_text;
    use boardstudio_model::model::{ExteriorProfileSpec, ProjectDoc, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, settle_vdom};
    use boardstudio_web_ui_model::{
        ScopedOwner, state::use_reactive_slot, store::use_app_store_test_provider,
    };
    use dioxus::core::{AttributeValue, Mutation};
    use dioxus::html::geometry::{ClientPoint, ElementPoint, PagePoint, ScreenPoint};
    use dioxus::html::input_data::{MouseButton, MouseButtonSet};
    use dioxus::html::{
        HasMouseData, HtmlEventConverter, InteractionElementOffset, InteractionLocation,
        ModifiersInteraction, PlatformEventData, PointerInteraction, set_event_converter,
    };
    use std::cell::RefCell;

    #[derive(Clone, Default)]
    struct TestMouse;

    impl ModifiersInteraction for TestMouse {
        fn modifiers(&self) -> Modifiers {
            Modifiers::empty()
        }
    }

    impl InteractionLocation for TestMouse {
        fn client_coordinates(&self) -> ClientPoint {
            ClientPoint::default()
        }
        fn screen_coordinates(&self) -> ScreenPoint {
            ScreenPoint::default()
        }
        fn page_coordinates(&self) -> PagePoint {
            PagePoint::default()
        }
    }

    impl InteractionElementOffset for TestMouse {
        fn element_coordinates(&self) -> ElementPoint {
            ElementPoint::default()
        }
    }

    impl PointerInteraction for TestMouse {
        fn trigger_button(&self) -> Option<MouseButton> {
            Some(MouseButton::Primary)
        }
        fn held_buttons(&self) -> MouseButtonSet {
            MouseButtonSet::empty()
        }
    }

    impl HasMouseData for TestMouse {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    struct MouseEventConverter;

    macro_rules! unused_mouse_events {
        ($($method:ident -> $data:ident),+ $(,)?) => {$(
            fn $method(&self, _: &PlatformEventData) -> dioxus::html::$data {
                unreachable!("the fixture dispatches only click events")
            }
        )+};
    }

    impl HtmlEventConverter for MouseEventConverter {
        fn convert_mouse_data(&self, _: &PlatformEventData) -> MouseData {
            MouseData::new(TestMouse)
        }

        unused_mouse_events! {
            convert_animation_data -> AnimationData,
            convert_cancel_data -> CancelData,
            convert_clipboard_data -> ClipboardData,
            convert_composition_data -> CompositionData,
            convert_drag_data -> DragData,
            convert_focus_data -> FocusData,
            convert_form_data -> FormData,
            convert_image_data -> ImageData,
            convert_keyboard_data -> KeyboardData,
            convert_media_data -> MediaData,
            convert_mounted_data -> MountedData,
            convert_pointer_data -> PointerData,
            convert_resize_data -> ResizeData,
            convert_scroll_data -> ScrollData,
            convert_selection_data -> SelectionData,
            convert_toggle_data -> ToggleData,
            convert_touch_data -> TouchData,
            convert_transition_data -> TransitionData,
            convert_visible_data -> VisibleData,
            convert_wheel_data -> WheelData,
        }
    }

    set_event_converter(Box::new(MouseEventConverter));

    #[derive(Clone)]
    struct HostRuntime(Rc<Runtime>);

    let doc: ProjectDoc = TestDoc::new("max-height-rejected-toggle")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 80.0, y: 60.0 })
        .with(|d| d.mechanical = Some(default_mech_config("board")))
        .build();
    let runtime = Runtime::new().unwrap();
    runtime.open_project(doc).unwrap();
    let accepted = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    let expected_runtime_seed = super::exterior_profile::default_max_height_mm(
        super::exterior_profile::shared_cap_seed_height_mm(&accepted, &scope, None),
    );
    assert!(
        expected_runtime_seed > 0.0 && (expected_runtime_seed - 20.0).abs() > 1e-6,
        "runtime fallback should resolve real board height rather than 20.0 mm: {expected_runtime_seed}"
    );

    let run_toggle_case = |provide_runtime_context: bool, expected_seed: f64| {
        let requests: Rc<RefCell<Vec<MechanicalSettingsRequest>>> =
            Rc::new(RefCell::new(Vec::new()));

        fn host() -> Element {
            let runtime = use_context::<HostRuntime>().0;
            let requests = use_context::<Rc<RefCell<Vec<MechanicalSettingsRequest>>>>();
            let _store = use_app_store_test_provider(runtime.clone());
            let scope = runtime.scope().unwrap();
            let accepted = runtime.model().accepted.unwrap();
            let identity = use_memo(move || {
                ScopedOwner::new(scope.clone(), accepted.token, accepted.document.revision)
            });
            let sequence = use_hook(|| CopyValue::new(0u64));
            let on_request = use_callback(move |req: MechanicalSettingsRequest| {
                requests.borrow_mut().push(req);
            });
            let send = Sender {
                identity: identity.into(),
                sequence,
                on_request,
            };
            let _ = use_reactive_slot(());
            rsx! {
                ExteriorProfileSection {
                    profile: ExteriorProfileSpec::default(),
                    resolved_height_mm: None,
                    editable: true,
                    send,
                }
            }
        }

        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(HostRuntime(runtime.clone()));
        if provide_runtime_context {
            dom.provide_root_context(runtime.clone());
        }
        dom.provide_root_context(requests.clone());
        let edits = dom.rebuild_to_vec().edits;
        let toggle_id = edits
            .iter()
            .find_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "id",
                    value: AttributeValue::Text(value),
                    id,
                    ..
                } if value == "exterior-max-height-toggle" => Some(*id),
                _ => None,
            })
            .expect("exterior-max-height-toggle checkbox element id");

        assert!(!contains_rendered_text(&dom, "Maximum height"));

        // First click: toggle ON -> requests SetExteriorProfile(expected_seed); accepted stays None (rejected),
        // yet draft fallback keeps "Maximum height" editable with guidance hint.
        dom.runtime().handle_event(
            "click",
            Event::new(Rc::new(PlatformEventData::new(Box::new(TestMouse))), true).into_any(),
            toggle_id,
        );
        settle_vdom(|cx| {
            dom.render_immediate_to_vec();
            std::pin::pin!(dom.wait_for_work()).poll(cx)
        });
        assert_eq!(requests.borrow().len(), 1);
        match &requests.borrow()[0].edit {
            MechanicalSettingsEdit::Change(MechanicalSettingsPatch::SetExteriorProfile(spec)) => {
                assert_eq!(
                    spec.max_height_mm,
                    Some(expected_seed),
                    "unexpected seed in SetExteriorProfile: {spec:?}"
                );
            }
            other => panic!("expected SetExteriorProfile, got {other:?}"),
        }
        assert!(contains_rendered_text(&dom, "Maximum height"));
        assert!(contains_rendered_text(
            &dom,
            "Enter a maximum height at least as tall as the current case to apply."
        ));

        // Second click: toggle OFF while draft-only -> no extra patch sent, numeric field closes.
        dom.runtime().handle_event(
            "click",
            Event::new(Rc::new(PlatformEventData::new(Box::new(TestMouse))), true).into_any(),
            toggle_id,
        );
        settle_vdom(|cx| {
            dom.render_immediate_to_vec();
            std::pin::pin!(dom.wait_for_work()).poll(cx)
        });
        assert_eq!(requests.borrow().len(), 1);
        assert!(!contains_rendered_text(&dom, "Maximum height"));
    };

    run_toggle_case(true, expected_runtime_seed);
    run_toggle_case(false, 20.0);
}

#[test]
fn exterior_joint_choices_preserve_dimensions_and_share_gasket_two_piece() {
    use super::shell_joint::*;
    use boardstudio_model::model::{EnclosureArchitecture, ShellOverlapSpec, TwoPieceSpec};
    default_overlap().validate().expect("valid overlap default");
    default_seam_gasket()
        .validate()
        .expect("valid gasket default");
    assert_eq!(joint_of(None), ExteriorJoint::Flush);
    assert_eq!(
        joint_of(Some(&default_overlap())),
        ExteriorJoint::Overlapping
    );
    // Re-enabling Overlapping preserves accepted dimensions; Flush clears.
    let custom = ShellOverlapSpec {
        drop_mm: 9.0,
        ..default_overlap()
    };
    assert_eq!(
        with_joint(Some(custom), ExteriorJoint::Overlapping),
        Some(custom)
    );
    assert_eq!(with_joint(Some(custom), ExteriorJoint::Flush), None);
    assert_eq!(
        with_joint(None, ExteriorJoint::Overlapping),
        Some(default_overlap())
    );
    // Gasket shares the joint UI: enabling adopts shared two-piece defaults,
    // clearing keeps the rest of the spec.
    use super::architecture::{construction_diagram, default_gasket, default_tray};
    use super::visual_cards::CaseSectionDiagram;
    let mut gasket = default_gasket();
    assert_eq!(gasket_two_piece_of(&gasket), None);
    set_gasket_overlap(&mut gasket, Some(default_overlap()));
    let spec = gasket_two_piece_of(&gasket).expect("adopted two-piece spec");
    assert_eq!(spec.overlap, Some(default_overlap()));
    assert_eq!(spec.bezel_top_height, 8.0);
    set_gasket_overlap(&mut gasket, None);
    let spec = gasket_two_piece_of(&gasket).expect("spec kept after clearing");
    assert_eq!(spec.overlap, None);
    assert_eq!(architecture_overlap(&gasket), None);
    set_gasket_overlap(&mut gasket, Some(default_overlap()));
    assert_eq!(architecture_overlap(&gasket), Some(default_overlap()));
    // Non-gasket architectures pass through untouched.
    let mut tray = default_tray();
    set_gasket_overlap(&mut tray, Some(default_overlap()));
    assert_eq!(architecture_overlap(&tray), None);
    assert_eq!(
        joint_diagram(ExteriorJoint::Flush, false),
        CaseSectionDiagram::Top
    );
    assert_eq!(
        joint_diagram(ExteriorJoint::Overlapping, false),
        CaseSectionDiagram::Overlap
    );
    assert_eq!(
        joint_diagram(ExteriorJoint::Overlapping, true),
        CaseSectionDiagram::OverlapGasket
    );
    // The build summary section follows the joint, including the gasket.
    let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
    config.architecture = EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            overlap: Some(default_overlap()),
            ..super::architecture::default_two_piece()
        },
    };
    assert_eq!(construction_diagram(&config), CaseSectionDiagram::Overlap);
    config.architecture = gasket;
    assert_eq!(construction_diagram(&config), CaseSectionDiagram::Overlap);
}

#[test]
fn sandwich_upper_view_resolves_standard_and_custom_frames() {
    use super::architecture::default_sandwich_layers;
    use super::sandwich_top::*;
    use boardstudio_model::model::StackLayerKind;
    // Standard stack: plate at 3.5, bezel 3.0 on top of the 1.5 plate.
    let layers = default_sandwich_layers();
    let view = sandwich_upper_view(&layers, 3.5, 5.0).expect("standard upper bezel");
    assert_eq!(view.layer_id, "bezel");
    assert_eq!(
        (view.base_z, view.top_z, view.thickness_mm),
        (5.0, 8.0, 3.0)
    );
    assert_eq!(view.height_above_plate_mm, 3.0);
    // Custom multilayer stacks adjust the topmost open frame; closed lids
    // above the plate never match.
    let mut custom = layers.clone();
    custom.push(boardstudio_model::model::StackLayerSpec {
        id: "lid".into(),
        name: "Lid".into(),
        kind: StackLayerKind::ClosedPlate,
        thickness: 1.0,
        inset: None,
    });
    custom.insert(
        4,
        boardstudio_model::model::StackLayerSpec {
            id: "frame".into(),
            name: "Frame".into(),
            kind: StackLayerKind::OpenMidFrame,
            thickness: 2.0,
            inset: None,
        },
    );
    let view = sandwich_upper_view(&custom, 3.5, 5.0).expect("custom upper frame");
    assert_eq!(view.layer_id, "frame");
    assert_eq!((view.base_z, view.top_z), (8.0, 10.0));
    // Anchorless stacks and invalid plates have no height-above-plate.
    let mut anchorless = layers.clone();
    anchorless.retain(|layer| layer.kind != StackLayerKind::SwitchPlate);
    assert_eq!(sandwich_upper_view(&anchorless, 3.5, 5.0), None);
    assert_eq!(sandwich_upper_view(&layers, f64::NAN, 5.0), None);
    // Commits edit thickness directly and reject non-positive values.
    let revised = sandwich_upper_commit(&layers, 4.5).expect("raise commit");
    assert_eq!(revised[3].thickness, 4.5);
    assert_eq!(revised[2].thickness, 1.5);
    assert_eq!(sandwich_upper_commit(&layers, 0.0), None);
    assert_eq!(sandwich_upper_commit(&layers, f64::NAN), None);
    // Raises leave fitting stacks untouched.
    let view = sandwich_upper_view(&layers, 3.5, 5.0).expect("view");
    assert_eq!(
        sandwich_raise_view_to_fit(&layers, &view, 8.0),
        Some(layers.clone())
    );
    let raised = sandwich_raise_view_to_fit(&layers, &view, 9.5).expect("raise");
    assert_eq!(raised[3].thickness, 4.5);
    assert_eq!(sandwich_raise_view_to_fit(&layers, &view, f64::NAN), None);
}

#[test]
fn sandwich_usb_view_agrees_with_core_resolution() {
    use super::sandwich_top::*;
    use boardstudio_core_mechanical_base::mechanical::datums::{
        DatumSolveInput, EnclosureDatums, SANDWICH_USB_MIN_ROOF_MM, SandwichUsbResolution,
        sandwich_resolve_usb,
    };
    let layers = super::architecture::default_sandwich_layers();
    let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
    config.architecture = boardstudio_model::model::EnclosureArchitecture::Sandwich {
        layers: layers.clone(),
    };
    let datums = EnclosureDatums::solve(DatumSolveInput::new(&config, -8.0));
    let view =
        sandwich_upper_view(&layers, datums.plate_bottom, datums.plate_top).expect("upper view");
    // Fits enclosed, raise with a feasible notch, raise without one, and the
    // invalid corridors all agree with Core.
    for (bottom, top) in [(0.0, 6.0), (0.0, 7.5), (9.0, 10.0), (7.9, 8.1)] {
        let core = sandwich_resolve_usb(&layers, &datums, bottom, top, SANDWICH_USB_MIN_ROOF_MM);
        let ui = sandwich_usb_view(&view, bottom, top);
        match core {
            Some(SandwichUsbResolution::FitsEnclosed { headroom_mm, .. }) => {
                assert_eq!(ui, Some(SandwichUsbView::FitsEnclosed { headroom_mm }));
            }
            Some(SandwichUsbResolution::RaiseTopCase {
                required_top_z,
                raise_delta_mm,
                raised_upper_thickness_mm,
                notch_feasible,
                current_top_z: _,
            }) => {
                assert_eq!(
                    ui,
                    Some(SandwichUsbView::RaiseTopCase {
                        required_top_z,
                        raise_delta_mm,
                        raised_upper_thickness_mm,
                        notch_feasible,
                    })
                );
            }
            None => assert_eq!(ui, None, "bottom={bottom} top={top}"),
        }
    }
    for (bottom, top) in [(f64::NAN, 6.0), (0.0, f64::NAN), (6.0, 6.0), (7.0, 6.0)] {
        assert_eq!(sandwich_usb_view(&view, bottom, top), None);
    }
    // Worst-span and controller-top projections feed the assistance inputs.
    assert_eq!(worst_usb_span(&[]), None);
    assert_eq!(highest_controller_top(&[]), None);
    assert_eq!(
        sandwich_min_top_z(5.0, 5.0, Some(9.0), Some(7.0), 0.5),
        Some(10.5)
    );
    assert_eq!(
        sandwich_min_top_z(0.0, 5.0, Some(9.0), Some(7.0), 0.5),
        Some(9.5)
    );
}

/// Bundled-generator controller (bundled USB recognition) with an authored
/// 2x2 layout plus an unpopulated optional group; placements cover a
/// socketed MCU, a stacked child, and a direct back-side part.
fn socketed_mount_doc() -> (
    boardstudio_model::model::ProjectDoc,
    boardstudio_model::model::MechanicalConfiguration,
) {
    use boardstudio_model::model::{
        Board, McuPinPreset, PartDefinition, PartStackSpec, PcbSocketPreset, ProjectDoc, SocketKind,
    };
    use serde_json::json;
    let mut doc = ProjectDoc::empty("d", "d");
    // Bundled-generator controller (bundled USB recognition) with an authored
    // 2x12 layout plus an unpopulated optional group.
    let profile = json!({
        "definitionId": "nano", "source": "test", "cutouts": [], "plateToPcb": 0.0,
        "socketLayout": {
            "groups": [
                {"id": "left", "positions": [{"x": -7.62, "y": 0.0}, {"x": -7.62, "y": 2.54}], "pitchMm": 2.54, "populatedCount": 2},
                {"id": "right", "positions": [{"x": 7.62, "y": 0.0}, {"x": 7.62, "y": 2.54}], "pitchMm": 2.54, "populatedCount": 2},
                {"id": "extra", "positions": [{"x": 0.0, "y": 0.0}], "pitchMm": 2.54, "populatedCount": 0, "requirement": "optional"},
            ]
        }
    });
    let mut nano: PartDefinition = serde_json::from_value(json!({
        "id": "nano", "name": "nice!nano", "kind": "controller",
        "courtyard": [], "pads": [],
        "generator": {"source": "ceoloide/mcu_nice_nano", "version": "1", "parameters": {}},
        "portInterfaces": [{
            "id": "usb-c", "label": "USB-C",
            "at": {"x": 0.0, "y": 9.0}, "out": {"x": 0.0, "y": 1.0},
            "width": 10.0, "zBottom": 1.5, "height": 4.5,
        }],
    }))
    .unwrap();
    nano.mechanical_profile =
        Some(serde_json::from_value(profile).expect("authored socket layout profile"));
    doc.definitions = vec![nano];
    doc.parts = vec![
        serde_json::from_value(json!({
            "id": "mcu", "definitionId": "nano", "reference": "U2",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "child", "definitionId": "nano", "reference": "U3",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
        }))
        .unwrap(),
        serde_json::from_value(json!({
            "id": "under", "definitionId": "nano", "reference": "U4",
            "pose": {"at": {"x": 30.0, "y": 0.0}, "rotation": 0.0}, "side": "back",
        }))
        .unwrap(),
    ];
    doc.parts
        .iter_mut()
        .find(|part| part.id == "mcu")
        .unwrap()
        .set_socket_kind(Some(SocketKind::Assembly {
            pcb: PcbSocketPreset::MillMax315,
            mcu_pin: McuPinPreset::MachinedRoundPin,
        }));
    doc.parts
        .iter_mut()
        .find(|part| part.id == "child")
        .unwrap()
        .set_stacked_on(Some(PartStackSpec {
            parent_part_id: "mcu".into(),
            clearance_z_mm: 1.0,
        }));
    doc.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec!["mcu".into(), "child".into(), "under".into()],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
    config.clearance = 0.3;
    config.pcb_thickness = 1.6;
    (doc, config)
}

#[test]
fn mount_summaries_resolve_groups_corridor_stack_and_usb() {
    use super::part_mounting::*;
    use boardstudio_model::model::SocketRequirement;
    let (doc, config) = socketed_mount_doc();
    let rows = part_mounting_rows(&doc, "board", &config);
    assert_eq!(rows.len(), 3);
    let mcu = rows.iter().find(|row| row.part_id == "mcu").unwrap();
    assert_eq!(mcu.summary.standoff_mm, 2.41);
    assert_eq!(mcu.summary.board_offset_mm, 2.41);
    // Populated groups only: the empty optional group drops out.
    assert_eq!(
        mcu.summary
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group.populated))
            .collect::<Vec<_>>(),
        [("left", 2), ("right", 2)]
    );
    assert_eq!(mcu.summary.total_populated_pins, 4);
    assert!(
        mcu.summary
            .groups
            .iter()
            .all(|group| group.requirement == SocketRequirement::Required)
    );
    // Corridor spans the rows minus housings, 2.41 mm tall.
    let corridor = mcu.summary.corridor.expect("under-mcu corridor");
    assert!((corridor.width_mm - 12.7).abs() < 1e-9);
    assert!((corridor.height_mm - 2.41).abs() < 1e-9);
    // USB center rides the seating plane; the swept span covers the 7.5 mm
    // overmold plus the 0.3 fit pad on the receptacle.
    assert!((mcu.summary.usb_center_z.unwrap() - 6.16).abs() < 1e-9);
    assert_eq!(mcu.summary.usb_interface_id.as_deref(), Some("usb-c"));
    let (bottom, top) = mcu.summary.swept_usb_span_z.unwrap();
    assert!((bottom - 2.41).abs() < 1e-9);
    assert!((top - 9.91).abs() < 1e-9);
    assert!((mcu.summary.controller_top_z.unwrap() - 7.21).abs() < 1e-9);
    assert!(mcu.summary.error.is_none());
    // The stacked child rides the parent standoff plus the parent body
    // height plus its clearance (2.41 + 4.8 + 1.0).
    let child = rows.iter().find(|row| row.part_id == "child").unwrap();
    assert!((child.summary.board_offset_mm - 8.21).abs() < 1e-9);
    // The direct back-side part hangs below the PCB: no corridor hardware,
    // USB mirrored under the board, controller top capped at the support face.
    let under = rows.iter().find(|row| row.part_id == "under").unwrap();
    assert_eq!(under.summary.standoff_mm, 0.0);
    assert!(under.summary.corridor.is_none());
    assert!((under.summary.usb_center_z.unwrap() + 5.35).abs() < 1e-9);
    assert!((under.summary.controller_top_z.unwrap() + 1.6).abs() < 1e-9);
    assert!(under.summary.error.is_none());
}
