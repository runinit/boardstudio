use super::*;
use crate::mechanical::datums::EnclosureDatums;
use crate::mechanical::joints::{apply_compiled_joints, compile_joints};
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::ports::apply_ports;
use crate::test_support::*;
use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;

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
        let datums = EnclosureDatums::solve(crate::mechanical::datums::DatumSolveInput::new(
            &config, -8.0,
        ));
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
            battery_mount: None,
            prior_blocked: false,
            underside_tilt: None,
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
    let assembly = crate::resolve::resolve(&document, &contours);
    (assembly, config)
}

fn has_diagnostic(assembly: &MechanicalAssembly, id: &str) -> bool {
    assembly.diagnostics.iter().any(|finding| finding.id == id)
}

fn assert_prepares(assembly: &MechanicalAssembly) {
    crate::test_support::assert_prepares(assembly);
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

/// Ops-carrying bottom shell over the harness frame for attachment tests.
fn ops_bottom_seed(harness: &Harness) -> CaseIR {
    ShellBuilder::walled_tub(
        harness.document.revision,
        "bottom",
        "bottom",
        "board",
        harness.datums.bottom_z,
        harness.datums.floor_z,
        harness.datums.floor_z + 6.0,
        2.0,
        None,
        None,
        harness.contours.clone(),
    )
    .expect("seed bottom shell")
    .build()
}

/// Ops-carrying top shell over the harness frame for attachment tests.
fn ops_top_seed(harness: &Harness, z_base: f64) -> CaseIR {
    let mut shell = ShellBuilder::multi_band_shell(
        harness.document.revision,
        "top-case",
        "top-case",
        "board",
        BodyRole::TopCase,
        z_base,
        2.0,
        harness.contours.clone(),
    );
    shell
        .extrude_band("shell-stock", &harness.contours, z_base, z_base + 8.0)
        .expect("seed top stock");
    shell.build()
}

/// Lower harness joints onto the compiled bodies, like Stage 3 does.
fn apply_harness_joints(out: &mut CompiledEnclosure, config: &MechanicalConfiguration) {
    let compiled = compile_joints(&out.joints, &out.bodies, config);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "{:?}",
        compiled.diagnostics
    );
    apply_compiled_joints(&mut out.bodies, &compiled);
}

fn find_body<'a>(out: &'a CompiledEnclosure, id: &str) -> &'a CaseIR {
    out.bodies
        .iter()
        .find(|body| body.body.id == id)
        .unwrap_or_else(|| panic!("missing body {id}"))
}

#[test]
fn empty_attachments_emit_nothing() {
    let (assembly, _) = resolve_with(|_| {});
    assert!(
        assembly.case.bodies.iter().all(|body| !matches!(
            body.body.role,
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
    let mut config = configuration("board");
    config.attachments.weights.push(weight_spec("brass", true));
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure {
        bodies: vec![ops_bottom_seed(&harness)],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&[]), &mut out);
    apply_harness_joints(&mut out, &harness.config);

    let bottom_z = harness.datums.bottom_z;
    let weight = find_body(&out, "weight:brass");
    assert_eq!(weight.body.name, "brass weight");
    assert_eq!(weight.body.role, BodyRole::Weight);
    assert_eq!(weight.body.z, Some(bottom_z));
    assert_eq!(weight.body.thickness, 3.0);
    let (lo, hi) = crate::geometry2d::points_bounds(&weight.contours[0].points);
    assert!((lo.x - 20.0).abs() < 1e-9);
    assert!((hi.x - 60.0).abs() < 1e-9);
    assert!((lo.y - 10.0).abs() < 1e-9);
    assert!((hi.y - 30.0).abs() < 1e-9);
    assert!(
        weight.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::Extrude { z_min, z_max, .. }
            if *z_min == bottom_z && *z_max == bottom_z + 3.0
        )),
        "weight body extrudes its stock: {:?}",
        weight.body.ops
    );

    let expected_pocket_depth = (harness.datums.bottom_thickness - 0.8).clamp(0.4, 3.0);
    let bottom = find_body(&out, "bottom");
    let pocket = bottom
        .body
        .ops
        .iter()
        .find(|op| {
            matches!(
                op,
                BodyOp::SubtractPrism {
                    z_min, z_max, semantic: Some(FeatureSemantic::WeightPocket), ..
                } if *z_min == bottom_z
                    && (*z_max - *z_min - expected_pocket_depth).abs() < 1e-9
            ) && op.id().starts_with("weight-pocket:brass")
        })
        .expect("weight pocket cut in bottom");
    assert!(
        matches!(pocket, BodyOp::SubtractPrism { ring, .. } if ring.segments.len() == 4),
        "4-corner pocket ring: {pocket:?}"
    );

    let seats = bottom
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("seat:weight-fastener:brass"))
        })
        .count();
    assert_eq!(seats, 4);
    let weight_holes = weight
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(
                op,
                BodyOp::SubtractCylinder { id, radius, .. }
                if id.starts_with("hole:weight-fastener:brass:")
                    && (*radius * 2.0 - FASTENER_HOLE_DIAMETER).abs() < 1e-9
            )
        })
        .count();
    assert_eq!(weight_holes, 4);

    let layer = out
        .stack
        .iter()
        .find(|layer| layer.id == "weight:brass")
        .expect("weight stack layer");
    assert_eq!((layer.z, layer.thickness), (bottom_z, 3.0));
    let compiled = compile_joints(&out.joints, &out.bodies, &harness.config);
    assert!(
        compiled.pcb_requirements.is_empty(),
        "weight fasteners need no PCB holes"
    );
}

#[test]
fn exposed_weight_skips_its_pocket_once_under_an_underside_tilt() {
    let mut config = configuration("board");
    config.attachments.weights.push(weight_spec("brass", true));
    let harness = Harness::new(config);
    let no_ports: Vec<AutoPort> = Vec::new();
    let mut ctx = harness.context(&no_ports);
    ctx.underside_tilt = crate::mechanical::tilt::SlopedUnderside::from_typing_angle(
        6.0,
        Vec2 { x: 40.0, y: 0.0 },
        harness.datums.bottom_z,
    );
    let mut out = CompiledEnclosure {
        bodies: vec![ops_bottom_seed(&harness)],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&ctx, &mut out);
    // The horizontal pocket would be buried by the wedge clip, so exactly one
    // notice replaces it; the sculpting pass seats the weight on the slope.
    let notices = out
        .diagnostics
        .iter()
        .filter(|finding| finding.id == "mechanical:typing-wedge-exposed-weight")
        .count();
    assert_eq!(notices, 1, "{:?}", out.diagnostics);
    assert!(
        !find_body(&out, "bottom").body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::WeightPocket),
                ..
            }
        )),
        "no buried pocket under the tilt"
    );
    // Recessed weights keep their floor pockets even when tilted.
    let mut config = configuration("board");
    config.attachments.weights.push(weight_spec("steel", false));
    let harness = Harness::new(config);
    let no_ports: Vec<AutoPort> = Vec::new();
    let mut ctx = harness.context(&no_ports);
    ctx.underside_tilt = crate::mechanical::tilt::SlopedUnderside::from_typing_angle(
        6.0,
        Vec2 { x: 40.0, y: 0.0 },
        harness.datums.bottom_z,
    );
    let mut out = CompiledEnclosure {
        bodies: vec![ops_bottom_seed(&harness)],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&ctx, &mut out);
    assert!(
        out.diagnostics
            .iter()
            .all(|finding| finding.id != "mechanical:typing-wedge-exposed-weight")
    );
    assert!(
        find_body(&out, "bottom").body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::WeightPocket),
                ..
            }
        )),
        "recessed pocket survives the tilt"
    );
}

#[test]
fn recessed_weight_sits_on_the_cavity_floor() {
    let mut config = configuration("board");
    config.attachments.weights.push(weight_spec("steel", false));
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure {
        bodies: vec![ops_bottom_seed(&harness)],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&[]), &mut out);
    let floor_z = harness.datums.floor_z;
    let expected_recess = (harness.datums.bottom_thickness - 0.8).clamp(0.4, 3.0);
    let expected_z = floor_z - expected_recess;
    let weight = find_body(&out, "weight:steel");
    let weight_z = weight.body.z.unwrap();
    assert!(
        (weight_z - expected_z).abs() < 1e-9,
        "recessed weight seats into the bottom floor: {weight_z} vs {expected_z}"
    );
    let bottom = find_body(&out, "bottom");
    assert!(
        bottom.body.ops.iter().any(|op| {
            matches!(
                op,
                BodyOp::SubtractPrism {
                    z_min, z_max, semantic: Some(FeatureSemantic::WeightPocket), ..
                } if (*z_min - expected_z).abs() < 1e-9
                    && (*z_max - *z_min - expected_recess).abs() < 1e-9
            )
        }),
        "recessed pocket milled into bottom floor: {:?}",
        bottom.body.ops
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
    assert!(body(&assembly, "weight:huge").body.role == BodyRole::Weight);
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
    bottom.body.role = BodyRole::BottomCase;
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
        assert!((joint.z_from - (harness.datums.bottom_z + expected_pocket_depth)).abs() < 1e-9);
        assert_eq!(joint.z_to, harness.datums.floor_z);
        assert!(joint.axis.z > 0.0);
    }
}

#[test]
fn badges_cover_all_sides_with_valid_poses() {
    let mut config = configuration("board");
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
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure {
        bodies: vec![ops_bottom_seed(&harness)],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&[]), &mut out);
    for id in ["top", "bottom", "front", "rear", "left", "right"] {
        let badge = find_body(&out, &format!("badge:{id}"));
        assert_eq!(badge.body.role, BodyRole::Badge);
        assert_eq!(badge.body.thickness, 1.0);
        assert!(
            badge.body.pose.validate().is_ok(),
            "{id} pose must be right-handed orthonormal"
        );
        assert!(
            badge.body.ops.iter().any(|op| matches!(
                op,
                BodyOp::Extrude { z_min, z_max, .. }
                if (*z_max - *z_min - 1.0).abs() < 1e-9
            )),
            "{id} badge extrudes its stock: {:?}",
            badge.body.ops
        );
    }
    // Flat badges stay in world XY; wall badges carry a rotated frame.
    assert!(find_body(&out, "badge:top").body.pose.is_identity());
    assert!(find_body(&out, "badge:bottom").body.pose.is_identity());
    for id in ["front", "rear", "left", "right"] {
        assert!(
            !find_body(&out, &format!("badge:{id}"))
                .body
                .pose
                .is_identity(),
            "{id} badge pose must be non-identity"
        );
    }
    // The tray housing has no top case, so the top badge sits proud with a
    // warning while the bottom badge recesses into the bottom shell.
    assert!(
        out.diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:badge-no-host"),
        "{:?}",
        out.diagnostics
    );
    let bottom_z = harness.datums.bottom_z;
    assert_eq!(find_body(&out, "badge:bottom").body.z, Some(bottom_z));
    let bottom = find_body(&out, "bottom");
    assert!(
        bottom.body.ops.iter().any(|op| {
            matches!(
                op,
                BodyOp::SubtractPrism {
                    z_min, z_max, semantic: Some(FeatureSemantic::ReliefSlot), ..
                } if *z_min == bottom_z && *z_max == bottom_z + 1.0
            ) && op.id().starts_with("badge:bottom")
        }),
        "bottom badge pocket: {:?}",
        bottom.body.ops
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
    let mut config = configuration("board");
    config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::Custom));
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure {
        bodies: vec![ops_bottom_seed(&harness)],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&[]), &mut out);
    apply_harness_joints(&mut out, &harness.config);
    let bottom = find_body(&out, "bottom");
    let floor_z = harness.datums.floor_z;
    // Standoffs sit intact on the solid bottom floor without a cavity-level pocket
    // deleting them across the same Z span (H1).
    assert!(
        !bottom.body.ops.iter().any(|op| {
            matches!(
                op,
                BodyOp::SubtractPrism { z_min, z_max, .. }
                if (*z_min - floor_z).abs() < 1e-9 && (*z_max - *z_min - 1.6).abs() < 1e-9
            )
        }),
        "daughterboard cavity pocket must not delete standoffs: {:?}",
        bottom.body.ops
    );
    // Four standoff bosses with blind top-entry seat bores (no through
    // drills: a through bore would punch the case floor under the boss).
    let bosses = bottom
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(op, BodyOp::UnionCylinder { id, .. } if id.starts_with("boss:daughterboard-mount:db1:"))
        })
        .count();
    assert_eq!(bosses, 4);
    let seats = bottom
        .body
        .ops
        .iter()
        .filter(|op| {
            matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("seat:daughterboard-mount:db1:"))
        })
        .count();
    assert_eq!(seats, 4);
    assert!(
        !bottom.body.ops.iter().any(|op| {
            matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("hole:daughterboard-mount:db1:"))
        }),
        "blind standoff drills stay suppressed: {:?}",
        bottom.body.ops
    );
    let compiled = compile_joints(&out.joints, &out.bodies, &harness.config);
    assert!(
        compiled.pcb_requirements.is_empty(),
        "daughterboard mounts need no PCB holes"
    );
}

#[test]
fn two_piece_with_lip_and_integrated_plate_compose_cleanly_with_attachments() {
    // Seeded two-shell composition: weights pocket the bottom, daughterboard
    // standoffs boss it, and the USB-C corridor cuts wherever it straddles.
    let mut config = configuration("board");
    config.bottom_thickness = 3.0;
    config.attachments.weights.push(WeightBaySpec {
        thickness: 1.5,
        ..weight_spec("brass", true)
    });
    config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure {
        bodies: vec![
            ops_bottom_seed(&harness),
            ops_top_seed(&harness, harness.datums.floor_z + 6.0),
        ],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&[]), &mut out);
    assert!(
        !out.diagnostics
            .iter()
            .any(|f| f.id == "mechanical:weight-footprint"),
        "ops shells must keep footprint contours so weights do not falsely warn: {:?}",
        out.diagnostics
    );
    apply_harness_joints(&mut out, &harness.config);
    let mut findings = Vec::new();
    let extra_ports = std::mem::take(&mut out.extra_ports);
    apply_ports(
        &mut out.bodies,
        &[],
        &extra_ports,
        &harness.config.attachments.port_inserts,
        &harness.config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let bottom = find_body(&out, "bottom");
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
    let has_port = out.bodies.iter().any(|b| {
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
    assert!(
        port.cable.is_some(),
        "fixed daughterboard USB must still sweep the overmold"
    );
    // Bay center (40, 20), rear edge y = 30; the corridor runs from just
    // inside the bay through the rear wall face (y = 40).
    assert_eq!(port.opening.points.len(), 4);
    let (lo, hi) = crate::geometry2d::points_bounds(&port.opening.points);
    assert!(lo.y < 30.0);
    assert!(hi.y > 40.0);
    // Finished 13.35 overmold (was 12.0 receptacle); rectangular, zero travel.
    assert!((hi.x - lo.x - 13.35).abs() < 1e-9);
    assert!((lo.x + hi.x - 80.0).abs() < 1e-9);
    assert_eq!(port.corner_radius, 0.0);
    let floor_z = harness.datums.floor_z;
    // Bottom -0.5 (overmold centered on the 12x6.5 datum at 3.25); exactly
    // 7.5 tall. Fixed mount: zero gasket travel.
    assert!((port.opening.z - (floor_z + 1.6 - 0.5)).abs() < 1e-9);
    assert!((port.opening.height - 7.5).abs() < 1e-9);
}

#[test]
fn daughterboard_usb_c_corridor_ignores_gasket_travel() {
    let mut config = configuration("board");
    config.attachments.daughterboard = Some(daughterboard_spec(DaughterboardPreset::UnifiedC3));
    config.architecture = crate::test_support::snug_plate_tab_gasket();
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure::default();
    compile_attachments(&harness.context(&[]), &mut out);
    assert_eq!(out.extra_ports.len(), 1);
    let port = &out.extra_ports[0];
    // Rigid-equivalent span: the bay is screwed to the floor, so gasket travel
    // adds nothing to the finished 7.5 mm envelope.
    assert!((port.opening.height - 7.5).abs() < 1e-9);
    let floor_z = harness.datums.floor_z;
    assert!((port.opening.z - (floor_z + 1.6 - 0.5)).abs() < 1e-9);
}

// A daughterboard bay deeper than `max_recess_mm` from the rear wall blocks
// with an Error and emits no corridor, like the board ports.
#[test]
fn daughterboard_bay_beyond_max_recess_blocks() {
    use crate::model::DaughterboardSpec;
    let mut config = configuration("board");
    // Bay pushed 30 mm forward (offset y -30): anchor y = 20 - 30 + 10 = 0,
    // reach to the rear wall (y 40) is 40 mm, beyond the 12.0 default.
    config.attachments.daughterboard = Some(DaughterboardSpec {
        offset: crate::model::Vec2 { x: 0.0, y: -30.0 },
        ..daughterboard_spec(DaughterboardPreset::UnifiedC3)
    });
    let harness = Harness::new(config);
    let mut out = CompiledEnclosure::default();
    compile_attachments(&harness.context(&[]), &mut out);
    assert!(out.extra_ports.is_empty(), "blocked bay emits no corridor");
    assert_eq!(out.diagnostics.len(), 1);
    assert_eq!(
        out.diagnostics[0].id,
        "mechanical:usb-recess-blocked:db1:usb-c"
    );
    assert_eq!(out.diagnostics[0].severity, crate::model::Severity::Error);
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
fn port_insert_for_a_missing_port_warns_and_omits_the_shell() {
    let (assembly, _) = resolve_with(|config| {
        config
            .attachments
            .port_inserts
            .push(port_insert_spec("usb-insert", "mcu"));
    });
    // No MCU part means no "mcu" port; single-body housings now settle real
    // ports, so the unknown reference (not the body count) warns.
    assert!(has_diagnostic(
        &assembly,
        "mechanical:port-insert-unknown-port"
    ));
    assert!(
        assembly
            .case
            .bodies
            .iter()
            .all(|body| body.body.role != BodyRole::PortInsert),
        "no unsettled shell without a port"
    );
    assert_prepares(&assembly);
}

// Single-body housings settle inserts through the unified Stage 3 path: the
// shell allocates, the pocket widens, and the plug cuts its aperture.
#[test]
fn port_insert_settles_on_a_single_body_housing() {
    let mut config = configuration("board");
    config.attachments.port_inserts.push(PortInsertSpec {
        height: 8.0,
        ..port_insert_spec("usb-insert", "mcu")
    });
    let harness = Harness::new(config);
    let automatic = vec![AutoPort {
        part_id: "mcu".into(),
        max_reach: 24.0,
        corner_radius: 0.0,
        cable: None,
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
        bodies: vec![walled_seed(
            harness.document.revision,
            "bottom",
            BodyRole::BottomCase,
            -10.0,
            8.0,
            &harness.contours,
        )],
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&automatic), &mut out);
    assert!(
        out.bodies.iter().any(|body| body.body.id == "usb-insert"),
        "single-body housing allocates the insert shell: {:?}",
        out.diagnostics
    );
    let mut findings = Vec::new();
    apply_ports(
        &mut out.bodies,
        &automatic,
        &[],
        &harness.config.attachments.port_inserts,
        &harness.config,
        &mut findings,
    );
    assert!(findings.is_empty(), "{findings:?}");
    let shell = out
        .bodies
        .iter()
        .find(|body| body.body.id == "usb-insert")
        .expect("settled single-body plug");
    assert_eq!(shell.body.thickness, 8.0);
    assert!(
        shell.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            }
        )),
        "single-body plug cuts its aperture: {:?}",
        shell.body.ops
    );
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
    let ops =
        crate::case::grouped_extrude_ops(contours, id, "shell-stock", z, z + 2.0 + wall_height)
            .unwrap();
    CaseIR {
        revision,
        body: CaseBody {
            id: id.into(),
            name: id.into(),
            role,
            z: Some(z),
            thickness: 2.0,
            ops,
            board_id: "board".into(),
            ..CaseBody::default()
        },
        contours: contours.to_vec(),
    }
}

/// Ops-carrying two-body housing sharing the harness frame contours.
fn two_ops_body_seed(harness: &Harness) -> Vec<CaseIR> {
    vec![
        ShellBuilder::walled_tub(
            harness.document.revision,
            "bottom",
            "bottom",
            "board",
            -10.0,
            -8.0,
            0.0,
            2.0,
            None,
            None,
            harness.contours.clone(),
        )
        .expect("seed bottom shell")
        .build(),
        ops_top_seed(harness, 0.0),
    ]
}

#[test]
fn port_insert_settles_across_a_straddled_seam() {
    let mut config = configuration("board");
    // Lane B: the pocket must contain the 10 x 8 mm corridor plus DFM walls,
    // so the insert is 14 x 8 mm (the 4.5 mm helper would mark a blank).
    config.attachments.port_inserts.push(PortInsertSpec {
        height: 8.0,
        ..port_insert_spec("usb-insert", "mcu")
    });
    let harness = Harness::new(config);
    // Port corridor through the shared wall (y = 40) spanning z = [-6, 2]:
    // bottom covers [-10, 0], top-case covers [0, 8].
    let automatic = vec![AutoPort {
        part_id: "mcu".into(),
        max_reach: 24.0,
        corner_radius: 0.0,
        cable: None,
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
        bodies: two_ops_body_seed(&harness),
        ..CompiledEnclosure::default()
    };
    compile_attachments(&harness.context(&automatic), &mut out);
    let shell = out
        .bodies
        .iter()
        .find(|body| body.body.id == "usb-insert")
        .expect("pre-allocated insert shell");
    assert_eq!(shell.body.role, BodyRole::PortInsert);
    assert!(shell.contours.is_empty());

    let mut findings = Vec::new();
    apply_ports(
        &mut out.bodies,
        &automatic,
        &[],
        &harness.config.attachments.port_inserts,
        &harness.config,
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
    // The settled plug spans the full corridor: z = -6 + (8 - 8) / 2.
    assert_eq!(shell.body.z, Some(-6.0));
    assert_eq!(shell.body.thickness, 8.0);
    assert!(
        shell.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::Extrude { z_min, z_max, .. }
            if (*z_min - -6.0).abs() < 1e-9 && (*z_max - 2.0).abs() < 1e-9
        )),
        "settled plug extrudes its stock: {:?}",
        shell.body.ops
    );
    // Lane B through-aperture: the 10 mm corridor slots the 14 mm plug.
    assert!(
        shell.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::PortCutout),
                z_min,
                z_max,
                ..
            } if (*z_min - -6.0).abs() < 1e-9 && (*z_max - 2.0).abs() < 1e-9
        )),
        "settled plug cuts its through-aperture: {:?}",
        shell.body.ops
    );
    // Both housings take exact Z-clipped shares of the corridor.
    for (id, z_min, z_max) in [("bottom", -6.0, 0.0), ("top-case", 0.0, 2.0)] {
        let housing = find_body(&out, id);
        assert!(
            housing.body.ops.iter().any(|op| {
                matches!(
                    op,
                    BodyOp::SubtractPrism {
                        z_min: lo,
                        z_max: hi,
                        semantic: Some(FeatureSemantic::PortCutout),
                        ..
                    } if (*lo - z_min).abs() < 1e-9 && (*hi - z_max).abs() < 1e-9
                )
            }),
            "{id} housing cut: {:?}",
            housing.body.ops
        );
    }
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
        assert_eq!(panel.body.role, BodyRole::SidePanel);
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
