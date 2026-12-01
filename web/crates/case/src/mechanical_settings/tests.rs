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
fn only_rejoin_and_mirror_link_patches_are_reviewed_link_actions() {
    let link = MechanicalSettingsPatch::RejoinFeatureMember {
        feature_id: "f".into(),
        instance_id: "i".into(),
        source_instance_id: "j".into(),
    };
    assert!(is_reviewed_link(&MechanicalSettingsEdit::Change(
        link.clone()
    )));
    assert!(is_reviewed_link(&MechanicalSettingsEdit::Reviewed {
        change: link,
        fingerprint: "fp".into()
    }));
    assert!(!is_reviewed_link(&MechanicalSettingsEdit::Change(
        MechanicalSettingsPatch::Enable
    )));
}

#[test]
fn architecture_kind_switching_preserves_nested_specs() {
    use super::architecture::*;
    use super::gasket::with_gasket_style;
    use boardstudio_model::model::{
        EnclosureArchitecture, GasketCarrier, GasketStyle, PlateMode, StackLayerKind,
    };
    assert_eq!(architecture_kind(None), ArchitectureKind::Auto);
    assert_eq!(default_architecture(ArchitectureKind::Auto), None);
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
        let architecture = default_architecture(kind).expect("default architecture");
        assert_eq!(architecture_kind(Some(&architecture)), kind);
        architecture.validate().expect("valid default");
    }
    let custom = EnclosureArchitecture::Gasket {
        style: GasketStyle::Tadpole,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: None,
        closure: None,
        two_piece: None,
    };
    assert_eq!(
        switch_architecture_kind(Some(&custom), ArchitectureKind::Gasket),
        Some(custom.clone()),
        "same-kind switches keep nested specs"
    );
    assert_eq!(
        switch_architecture_kind(Some(&custom), ArchitectureKind::Tray),
        Some(EnclosureArchitecture::Tray),
        "cross-kind switches reset to defaults"
    );
    let two_piece = default_architecture(ArchitectureKind::TwoPiece).unwrap();
    let mut spec = two_piece_of(Some(&two_piece)).unwrap();
    assert_eq!(spec.bezel_top_height, 8.0);
    spec.bezel_margin = 3.0;
    let edited = with_two_piece(&two_piece, spec);
    assert_eq!(two_piece_of(Some(&edited)).unwrap().bezel_margin, 3.0);
    assert_eq!(two_piece_of(Some(&custom)), None);
    let restyled = with_gasket_style(&custom, GasketStyle::ORing);
    assert!(matches!(
        restyled,
        EnclosureArchitecture::Gasket {
            style: GasketStyle::ORing,
            ..
        }
    ));
    let sandwich = default_architecture(ArchitectureKind::Sandwich).unwrap();
    let EnclosureArchitecture::Sandwich { layers } = &sandwich else {
        panic!("sandwich default carries layers");
    };
    assert_eq!(layers.len(), 4);
    assert_eq!(
        layers
            .iter()
            .map(|layer| (layer.kind, layer.thickness))
            .collect::<Vec<_>>(),
        vec![
            (StackLayerKind::ClosedPlate, 3.0),
            (StackLayerKind::OpenMidFrame, 8.1),
            (StackLayerKind::SwitchPlate, 1.5),
            (StackLayerKind::OpenMidFrame, 3.0),
        ]
    );
    assert_eq!(next_layer_id(layers), "layer-5");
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
    assert_eq!(attachment_count(&empty), 0);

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
    assert!(empty.is_default());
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
fn curated_presets_resolve_to_valid_reference_architectures() {
    use super::architecture::*;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketStyle, PlateMode,
        StackLayerKind,
    };
    // Recessed Tray: the Tray architecture over the sticky Recessed / auto-rim
    // tray settings (Recessed + 8.0 mm rim from the Core defaults).
    assert_eq!(
        preset_architecture(CasePreset::RecessedTray),
        EnclosureArchitecture::Tray
    );
    // Top Mount: +8.0 mm bezel with a +3.0 mm parting seam.
    let EnclosureArchitecture::TopMount { two_piece } = preset_architecture(CasePreset::TopMount)
    else {
        panic!("top mount preset");
    };
    assert_eq!(
        (two_piece.bezel_top_height, two_piece.parting_seam_z),
        (8.0, Some(3.0))
    );
    // Floating-PCB Gasket (Cherish-style): PCB carrier, Poron strip, plated,
    // outboard screws, 2.0 mm @ 15% preload.
    let EnclosureArchitecture::Gasket {
        style,
        carrier,
        plate_mode,
        compression,
        closure,
        ..
    } = preset_architecture(CasePreset::FloatingPcbGasket)
    else {
        panic!("floating-pcb preset");
    };
    assert_eq!(
        (style, carrier, plate_mode),
        (
            GasketStyle::PoronStrip,
            GasketCarrier::Pcb,
            PlateMode::Plated
        )
    );
    let compression = compression.expect("curated compression");
    assert_eq!(
        (compression.free_thickness_mm, compression.preload_ratio),
        (2.0, 0.15)
    );
    assert!(matches!(
        closure,
        Some(CaseClosureSpec::Screws { hardware_id: None })
    ));
    // Plate-Tab Gasket (Blossom-style): same stack on the plate carrier.
    let EnclosureArchitecture::Gasket {
        carrier,
        compression,
        closure,
        ..
    } = preset_architecture(CasePreset::PlateTabGasket)
    else {
        panic!("plate-tab preset");
    };
    assert_eq!(carrier, GasketCarrier::Plate);
    assert!(compression.is_some() && closure.is_some());
    // Sandwich (Framed): 3.0 mm base, 8.1 mm mid, 1.5 mm plate, 3.0 mm bezel.
    let EnclosureArchitecture::Sandwich { layers } =
        preset_architecture(CasePreset::SandwichFramed)
    else {
        panic!("sandwich preset");
    };
    assert_eq!(
        layers
            .iter()
            .map(|layer| (layer.kind, layer.thickness))
            .collect::<Vec<_>>(),
        vec![
            (StackLayerKind::ClosedPlate, 3.0),
            (StackLayerKind::OpenMidFrame, 8.1),
            (StackLayerKind::SwitchPlate, 1.5),
            (StackLayerKind::OpenMidFrame, 3.0),
        ]
    );
    for (preset, _) in preset_options() {
        preset_architecture(preset)
            .validate()
            .expect("valid preset");
    }
    assert_eq!(preset_options().len(), 5);
}

#[test]
fn tray_profile_helpers_default_to_recessed_with_an_8mm_rim() {
    use super::tray::*;
    use boardstudio_model::model::TrayProfile;
    assert_eq!(effective_tray_profile(None), TrayProfile::Recessed);
    assert_eq!(
        effective_tray_profile(Some(TrayProfile::LowProfile)),
        TrayProfile::LowProfile
    );
    assert_eq!(default_rim_height(TrayProfile::Recessed), 8.0);
    assert_eq!(default_rim_height(TrayProfile::LowProfile), 4.5);
    assert_eq!(
        tray_profile_options(),
        vec![
            (TrayProfile::Recessed, "Recessed / High-profile".to_owned()),
            (
                TrayProfile::LowProfile,
                "Low-profile / Floating-key".to_owned()
            ),
        ]
    );
}

#[test]
fn gasket_selectors_filter_and_coerce_unsupported_combinations() {
    use super::gasket::*;
    use boardstudio_model::model::{EnclosureArchitecture, GasketCarrier, GasketStyle, PlateMode};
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
        compression: None,
        closure: None,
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
        compression: None,
        closure: None,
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
    use super::gasket::*;
    use boardstudio_model::model::{
        CaseClosureSpec, EnclosureArchitecture, GasketCarrier, GasketStyle, PlateMode,
    };
    let start = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: Some(default_compression()),
        closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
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
    assert_eq!(compression, &Some(default_compression()));
    assert_eq!(
        closure,
        &Some(CaseClosureSpec::Screws { hardware_id: None })
    );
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
        with_carrier(&EnclosureArchitecture::Tray, GasketCarrier::Pcb),
        EnclosureArchitecture::Tray
    );
    // Compression edits preserve the other axes too.
    let cleared = with_compression(&start, None);
    assert!(matches!(
        cleared,
        EnclosureArchitecture::Gasket {
            compression: None,
            carrier: GasketCarrier::Plate,
            ..
        }
    ));
}

#[test]
fn gasket_closure_kinds_keep_tuned_dimensions() {
    use super::gasket::*;
    use boardstudio_model::model::CaseClosureSpec;
    // Absent and snap closures read as the outboard-screw path the compiler builds.
    assert_eq!(closure_kind(None), ClosureKind::Screws);
    assert_eq!(
        closure_kind(Some(&CaseClosureSpec::Snap {
            clip_width_mm: 6.0,
            undercut_mm: 0.6,
        })),
        ClosureKind::Screws
    );
    assert_eq!(
        closure_kind(Some(&CaseClosureSpec::Screws { hardware_id: None })),
        ClosureKind::Screws
    );
    let magnets = default_magnets();
    assert_eq!(closure_kind(Some(&magnets)), ClosureKind::Magnets);
    // Re-selecting a kind keeps tuned values; switching applies curated defaults.
    let tuned = CaseClosureSpec::Magnets {
        diameter_mm: 4.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 6,
    };
    assert_eq!(closure_for_kind(Some(&tuned), ClosureKind::Magnets), tuned);
    assert_eq!(
        closure_for_kind(Some(&tuned), ClosureKind::Screws),
        CaseClosureSpec::Screws { hardware_id: None }
    );
    assert_eq!(
        closure_for_kind(None, ClosureKind::Magnets),
        default_magnets()
    );
    let CaseClosureSpec::Magnets {
        diameter_mm,
        depth_mm,
        step_height_mm,
        min_per_half,
        ..
    } = default_magnets()
    else {
        panic!("magnet defaults");
    };
    assert_eq!(
        (diameter_mm, depth_mm, step_height_mm, min_per_half),
        (3.0, 2.1, 3.0, 4)
    );
}

#[cfg(not(target_arch = "wasm32"))]
mod render_tests {
    use super::*;
    use boardstudio_model::model::{BodyRole, HardwareConfiguration, PartDescriptor, Pose3, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};
    use boardstudio_web_ui_model::{state::use_reactive_slot, store::use_app_store_test_provider};
    use dioxus::core::{AttributeValue, DynamicNode, Mutation, TemplateNode, VNode};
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

    fn attribute_values(edits: &[Mutation], name: &str) -> Vec<String> {
        edits
            .iter()
            .filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: actual,
                    value: AttributeValue::Text(value),
                    ..
                } if actual == &name => Some(value.clone()),
                _ => None,
            })
            .collect()
    }

    fn contains_rendered_text(dom: &VirtualDom, node: &VNode, expected: &str) -> bool {
        fn static_text(nodes: &[TemplateNode], expected: &str) -> bool {
            nodes.iter().any(|node| match node {
                TemplateNode::Text { text } => *text == expected,
                TemplateNode::Element { children, .. } => static_text(children, expected),
                TemplateNode::Dynamic { .. } => false,
            })
        }
        static_text(node.template.roots, expected)
            || node
                .dynamic_nodes
                .iter()
                .enumerate()
                .any(|(index, child)| match child {
                    DynamicNode::Text(text) => text.value == expected,
                    DynamicNode::Component(child) => {
                        child.mounted_scope(index, node, dom).is_some_and(|scope| {
                            contains_rendered_text(dom, scope.root_node(), expected)
                        })
                    }
                    DynamicNode::Fragment(nodes) => nodes
                        .iter()
                        .any(|child| contains_rendered_text(dom, child, expected)),
                    DynamicNode::Placeholder(_) => false,
                })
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
        let rendered = |text| contains_rendered_text(&dom, dom.base_scope().root_node(), text);
        for required in [
            "Auto-generated defaults · edits save to project",
            "Disable mechanical stack",
            "Needs build",
            "JLC3DP STLs",
            "JLCCNC STEPs",
        ] {
            assert!(rendered(required), "missing {required:?}");
        }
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
        let preset = apply(MechanicalSettingsPatch::SetManufacturingPreset {
            part_id: "plate".into(),
            profile: ManufacturingProcessProfile::Jlc3dpSla,
        });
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

        let port = apply(MechanicalSettingsPatch::SetAutoPortEnabled {
            part_id: "mcu".into(),
            enabled: false,
        });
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
            !submitted_hole(MechanicalSettingsPatch::SetBatteryEnabled(true)),
            "an ordinary settings edit never adopts PCB holes as a side effect"
        );
        assert!(
            submitted_hole(MechanicalSettingsPatch::AddMount {
                collection: MechanicalMountCollection::Suspension,
            }),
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
        let rendered = |text| contains_rendered_text(&dom, dom.base_scope().root_node(), text);
        assert!(rendered("Set wall thickness to 1.20 mm"));
        assert!(!rendered("Set thickness to 2.00 mm"));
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
    let rows = part_mounting_rows(&doc, "board");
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
    assert!(part_mounting_rows(&doc, "ghost").is_empty());
}

#[test]
fn socket_choice_and_patch_round_trip_presets_and_custom_heights() {
    use super::part_mounting::*;
    use SocketKindChoice::*;
    use boardstudio_model::model::SocketKind;
    assert_eq!(
        socket_options()
            .into_iter()
            .map(|(_, label)| label)
            .collect::<Vec<_>>(),
        [
            "Direct (0 mm)",
            "Mill-Max low-profile (2.5 mm)",
            "Pin header (5.0 mm)",
            "Custom",
        ]
    );
    for (socket, expected) in [
        (None, (Direct, 0.0)),
        (Some(SocketKind::Direct), (Direct, 0.0)),
        (Some(SocketKind::MillMaxLow), (MillMaxLow, 2.5)),
        (Some(SocketKind::PinHeader), (PinHeader, 5.0)),
        (Some(SocketKind::Custom { height_mm: 3.5 }), (Custom, 3.5)),
    ] {
        assert_eq!(socket_choice(socket), expected);
    }
    // `Direct` clears the property; presets round-trip; `Custom` keeps the draft.
    assert_eq!(socket_patch(Direct, 0.0), None);
    assert_eq!(socket_patch(MillMaxLow, 2.5), Some(SocketKind::MillMaxLow));
    assert_eq!(socket_patch(PinHeader, 5.0), Some(SocketKind::PinHeader));
    assert_eq!(
        socket_patch(Custom, 3.5),
        Some(SocketKind::Custom { height_mm: 3.5 })
    );
    for socket in [
        None,
        Some(SocketKind::MillMaxLow),
        Some(SocketKind::PinHeader),
        Some(SocketKind::Custom { height_mm: 3.5 }),
    ] {
        let (choice, height) = socket_choice(socket);
        assert_eq!(socket_patch(choice, height), socket);
    }
}

#[test]
fn stack_parent_options_offer_the_surface_and_other_eligible_parts() {
    use super::part_mounting::*;
    use boardstudio_model::model::PartStackSpec;
    let rows = vec![
        PartMountingRow {
            part_id: "mcu".into(),
            label: "U2 · nice!nano".into(),
            socket: None,
            stacked_on: None,
        },
        PartMountingRow {
            part_id: "display".into(),
            label: "U1 · nice!view".into(),
            socket: None,
            stacked_on: None,
        },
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
