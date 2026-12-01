    use super::super::super::datums::EnclosureDatums;
    use super::super::super::keepouts::KeepoutMap;
    use super::*;
    use crate::test_support::*;

    /// Owned inputs for a [`CompileContext`]; every slice borrows from here.
    struct Harness {
        document: ProjectDoc,
        config: MechanicalConfiguration,
        contours: Vec<Contour>,
        datums: EnclosureDatums,
        keepouts: KeepoutMap,
    }

    impl Harness {
        fn new(config: MechanicalConfiguration) -> Self {
            let document = switch_document(Vec::new(), Vec::new());
            let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
            let datums = EnclosureDatums::solve(&config, -8.0, 0.0);
            let keepouts = KeepoutMap::from_configuration(&config);
            Self {
                document,
                config,
                contours,
                datums,
                keepouts,
            }
        }

        fn context<'a>(&'a self, auto_openings: &'a [AutoPort]) -> CompileContext<'a> {
            CompileContext {
                document: &self.document,
                config: &self.config,
                contours: &self.contours,
                plate_contours: &self.contours,
                frame_contours: &self.contours,
                plate_foam_contours: &[],
                bottom_foam_contours: &[],
                profile_openings: &[],
                auto_openings,
                component_volumes: &[],
                keepouts: &self.keepouts,
                datums: &self.datums,
                suspension_bosses: &[],
                prior_blocked: false,
            }
        }
    }

    /// Full `resolve` with `mutate` applied to the tray configuration.
    fn resolve_with(
        mutate: impl FnOnce(&mut MechanicalConfiguration),
    ) -> (MechanicalAssembly, MechanicalConfiguration) {
        let mut document = switch_document(Vec::new(), Vec::new());
        let mut config = configuration("board");
        mutate(&mut config);
        document.mechanical = Some(config.clone());
        let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
        let assembly = super::super::super::resolve(&document, &contours);
        (assembly, config)
    }

    fn body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|body| body.body.id == id)
            .unwrap_or_else(|| panic!("expected body {id:?}"))
    }

    fn has_diagnostic(assembly: &MechanicalAssembly, id: &str) -> bool {
        assembly.diagnostics.iter().any(|finding| finding.id == id)
    }

    fn assert_prepares(assembly: &MechanicalAssembly) {
        assert!(
            crate::case::prepare(&assembly.case).is_ok(),
            "case::prepare failed: {:?}",
            crate::case::prepare(&assembly.case).err()
        );
        assert!(
            !assembly
                .diagnostics
                .iter()
                .any(|finding| finding.severity == Severity::Error),
            "unexpected errors: {:?}",
            assembly.diagnostics
        );
    }

    fn weight_spec(id: &str, exposed: bool) -> WeightBaySpec {
        WeightBaySpec {
            id: id.into(),
            name: format!("{id} weight"),
            exposed,
            width: 40.0,
            depth: 20.0,
            thickness: 3.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }
    }

    fn badge_spec(id: &str, side: AttachmentSide) -> BadgeSpec {
        BadgeSpec {
            id: id.into(),
            name: format!("{id} badge"),
            side,
            width: 20.0,
            height: 10.0,
            thickness: 1.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }
    }

    #[test]
    fn empty_attachments_emit_nothing() {
        let (assembly, _) = resolve_with(|_| {});
        assert!(
            assembly.case.bodies.iter().all(|body| !matches!(
                body.body.effective_role(),
                BodyRole::Weight | BodyRole::Badge | BodyRole::PortInsert | BodyRole::SidePanel
            )),
            "no attachment bodies without attachments"
        );
        assert_prepares(&assembly);
    }

    #[test]
    fn blocked_generation_returns_early() {
        let mut config = configuration("board");
        config.attachments.weights.push(weight_spec("brass", true));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure {
            generation_blocked: true,
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&[]), &mut out);
        assert!(out.bodies.is_empty());
        assert!(out.joints.is_empty());
        assert!(out.extra_ports.is_empty());
        assert!(out.diagnostics.is_empty());
    }

    #[test]
    fn exposed_weight_sits_flush_with_pocket_fasteners_and_stack_layer() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(weight_spec("brass", true));
        });
        assert_prepares(&assembly);
        let bottom = body(&assembly, "bottom");
        let bottom_z = bottom.body.z.unwrap();
        let weight = body(&assembly, "weight:brass");
        assert_eq!(weight.body.name, "brass weight");
        assert_eq!(weight.body.role, Some(BodyRole::Weight));
        assert_eq!(weight.body.kind, CaseKind::Plate);
        assert_eq!(weight.body.z, Some(bottom_z));
        assert_eq!(weight.body.thickness, 3.0);
        let (lo, hi) = crate::geometry2d::points_bounds(&weight.contours[0].points);
        assert!((lo.x - 20.0).abs() < 1e-9);
        assert!((hi.x - 60.0).abs() < 1e-9);
        assert!((lo.y - 10.0).abs() < 1e-9);
        assert!((hi.y - 30.0).abs() < 1e-9);

        let openings = bottom.body.openings.as_ref().unwrap();
        let expected_pocket_depth = (bottom.body.thickness - 0.8).clamp(0.4, 3.0);
        let pocket = openings
            .iter()
            .find(|opening| {
                opening.z == bottom_z && (opening.height - expected_pocket_depth).abs() < 1e-9
            })
            .expect("weight pocket in bottom");
        assert_eq!(pocket.points.len(), 4);
        let position = openings.iter().position(|o| o == pocket).unwrap();
        assert_eq!(
            bottom
                .body
                .feature_semantics
                .get(&format!("opening:{position}")),
            Some(&FeatureSemantic::WeightPocket)
        );

        let fasteners: Vec<_> = bottom
            .body
            .mounts
            .as_ref()
            .unwrap()
            .iter()
            .filter(|mount| mount.id.starts_with("weight-fastener:brass:"))
            .collect();
        assert_eq!(fasteners.len(), 4);
        for mount in &fasteners {
            assert_eq!(mount.hole_diameter, FASTENER_HOLE_DIAMETER);
        }
        let weight_holes = weight
            .body
            .mounts
            .as_ref()
            .unwrap()
            .iter()
            .filter(|mount| mount.id.starts_with("weight-fastener:brass:"))
            .count();
        assert_eq!(weight_holes, 4);

        let layer = assembly
            .stack
            .iter()
            .find(|layer| layer.id == "weight:brass")
            .expect("weight stack layer");
        assert_eq!((layer.z, layer.thickness), (bottom_z, 3.0));
        assert!(
            assembly
                .pcb_mount_requirements
                .iter()
                .all(|requirement| { !requirement.id.starts_with("weight-fastener:") }),
            "weight fasteners need no PCB holes"
        );
    }

    #[test]
    fn recessed_weight_sits_on_the_cavity_floor() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(weight_spec("steel", false));
        });
        assert_prepares(&assembly);
        let bottom = body(&assembly, "bottom");
        let floor_z = bottom.body.z.unwrap() + bottom.body.thickness;
        let expected_recess = (bottom.body.thickness - 0.8).clamp(0.4, 3.0);
        let expected_z = floor_z - expected_recess;
        let weight = body(&assembly, "weight:steel");
        let weight_z = weight.body.z.unwrap();
        assert!(
            (weight_z - expected_z).abs() < 1e-9,
            "recessed weight seats into the bottom floor: {weight_z} vs {expected_z}"
        );
        let openings = bottom.body.openings.as_ref().unwrap();
        assert!(
            openings.iter().any(|opening| {
                (opening.z - expected_z).abs() < 1e-9
                    && (opening.height - expected_recess).abs() < 1e-9
            }),
            "recessed pocket milled into bottom floor: {openings:?}"
        );
    }

    #[test]
    fn oversize_weight_warns_but_still_prepares() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(WeightBaySpec {
                width: 200.0,
                depth: 200.0,
                ..weight_spec("huge", true)
            });
        });
        assert!(has_diagnostic(&assembly, "mechanical:weight-footprint"));
        assert!(body(&assembly, "weight:huge").body.role == Some(BodyRole::Weight));
        assert_prepares(&assembly);
    }

    #[test]
    fn invalid_weight_dimensions_are_skipped() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.weights.push(WeightBaySpec {
                width: 0.0,
                ..weight_spec("broken", true)
            });
        });
        assert!(has_diagnostic(&assembly, "mechanical:weight-invalid"));
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .all(|body| body.body.id != "weight:broken")
        );
        assert_prepares(&assembly);
    }

    #[test]
    fn weight_fastener_joints_carry_absolute_z_without_pcb_holes() {
        let mut config = configuration("board");
        config.attachments.weights.push(weight_spec("brass", true));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        // Seed the bottom shell the fasteners thread into.
        let mut bottom = plate_case_ir(
            harness.document.revision,
            "bottom",
            "bottom",
            "board",
            Some(harness.datums.bottom_z),
            harness.datums.bottom_thickness,
            harness.contours.clone(),
        );
        bottom.body.role = Some(BodyRole::BottomCase);
        out.bodies.push(bottom);
        compile_attachments(&harness.context(&[]), &mut out);
        let joints: Vec<_> = out
            .joints
            .iter()
            .filter(|joint| joint.kind == JointKind::WeightFastener)
            .collect();
        assert_eq!(joints.len(), 4);
        let expected_pocket_depth = (harness.datums.bottom_thickness - 0.8).clamp(0.4, 3.0);
        for joint in joints {
            assert!(!joint.needs_pcb_hole);
            assert_eq!(joint.receiver_body_id, "bottom");
            assert_eq!(joint.pass_through_body_ids, vec!["weight:brass"]);
            // Seat anchors in the remaining roof above the pocket, not inside removed material.
            assert!(
                (joint.z_from - (harness.datums.bottom_z + expected_pocket_depth)).abs() < 1e-9
            );
            assert_eq!(joint.z_to, harness.datums.floor_z);
            assert!(joint.axis.z > 0.0);
        }
    }

    #[test]
    fn badges_cover_all_sides_with_valid_poses() {
        let (assembly, _) = resolve_with(|config| {
            for (id, side) in [
                ("top", AttachmentSide::Top),
                ("bottom", AttachmentSide::Bottom),
                ("front", AttachmentSide::Front),
                ("rear", AttachmentSide::Rear),
                ("left", AttachmentSide::Left),
                ("right", AttachmentSide::Right),
            ] {
                config.attachments.badges.push(badge_spec(id, side));
            }
        });
        assert_prepares(&assembly);
        for id in ["top", "bottom", "front", "rear", "left", "right"] {
            let badge = body(&assembly, &format!("badge:{id}"));
            assert_eq!(badge.body.role, Some(BodyRole::Badge));
            assert_eq!(badge.body.kind, CaseKind::Plate);
            assert_eq!(badge.body.thickness, 1.0);
            assert!(
                badge.body.pose.validate().is_ok(),
                "{id} pose must be right-handed orthonormal"
            );
        }
        // Flat badges stay in world XY; wall badges carry a rotated frame.
        assert!(body(&assembly, "badge:top").body.pose.is_identity());
        assert!(body(&assembly, "badge:bottom").body.pose.is_identity());
        for id in ["front", "rear", "left", "right"] {
            assert!(
                !body(&assembly, &format!("badge:{id}"))
                    .body
                    .pose
                    .is_identity(),
                "{id} badge pose must be non-identity"
            );
        }
        // The tray housing has no top case, so the top badge sits proud with a
        // warning while the bottom badge recesses into the bottom shell.
        assert!(has_diagnostic(&assembly, "mechanical:badge-no-host"));
        let bottom = body(&assembly, "bottom");
        let bottom_z = bottom.body.z.unwrap();
        assert_eq!(body(&assembly, "badge:bottom").body.z, Some(bottom_z));
        let openings = bottom.body.openings.as_ref().unwrap();
        assert!(
            openings
                .iter()
                .any(|opening| opening.z == bottom_z && opening.height == 1.0),
            "bottom badge pocket: {openings:?}"
        );
    }

    #[test]
    fn wall_badge_poses_face_outward() {
        let mut config = configuration("board");
        config
            .attachments
            .badges
            .push(badge_spec("rear", AttachmentSide::Rear));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        compile_attachments(&harness.context(&[]), &mut out);
        let badge = out
            .bodies
            .iter()
            .find(|body| body.body.id == "badge:rear")
            .expect("rear badge");
        let pose = &badge.body.pose;
        assert!(pose.validate().is_ok());
        // Local +Z (the badge face normal) points out the rear wall (+Y).
        assert_eq!(
            pose.transform_vector(Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0
            }),
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0
            }
        );
        // The badge outer face sits flush with the rear wall face (y = 40).
        let face = pose.transform_point(Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        });
        assert!((face.y - 40.0).abs() < 1e-9);
        assert!((face.x - 40.0).abs() < 1e-9);
    }

    fn daughterboard_spec(preset: DaughterboardPreset) -> DaughterboardSpec {
        DaughterboardSpec {
            id: "db1".into(),
            preset,
            width: 36.0,
            depth: 20.0,
            thickness: 1.6,
            offset: Vec2 { x: 0.0, y: 0.0 },
        }
    }

    #[test]
    fn daughterboard_cuts_bay_with_mounts() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.daughterboard =
                Some(daughterboard_spec(DaughterboardPreset::Custom));
        });
        assert_prepares(&assembly);
        let bottom = body(&assembly, "bottom");
        let floor_z = bottom.body.z.unwrap() + bottom.body.thickness;
        // Standoffs sit intact on the solid bottom floor without a cavity-level pocket
        // deleting them across the same Z span (H1).
        let openings = bottom.body.openings.as_deref().unwrap_or(&[]);
        assert!(
            !openings
                .iter()
                .any(|opening| (opening.z - floor_z).abs() < 1e-9 && opening.height == 1.6),
            "daughterboard cavity pocket must not delete standoffs: {openings:?}"
        );
        let mounts: Vec<_> = bottom
            .body
            .mounts
            .as_ref()
            .unwrap()
            .iter()
            .filter(|mount| mount.id.starts_with("daughterboard-mount:db1:"))
            .collect();
        assert_eq!(mounts.len(), 4);
        assert!(mounts.iter().all(|mount| mount.kind == MountKind::Boss));
        assert!(
            assembly
                .pcb_mount_requirements
                .iter()
                .all(|requirement| { !requirement.id.starts_with("daughterboard-mount:") }),
            "daughterboard mounts need no PCB holes"
        );
    }

    #[test]
    fn two_piece_with_lip_and_integrated_plate_compose_cleanly_with_attachments() {
        for architecture in [
            EnclosureArchitecture::TwoPiece {
                spec: TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 3.0,
                    parting_seam_z: Some(3.5),
                    lip: Some(AlignmentLipSpec {
                        width: 1.0,
                        height: 1.2,
                        radial_clearance: 0.15,
                        vertical_clearance: 0.15,
                    }),
                    blocker: None,
                },
            },
            EnclosureArchitecture::IntegratedPlate {
                two_piece: TwoPieceSpec {
                    bezel_top_height: 8.0,
                    bezel_margin: 3.0,
                    parting_seam_z: Some(3.5),
                    lip: None,
                    blocker: None,
                },
            },
        ] {
            let (assembly, _) = resolve_with(|config| {
                config.architecture = Some(architecture);
                config.bottom_thickness = 3.0;
                config.attachments.weights.push(WeightBaySpec {
                    thickness: 1.5,
                    ..weight_spec("brass", true)
                });
                config.attachments.daughterboard =
                    Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
            });
            assert_prepares(&assembly);
            assert!(
                !assembly
                    .diagnostics
                    .iter()
                    .any(|f| f.id == "mechanical:weight-footprint"),
                "ops shells must keep footprint contours so weights do not falsely warn: {:?}",
                assembly.diagnostics
            );
            let bottom = body(&assembly, "bottom");
            assert!(
                !bottom.contours.is_empty(),
                "ops shell keeps footprint contours"
            );
            assert!(!bottom.body.ops.is_empty(), "lowered to BodyOp ops");
            assert!(bottom.body.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractPrism {
                    semantic: Some(FeatureSemantic::WeightPocket),
                    ..
                }
            )));
            let db_bosses = bottom
                .body
                .ops
                .iter()
                .filter(|op| {
                    matches!(op, BodyOp::UnionCylinder { id, .. } if id.starts_with("boss:daughterboard-mount:"))
                })
                .count();
            assert_eq!(db_bosses, 4);
            let has_port = assembly.case.bodies.iter().any(|b| {
                b.body.ops.iter().any(|op| {
                    matches!(
                        op,
                        BodyOp::SubtractPrism {
                            semantic: Some(FeatureSemantic::PortCutout),
                            ..
                        }
                    )
                })
            });
            assert!(
                has_port,
                "daughterboard USB-C corridor must be cut into ops shells"
            );
        }
    }

    #[test]
    fn daughterboard_mounts_follow_preset_spacing() {
        for (preset, width, depth, expected) in [
            (DaughterboardPreset::UnifiedC3, 36.0, 20.0, (24.0, 12.0)),
            (DaughterboardPreset::UnifiedS1, 20.0, 10.0, (20.0, 10.0)),
            (DaughterboardPreset::Custom, 30.0, 18.0, (24.0, 12.0)),
        ] {
            let mut config = configuration("board");
            config.attachments.daughterboard = Some(DaughterboardSpec {
                width,
                depth,
                ..daughterboard_spec(preset)
            });
            let harness = Harness::new(config);
            let mut out = CompiledEnclosure::default();
            compile_attachments(&harness.context(&[]), &mut out);
            let mut joints: Vec<_> = out
                .joints
                .iter()
                .filter(|joint| joint.kind == JointKind::DaughterboardMount)
                .collect();
            assert_eq!(joints.len(), 4, "{preset:?} emits four standoffs");
            joints.sort_by(|a, b| a.at.x.total_cmp(&b.at.x).then(a.at.y.total_cmp(&b.at.y)));
            let (span_x, span_y) = expected;
            assert!((joints[3].at.x - joints[0].at.x - span_x).abs() < 1e-9);
            assert!((joints[3].at.y - joints[0].at.y - span_y).abs() < 1e-9);
            for joint in joints {
                assert!(!joint.needs_pcb_hole);
                assert_eq!(joint.z_from, harness.datums.floor_z);
                assert_eq!(joint.z_to, harness.datums.floor_z + 1.6);
            }
        }
    }

    #[test]
    fn daughterboard_emits_a_rear_usb_c_corridor() {
        let mut config = configuration("board");
        config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        compile_attachments(&harness.context(&[]), &mut out);
        assert_eq!(out.extra_ports.len(), 1);
        let port = &out.extra_ports[0];
        assert_eq!(port.part_id, "db1:usb-c");
        // Bay center (40, 20), rear edge y = 30; the corridor runs from just
        // inside the bay through the rear wall face (y = 40).
        assert_eq!(port.opening.points.len(), 4);
        let (lo, hi) = crate::geometry2d::points_bounds(&port.opening.points);
        assert!(lo.y < 30.0);
        assert!(hi.y > 40.0);
        assert!((hi.x - lo.x - (12.0 + 2.0 * 0.2)).abs() < 1e-9);
        assert!((lo.x + hi.x - 80.0).abs() < 1e-9);
        let floor_z = harness.datums.floor_z;
        assert!((port.opening.z - (floor_z + 1.6 - 0.2)).abs() < 1e-9);
        assert!((port.opening.height - (6.5 + 2.0 * 0.2)).abs() < 1e-9);
    }

    fn port_insert_spec(id: &str, port_id: &str) -> PortInsertSpec {
        PortInsertSpec {
            id: id.into(),
            port_id: port_id.into(),
            width: 14.0,
            height: 4.5,
            depth: 3.0,
        }
    }

    #[test]
    fn port_insert_without_a_seam_warns_and_omits_the_shell() {
        let (assembly, _) = resolve_with(|config| {
            config
                .attachments
                .port_inserts
                .push(port_insert_spec("usb-insert", "mcu"));
        });
        assert!(has_diagnostic(
            &assembly,
            "mechanical:port-insert-single-body"
        ));
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .all(|body| body.body.effective_role() != BodyRole::PortInsert),
            "no unsettled shell without a seam"
        );
        assert_prepares(&assembly);
    }

    /// Walled two-body housing sharing the harness frame contours.
    fn two_body_seed(revision: u64, contours: Vec<Contour>) -> Vec<CaseIR> {
        vec![
            walled_seed(
                revision,
                "bottom",
                BodyRole::BottomCase,
                -10.0,
                8.0,
                &contours,
            ),
            walled_seed(revision, "top-case", BodyRole::TopCase, 0.0, 6.0, &contours),
        ]
    }

    fn walled_seed(
        revision: u64,
        id: &str,
        role: BodyRole,
        z: f64,
        wall_height: f64,
        contours: &[Contour],
    ) -> CaseIR {
        CaseIR {
            revision,
            body: CaseBody {
                id: id.into(),
                name: id.into(),
                role: Some(role),
                z: Some(z),
                wall_height: Some(wall_height),
                wall_thickness: Some(2.0),
                thickness: 2.0,
                clearance: 0.0,
                kind: CaseKind::Tray,
                board_id: "board".into(),
                ..CaseBody::default()
            },
            contours: contours.to_vec(),
        }
    }

    #[test]
    fn port_insert_settles_across_a_straddled_seam() {
        let mut config = configuration("board");
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("usb-insert", "mcu"));
        let harness = Harness::new(config);
        // Port corridor through the shared wall (y = 40) spanning z = [-6, 2]:
        // bottom covers [-10, 0], top-case covers [0, 8].
        let automatic = vec![AutoPort {
            part_id: "mcu".into(),
            max_reach: 24.0,
            corner_radius: 0.0,
            opening: CaseOpening {
                points: vec![
                    Vec2 { x: 35.0, y: 20.0 },
                    Vec2 { x: 35.0, y: 40.05 },
                    Vec2 { x: 45.0, y: 40.05 },
                    Vec2 { x: 45.0, y: 20.0 },
                ],
                z: -6.0,
                height: 8.0,
            },
        }];
        let mut out = CompiledEnclosure {
            bodies: two_body_seed(harness.document.revision, harness.contours.clone()),
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&automatic), &mut out);
        let shell = out
            .bodies
            .iter()
            .find(|body| body.body.id == "usb-insert")
            .expect("pre-allocated insert shell");
        assert_eq!(shell.body.role, Some(BodyRole::PortInsert));
        assert!(shell.contours.is_empty());

        let mut findings = Vec::new();
        super::super::super::ports::fit_openings(
            &mut out.bodies,
            &automatic,
            &harness.config.attachments.port_inserts,
            false,
            &mut findings,
        );
        assert!(findings.is_empty(), "{findings:?}");
        let shell = out
            .bodies
            .iter()
            .find(|body| body.body.id == "usb-insert")
            .expect("settled insert shell");
        assert_eq!(shell.contours.len(), 1);
        assert_eq!(shell.contours[0].points.len(), 4);
        assert!(shell.body.z.is_some());
        assert_eq!(shell.body.thickness, 4.5);
        assert!(
            crate::case::prepare(&CaseAssemblyIR {
                revision: harness.document.revision,
                bodies: out.bodies.clone(),
            })
            .is_ok(),
            "settled inserts prepare cleanly"
        );
    }

    #[test]
    fn port_insert_for_an_unknown_port_warns() {
        let mut config = configuration("board");
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("usb-insert", "ghost"));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure {
            bodies: two_body_seed(harness.document.revision, harness.contours.clone()),
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&[]), &mut out);
        assert_eq!(out.diagnostics.len(), 1);
        assert_eq!(out.diagnostics[0].id, "mechanical:port-insert-unknown-port");
        assert!(out.bodies.iter().all(|body| body.body.id != "usb-insert"));
    }

    #[test]
    fn daughterboard_usb_c_port_accepts_a_matching_insert() {
        let mut config = configuration("board");
        config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("db-insert", "db1:usb-c"));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure {
            bodies: two_body_seed(harness.document.revision, harness.contours.clone()),
            ..CompiledEnclosure::default()
        };
        compile_attachments(&harness.context(&[]), &mut out);
        assert_eq!(out.extra_ports.len(), 1);
        assert!(
            out.bodies.iter().any(|body| body.body.id == "db-insert"),
            "insert shell allocated for the daughterboard corridor: {:?}",
            out.diagnostics
        );
    }

    fn side_panel_spec(id: &str, side: AttachmentSide) -> SidePanelSpec {
        SidePanelSpec {
            id: id.into(),
            name: format!("{id} panel"),
            side,
            thickness: 1.5,
            inset: 2.0,
        }
    }

    #[test]
    fn side_panels_mount_every_side_with_valid_poses() {
        let (assembly, _) = resolve_with(|config| {
            for (id, side) in [
                ("rear", AttachmentSide::Rear),
                ("front", AttachmentSide::Front),
                ("left", AttachmentSide::Left),
                ("right", AttachmentSide::Right),
            ] {
                config
                    .attachments
                    .side_panels
                    .push(side_panel_spec(id, side));
            }
        });
        assert_prepares(&assembly);
        for id in ["rear", "front", "left", "right"] {
            let panel = body(&assembly, &format!("side-panel:{id}"));
            assert_eq!(panel.body.role, Some(BodyRole::SidePanel));
            assert_eq!(panel.body.kind, CaseKind::Plate);
            assert_eq!(panel.body.thickness, 1.5);
            assert!(
                panel.body.pose.validate().is_ok(),
                "{id} pose must be right-handed orthonormal"
            );
            assert!(
                !panel.body.pose.is_identity(),
                "{id} panel pose must be non-identity"
            );
            // Local `[0..length] x [0..height]` construction frame.
            let (lo, hi) = crate::geometry2d::points_bounds(&panel.contours[0].points);
            assert_eq!((lo.x, lo.y), (0.0, 0.0));
            assert!(hi.x > 0.0 && hi.y > 0.0);
        }
    }

    #[test]
    fn side_panel_poses_land_on_their_walls() {
        let mut config = configuration("board");
        config
            .attachments
            .side_panels
            .push(side_panel_spec("rear", AttachmentSide::Rear));
        let harness = Harness::new(config);
        let mut out = CompiledEnclosure::default();
        compile_attachments(&harness.context(&[]), &mut out);
        let panel = out
            .bodies
            .iter()
            .find(|body| body.body.id == "side-panel:rear")
            .expect("rear panel");
        let pose = &panel.body.pose;
        assert!(pose.validate().is_ok());
        // Local origin lands on the rear wall face (y = 40); local +Z exits.
        assert!((pose.origin.y - 40.0).abs() < 1e-9);
        assert_eq!(
            pose.transform_vector(Vec3 {
                x: 0.0,
                y: 0.0,
                z: 1.0
            }),
            Vec3 {
                x: 0.0,
                y: 1.0,
                z: 0.0
            }
        );
        // The far local corner maps back inside the enclosure footprint.
        let (lo, hi) = crate::geometry2d::points_bounds(&panel.contours[0].points);
        let far = pose.transform_point(Vec3 {
            x: hi.x,
            y: hi.y,
            z: 0.0,
        });
        assert!((far.x - 2.0).abs() < 1e-9);
        assert!((far.y - 40.0).abs() < 1e-9);
        assert!(far.z > harness.datums.bottom_z);
        let _ = lo;
    }

    #[test]
    fn invalid_specs_are_skipped_with_warnings() {
        let (assembly, _) = resolve_with(|config| {
            config.attachments.badges.push(BadgeSpec {
                width: 0.0,
                ..badge_spec("broken", AttachmentSide::Top)
            });
            config.attachments.daughterboard = Some(DaughterboardSpec {
                depth: f64::NAN,
                ..daughterboard_spec(DaughterboardPreset::Custom)
            });
            config.attachments.side_panels.push(SidePanelSpec {
                thickness: -1.0,
                ..side_panel_spec("broken", AttachmentSide::Rear)
            });
        });
        assert!(has_diagnostic(&assembly, "mechanical:badge-invalid"));
        assert!(has_diagnostic(
            &assembly,
            "mechanical:daughterboard-invalid"
        ));
        assert!(has_diagnostic(&assembly, "mechanical:side-panel-invalid"));
        assert_prepares(&assembly);
    }
