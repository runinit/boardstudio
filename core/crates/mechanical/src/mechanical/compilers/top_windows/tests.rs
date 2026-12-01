    use super::*;
    use crate::mechanical::resolve;
    use crate::test_support::{
        configuration, definition, part_at, part_full, rectangle, switch_document,
    };

    const DISPLAY_X: f64 = 50.0;
    const DISPLAY_Y: f64 = 35.0;

    fn catalogue_definition(source: &str) -> PartDefinition {
        crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|entry| {
                entry
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == source)
            })
            .unwrap_or_else(|| panic!("catalogue is missing generator {source}"))
    }

    fn two_piece_spec() -> TwoPieceSpec {
        TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
        }
    }

    fn framed_sandwich_layers() -> Vec<StackLayerSpec> {
        [
            ("base", "Base", StackLayerKind::ClosedPlate, 3.0),
            ("mid", "Mid frame", StackLayerKind::OpenMidFrame, 8.1),
            ("plate", "Switch plate", StackLayerKind::SwitchPlate, 1.5),
            ("bezel", "Top bezel", StackLayerKind::OpenMidFrame, 3.0),
        ]
        .map(|(id, name, kind, thickness)| StackLayerSpec {
            id: id.into(),
            name: name.into(),
            kind,
            thickness,
            inset: None,
        })
        .to_vec()
    }

    fn display_document(source: &str) -> (ProjectDoc, PartDefinition) {
        let definition = catalogue_definition(source);
        assert!(
            !definition.top_interfaces.is_empty(),
            "catalogue {source} must carry top_interfaces"
        );
        let part = part_at("display", &definition.id, DISPLAY_X, DISPLAY_Y);
        let mut document = switch_document(vec![part], vec![definition.clone()]);
        document.mechanical_auto = true;
        (document, definition)
    }

    struct Cut {
        semantic: FeatureSemantic,
        min: Vec2,
        max: Vec2,
        z: f64,
        height: f64,
    }

    fn ring_points(ring: &ExactRing) -> Vec<Vec2> {
        let mut points = vec![ring.start];
        for segment in &ring.segments {
            points.push(match *segment {
                RingSegment::Line { end } => end,
                RingSegment::Arc { end, .. } => end,
            });
        }
        points
    }

    fn bounds(points: &[Vec2]) -> (Vec2, Vec2) {
        let min = Vec2 {
            x: points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min),
            y: points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min),
        };
        let max = Vec2 {
            x: points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max),
            y: points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max),
        };
        (min, max)
    }

    /// Tagged cuts on a body across both representations (legacy openings and
    /// lowered [`BodyOp::SubtractPrism`] ops).
    fn cuts(body: &CaseIR) -> Vec<Cut> {
        let mut out = Vec::new();
        if let Some(openings) = body.body.openings.as_ref() {
            for (index, opening) in openings.iter().enumerate() {
                let key = format!("opening:{index}");
                if let Some(semantic) = body.body.feature_semantics.get(&key) {
                    let (min, max) = bounds(&opening.points);
                    out.push(Cut {
                        semantic: *semantic,
                        min,
                        max,
                        z: opening.z,
                        height: opening.height,
                    });
                }
            }
        }
        for op in &body.body.ops {
            if let BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic: Some(semantic),
                ..
            } = op
            {
                let (min, max) = bounds(&ring_points(ring));
                out.push(Cut {
                    semantic: *semantic,
                    min,
                    max,
                    z: *z_min,
                    height: z_max - z_min,
                });
            }
        }
        out
    }

    fn close(actual: f64, expected: f64) -> bool {
        (actual - expected).abs() < 0.01
    }

    fn assert_has_cut(
        body: &CaseIR,
        semantic: FeatureSemantic,
        min: (f64, f64),
        max: (f64, f64),
        z: f64,
        height: f64,
    ) {
        let found = cuts(body).iter().any(|cut| {
            cut.semantic == semantic
                && close(cut.min.x, min.0)
                && close(cut.min.y, min.1)
                && close(cut.max.x, max.0)
                && close(cut.max.y, max.1)
                && close(cut.z, z)
                && close(cut.height, height)
        });
        assert!(
            found,
            "body '{}' is missing {semantic:?} cut [{min:?}..{max:?}] z={z}+{height}; got {:?}",
            body.body.id,
            cuts(body)
                .iter()
                .map(|cut| (
                    cut.semantic,
                    (cut.min.x, cut.min.y),
                    (cut.max.x, cut.max.y),
                    cut.z,
                    cut.height
                ))
                .collect::<Vec<_>>(),
        );
    }

    fn find_body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == id)
            .unwrap_or_else(|| panic!("expected body '{id}' in compiled assembly"))
    }

    fn find_top_shell(assembly: &MechanicalAssembly) -> &CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.effective_role() == BodyRole::TopCase)
            .expect("expected a TopCase body in compiled assembly")
    }

    fn local_bounds(points: &[Vec2]) -> ((f64, f64), (f64, f64)) {
        let (min, max) = bounds(points);
        ((min.x, min.y), (max.x, max.y))
    }

    #[test]
    fn displays_cut_plate_window_and_recess_on_gasket_top_mount_and_sandwich() {
        for source in ["ceoloide/display_nice_view", "ceoloide/display_ssd1306"] {
            let outline = vec![rectangle(0.0, 0.0, 100.0, 70.0)];
            // 2-piece Gasket resolves from the rectangle fixture, which carries
            // the internal-gasket settings a bare test configuration lacks.
            let gasket_input: serde_json::Value = serde_json::from_str(include_str!(
                "../../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
            ))
            .unwrap();
            let mut gasket_doc: ProjectDoc =
                serde_json::from_value(gasket_input["document"].clone()).unwrap();
            let gasket_contours: Vec<Contour> =
                serde_json::from_value(gasket_input["contours"].clone()).unwrap();

            let mut cases: Vec<(&str, ProjectDoc, Vec<Contour>)> = Vec::new();
            let mut top_mount_doc = {
                let (document, _) = display_document(source);
                document
            };
            let mut sandwich_doc = {
                let (document, _) = display_document(source);
                document
            };
            let (_, definition) = display_document(source);
            gasket_doc.definitions.push(definition.clone());
            gasket_doc
                .parts
                .push(part_at("display", &definition.id, DISPLAY_X, DISPLAY_Y));
            gasket_doc.boards[0].part_ids.push("display".into());
            let mut gasket_cfg = gasket_doc.mechanical.clone().unwrap();
            gasket_cfg.architecture = Some(EnclosureArchitecture::Gasket {
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                compression: None,
                closure: None,
                two_piece: Some(two_piece_spec()),
            });
            gasket_doc.mechanical = Some(gasket_cfg);
            cases.push(("gasket", gasket_doc, gasket_contours));

            let mut top_mount_cfg = configuration("board");
            top_mount_cfg.mount = MechanicalMount::Rigid;
            top_mount_cfg.architecture = Some(EnclosureArchitecture::TopMount {
                two_piece: two_piece_spec(),
            });
            top_mount_doc.mechanical = Some(top_mount_cfg);
            cases.push(("top-mount", top_mount_doc, outline.clone()));

            let mut sandwich_cfg = configuration("board");
            sandwich_cfg.mount = MechanicalMount::Rigid;
            sandwich_cfg.architecture = Some(EnclosureArchitecture::Sandwich {
                layers: framed_sandwich_layers(),
            });
            sandwich_doc.mechanical = Some(sandwich_cfg);
            cases.push(("sandwich", sandwich_doc, outline.clone()));

            for (name, document, contours) in &cases {
                let assembly = resolve(document, contours);
                assert!(
                    !assembly.generation_blocked,
                    "{source} on {name} blocked: {:?}",
                    assembly.diagnostics
                );
                assert!(
                    !assembly
                        .diagnostics
                        .iter()
                        .any(|finding| finding.id.starts_with("mechanical:top-interface-proud")),
                    "{source} on {name} must not warn while recessed: {:?}",
                    assembly.diagnostics
                );
                let iface = &definition.top_interfaces[0];
                let ((bmin_x, bmin_y), (bmax_x, bmax_y)) = local_bounds(&iface.body);
                let aperture = iface.aperture.as_deref().unwrap_or(&iface.body);
                let ((amin_x, amin_y), (amax_x, amax_y)) = local_bounds(aperture);
                let recess = iface.recess.as_ref().unwrap();

                let plate = find_body(&assembly, "plate");
                let clearance = document.mechanical.as_ref().unwrap().clearance.max(0.15);
                let (plate_z, plate_top) = body_z_span(plate).unwrap();
                assert_has_cut(
                    plate,
                    FeatureSemantic::DisplayWindow,
                    (
                        DISPLAY_X + bmin_x - clearance,
                        DISPLAY_Y + bmin_y - clearance,
                    ),
                    (
                        DISPLAY_X + bmax_x + clearance,
                        DISPLAY_Y + bmax_y + clearance,
                    ),
                    plate_z,
                    plate_top - plate_z,
                );

                let top = find_top_shell(&assembly);
                // B2: framed top shells must bridge real solid roof stock over the display.
                let center = Vec2 {
                    x: DISPLAY_X,
                    y: DISPLAY_Y,
                };
                let outers_containing = top
                    .contours
                    .iter()
                    .filter(|c| {
                        !c.hole && boardstudio_contracts::polygon_contains(&c.points, center)
                    })
                    .count();
                let holes_containing = top
                    .contours
                    .iter()
                    .filter(|c| {
                        c.hole && boardstudio_contracts::polygon_contains(&c.points, center)
                    })
                    .count();
                assert!(
                    outers_containing > holes_containing,
                    "{source} on {name}: top shell must have solid roof stock over display (outers={outers_containing}, holes={holes_containing})"
                );
                let (shell_lo, shell_hi) = roof_band(top).unwrap();
                let desired_roof = (recess.depth_mm + 1.0).max(2.0);
                let (roof_lo, roof_hi) = ((shell_hi - desired_roof).max(shell_lo), shell_hi);
                assert_has_cut(
                    top,
                    FeatureSemantic::DisplayWindow,
                    (DISPLAY_X + amin_x, DISPLAY_Y + amin_y),
                    (DISPLAY_X + amax_x, DISPLAY_Y + amax_y),
                    roof_lo,
                    roof_hi - roof_lo,
                );
                let pocket_top = (roof_lo + recess.depth_mm).min(roof_hi - MIN_RECESS_RETENTION_MM);
                assert_has_cut(
                    top,
                    FeatureSemantic::DisplayWindow,
                    (
                        DISPLAY_X + amin_x - recess.ledge_width_mm,
                        DISPLAY_Y + amin_y - recess.ledge_width_mm,
                    ),
                    (
                        DISPLAY_X + amax_x + recess.ledge_width_mm,
                        DISPLAY_Y + amax_y + recess.ledge_width_mm,
                    ),
                    roof_lo,
                    pocket_top - roof_lo,
                );

                crate::case::prepare(&assembly.case)
                    .unwrap_or_else(|error| panic!("{source} on {name} failed prepare: {error}"));
            }
        }
    }

    #[test]
    fn reset_switch_front_cuts_top_access_hole_and_back_cuts_bottom_pinhole() {
        let definition = catalogue_definition("ceoloide/reset_switch_tht_top");
        assert_eq!(definition.top_interfaces.len(), 1);
        let mut front = part_at("reset-front", &definition.id, 30.0, 35.0);
        front.side = Side::Front;
        let mut back = part_at("reset-back", &definition.id, 70.0, 35.0);
        back.side = Side::Back;
        let mut document = switch_document(vec![front, back], vec![definition.clone()]);
        document.mechanical_auto = true;
        let mut config = configuration("board");
        config.mount = MechanicalMount::Rigid;
        config.architecture = Some(EnclosureArchitecture::TopMount {
            two_piece: two_piece_spec(),
        });
        document.mechanical = Some(config);
        let outline = vec![rectangle(0.0, 0.0, 100.0, 70.0)];

        let assembly = resolve(&document, &outline);
        assert!(
            !assembly.generation_blocked,
            "reset resolve blocked: {:?}",
            assembly.diagnostics
        );
        let iface = &definition.top_interfaces[0];
        assert!(iface.recess.is_none());
        let aperture = iface.aperture.as_deref().unwrap_or(&iface.body);
        let ((amin_x, amin_y), (amax_x, amax_y)) = local_bounds(aperture);

        // Front reset: plate cutout plus an AccessHole window through the top shell.
        let plate = find_body(&assembly, "plate");
        assert!(
            cuts(plate)
                .iter()
                .any(|cut| cut.semantic == FeatureSemantic::AccessHole
                    && cut.min.x < 30.0
                    && cut.max.x > 30.0),
            "plate must clear the front reset body"
        );
        assert!(
            cuts(plate).iter().all(|cut| {
                cut.semantic != FeatureSemantic::AccessHole
                    || cut.min.x > 50.0
                    || cut.max.x < 50.0
                    || (cut.min.x < 30.0 && cut.max.x > 30.0)
            }),
            "plate must not clear the back reset body"
        );
        let top = find_top_shell(&assembly);
        let (shell_lo, shell_hi) = roof_band(top).unwrap();
        let (roof_lo, roof_hi) = ((shell_hi - 2.0).max(shell_lo), shell_hi);
        assert_has_cut(
            top,
            FeatureSemantic::AccessHole,
            (30.0 + amin_x, 35.0 + amin_y),
            (30.0 + amax_x, 35.0 + amax_y),
            roof_lo,
            roof_hi - roof_lo,
        );
        assert!(
            cuts(top)
                .iter()
                .all(|cut| cut.max.x < 50.0 || cut.min.x > 90.0),
            "top shell must not open above the back reset"
        );

        // Back reset: pinhole through the bottom floor, nothing above.
        let bottom = find_body(&assembly, "bottom");
        let floor_z = bottom.body.z.unwrap();
        assert_has_cut(
            bottom,
            FeatureSemantic::AccessHole,
            (70.0 + amin_x, 35.0 + amin_y),
            (70.0 + amax_x, 35.0 + amax_y),
            floor_z,
            bottom.body.thickness,
        );

        crate::case::prepare(&assembly.case).expect("reset assembly must prepare");
    }

    #[test]
    fn stacked_pin_header_display_warns_when_proud_of_enclosure() {
        let display_def = catalogue_definition("ceoloide/display_nice_view");
        let iface = &display_def.top_interfaces[0];
        let interface_top = iface.z_bottom + iface.height;
        let outline = vec![rectangle(0.0, 0.0, 100.0, 70.0)];
        let resolve_with =
            |part: Part, extra_parts: Vec<Part>, extra_definitions: Vec<PartDefinition>| {
                let mut parts = vec![part];
                parts.extend(extra_parts);
                let mut definitions = vec![display_def.clone()];
                definitions.extend(extra_definitions);
                let mut document = switch_document(parts, definitions);
                document.mechanical_auto = true;
                let mut config = configuration("board");
                config.mount = MechanicalMount::Rigid;
                config.architecture = Some(EnclosureArchitecture::TopMount {
                    two_piece: two_piece_spec(),
                });
                document.mechanical = Some(config);
                resolve(&document, &outline)
            };

        // Recessed control: a directly soldered display sits below the bezel.
        let assembly = resolve_with(
            part_at("display", &display_def.id, DISPLAY_X, DISPLAY_Y),
            Vec::new(),
            Vec::new(),
        );
        assert!(
            !assembly.generation_blocked,
            "control blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .all(|finding| !finding.id.starts_with("mechanical:top-interface-proud")),
            "recessed display must not warn: {:?}",
            assembly.diagnostics
        );
        let enclosure_top = assembly
            .case
            .bodies
            .iter()
            .filter_map(body_z_span)
            .map(|(_, top)| top)
            .fold(f64::NEG_INFINITY, f64::max);

        // Stacked offender: pin-header MCU parent plus pin-header display plus
        // Z clearance pushes the display past the bezel + proud limit.
        let mut mcu = part_at("mcu", "mcu", DISPLAY_X, DISPLAY_Y);
        mcu.set_socket_kind(Some(SocketKind::PinHeader));
        let mut display = part_at("display", &display_def.id, DISPLAY_X, DISPLAY_Y);
        display.set_socket_kind(Some(SocketKind::PinHeader));
        display.set_stacked_on(Some(PartStackSpec {
            parent_part_id: "mcu".into(),
            clearance_z_mm: 2.0,
        }));
        let mcu_def = crate::test_support::generator_definition(
            "mcu",
            "ceoloide/mcu_nice_nano",
            serde_json::json!({}),
        );
        let stacked = resolve_with(display, vec![mcu], vec![mcu_def]);
        assert!(
            !stacked.generation_blocked,
            "stacked blocked: {:?}",
            stacked.diagnostics
        );
        let expected_base = 5.0 + 4.8 + 2.0 + 5.0;
        assert!(
            expected_base + interface_top > enclosure_top + iface.max_proud_mm,
            "fixture must protrude: {expected_base} + {interface_top} vs {enclosure_top} + {}",
            iface.max_proud_mm
        );
        let warning = stacked
            .diagnostics
            .iter()
            .find(|finding| finding.id == "mechanical:top-interface-proud:display:display-window")
            .expect("stacked display must warn when proud");
        assert_eq!(warning.severity, Severity::Warning);
        assert_eq!(warning.target_ids, vec!["display".to_string()]);
        assert!(
            warning.message.contains("display") && warning.message.contains("mm"),
            "warning must name the part and overshoot: {}",
            warning.message
        );
    }

    #[test]
    fn stacked_socket_chain_is_cycle_safe_and_stays_on_board() {
        let mut first = part_at("first", "mcu", 10.0, 10.0);
        first.set_socket_kind(Some(SocketKind::PinHeader));
        first.set_stacked_on(Some(PartStackSpec {
            parent_part_id: "second".into(),
            clearance_z_mm: 1.0,
        }));
        let mut second = part_at("second", "mcu", 10.0, 10.0);
        second.set_socket_kind(Some(SocketKind::MillMaxLow));
        second.set_stacked_on(Some(PartStackSpec {
            parent_part_id: "first".into(),
            clearance_z_mm: 2.0,
        }));
        let mut off_board = part_at("off-board", "mcu", 10.0, 10.0);
        off_board.set_socket_kind(Some(SocketKind::PinHeader));
        let mut orphan = part_at("orphan", "mcu", 10.0, 10.0);
        orphan.set_stacked_on(Some(PartStackSpec {
            parent_part_id: "off-board".into(),
            clearance_z_mm: 1.0,
        }));
        let document = switch_document(
            vec![first, second, off_board, orphan],
            vec![definition("mcu", "controller", None)],
        );
        // `switch_document` puts every part on the board; drop the off-board
        // parent to prove the lookup stays on the same board.
        let mut document = document;
        document.boards[0].part_ids.retain(|id| id != "off-board");
        let definitions: std::collections::HashMap<&str, &PartDefinition> = document
            .definitions
            .iter()
            .map(|definition| (definition.id.as_str(), definition))
            .collect();
        let part = |id: &str| document.parts.iter().find(|part| part.id == id).unwrap();
        let board_id = &document.boards[0].id;
        assert!(
            crate::mechanical::clearance::part_z_offset_mm(
                &document,
                board_id,
                part("first"),
                &definitions
            )
            .is_err()
        );
        assert!(
            crate::mechanical::clearance::part_z_offset_mm(
                &document,
                board_id,
                part("second"),
                &definitions
            )
            .is_err()
        );
        assert!(
            crate::mechanical::clearance::part_z_offset_mm(
                &document,
                board_id,
                part("orphan"),
                &definitions
            )
            .is_err()
        );
        let mut custom = part_at("custom", "mcu", 10.0, 10.0);
        custom.set_socket_kind(Some(SocketKind::Custom { height_mm: 3.5 }));
        assert!(
            (crate::mechanical::clearance::part_z_offset_mm(
                &document,
                board_id,
                &custom,
                &definitions
            )
            .unwrap()
                - 3.5)
                .abs()
                < 1e-9
        );
    }

    fn rect_points(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Vec2> {
        vec![
            Vec2 { x: x0, y: y0 },
            Vec2 { x: x1, y: y0 },
            Vec2 { x: x1, y: y1 },
            Vec2 { x: x0, y: y1 },
        ]
    }

    fn test_iface(id: &str, face: TopInterfaceFace, recess: bool) -> TopInterface {
        TopInterface {
            id: id.into(),
            label: id.into(),
            body: rect_points(-7.0, -5.0, 7.0, 5.0),
            aperture: Some(rect_points(-5.0, -3.0, 5.0, 3.0)),
            z_bottom: 0.0,
            height: 3.0,
            max_proud_mm: 0.5,
            recess: recess.then_some(RecessSpec {
                depth_mm: 1.5,
                ledge_width_mm: 1.0,
            }),
            face,
        }
    }

    fn iface_definition(id: &str, interfaces: Vec<TopInterface>) -> PartDefinition {
        let mut def = definition(id, "custom", None);
        def.top_interfaces = interfaces;
        def
    }

    fn legacy_bodies() -> Vec<CaseIR> {
        let contours = || vec![rectangle(0.0, 0.0, 100.0, 70.0)];
        vec![
            CaseIR {
                revision: 7,
                body: CaseBody {
                    id: "plate".into(),
                    name: "plate".into(),
                    role: Some(BodyRole::Plate),
                    kind: CaseKind::Plate,
                    board_id: "board".into(),
                    thickness: 1.5,
                    z: Some(3.5),
                    ..CaseBody::default()
                },
                contours: contours(),
            },
            CaseIR {
                revision: 7,
                body: CaseBody {
                    id: "top-case".into(),
                    name: "top-case".into(),
                    role: Some(BodyRole::TopCase),
                    kind: CaseKind::Plate,
                    board_id: "board".into(),
                    thickness: 3.0,
                    z: Some(5.0),
                    ..CaseBody::default()
                },
                contours: contours(),
            },
            CaseIR {
                revision: 7,
                body: CaseBody {
                    id: "bottom".into(),
                    name: "bottom".into(),
                    role: Some(BodyRole::BottomCase),
                    kind: CaseKind::Tray,
                    board_id: "board".into(),
                    thickness: 2.0,
                    z: Some(-4.0),
                    wall_height: Some(9.0),
                    wall_thickness: Some(2.0),
                    ..CaseBody::default()
                },
                contours: contours(),
            },
        ]
    }

    fn body_by_id<'a>(bodies: &'a [CaseIR], id: &str) -> &'a CaseIR {
        bodies
            .iter()
            .find(|body| body.body.id == id)
            .unwrap_or_else(|| panic!("expected body '{id}'"))
    }

    #[test]
    fn face_selects_physical_shell_and_id_or_recess_selects_semantic() {
        let config = configuration("board");
        for (side, face, expect_top) in [
            (Side::Front, TopInterfaceFace::Top, true),
            (Side::Back, TopInterfaceFace::Top, false),
            (Side::Front, TopInterfaceFace::Bottom, false),
            (Side::Back, TopInterfaceFace::Bottom, true),
        ] {
            for (iface_id, recess, semantic) in [
                ("display-x", false, FeatureSemantic::DisplayWindow),
                ("button", false, FeatureSemantic::AccessHole),
                ("button", true, FeatureSemantic::DisplayWindow),
            ] {
                let part = part_full("p", "def", "P1", 50.0, 35.0, 0.0, side.clone());
                let document = switch_document(
                    vec![part],
                    vec![iface_definition(
                        "def",
                        vec![test_iface(iface_id, face, recess)],
                    )],
                );
                let mut bodies = legacy_bodies();
                let mut diagnostics = Vec::new();
                apply(&document, &config, &mut bodies, &mut diagnostics);
                assert!(
                    diagnostics.is_empty(),
                    "side {side:?} face {face:?}: {diagnostics:?}"
                );
                let plate = body_by_id(&bodies, "plate");
                let top = body_by_id(&bodies, "top-case");
                let bottom = body_by_id(&bodies, "bottom");
                if expect_top {
                    assert_has_cut(
                        plate,
                        semantic,
                        (50.0 - 7.0 - 0.2, 35.0 - 5.0 - 0.2),
                        (50.0 + 7.0 + 0.2, 35.0 + 5.0 + 0.2),
                        3.5,
                        1.5,
                    );
                    assert_has_cut(
                        top,
                        semantic,
                        (50.0 - 5.0, 35.0 - 3.0),
                        (50.0 + 5.0, 35.0 + 3.0),
                        5.0,
                        3.0,
                    );
                    assert!(
                        bottom.body.openings.is_none(),
                        "side {side:?} face {face:?} must not cut the floor"
                    );
                } else {
                    assert!(
                        plate.body.openings.is_none(),
                        "side {side:?} face {face:?} must not cut the plate"
                    );
                    assert!(
                        top.body.openings.is_none(),
                        "side {side:?} face {face:?} must not cut the top shell"
                    );
                    assert_has_cut(
                        bottom,
                        FeatureSemantic::AccessHole,
                        (50.0 - 5.0, 35.0 - 3.0),
                        (50.0 + 5.0, 35.0 + 3.0),
                        -4.0,
                        2.0,
                    );
                }
            }
        }
    }

    #[test]
    fn visual_only_parts_and_invalid_interfaces_are_skipped_with_findings() {
        let config = configuration("board");
        let mut visual = part_full("visual", "def", "V1", 50.0, 35.0, 0.0, Side::Front);
        visual.properties = Some(std::collections::BTreeMap::from([(
            "visualOnly".to_string(),
            serde_json::Value::Bool(true),
        )]));
        let document = switch_document(
            vec![visual],
            vec![iface_definition(
                "def",
                vec![test_iface("display-x", TopInterfaceFace::Top, true)],
            )],
        );
        let mut bodies = legacy_bodies();
        let mut diagnostics = Vec::new();
        apply(&document, &config, &mut bodies, &mut diagnostics);
        assert!(diagnostics.is_empty());
        assert!(bodies.iter().all(|body| body.body.openings.is_none()));

        let mut broken = test_iface("broken", TopInterfaceFace::Top, false);
        broken.body.clear();
        let document = switch_document(
            vec![part_at("p", "def", 50.0, 35.0)],
            vec![iface_definition("def", vec![broken])],
        );
        let mut bodies = legacy_bodies();
        let mut diagnostics = Vec::new();
        apply(&document, &config, &mut bodies, &mut diagnostics);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(
            diagnostics[0].id,
            "mechanical:top-interface-invalid:p:broken"
        );
        assert_eq!(diagnostics[0].severity, Severity::Warning);
        assert!(bodies.iter().all(|body| body.body.openings.is_none()));
    }

    #[test]
    fn generator_fallback_resolves_live_registry_interfaces() {
        let config = configuration("board");
        let def = definition(
            "disp",
            "custom",
            Some(("ceoloide/display_nice_view", serde_json::json!({}))),
        );
        assert!(def.top_interfaces.is_empty());
        let mut part = part_at("display", "disp", DISPLAY_X, DISPLAY_Y);
        part.generator_parameters = Some(std::collections::BTreeMap::new());
        let document = switch_document(vec![part], vec![def]);
        let mut bodies = legacy_bodies();
        let mut diagnostics = Vec::new();
        apply(&document, &config, &mut bodies, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        // Real F-Base numbers through the fallback: body 14x36, aperture
        // 10.8x25.3, recess depth 1.5 / ledge 1.0.
        assert_has_cut(
            body_by_id(&bodies, "plate"),
            FeatureSemantic::DisplayWindow,
            (DISPLAY_X - 7.0 - 0.2, DISPLAY_Y - 18.0 - 0.2),
            (DISPLAY_X + 7.0 + 0.2, DISPLAY_Y + 18.0 + 0.2),
            3.5,
            1.5,
        );
        assert_has_cut(
            body_by_id(&bodies, "top-case"),
            FeatureSemantic::DisplayWindow,
            (DISPLAY_X - 5.4, DISPLAY_Y - 13.4),
            (DISPLAY_X + 5.4, DISPLAY_Y + 11.9),
            5.0,
            3.0,
        );
        assert_has_cut(
            body_by_id(&bodies, "top-case"),
            FeatureSemantic::DisplayWindow,
            (DISPLAY_X - 6.4, DISPLAY_Y - 14.4),
            (DISPLAY_X + 6.4, DISPLAY_Y + 12.9),
            5.0,
            1.5,
        );
    }

    #[test]
    fn bodies_with_ops_receive_tagged_subtract_prisms() {
        let config = configuration("board");
        let document = switch_document(
            vec![part_at("p", "def", 50.0, 35.0)],
            vec![iface_definition(
                "def",
                vec![test_iface("display-x", TopInterfaceFace::Top, true)],
            )],
        );
        let mut bodies = legacy_bodies();
        for body in &mut bodies {
            body.body.ops.push(BodyOp::SubtractPrism {
                id: format!("seed:{}", body.body.id),
                ring: ExactRing::from_polygon(&rect_points(1.0, 1.0, 2.0, 2.0)),
                z_min: 0.0,
                z_max: 1.0,
                semantic: None,
            });
        }
        let mut diagnostics = Vec::new();
        apply(&document, &config, &mut bodies, &mut diagnostics);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        for body in &bodies {
            assert!(
                body.body.openings.is_none(),
                "body '{}' must not mix ops with legacy openings",
                body.body.id
            );
        }
        // Plate cutout, window aperture, and recess pocket all land as tagged ops.
        assert_has_cut(
            body_by_id(&bodies, "plate"),
            FeatureSemantic::DisplayWindow,
            (50.0 - 7.0 - 0.2, 35.0 - 5.0 - 0.2),
            (50.0 + 7.0 + 0.2, 35.0 + 5.0 + 0.2),
            3.5,
            1.5,
        );
        assert_has_cut(
            body_by_id(&bodies, "top-case"),
            FeatureSemantic::DisplayWindow,
            (50.0 - 5.0, 35.0 - 3.0),
            (50.0 + 5.0, 35.0 + 3.0),
            5.0,
            3.0,
        );
        assert_has_cut(
            body_by_id(&bodies, "top-case"),
            FeatureSemantic::DisplayWindow,
            (50.0 - 6.0, 35.0 - 4.0),
            (50.0 + 6.0, 35.0 + 4.0),
            5.0,
            1.5,
        );
        let mut ids = std::collections::HashSet::new();
        for body in &bodies {
            for op in &body.body.ops {
                let id = match op {
                    BodyOp::SubtractPrism { id, .. } => id,
                    _ => continue,
                };
                assert!(!id.is_empty(), "op ids must not be empty");
                assert!(
                    ids.insert((body.body.id.clone(), id.clone())),
                    "duplicate op id '{id}' on '{}'",
                    body.body.id
                );
            }
        }
        let assembly = CaseAssemblyIR {
            revision: 7,
            bodies,
        };
        crate::case::prepare(&assembly).expect("ops assembly must prepare");
    }

    #[test]
    fn recess_pocket_keeps_retention_lip_on_thin_roofs() {
        let iface = test_iface("display-x", TopInterfaceFace::Top, true);
        assert_eq!(recess_pocket(&iface, 5.0, 8.0), Some((1.0, 6.5)));
        // A 1.0 mm roof keeps a 0.2 mm pocket under the 0.8 mm lip.
        assert_eq!(recess_pocket(&iface, 5.0, 6.0), Some((1.0, 5.2)));
        // A 0.7 mm roof cannot keep the lip: no pocket.
        assert_eq!(recess_pocket(&iface, 5.0, 5.7), None);
        let plain = test_iface("button", TopInterfaceFace::Top, false);
        assert_eq!(recess_pocket(&plain, 5.0, 8.0), None);
    }
