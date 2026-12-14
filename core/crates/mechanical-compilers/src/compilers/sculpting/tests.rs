use super::*;
use crate::geometry2d::{contour_bounds, points_bounds};
use crate::mechanical::part_geometry::battery_keepout;
use crate::mechanical::resolve;
use crate::test_support::{
    BodyDetails, assert_close, assert_prepares, body, body_by_role, configuration, definition,
    framed_sandwich_layers, part_at, profile, rectangle, rectangle_gasket_fixture, switch_document,
    two_piece_spec,
};
use boardstudio_core_mechanical_base::mechanical::shell_builder::has_arcs;

fn pcb() -> Vec<Contour> {
    vec![rectangle(0.0, 0.0, 60.0, 40.0)]
}

fn tray_doc(profile: ExteriorProfileSpec, panels: Vec<SidePanelSpec>) -> ProjectDoc {
    let mut doc = switch_document(vec![], vec![]);
    let mut config = configuration("board");
    config.exterior_profile = profile;
    config.attachments.side_panels = panels;
    doc.mechanical = Some(config);
    doc
}

fn two_piece_doc(profile: ExteriorProfileSpec) -> ProjectDoc {
    arch_doc(
        EnclosureArchitecture::TwoPiece {
            spec: two_piece_spec(4.0, None, None),
        },
        profile,
    )
}

fn signed_plane_distance(origin: &Vec3, normal: &Vec3, p: Vec3) -> f64 {
    (p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y + (p.z - origin.z) * normal.z
}

fn has_warning(assembly: &MechanicalAssembly, id: &str) -> bool {
    assembly
        .diagnostics
        .iter()
        .any(|finding| finding.id == id && finding.severity == Severity::Warning)
}

fn clip_plane<'a>(
    shell: &'a CaseIR,
    id: &str,
) -> (&'a Vec3, &'a Vec3, &'a Option<FeatureSemantic>) {
    shell
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::ClipPlane {
                id: op_id,
                origin,
                normal,
                semantic,
            } if op_id == id => Some((origin, normal, semantic)),
            _ => None,
        })
        .unwrap()
}

#[test]
fn default_profile_adds_no_sculpting_operations() {
    let doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    for shell in &assembly.case.bodies {
        assert!(
            !shell
                .body
                .ops
                .iter()
                .any(|op| matches!(op, BodyOp::ClipPlane { .. } | BodyOp::CrossBore { .. })),
            "{} carries sculpting ops",
            shell.body.id
        );
    }
    assert!(
        assembly.diagnostics.iter().all(|finding| {
            !finding.id.starts_with("mechanical:typing-wedge")
                && !finding.id.starts_with("mechanical:exterior-chamfer")
                && !finding.id.starts_with("mechanical:sculpting-")
        }),
        "{:?}",
        assembly.diagnostics
    );
}

#[test]
fn typing_wedge_slopes_down_toward_the_rear() {
    let doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    assert!(!bottom.body.ops.is_empty());
    // Contours stay intact so preparation still populates DFM regions.
    assert!(!bottom.contours.is_empty());
    let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    let theta = 6.0f64.to_radians();
    assert_close(normal.x, 0.0);
    assert_close(normal.y, -theta.sin());
    assert_close(normal.z, -theta.cos());
    // Sign check: a kept point on the rear plane scores `<= 0` while a
    // point below the front plane (removed wedge) scores `> 0`.
    let (lo, hi) = contour_bounds(&bottom.contours);
    let z_front = origin.z;
    let z_rear = z_front - (hi.y - lo.y) * theta.tan();
    let rear_bottom = Vec3 {
        x: (lo.x + hi.x) / 2.0,
        y: hi.y,
        z: z_rear,
    };
    let front_below = Vec3 {
        x: (lo.x + hi.x) / 2.0,
        y: lo.y,
        z: z_front - 1.0,
    };
    assert!(
        signed_plane_distance(origin, normal, rear_bottom) <= 1e-9,
        "rear bottom must be kept"
    );
    assert!(
        signed_plane_distance(origin, normal, front_below) > 0.0,
        "below-front must be removed"
    );
    assert_prepares(&assembly);
}

#[test]
fn front_chin_height_clamps_with_a_warning_when_the_floor_thins() {
    let doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            front_chin_height_mm: Some(2.0),
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:typing-wedge-chin"),
        "{:?}",
        assembly.diagnostics
    );
    assert_prepares(&assembly);
}

#[test]
fn typing_wedge_seats_exposed_weights_flush_on_the_slope() {
    let mut doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let config = doc.mechanical.as_mut().unwrap();
    config.attachments.weights.push(WeightBaySpec {
        id: "brass".into(),
        name: "Brass".into(),
        exposed: true,
        width: 40.0,
        depth: 20.0,
        thickness: 3.0,
        offset: Vec2 { x: 0.0, y: 0.0 },
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let weight = body(&assembly, "weight:brass");
    assert!(!weight.body.pose.is_identity());
    assert!(weight.body.pose.validate().is_ok());
    // Local `+Z` aligns with the sloped plane normal `(0, sin, cos)`.
    let theta = 6.0f64.to_radians();
    let z_axis = weight.body.pose.z_axis;
    assert_close(z_axis.x, 0.0);
    assert_close(z_axis.y, theta.sin());
    assert_close(z_axis.z, theta.cos());
    assert_prepares(&assembly);
}

#[test]
fn top_and_bottom_chamfers_emit_continuous_perimeter_bevels() {
    let doc = two_piece_doc(ExteriorProfileSpec {
        top_chamfer_mm: 1.0,
        bottom_chamfer_mm: 1.0,
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    for (body_id, op_id, expected_top) in [
        ("top-case", "chamfer:top", true),
        ("bottom", "chamfer:bottom", false),
    ] {
        let shell = body(&assembly, body_id);
        let found = shell.body.ops.iter().find_map(|op| match op {
            BodyOp::PerimeterChamfer {
                id,
                size,
                top,
                target_normal,
                semantic,
            } if id == op_id => Some((*size, *top, *target_normal, *semantic)),
            _ => None,
        });
        assert_eq!(
            found,
            Some((
                1.0,
                expected_top,
                None,
                Some(FeatureSemantic::ExteriorChamfer)
            )),
            "{body_id} missing expected flat PerimeterChamfer {op_id}"
        );
    }
    // An oversized chamfer clamps to the wall instead of piercing it.
    let doc = two_piece_doc(ExteriorProfileSpec {
        top_chamfer_mm: 10.0,
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:exterior-chamfer-clamp"),
        "{:?}",
        assembly.diagnostics
    );
    assert_prepares(&assembly);
}

#[test]
fn integrated_plate_routes_top_chamfer_onto_the_plate_lid() {
    // Rigid integrated-plate routes the top chamfer onto the `plate` lid
    // rather than the buried bottom sheet.
    use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;
    let doc = arch_doc(
        EnclosureArchitecture::Rigid {
            integrated_plate_frame: true,
            bottom_style: MechanicalBottomStyle::Sheet,
            middle_frame: false,
        },
        ExteriorProfileSpec {
            top_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        },
    );
    let config = doc.mechanical.clone().expect("mechanical config");
    let contours = vec![rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut plate_builder = ShellBuilder::multi_band_shell(
        doc.revision,
        "plate",
        "plate",
        "board",
        BodyRole::Plate,
        3.5,
        1.5,
        contours.clone(),
    );
    plate_builder
        .extrude_band("shell-stock", &[rectangle(0.0, 0.0, 60.0, 40.0)], 3.5, 11.0)
        .expect("lid stock band");
    let plate = plate_builder.build();
    assert!(plate.body.is_lid_shell(), "seed must be a lid-like plate");
    let datums = crate::mechanical::datums::EnclosureDatums::solve(
        crate::mechanical::datums::DatumSolveInput::new(&config, 3.5),
    );
    let keepouts = crate::mechanical::keepouts::KeepoutMap::from_configuration(&config);
    let ctx = CompileContext {
        document: &doc,
        config: &config,
        contours: &contours,
        plate_contours: &contours,
        frame_contours: &contours,
        plate_foam_contours: &[],
        bottom_foam_contours: &[],
        profile_openings: &[],
        auto_openings: &[],
        component_volumes: &[],
        keepouts: &keepouts,
        datums: &datums,
        suspension_bosses: &[],
        prior_blocked: false,
        underside_tilt: None,
    };
    let mut bodies = vec![plate];
    let mut diagnostics = Vec::new();
    apply_exterior_chamfers(&ctx, &mut bodies, &mut diagnostics);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let found = bodies[0].body.ops.iter().find_map(|op| match op {
        BodyOp::PerimeterChamfer {
            id,
            size,
            top,
            target_normal,
            semantic,
        } if id == "chamfer:top" => Some((*size, *top, *target_normal, *semantic)),
        _ => None,
    });
    assert_eq!(
        found,
        Some((1.0, true, None, Some(FeatureSemantic::ExteriorChamfer))),
        "{:?}",
        bodies[0].body.ops
    );
}

#[test]
fn tray_routes_top_chamfer_onto_bottom_not_flat_plate() {
    // A tray build has a flat switch plate and no top case: the top chamfer
    // belongs on the bottom shell rim, never on the flat plate.
    let doc = tray_doc(
        ExteriorProfileSpec {
            top_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let has_top_chamfer = |id: &str| {
        body(&assembly, id).body.ops.iter().any(|op| {
            matches!(op, BodyOp::PerimeterChamfer { id: op_id, top: true, .. } if op_id == "chamfer:top")
        })
    };
    assert!(
        has_top_chamfer("bottom"),
        "bottom rim must take the top chamfer"
    );
    assert!(
        !has_top_chamfer("plate"),
        "flat plate must not take the top chamfer"
    );
}

#[test]
fn sloped_bottoms_apply_continuous_perimeter_chamfer_after_wedge() {
    let doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            bottom_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    let bottom = body(&assembly, "bottom");
    let wedge_pos = bottom
        .body
        .ops
        .iter()
        .position(|op| matches!(op, BodyOp::ClipPlane { id, .. } if id == "typing-wedge"))
        .expect("typing-wedge ClipPlane");
    let chamfer_pos = bottom
        .body
        .ops
        .iter()
        .position(|op| matches!(op, BodyOp::PerimeterChamfer { id, top: false, .. } if id == "chamfer:bottom"))
        .expect("chamfer:bottom PerimeterChamfer");
    assert!(
        chamfer_pos > wedge_pos,
        "PerimeterChamfer must run after typing-wedge clip so the full sloped underside bevels"
    );
    let (_, wedge_normal, _) = clip_plane(bottom, "typing-wedge");
    let chamfer_normal = bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::PerimeterChamfer {
                id,
                top: false,
                target_normal,
                ..
            } if id == "chamfer:bottom" => *target_normal,
            _ => None,
        })
        .expect("wedged bottom chamfer must emit target_normal");
    let wedge_len = (wedge_normal.x * wedge_normal.x
        + wedge_normal.y * wedge_normal.y
        + wedge_normal.z * wedge_normal.z)
        .sqrt();
    assert_close(chamfer_normal.x, wedge_normal.x / wedge_len);
    assert_close(chamfer_normal.y, wedge_normal.y / wedge_len);
    assert_close(chamfer_normal.z, wedge_normal.z / wedge_len);
    assert_prepares(&assembly);
}

#[test]
fn cherry_lip_trims_only_the_front_top_corner() {
    let lip = CherryLipSpec {
        height_mm: 2.0,
        depth_mm: 2.0,
        angle_deg: 45.0,
    };
    let doc = two_piece_doc(ExteriorProfileSpec {
        cherry_lip: Some(lip),
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let top = body(&assembly, "top-case");
    let (origin, normal, semantic) = clip_plane(top, "cherry-lip");
    assert_eq!(*semantic, Some(FeatureSemantic::ExteriorChamfer));
    let (lo, _) = contour_bounds(&top.contours);
    let angle = 45.0f64.to_radians();
    assert_close(origin.y, lo.y + 2.0);
    assert_close(normal.x, 0.0);
    assert_close(normal.y, -angle.sin());
    assert_close(normal.z, angle.cos());
    let cx = origin.x;
    let top_z = origin.z;
    // Front-top corner is removed; the bezel face and interior stay.
    assert!(
        signed_plane_distance(
            origin,
            normal,
            Vec3 {
                x: cx,
                y: lo.y,
                z: top_z
            }
        ) > 0.0
    );
    assert!(
        signed_plane_distance(
            origin,
            normal,
            Vec3 {
                x: cx,
                y: lo.y + 3.0,
                z: top_z - 1.0
            }
        ) < 0.0
    );
    assert!(
        signed_plane_distance(
            origin,
            normal,
            Vec3 {
                x: cx,
                y: lo.y,
                z: top_z - 5.0
            }
        ) < 0.0
    );
    assert_prepares(&assembly);
}

#[test]
fn side_panel_drills_two_inward_horizontal_cross_bores() {
    for side in [AttachmentSide::Left, AttachmentSide::Front] {
        let doc = tray_doc(
            ExteriorProfileSpec::default(),
            vec![SidePanelSpec {
                id: format!("trim-{side:?}").to_lowercase(),
                name: "Trim".into(),
                side,
                thickness: 1.5,
                inset: 2.0,
            }],
        );
        let assembly = resolve(&doc, &pcb());
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let bottom = body(&assembly, "bottom");
        let bores: Vec<(&Vec3, &Vec3, f64, f64, &Option<FeatureSemantic>)> = bottom
            .body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::CrossBore {
                    origin,
                    axis,
                    radius,
                    depth,
                    semantic,
                    ..
                } => Some((origin, axis, *radius, *depth, semantic)),
                _ => None,
            })
            .collect();
        assert_eq!(bores.len(), 2, "{side:?}: {bottom:?}");
        let (lo, hi) = contour_bounds(&bottom.contours);
        for (origin, axis, radius, depth, semantic) in &bores {
            assert_eq!(**semantic, Some(FeatureSemantic::CrossBore));
            assert_close(axis.z, 0.0);
            assert_close(*radius, 1.1);
            assert_close(*depth, 1.5);
            match side {
                AttachmentSide::Left => {
                    assert_close(axis.x, 1.0);
                    assert_close(origin.x, lo.x);
                }
                AttachmentSide::Front => {
                    assert_close(axis.y, 1.0);
                    assert_close(origin.y, lo.y);
                }
                _ => unreachable!(),
            }
        }
        // Bores land at 25% and 75% along the inset panel span.
        let (span_lo, span_hi) = match side {
            AttachmentSide::Left => (lo.y + 2.0, hi.y - 2.0),
            _ => (lo.x + 2.0, hi.x - 2.0),
        };
        let mut along: Vec<f64> = bores
            .iter()
            .map(|(origin, _, _, _, _)| {
                if side == AttachmentSide::Left {
                    (origin.y - span_lo) / (span_hi - span_lo)
                } else {
                    (origin.x - span_lo) / (span_hi - span_lo)
                }
            })
            .collect();
        along.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_close(along[0], 0.25);
        assert_close(along[1], 0.75);
        assert_prepares(&assembly);
    }
}

#[test]
fn banded_lid_shell_keeps_walls_below_roof() {
    // Lid shells carry one stock extrusion with the cavity hollowed below the
    // roof slab, so skirts never poke through the lid top.
    use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;
    let contours = vec![rectangle(0.0, 0.0, 60.0, 40.0)];
    let mut shell = ShellBuilder::multi_band_shell(
        0,
        "top-case",
        "top-case",
        "board",
        BodyRole::TopCase,
        2.0,
        2.0,
        contours,
    );
    shell
        .extrude_band("shell-stock", &[rectangle(0.0, 0.0, 60.0, 40.0)], 2.0, 10.0)
        .expect("lid stock band");
    shell.subtract_prism(
        "cavity:0",
        ExactRing::from_polygon(&rectangle(2.0, 2.0, 58.0, 38.0).points),
        2.0,
        8.0,
        None,
    );
    let top = shell.build();
    assert_eq!(top.body.role, BodyRole::TopCase);
    let stock = top
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::Extrude {
                id, z_min, z_max, ..
            } if id.starts_with("shell-stock:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .expect("lowered lid stock");
    let cavity = top
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::SubtractPrism {
                id, z_min, z_max, ..
            } if id.starts_with("cavity:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .expect("lowered lid cavity");
    assert_close(cavity.0, stock.0);
    assert_close(stock.1 - cavity.1, top.body.thickness);
    assert!(
        crate::case::prepare(&CaseAssemblyIR {
            revision: 0,
            bodies: vec![top],
        })
        .is_ok()
    );
}

#[test]
fn typing_wedge_seats_exposed_weight_without_a_buried_pocket() {
    // Bottom-entry hole spans to the tilt stock floor are pinned by the
    // joint-lowering tests; the wedge itself only clips, pockets, and poses.
    let mut doc = two_piece_doc(ExteriorProfileSpec {
        typing_angle_deg: 6.0,
        ..ExteriorProfileSpec::default()
    });
    let config = doc.mechanical.as_mut().unwrap();
    config.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        Mount {
            id: "closure-1".into(),
            at: Vec2 { x: 4.0, y: 20.0 },
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: Some(5.0),
            height: None,
        },
    )]);
    config.attachments.weights.push(WeightBaySpec {
        id: "brass".into(),
        name: "Brass".into(),
        exposed: true,
        width: 30.0,
        depth: 16.0,
        thickness: 3.0,
        offset: Vec2 { x: 0.0, y: 0.0 },
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    // The horizontal exposed-weight pocket is skipped (not buried) with exactly
    // one notice from the attachment pass.
    assert!(
        !bottom.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::WeightPocket),
                ..
            }
        )),
        "buried horizontal exposed weight pocket must be skipped"
    );
    assert_eq!(
        assembly
            .diagnostics
            .iter()
            .filter(|f| f.id == "mechanical:typing-wedge-exposed-weight")
            .count(),
        1,
        "{:?}",
        assembly.diagnostics
    );
    // Weight top face sits flush on the sloped underside (zero overlap into BottomCase).
    let weight = body(&assembly, "weight:brass");
    let (wlo, whi) = contour_bounds(&weight.contours);
    let cy = (wlo.y + whi.y) / 2.0;
    let z_top = weight.body.z.unwrap_or(0.0) + weight.body.thickness;
    let world_top = weight.body.pose.transform_point(Vec3 {
        x: 0.0,
        y: cy,
        z: z_top,
    });
    let (origin, normal, _) = clip_plane(bottom, "typing-wedge");
    let sd = signed_plane_distance(origin, normal, world_top);
    assert!(
        sd.abs() < 1e-6,
        "exposed weight top face must lie on wedge plane (sd={sd})"
    );
    assert_prepares(&assembly);
}

#[test]
fn wedged_bottom_chamfers_follow_sloped_underside_plane() {
    let doc = two_piece_doc(ExteriorProfileSpec {
        typing_angle_deg: 7.0,
        top_chamfer_mm: 1.0,
        bottom_chamfer_mm: 1.0,
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let (_, wedge_normal, _) = clip_plane(bottom, "typing-wedge");
    let chamfer = bottom.body.ops.iter().find_map(|op| match op {
        BodyOp::PerimeterChamfer {
            id,
            size,
            top,
            target_normal,
            semantic,
        } if id == "chamfer:bottom" => Some((*size, *top, *target_normal, *semantic)),
        _ => None,
    });
    let (size, top, target_normal, semantic) = chamfer.expect("chamfer:bottom PerimeterChamfer");
    assert_close(size, 1.0);
    assert!(!top);
    assert_eq!(semantic, Some(FeatureSemantic::ExteriorChamfer));
    let target_normal = target_normal.expect("wedged bottom chamfer must carry target_normal");
    assert_close(target_normal.x, wedge_normal.x);
    assert_close(target_normal.y, wedge_normal.y);
    assert_close(target_normal.z, wedge_normal.z);

    let top_case = body(&assembly, "top-case");
    let top_chamfer_normal = top_case.body.ops.iter().find_map(|op| match op {
        BodyOp::PerimeterChamfer {
            id,
            top: true,
            target_normal,
            ..
        } if id == "chamfer:top" => Some(*target_normal),
        _ => None,
    });
    assert_eq!(
        top_chamfer_normal,
        Some(None),
        "top chamfer must keep target_normal: None even on a wedged board"
    );
    assert_prepares(&assembly);
}

#[test]
fn cnc_cavity_corner_radius_preserved_when_sculpting_lowers_shell() {
    let mut doc = tray_doc(
        ExteriorProfileSpec {
            top_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let config = doc.mechanical.as_mut().unwrap();
    config.method = PlateMethod::Cnc;
    let mut proc = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
    proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
    proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
    config.part_processes = Some(vec![proc]);
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    assert!(
        bottom.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism { id, ring, .. }
                if id.starts_with("cavity:") && has_arcs(ring)
        )),
        "CNC cavity corner fillet must be preserved in the lowered cutter"
    );
    assert_prepares(&assembly);
}

#[test]
fn cherry_lip_height_bounds_the_bevel_and_clamps_safely() {
    let doc = two_piece_doc(ExteriorProfileSpec {
        cherry_lip: Some(CherryLipSpec {
            height_mm: 1.0,
            depth_mm: 3.0,
            angle_deg: 45.0,
        }),
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let top = body(&assembly, "top-case");
    let (origin, _, _) = clip_plane(top, "cherry-lip");
    let (lo, _) = contour_bounds(&top.contours);
    // At 45 deg, height_mm=1.0 caps effective depth to 1.0 mm (not 3.0 mm).
    assert!(
        (origin.y - (lo.y + 1.0)).abs() < 1e-6,
        "origin.y {} should reflect height_mm cap of 1.0 mm",
        origin.y - lo.y
    );

    let oversized = two_piece_doc(ExteriorProfileSpec {
        cherry_lip: Some(CherryLipSpec {
            height_mm: 20.0,
            depth_mm: 20.0,
            angle_deg: 45.0,
        }),
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&oversized, &pcb());
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|f| f.id == "mechanical:cherry-lip-clamp"),
        "{:?}",
        assembly.diagnostics
    );
}

#[test]
fn side_panel_on_non_orthogonal_outline_skips_cross_bores_with_warning() {
    // Octagonal outline with angled left edge (no vertical segment at `lo.x`).
    let octagon = vec![Contour {
        points: vec![
            Vec2 { x: 10.0, y: 0.0 },
            Vec2 { x: 50.0, y: 0.0 },
            Vec2 { x: 60.0, y: 20.0 },
            Vec2 { x: 50.0, y: 40.0 },
            Vec2 { x: 10.0, y: 40.0 },
            Vec2 { x: 0.0, y: 20.0 },
        ],
        hole: false,
    }];
    let doc = tray_doc(
        ExteriorProfileSpec::default(),
        vec![SidePanelSpec {
            id: "left-trim".into(),
            name: "Left Trim".into(),
            side: AttachmentSide::Left,
            thickness: 1.5,
            inset: 2.0,
        }],
    );
    let assembly = resolve(&doc, &octagon);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    assert!(
        !bottom
            .body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::CrossBore { .. })),
        "non-orthogonal side must not emit failing CrossBore ops"
    );
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|f| f.id == "mechanical:crossbore-skipped"),
        "{:?}",
        assembly.diagnostics
    );
}

fn angle_profile(angle: f64) -> ExteriorProfileSpec {
    ExteriorProfileSpec {
        typing_angle_deg: angle,
        ..ExteriorProfileSpec::default()
    }
}

fn arch_doc(architecture: EnclosureArchitecture, profile: ExteriorProfileSpec) -> ProjectDoc {
    let mut doc = switch_document(vec![], vec![]);
    let mut config = configuration("board");
    config.architecture = architecture;
    config.exterior_profile = profile;
    doc.mechanical = Some(config);
    doc
}

fn gasket_fixture_doc(
    profile: ExteriorProfileSpec,
    carrier: GasketCarrier,
    closure: CaseClosureSpec,
) -> (ProjectDoc, Vec<Contour>) {
    let (mut document, contours) = rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure,
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    config.exterior_profile = profile;
    (document, contours)
}

/// Exact typing-wedge contract shared by every architecture: the wedge
/// plane passes through the front base (`z_front == flat_base`) and drops
/// Owned inputs for a wedge [`CompileContext`]; every slice borrows from here.
struct WedgeHarness {
    document: ProjectDoc,
    config: MechanicalConfiguration,
    contours: Vec<Contour>,
    datums: crate::mechanical::datums::EnclosureDatums,
    keepouts: crate::mechanical::keepouts::KeepoutMap,
}

impl WedgeHarness {
    /// Harness for the wedged `doc` whose nominal base/floor are the flat
    /// shell scalars: the wedge resolves the tilt from these datums while the
    /// seeded shell already carries the tilted stock.
    fn new(doc: ProjectDoc, flat_bottom: &CaseIR) -> Self {
        let config = doc.mechanical.clone().expect("mechanical config");
        let flat_base = flat_bottom.body.z.unwrap();
        let flat_top = flat_base + flat_bottom.body.thickness;
        let mut datums = crate::mechanical::datums::EnclosureDatums::solve(
            crate::mechanical::datums::DatumSolveInput::new(&config, flat_top),
        );
        datums.bottom_z = flat_base;
        datums.floor_z = flat_top;
        datums.bottom_thickness = flat_top - flat_base;
        let contours: Vec<Contour> = flat_bottom
            .contours
            .iter()
            .filter(|contour| !contour.hole)
            .cloned()
            .collect();
        let keepouts = crate::mechanical::keepouts::KeepoutMap::from_configuration(&config);
        Self {
            document: doc,
            config,
            contours,
            datums,
            keepouts,
        }
    }

    fn context(&self) -> CompileContext<'_> {
        CompileContext {
            document: &self.document,
            config: &self.config,
            contours: &self.contours,
            plate_contours: &self.contours,
            frame_contours: &self.contours,
            plate_foam_contours: &[],
            bottom_foam_contours: &[],
            profile_openings: &[],
            auto_openings: &[],
            component_volumes: &[],
            keepouts: &self.keepouts,
            datums: &self.datums,
            suspension_bosses: &[],
            prior_blocked: false,
            underside_tilt: None,
        }
    }
}

/// Tilted bottom shell over the harness frame: stock pre-extends to
/// `z_deepest - 1.0` with `body.z` at `z_deepest`, exactly as Stage 2 builds it.
/// Flat-sheet bottoms (Sandwich) seed as wall-less slabs like their flat shells.
fn wedge_bottom_seed(harness: &WedgeHarness, flat_bottom: &CaseIR) -> CaseIR {
    use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;
    let mut scratch = Vec::new();
    let resolved = crate::mechanical::tilt::ResolvedUnderside::resolve(
        &harness.config,
        &harness.datums,
        &harness.contours,
        harness.datums.bottom_z,
        harness.datums.floor_z,
        None,
        "bottom",
        &mut scratch,
    )
    .expect("wedge resolves");
    assert!(scratch.is_empty(), "{scratch:?}");
    let wall_top = harness.datums.floor_z + flat_bottom.body.wall_height_from_ops();
    ShellBuilder::walled_tub(
        harness.document.revision,
        "bottom",
        "bottom",
        "board",
        harness.datums.bottom_z,
        harness.datums.floor_z,
        wall_top,
        2.0,
        None,
        Some(resolved),
        harness.contours.clone(),
    )
    .expect("seed bottom shell")
    .build()
}

/// The clip normal matches the typing angle, `z_front` stays on the flat base
/// datum while the plane drops to `z_rear` at the rear edge, the floor/mating
/// interface (`body.z + thickness == flat_top`) never moves, the front floor
/// never thins, stock extends 1 mm below the rear corner for the clip, and the
/// prepared cavities stay empty.
#[track_caller]
fn assert_typing_wedge(
    case: &CaseAssemblyIR,
    diagnostics: &[Finding],
    angle_deg: f64,
    flat_base: f64,
    flat_top: f64,
    label: &str,
) {
    assert!(
        diagnostics
            .iter()
            .all(|finding| finding.severity != Severity::Error),
        "{label} @{angle_deg}: {diagnostics:?}"
    );
    assert!(
        diagnostics
            .iter()
            .all(|finding| finding.id != "mechanical:sculpting-lower"),
        "{label} @{angle_deg} skipped the wedge: {diagnostics:?}"
    );
    let prepared = crate::case::prepare(case)
        .unwrap_or_else(|error| panic!("{label} @{angle_deg} prepare: {error}"));
    for (shell, prep) in case.bodies.iter().zip(&prepared.bodies) {
        if shell.body.ops.is_empty() {
            continue;
        }
        assert!(
            prep.regions.is_empty(),
            "{label} @{angle_deg}: {} BodyOp bodies carry no legacy prepared regions",
            shell.body.id
        );
    }
    let bottom = case
        .bodies
        .iter()
        .find(|shell| shell.body.role == BodyRole::BottomCase)
        .unwrap_or_else(|| panic!("{label} @{angle_deg}: no bottom shell"));
    let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    let theta = angle_deg.to_radians();
    assert_close(normal.x, 0.0);
    assert_close(normal.y, -theta.sin());
    assert_close(normal.z, -theta.cos());
    let (lo, hi) = contour_bounds(&bottom.contours);
    let z_front = origin.z;
    let z_rear = z_front - (hi.y - lo.y) * theta.tan();
    assert!(
        (origin.y - lo.y).abs() < 1e-9,
        "{label} @{angle_deg}: wedge datum must sit on the front edge"
    );
    assert!(
        (z_front - flat_base).abs() < 1e-6,
        "{label} @{angle_deg}: z_front {z_front} != flat base {flat_base}"
    );
    assert!(
        (bottom.body.z.unwrap() - z_rear).abs() < 1e-6,
        "{label} @{angle_deg}: body.z {:?} != z_rear {z_rear}",
        bottom.body.z
    );
    // The wedge only adds material under the floor toward the rear: the
    // floor top / mating interface and the front floor thickness are exact.
    assert!(
        (bottom.body.z.unwrap() + bottom.body.thickness - flat_top).abs() < 1e-6,
        "{label} @{angle_deg}: floor top moved from {flat_top}"
    );
    assert!(
        (flat_top - z_front - (flat_top - flat_base)).abs() < 1e-6,
        "{label} @{angle_deg}: front floor thinned"
    );
    let slab_min = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::Extrude { z_min, .. } => Some(*z_min),
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    assert!(
        (slab_min - (z_rear - 1.0)).abs() < 1e-6,
        "{label} @{angle_deg}: stock min {slab_min} != z_rear - 1.0 ({})",
        z_rear - 1.0
    );
}

#[test]
fn customizable_typing_angles_wedge_every_architecture() {
    type Builder = fn(ExteriorProfileSpec) -> (ProjectDoc, Vec<Contour>);
    let cases: [(&str, Builder); 9] = [
        ("tray-recessed", |profile| {
            (tray_doc(profile, vec![]), pcb())
        }),
        ("tray-low-profile", |profile| {
            let mut doc = tray_doc(profile, vec![]);
            doc.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Tray {
                profile: TrayProfile::LowProfile,
                rim_height_mm: None,
            };
            (doc, pcb())
        }),
        ("top-mount", |profile| {
            (
                arch_doc(
                    EnclosureArchitecture::TopMount {
                        two_piece: two_piece_spec(4.0, None, None),
                    },
                    profile,
                ),
                pcb(),
            )
        }),
        ("bottom-mount", |profile| {
            (
                arch_doc(
                    EnclosureArchitecture::BottomMount {
                        two_piece: two_piece_spec(4.0, None, None),
                    },
                    profile,
                ),
                pcb(),
            )
        }),
        ("integrated-plate", |profile| {
            (
                arch_doc(
                    EnclosureArchitecture::IntegratedPlate {
                        two_piece: two_piece_spec(4.0, None, None),
                    },
                    profile,
                ),
                pcb(),
            )
        }),
        ("sandwich", |profile| {
            (
                arch_doc(
                    EnclosureArchitecture::Sandwich {
                        layers: framed_sandwich_layers(),
                    },
                    profile,
                ),
                pcb(),
            )
        }),
        ("gasket-plate-screws", |profile| {
            gasket_fixture_doc(
                profile,
                GasketCarrier::Plate,
                CaseClosureSpec::default_screws(),
            )
        }),
        ("gasket-pcb-screws", |profile| {
            gasket_fixture_doc(
                profile,
                GasketCarrier::Pcb,
                CaseClosureSpec::default_screws(),
            )
        }),
        ("gasket-pcb-magnets", |profile| {
            gasket_fixture_doc(
                profile,
                GasketCarrier::Pcb,
                CaseClosureSpec::Magnets {
                    diameter_mm: 3.0,
                    depth_mm: 2.1,
                    step_height_mm: 3.0,
                    radial_clearance_mm: 0.15,
                    min_per_half: 4,
                },
            )
        }),
    ];
    for (label, build) in cases {
        let (flat_doc, contours) = build(ExteriorProfileSpec::default());
        let flat = resolve(&flat_doc, &contours);
        assert!(
            !flat.generation_blocked,
            "{label} flat baseline blocked: {:?}",
            flat.diagnostics
        );
        let flat_bottom = body_by_role(&flat, BodyRole::BottomCase);
        let flat_base = flat_bottom.body.z.unwrap();
        let flat_top = flat_base + flat_bottom.body.thickness;
        for angle in [4.5, 6.0, 8.0, 12.0] {
            let (doc, _) = build(angle_profile(angle));
            let harness = WedgeHarness::new(doc, flat_bottom);
            let ctx = harness.context();
            let mut bodies = vec![wedge_bottom_seed(&harness, flat_bottom)];
            let mut diagnostics = Vec::new();
            let _pose = apply_typing_wedge(&ctx, &mut bodies, &mut diagnostics);
            let case = CaseAssemblyIR {
                revision: harness.document.revision,
                bodies,
            };
            assert_typing_wedge(&case, &diagnostics, angle, flat_base, flat_top, label);
        }
        // End-to-end smoke: the wedged architecture still resolves, clips,
        // and prepares through the full pipeline.
        let (doc, contours) = build(angle_profile(6.0));
        let assembly = resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "{label} smoke blocked: {:?}",
            assembly.diagnostics
        );
        let bottom = body_by_role(&assembly, BodyRole::BottomCase);
        let (_, _, semantic) = clip_plane(bottom, "typing-wedge");
        assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
        assert_prepares(&assembly);
    }
}

#[test]
fn sandwich_typing_wedge_warns_that_the_bottom_plate_leaves_flat_sheet() {
    let doc = arch_doc(
        EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        },
        angle_profile(6.0),
    );
    let assembly = resolve(&doc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:typing-wedge-sandwich"),
        "{:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    let (_, _, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    assert_prepares(&assembly);
}

#[test]
fn split_two_half_tray_tilts_both_halves_on_one_datum() {
    // 10 mm inter-half gap so the expanded frame outline stays two
    // disjoint outer rings (a 4 mm gap would merge under the wall offset).
    let halves = vec![
        rectangle(0.0, 0.0, 25.0, 40.0),
        rectangle(35.0, 0.0, 60.0, 40.0),
    ];
    let flat = resolve(&tray_doc(ExteriorProfileSpec::default(), vec![]), &halves);
    assert!(!flat.generation_blocked, "{:?}", flat.diagnostics);
    let flat_bottom = body(&flat, "bottom");
    let flat_base = flat_bottom.body.z.unwrap();
    let flat_top = flat_base + flat_bottom.body.thickness;

    let doc = tray_doc(angle_profile(6.5), vec![]);
    let harness = WedgeHarness::new(doc, flat_bottom);
    let ctx = harness.context();
    let mut bodies = vec![wedge_bottom_seed(&harness, flat_bottom)];
    let mut diagnostics = Vec::new();
    let _pose = apply_typing_wedge(&ctx, &mut bodies, &mut diagnostics);
    let case = CaseAssemblyIR {
        revision: harness.document.revision,
        bodies,
    };
    assert_typing_wedge(&case, &diagnostics, 6.5, flat_base, flat_top, "split-tray");
    let bottom = case
        .bodies
        .iter()
        .find(|shell| shell.body.id == "bottom")
        .unwrap();
    assert!(
        bottom.body.allow_multi_shell,
        "split halves must lower with allow_multi_shell preserved"
    );
    let stock: Vec<(f64, f64)> = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::Extrude {
                id, z_min, z_max, ..
            } if id.starts_with("shell-stock:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .collect();
    assert_eq!(
        stock.len(),
        2,
        "one stock extrusion per half: {:?}",
        bottom.body.ops
    );
    assert_eq!(
        stock[0], stock[1],
        "both halves share identical wedge stock bounds"
    );
    let prepared = crate::case::prepare(&case).unwrap();
    let prepared_bottom = prepared
        .bodies
        .iter()
        .find(|prep| prep.body.id == "bottom")
        .unwrap();
    // Ops bodies carry no prepared contour regions; the slab extrusions at
    // the exterior face supply one footprint region per split half.
    let details = BodyDetails::new(prepared_bottom);
    assert_eq!(details.regions.len(), 2);
}

fn wedge_battery(recess_in_wedge: bool, at: Vec2) -> MechanicalBattery {
    MechanicalBattery {
        at,
        cable_exit: Vec2 {
            x: at.x + 2.0,
            y: at.y,
        },
        size: Vec3 {
            x: 30.0,
            y: 20.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

fn tray_with_battery(profile: ExteriorProfileSpec, recess_in_wedge: bool) -> ProjectDoc {
    let mut doc = tray_doc(profile, vec![]);
    let config = doc.mechanical.as_mut().unwrap();
    config.battery = Some(wedge_battery(recess_in_wedge, Vec2 { x: 30.0, y: 20.0 }));
    doc
}

fn battery_stack_z(assembly: &MechanicalAssembly) -> f64 {
    assembly
        .stack
        .iter()
        .find(|layer| layer.id == "battery")
        .expect("battery stack layer")
        .z
}

fn battery_pocket(shell: &CaseIR) -> Option<(&ExactRing, f64)> {
    shell.body.ops.iter().find_map(|op| match op {
        BodyOp::SubtractPrism {
            ring,
            z_min,
            semantic: Some(FeatureSemantic::BatteryPocket),
            ..
        } => Some((ring, *z_min)),
        _ => None,
    })
}

#[test]
fn wedge_battery_pocket_precedes_clip_and_keeps_the_floor_reclaimed() {
    let doc = tray_with_battery(angle_profile(6.0), true);
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let pocket_pos = bottom
        .body
        .ops
        .iter()
        .position(|op| {
            matches!(
                op,
                BodyOp::SubtractPrism {
                    semantic: Some(FeatureSemantic::BatteryPocket),
                    ..
                }
            )
        })
        .expect("battery pocket must be cut");
    let wedge_pos = bottom
        .body
        .ops
        .iter()
        .position(|op| matches!(op, BodyOp::ClipPlane { id, .. } if id == "typing-wedge"))
        .expect("typing wedge clip");
    assert!(
        pocket_pos < wedge_pos,
        "battery pocket must precede the typing-wedge clip: {:?}",
        bottom.body.ops
    );
    let battery_z = battery_stack_z(&assembly);
    let (_, pocket_z_min) = battery_pocket(bottom).expect("battery pocket ring");
    assert_close(pocket_z_min, battery_z);
    let z_rear = bottom.body.z.unwrap();
    assert!(
        pocket_z_min > z_rear - 1.0 + 1e-6,
        "pocket z_min {pocket_z_min} must not extend to the rear stock {}",
        z_rear - 1.0
    );
    // The wedge backfills the pocket, so its floor stays above the flat solve.
    let flat = resolve(
        &tray_with_battery(ExteriorProfileSpec::default(), true),
        &pcb(),
    );
    let flat_bottom = body(&flat, "bottom");
    let floor = bottom.body.z.unwrap() + bottom.body.thickness;
    let flat_floor = flat_bottom.body.z.unwrap() + flat_bottom.body.thickness;
    assert!(
        floor > flat_floor + 0.5,
        "wedge floor {floor} should stay above the flat floor {flat_floor}"
    );
    let prepared = crate::case::prepare(&assembly.case).expect("prepares");
    let findings = crate::mechanical::dfm::check(
        doc.mechanical.as_ref().expect("config"),
        &assembly,
        &prepared,
    );
    assert!(
        findings.iter().all(|f| f.severity != Severity::Error),
        "{findings:?}"
    );
    assert_prepares(&assembly);
}

#[test]
fn recess_disabled_skips_the_pocket_and_drops_the_flat_floor() {
    let doc = tray_with_battery(angle_profile(6.0), false);
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    assert!(
        battery_pocket(bottom).is_none(),
        "recess_in_wedge=false must not cut a battery pocket"
    );
    let battery_z = battery_stack_z(&assembly);
    let floor = bottom.body.z.unwrap() + bottom.body.thickness;
    assert_close(floor, battery_z);
    assert_prepares(&assembly);
}

#[test]
fn tight_front_chin_preserves_pocket_floor_with_a_warning() {
    let mut doc = tray_with_battery(
        ExteriorProfileSpec {
            typing_angle_deg: 4.0,
            front_chin_height_mm: Some(2.0),
            ..ExteriorProfileSpec::default()
        },
        true,
    );
    let mut bottom_process =
        crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 2.0);
    bottom_process.profile = Some(ManufacturingProcessProfile::JlcCncPlastic);
    bottom_process.material =
        ManufacturingProcessProfile::JlcCncPlastic.material_options()[0].into();
    let cfg = doc.mechanical.as_mut().expect("config");
    cfg.method = PlateMethod::Cnc;
    cfg.wall_thickness = 1.2;
    cfg.part_processes = Some(vec![bottom_process]);
    let assembly = resolve(&doc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:battery-tilt-clearance"),
        "{:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    let (origin, normal, _) = clip_plane(bottom, "typing-wedge");
    let sloped = SlopedUnderside::from_plane(*origin, *normal).expect("sloped plane");
    let config = doc.mechanical.as_ref().expect("config");
    let keepout = battery_keepout(config.battery.as_ref().expect("battery"), config.clearance);
    let battery_z = battery_stack_z(&assembly);
    assert!(
        sloped.perpendicular_thickness(&keepout, battery_z) >= 1.2 - 1e-6,
        "clamped front must keep the minimum CNC-plastic perpendicular floor"
    );
    assert!(battery_pocket(bottom).is_some(), "pocket still cut");
    assert_prepares(&assembly);
}

#[test]
fn unresolvable_front_breach_errors_and_skips_the_pocket() {
    let mut doc = tray_with_battery(angle_profile(6.0), true);
    {
        let config = doc.mechanical.as_mut().expect("config");
        // A floor thinner than the frame's front expansion plus the minimum
        // perpendicular stock cannot be saved by lowering the wedge front.
        config.bottom_thickness = 0.5;
        let battery = config.battery.as_mut().expect("battery");
        battery.at = Vec2 { x: 30.0, y: 11.0 };
        battery.cable_exit = Vec2 { x: 32.0, y: 11.0 };
    }
    let assembly = resolve(&doc, &pcb());
    assert!(
        assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:battery-tilt-clearance" && finding.severity == Severity::Error
        }),
        "{:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    assert!(
        battery_pocket(bottom).is_none(),
        "an unresolvable breach must not cut a battery pocket"
    );
}

#[test]
fn recessed_weight_overlap_with_battery_pocket_warns() {
    let mut doc = tray_with_battery(angle_profile(6.0), true);
    doc.mechanical
        .as_mut()
        .expect("config")
        .attachments
        .weights
        .push(WeightBaySpec {
            id: "steel".into(),
            name: "Steel".into(),
            exposed: false,
            width: 10.0,
            depth: 10.0,
            thickness: 1.0,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
    let assembly = resolve(&doc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:battery-weight-overlap"),
        "{:?}",
        assembly.diagnostics
    );
    assert!(
        battery_pocket(body(&assembly, "bottom")).is_some(),
        "the pocket is still cut when only a weight overlaps"
    );
}

#[test]
fn unsupported_bottom_reports_battery_wedge_recess_info() {
    let mut doc = tray_with_battery(angle_profile(6.0), true);
    {
        let config = doc.mechanical.as_mut().expect("config");
        let mut process =
            crate::mechanical::default_layer_process("bottom", PlateMethod::CutSheet, 2.0);
        process.profile = None;
        config.part_processes = Some(vec![process]);
    }
    let assembly = resolve(&doc, &pcb());
    assert!(
        assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:battery-wedge-recess-unsupported"
                && finding.severity == Severity::Info
        }),
        "{:?}",
        assembly.diagnostics
    );
    assert!(
        battery_pocket(body(&assembly, "bottom")).is_none(),
        "a flat sheet bottom cannot carry a sculpted pocket"
    );
}

#[test]
fn cnc_wedge_battery_pocket_keeps_filleted_arcs_and_expanded_clearance() {
    let mut doc = tray_with_battery(angle_profile(6.0), true);
    {
        let config = doc.mechanical.as_mut().expect("config");
        config.method = PlateMethod::Cnc;
        let mut process = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        config.part_processes = Some(vec![process]);
    }
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let (ring, _) = battery_pocket(bottom).expect("cnc battery pocket");
    assert!(has_arcs(ring), "CNC pocket must carry analytic arcs");
    let config = doc.mechanical.as_ref().expect("config");
    let keepout = battery_keepout(config.battery.as_ref().expect("battery"), config.clearance);
    let (klo, khi) = points_bounds(&keepout);
    let sampled = crate::geometry::tessellate_exact_ring(ring, 0.005);
    let (plo, phi) = points_bounds(&sampled);
    assert!(
        phi.x - plo.x > khi.x - klo.x + 0.1,
        "pocket ring must use the expanded CNC clearance"
    );
}

#[test]
fn gasket_wedge_recess_does_not_double_subtract_gasket_travel() {
    let (mut doc, contours) = gasket_fixture_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            ..ExteriorProfileSpec::default()
        },
        GasketCarrier::Plate,
        CaseClosureSpec::default_screws(),
    );
    let config = doc.mechanical.as_mut().expect("config");
    config.battery = Some(MechanicalBattery {
        at: Vec2 { x: 50.0, y: 35.0 },
        cable_exit: Vec2 { x: 52.0, y: 35.0 },
        size: Vec3 {
            x: 60.0,
            y: 40.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    let assembly = resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let floor_top = bottom.body.z.expect("bottom z") + bottom.body.thickness;
    let battery_z = battery_stack_z(&assembly);
    assert!(
        battery_z < floor_top - 1e-6,
        "battery must be recessed below the floor ({battery_z} !< {floor_top})"
    );
    let config = doc.mechanical.as_ref().expect("config");
    let (lo, hi) = contour_bounds(&contours);
    let frame_offset = config.wall_thickness + config.clearance;
    let gain = SlopedUnderside::from_typing_angle(
        6.0,
        Vec2 {
            x: (lo.x + hi.x) / 2.0,
            y: lo.y - frame_offset,
        },
        0.0,
    )
    .expect("sloped plane")
    .wedge_gain_for_polygon(
        &battery_keepout(config.battery.as_ref().expect("battery"), config.clearance),
        config.bottom_thickness,
    );
    assert!(
        (floor_top - battery_z - gain).abs() < 1e-6,
        "floor {floor_top} must sit one wedge gain ({gain}) above the cell ({battery_z})"
    );
}

fn tenting_profile(angle: f64) -> ExteriorProfileSpec {
    ExteriorProfileSpec {
        tenting_angle_deg: angle,
        ..ExteriorProfileSpec::default()
    }
}

fn sloped_battery_doc(profile: ExteriorProfileSpec, at: Vec2) -> ProjectDoc {
    let mut doc = tray_doc(profile, vec![]);
    let config = doc.mechanical.as_mut().expect("config");
    let mut battery = wedge_battery(true, at);
    battery.follow_underside = true;
    config.battery = Some(battery);
    doc
}

fn sloped_pocket(shell: &CaseIR) -> Option<(&ExactRing, f64, Vec3, Vec3)> {
    shell.body.ops.iter().find_map(|op| match op {
        BodyOp::SubtractSlopedPocket {
            ring,
            z_max,
            floor_origin,
            floor_normal,
            semantic: Some(FeatureSemantic::BatteryPocket),
            ..
        } => Some((ring, *z_max, *floor_origin, *floor_normal)),
        _ => None,
    })
}

fn op_position(shell: &CaseIR, predicate: impl Fn(&BodyOp) -> bool) -> Option<usize> {
    shell.body.ops.iter().position(predicate)
}

fn flat_bottom_bounds() -> (f64, f64) {
    let flat = resolve(&tray_doc(ExteriorProfileSpec::default(), vec![]), &pcb());
    let bottom = body(&flat, "bottom");
    let base = bottom.body.z.expect("flat bottom z");
    (base, base + bottom.body.thickness)
}

#[test]
fn pure_tenting_drops_the_underside_and_seats_weights_on_the_tilted_plane() {
    let (flat_base, flat_top) = flat_bottom_bounds();
    for tenting in [10.0, -10.0] {
        let mut doc = tray_doc(tenting_profile(tenting), vec![]);
        doc.mechanical
            .as_mut()
            .expect("config")
            .attachments
            .weights
            .push(WeightBaySpec {
                id: "brass".into(),
                name: "Brass".into(),
                exposed: true,
                width: 40.0,
                depth: 20.0,
                thickness: 3.0,
                offset: Vec2 { x: 0.0, y: 0.0 },
            });
        let assembly = resolve(&doc, &pcb());
        assert!(
            !assembly.generation_blocked,
            "tenting {tenting}: {:?}",
            assembly.diagnostics
        );
        let bottom = body(&assembly, "bottom");
        let (lo, hi) = contour_bounds(&bottom.contours);
        let expected =
            SlopedUnderside::from_tilt_angles(0.0, tenting, lo, hi, flat_base).expect("tilt");
        let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
        assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
        assert_close(origin.x, expected.origin.x);
        assert_close(origin.y, expected.origin.y);
        assert_close(origin.z, expected.origin.z);
        assert_close(normal.x, expected.normal.x);
        assert_close(normal.y, expected.normal.y);
        assert_close(normal.z, expected.normal.z);
        // The plane drops away from the shallow origin corner toward the far side.
        let deepest = Vec2 {
            x: if normal.x < 0.0 { hi.x } else { lo.x },
            y: hi.y,
        };
        let deepest_z = expected.height_at(deepest);
        assert!(deepest_z < origin.z - 1.0);
        assert_close(deepest_z, expected.min_height_over_bounds(lo, hi));
        assert_close(bottom.body.z.expect("bottom z"), deepest_z);
        assert_close(bottom.body.z.unwrap() + bottom.body.thickness, flat_top);
        assert!(
            signed_plane_distance(
                origin,
                normal,
                Vec3 {
                    x: deepest.x,
                    y: deepest.y,
                    z: deepest_z - 1.0,
                }
            ) > 0.0,
            "material below the deep corner must be removed"
        );
        // The exposed weight's mating face sits flush on the tilted plane.
        let weight = body(&assembly, "weight:brass");
        assert!(weight.body.pose.validate().is_ok());
        let (wlo, whi) = contour_bounds(&weight.contours);
        let center = Vec2 {
            x: (wlo.x + whi.x) / 2.0,
            y: (wlo.y + whi.y) / 2.0,
        };
        let z_top = weight.body.z.unwrap_or(0.0) + weight.body.thickness;
        let world_top = weight.body.pose.transform_point(Vec3 {
            x: center.x,
            y: center.y,
            z: z_top,
        });
        assert_close(world_top.x, center.x);
        assert_close(world_top.y, center.y);
        assert_close(world_top.z, expected.height_at(center));
        let (_, _, up) = expected.sloped_frame();
        assert_close(weight.body.pose.z_axis.x, up.x);
        assert_close(weight.body.pose.z_axis.y, up.y);
        assert_close(weight.body.pose.z_axis.z, up.z);
        assert_prepares(&assembly);
    }
}

#[test]
fn compound_typing_and_tenting_uses_the_deepest_corner_and_prepares() {
    let (flat_base, flat_top) = flat_bottom_bounds();
    let (typing, tenting) = (6.0, 8.0);
    let doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: typing,
            tenting_angle_deg: tenting,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let (lo, hi) = contour_bounds(&bottom.contours);
    let expected =
        SlopedUnderside::from_tilt_angles(typing, tenting, lo, hi, flat_base).expect("tilt");
    let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    for (actual, expected) in [
        (origin.x, expected.origin.x),
        (origin.y, expected.origin.y),
        (origin.z, expected.origin.z),
        (normal.x, expected.normal.x),
        (normal.y, expected.normal.y),
        (normal.z, expected.normal.z),
    ] {
        assert_close(actual, expected);
    }
    let deepest = expected.min_height_over_bounds(lo, hi);
    assert_close(bottom.body.z.expect("bottom z"), deepest);
    // With tenting the rear edge is no longer the deepest point.
    let rear = expected.height_at(Vec2 {
        x: (lo.x + hi.x) / 2.0,
        y: hi.y,
    });
    assert!(deepest < rear - 1e-6, "deepest {deepest} vs rear {rear}");
    assert_close(bottom.body.z.unwrap() + bottom.body.thickness, flat_top);
    assert!(crate::case::prepare(&assembly.case).is_ok());
    assert_prepares(&assembly);
}

#[track_caller]
fn assert_sloped_battery_bay(
    assembly: &MechanicalAssembly,
    battery: &MechanicalBattery,
    label: &str,
) {
    let bottom = body(assembly, "bottom");
    let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    let sloped = SlopedUnderside::from_plane(*origin, *normal).expect("sloped plane");
    let (_, z_max, floor_origin, floor_normal) =
        sloped_pocket(bottom).expect("sloped battery pocket");
    let pocket_ring = sloped_pocket(bottom).expect("sloped battery pocket").0;
    let pocket_poly = crate::geometry::tessellate_exact_ring(pocket_ring, 0.005);
    let clip_pos = op_position(
        bottom,
        |op| matches!(op, BodyOp::ClipPlane { id, .. } if id == "typing-wedge"),
    )
    .expect("typing-wedge clip");
    let pocket_pos = op_position(bottom, |op| {
        matches!(op, BodyOp::SubtractSlopedPocket { .. })
    })
    .expect("sloped pocket");
    assert!(
        clip_pos < pocket_pos,
        "{label}: ClipPlane must precede SubtractSlopedPocket: {:?}",
        bottom.body.ops
    );
    let floor_top = bottom.body.z.expect("bottom z") + bottom.body.thickness;
    assert_close(z_max, floor_top);
    assert_close(floor_normal.x, sloped.normal.x);
    assert_close(floor_normal.y, sloped.normal.y);
    assert_close(floor_normal.z, sloped.normal.z);

    let pose = assembly.battery_pose.expect("battery pose");
    pose.validate().expect("valid battery pose");
    let ceiling = battery_stack_z(assembly) + battery.size.z;
    let up = Vec3 {
        x: -sloped.normal.x,
        y: -sloped.normal.y,
        z: -sloped.normal.z,
    };
    let mut corners_on_floor = 0;
    for sx in [-1.0, 1.0] {
        for sy in [-1.0, 1.0] {
            for sz in [-1.0, 1.0] {
                let corner = pose.transform_point(Vec3 {
                    x: sx * battery.size.x / 2.0,
                    y: sy * battery.size.y / 2.0,
                    z: sz * battery.size.z / 2.0,
                });
                let corner_xy = Vec2 {
                    x: corner.x,
                    y: corner.y,
                };
                assert!(
                    boardstudio_contracts::polygon_contains(&pocket_poly, corner_xy)
                        && crate::geometry2d::point_ring_distance(corner_xy, &pocket_poly) > 0.05,
                    "{label}: projected corner {corner_xy:?} overhung or hugged pocket wall"
                );
                assert!(
                    corner.z <= ceiling + 1e-6,
                    "{label}: corner {corner:?} pokes above the ceiling {ceiling}"
                );
                let above_floor = (corner.x - floor_origin.x) * up.x
                    + (corner.y - floor_origin.y) * up.y
                    + (corner.z - floor_origin.z) * up.z;
                assert!(
                    above_floor >= -1e-6,
                    "{label}: corner {corner:?} sits {above_floor} below the pocket floor"
                );
                if sz < 0.0 {
                    assert_close(above_floor, 0.0);
                    corners_on_floor += 1;
                }
            }
        }
    }
    assert_eq!(corners_on_floor, 4, "{label}: four bottom corners touch");
    let floor_stock = (floor_origin.x - origin.x) * up.x
        + (floor_origin.y - origin.y) * up.y
        + (floor_origin.z - origin.z) * up.z;
    assert!(
        floor_stock >= 1.0 - 1e-6,
        "{label}: pocket floor stock {floor_stock} below the minimum"
    );
}

#[test]
fn sloped_battery_bay_follows_the_underside_for_every_tilt() {
    for (label, profile, angle_deg, cnc) in [
        ("typing", angle_profile(6.0), 0.0, false),
        ("tenting-pos", tenting_profile(10.0), 0.0, false),
        ("tenting-neg", tenting_profile(-10.0), 0.0, false),
        (
            "compound",
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                tenting_angle_deg: 8.0,
                ..ExteriorProfileSpec::default()
            },
            0.0,
            false,
        ),
        (
            "compound-yaw-30",
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                tenting_angle_deg: 8.0,
                ..ExteriorProfileSpec::default()
            },
            30.0,
            false,
        ),
        (
            "compound-yaw-neg45-cnc",
            ExteriorProfileSpec {
                typing_angle_deg: 6.0,
                tenting_angle_deg: 8.0,
                ..ExteriorProfileSpec::default()
            },
            -45.0,
            true,
        ),
    ] {
        let mut doc = sloped_battery_doc(profile, Vec2 { x: 30.0, y: 20.0 });
        {
            let config = doc.mechanical.as_mut().expect("config");
            let battery = config.battery.as_mut().expect("battery");
            battery.angle_deg = angle_deg;
            battery.cable_exit =
                crate::mechanical::part_geometry::rotated_battery_exit(battery, angle_deg);
            if cnc {
                config.method = PlateMethod::Cnc;
                let mut process =
                    crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
                process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
                process.material =
                    ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
                config.part_processes = Some(vec![process]);
            }
        }
        let assembly = resolve(&doc, &pcb());
        assert!(
            !assembly.generation_blocked,
            "{label}: {:?}",
            assembly.diagnostics
        );
        let battery = doc
            .mechanical
            .as_ref()
            .expect("config")
            .battery
            .as_ref()
            .expect("battery");
        assert_sloped_battery_bay(&assembly, battery, label);
        assert_prepares(&assembly);
    }
}

#[test]
fn sloped_battery_bay_warns_only_for_strict_cnc() {
    let printed = sloped_battery_doc(angle_profile(6.0), Vec2 { x: 30.0, y: 20.0 });
    let assembly = resolve(&printed, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:battery-sloped-cnc"),
        "{:?}",
        assembly.diagnostics
    );
    let battery = printed
        .mechanical
        .as_ref()
        .expect("config")
        .battery
        .as_ref()
        .expect("battery");
    assert_sloped_battery_bay(&assembly, battery, "printed");
    assert_prepares(&assembly);

    let mut cnc = sloped_battery_doc(angle_profile(6.0), Vec2 { x: 30.0, y: 20.0 });
    {
        let config = cnc.mechanical.as_mut().expect("config");
        config.method = PlateMethod::Cnc;
        let mut process = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        process.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        process.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        config.part_processes = Some(vec![process]);
    }
    let assembly = resolve(&cnc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:battery-sloped-cnc"),
        "{:?}",
        assembly.diagnostics
    );
    let battery = cnc
        .mechanical
        .as_ref()
        .expect("config")
        .battery
        .as_ref()
        .expect("battery");
    assert_sloped_battery_bay(&assembly, battery, "cnc");
    assert_prepares(&assembly);
}

#[test]
fn impossible_sloped_battery_floor_errors_and_skips_the_pocket() {
    let mut doc = sloped_battery_doc(angle_profile(6.0), Vec2 { x: 30.0, y: 20.0 });
    {
        let config = doc.mechanical.as_mut().expect("config");
        config.bottom_thickness = 0.5;
        let battery = config.battery.as_mut().expect("battery");
        battery.at = Vec2 { x: 30.0, y: 11.0 };
        battery.cable_exit = Vec2 { x: 32.0, y: 11.0 };
    }
    let assembly = resolve(&doc, &pcb());
    assert!(
        assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:battery-tilt-clearance" && finding.severity == Severity::Error
        }),
        "{:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    assert!(
        sloped_pocket(bottom).is_none(),
        "an impossible sloped floor must not cut a sloped pocket: {:?}",
        bottom.body.ops
    );
    assert!(assembly.battery_pose.is_none());
}

#[test]
fn chin_clamp_preserves_the_sloped_pocket_floor() {
    let mut doc = sloped_battery_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 3.0,
            front_chin_height_mm: Some(2.0),
            ..ExteriorProfileSpec::default()
        },
        Vec2 { x: 30.0, y: 20.0 },
    );
    {
        let mut bottom_process =
            crate::mechanical::profiles::default_layer_process("bottom", PlateMethod::Cnc, 2.0);
        bottom_process.profile = Some(ManufacturingProcessProfile::JlcCncPlastic);
        bottom_process.material =
            ManufacturingProcessProfile::JlcCncPlastic.material_options()[0].into();
        let config = doc.mechanical.as_mut().expect("config");
        config.method = PlateMethod::Cnc;
        config.wall_thickness = 1.2;
        config.part_processes = Some(vec![bottom_process]);
    }
    let assembly = resolve(&doc, &pcb());
    assert!(
        has_warning(&assembly, "mechanical:battery-tilt-clearance"),
        "{:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    let (origin, normal, _) = clip_plane(bottom, "typing-wedge");
    let sloped = SlopedUnderside::from_plane(*origin, *normal).expect("sloped plane");
    let (_, _, floor_origin, _) = sloped_pocket(bottom).expect("sloped pocket still cut");
    let up = Vec3 {
        x: -sloped.normal.x,
        y: -sloped.normal.y,
        z: -sloped.normal.z,
    };
    let floor_stock = (floor_origin.x - origin.x) * up.x
        + (floor_origin.y - origin.y) * up.y
        + (floor_origin.z - origin.z) * up.z;
    let config = doc.mechanical.as_ref().expect("config");
    let min_floor = crate::mechanical::dfm::bottom_rules(config)
        .map_or(1.0, |rules| rules.min_pocket_floor.0)
        .max(1.0);
    assert!(
        floor_stock >= min_floor - 1e-6,
        "clamped floor stock {floor_stock} must keep the {min_floor} mm minimum"
    );
    assert!(assembly.battery_pose.is_some());
    assert_prepares(&assembly);
}

#[test]
fn horizontal_battery_pocket_keeps_subtract_prism_before_clip_and_no_pose() {
    let doc = tray_with_battery(angle_profile(6.0), true);
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    assert!(
        !doc.mechanical
            .as_ref()
            .expect("config")
            .battery
            .as_ref()
            .expect("battery")
            .follow_underside
    );
    let pocket_pos = op_position(bottom, |op| {
        matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::BatteryPocket),
                ..
            }
        )
    })
    .expect("horizontal battery pocket");
    let clip_pos = op_position(
        bottom,
        |op| matches!(op, BodyOp::ClipPlane { id, .. } if id == "typing-wedge"),
    )
    .expect("typing-wedge clip");
    assert!(
        pocket_pos < clip_pos,
        "horizontal pocket must precede the wedge clip: {:?}",
        bottom.body.ops
    );
    assert!(assembly.battery_pose.is_none());
    assert_prepares(&assembly);
}

#[test]
fn internal_weight_overlap_errors_on_sloped_pocket_and_warns_on_horizontal_pocket() {
    let overlapping_weight = WeightBaySpec {
        id: "brass-internal".into(),
        name: "Brass".into(),
        exposed: false,
        width: 24.0,
        depth: 16.0,
        thickness: 2.0,
        offset: Vec2 { x: 0.0, y: 0.0 },
    };

    let mut sloped_doc = sloped_battery_doc(angle_profile(6.0), Vec2 { x: 30.0, y: 20.0 });
    sloped_doc
        .mechanical
        .as_mut()
        .expect("config")
        .attachments
        .weights
        .push(overlapping_weight.clone());
    let sloped_assembly = resolve(&sloped_doc, &pcb());
    assert!(
        sloped_assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:battery-weight-overlap" && finding.severity == Severity::Error
        }),
        "{:?}",
        sloped_assembly.diagnostics
    );
    let sloped_bottom = body(&sloped_assembly, "bottom");
    assert!(
        sloped_pocket(sloped_bottom).is_none(),
        "overlapping weight bay must suppress the sloped pocket cut: {:?}",
        sloped_bottom.body.ops
    );
    assert!(sloped_assembly.battery_pose.is_none());
    assert!(crate::case::prepare(&sloped_assembly.case).is_ok());

    let mut horiz_doc = tray_with_battery(angle_profile(6.0), true);
    horiz_doc
        .mechanical
        .as_mut()
        .expect("config")
        .attachments
        .weights
        .push(overlapping_weight);
    let horiz_assembly = resolve(&horiz_doc, &pcb());
    assert!(
        has_warning(&horiz_assembly, "mechanical:battery-weight-overlap"),
        "{:?}",
        horiz_assembly.diagnostics
    );
    let horiz_bottom = body(&horiz_assembly, "bottom");
    assert!(
        horiz_bottom.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::BatteryPocket),
                ..
            }
        )),
        "horizontal pocket still warns and cuts: {:?}",
        horiz_bottom.body.ops
    );
    assert_prepares(&horiz_assembly);
}

#[test]
fn flat_floor_battery_pocket_compiles_across_solid_architectures_with_clean_dfm_and_weight_parity()
{
    let flat_bat = |recess_in_floor: bool, size_z: f64| MechanicalBattery {
        at: Vec2 { x: 30.0, y: 20.0 },
        cable_exit: Vec2 { x: 46.0, y: 20.0 },
        size: Vec3 {
            x: 24.0,
            y: 16.0,
            z: size_z,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor,
        preset: None,
        placement: BatteryPlacement::Manual,
    };
    let has_clip = |shell: &CaseIR| {
        shell
            .body
            .ops
            .iter()
            .any(|op| matches!(op, BodyOp::ClipPlane { .. }))
    };

    // 1. Flat Tray, Solid Rigid, and TwoPiece all save 1.8 mm (3.0 mm -> 1.2 mm FDM target),
    // keep flat bottom_z (zero ClipPlane), cut SubtractPrism(BatteryPocket), and pass DFM cleanly.
    for arch in [
        EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: None,
        },
        EnclosureArchitecture::Rigid {
            integrated_plate_frame: false,
            bottom_style: MechanicalBottomStyle::Shell,
            middle_frame: false,
        },
        EnclosureArchitecture::TwoPiece {
            spec: two_piece_spec(4.0, None, None),
        },
    ] {
        let mut flat_doc = arch_doc(arch.clone(), ExteriorProfileSpec::default());
        flat_doc.mechanical.as_mut().unwrap().bottom_thickness = 3.0;
        flat_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(false, 6.0));
        let flat_asm = resolve(&flat_doc, &pcb());

        let mut recess_doc = flat_doc.clone();
        recess_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 6.0));
        let recess_asm = resolve(&recess_doc, &pcb());
        assert!(
            !recess_asm.generation_blocked,
            "{arch:?} blocked: {:?}",
            recess_asm.diagnostics
        );
        assert!(
            ((flat_asm.enclosure_height_mm.unwrap() - recess_asm.enclosure_height_mm.unwrap())
                - 1.8)
                .abs()
                < 1e-6,
            "{arch:?} height diff: flat={:?} recess={:?}",
            flat_asm.enclosure_height_mm,
            recess_asm.enclosure_height_mm
        );
        let bottom = body(&recess_asm, "bottom");
        assert!(
            !has_clip(bottom),
            "{arch:?} must stay flat without ClipPlane"
        );
        let (ring, z_min) = battery_pocket(bottom).expect("flat-floor pocket SubtractPrism");
        assert!(!has_arcs(ring));
        assert!(
            (z_min - bottom.body.z.unwrap() - 1.2).abs() < 1e-6,
            "{arch:?} must keep 1.2 mm solid floor"
        );
        assert!(
            !recess_asm
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
            "unexpected DFM pocket-floor diagnostic on {arch:?}: {:?}",
            recess_asm.diagnostics
        );
        assert_prepares(&recess_asm);
    }

    // 2. Strict CNC Metal & CNC Plastic produce analytic arc fillets and process-aware floor targets.
    for (profile, expected_stock) in [
        (ManufacturingProcessProfile::JlcCncMetal, 1.0),
        (ManufacturingProcessProfile::JlcCncPlastic, 1.5),
    ] {
        let mut cnc_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
        let cfg = cnc_doc.mechanical.as_mut().unwrap();
        cfg.method = PlateMethod::Cnc;
        cfg.bottom_thickness = 3.0;
        let mut proc = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(profile);
        proc.material = profile.material_options()[0].into();
        cfg.part_processes = Some(vec![proc]);
        cfg.battery = Some(flat_bat(true, 6.0));
        let asm = resolve(&cnc_doc, &pcb());
        assert!(
            !asm.generation_blocked,
            "{profile:?}: {:?}",
            asm.diagnostics
        );
        let bottom = body(&asm, "bottom");
        let (ring, z_min) = battery_pocket(bottom).expect("cnc flat-floor pocket");
        assert!(has_arcs(ring), "CNC flat pocket must carry arc fillets");
        assert!(
            (z_min - bottom.body.z.unwrap() - expected_stock).abs() < 1e-6,
            "{profile:?} expected {expected_stock} mm floor"
        );
        assert!(
            !asm.diagnostics
                .iter()
                .any(|d| d.id.starts_with("mechanical:dfm:pocket-floor:bottom")),
            "{profile:?}: {:?}",
            asm.diagnostics
        );
        assert_prepares(&asm);
    }

    // 3. Flat Gasket: thick battery saves height cleanly; thin battery + deep switch does not double-subtract travel.
    let (mut gasket_doc, gasket_contours) = gasket_fixture_doc(
        ExteriorProfileSpec::default(),
        GasketCarrier::Plate,
        CaseClosureSpec::default_screws(),
    );
    gasket_doc.mechanical.as_mut().unwrap().bottom_thickness = 3.0;
    let mut gasket_cell = flat_bat(true, 6.0);
    gasket_cell.at = Vec2 { x: 50.0, y: 35.0 };
    gasket_cell.cable_exit = Vec2 { x: 64.0, y: 35.0 };
    gasket_doc.mechanical.as_mut().unwrap().battery = Some(gasket_cell.clone());
    let gasket_recess = resolve(&gasket_doc, &gasket_contours);
    assert!(
        !gasket_recess.generation_blocked,
        "{:?}",
        gasket_recess.diagnostics
    );
    let gasket_bottom = body(&gasket_recess, "bottom");
    assert!(battery_pocket(gasket_bottom).is_some());
    assert_prepares(&gasket_recess);

    // Thin battery on deep-cavity flat Gasket must match recess_in_floor=false floor_z identically.
    let mut thin_gasket_base = gasket_doc.clone();
    let mut deep_bat = flat_bat(false, 1.5);
    deep_bat.at = Vec2 { x: 50.0, y: 35.0 };
    deep_bat.cable_exit = Vec2 { x: 64.0, y: 35.0 };
    thin_gasket_base
        .mechanical
        .as_mut()
        .unwrap()
        .bottom_foam_thickness = 4.4;
    thin_gasket_base.mechanical.as_mut().unwrap().battery = Some(deep_bat.clone());
    let mut thin_gasket_opt = thin_gasket_base.clone();
    thin_gasket_opt
        .mechanical
        .as_mut()
        .unwrap()
        .battery
        .as_mut()
        .unwrap()
        .recess_in_floor = true;
    let thin_base_asm = resolve(&thin_gasket_base, &gasket_contours);
    let thin_opt_asm = resolve(&thin_gasket_opt, &gasket_contours);
    assert!(battery_pocket(body(&thin_opt_asm, "bottom")).is_none());
    assert!(
        (thin_base_asm.enclosure_height_mm.unwrap() - thin_opt_asm.enclosure_height_mm.unwrap())
            .abs()
            < 1e-6,
        "thin gasket cell must not double-subtract travel reserve: base={:?} opt={:?}",
        thin_base_asm.enclosure_height_mm,
        thin_opt_asm.enclosure_height_mm
    );

    // 4. Zero spare stock (bottom_thickness == 1.2 on FDM) cuts no pocket.
    let mut zero_stock = tray_doc(ExteriorProfileSpec::default(), vec![]);
    zero_stock.mechanical.as_mut().unwrap().bottom_thickness = 1.2;
    zero_stock.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 6.0));
    let zero_asm = resolve(&zero_stock, &pcb());
    assert!(battery_pocket(body(&zero_asm, "bottom")).is_none());

    // 5. Unsupported flat bottoms (CutSheet and Sandwich) emit battery-floor-pocket-unsupported and cut no pocket.
    let mut sheet_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    {
        let cfg = sheet_doc.mechanical.as_mut().unwrap();
        let mut proc =
            crate::mechanical::default_layer_process("bottom", PlateMethod::CutSheet, 2.0);
        proc.profile = None;
        cfg.part_processes = Some(vec![proc]);
        cfg.battery = Some(flat_bat(true, 6.0));
    }
    let sheet_asm = resolve(&sheet_doc, &pcb());
    assert!(sheet_asm.diagnostics.iter().any(|d| {
        d.id == "mechanical:battery-floor-pocket-unsupported" && d.severity == Severity::Info
    }));
    assert!(battery_pocket(body(&sheet_asm, "bottom")).is_none());

    let mut sandwich_doc = arch_doc(
        EnclosureArchitecture::Sandwich {
            layers: framed_sandwich_layers(),
        },
        ExteriorProfileSpec::default(),
    );
    sandwich_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 6.0));
    let sandwich_asm = resolve(&sandwich_doc, &pcb());
    assert!(sandwich_asm.diagnostics.iter().any(|d| {
        d.id == "mechanical:battery-floor-pocket-unsupported" && d.severity == Severity::Info
    }));
    assert!(battery_pocket(body(&sandwich_asm, "bottom")).is_none());

    // 6. Flat-bottom internal weight overlap blocks & suppresses pocket cut; thick-web exposed weight passes.
    let mut weight_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    weight_doc.mechanical.as_mut().unwrap().bottom_thickness = 3.0;
    weight_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 6.0));
    weight_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .weights
        .push(WeightBaySpec {
            id: "flat-int-weight".into(),
            name: "Flat Internal Weight".into(),
            exposed: false,
            width: 24.0,
            depth: 16.0,
            thickness: 1.5,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
    let weight_asm = resolve(&weight_doc, &pcb());
    assert!(
        weight_asm.diagnostics.iter().any(|d| {
            d.id == "mechanical:battery-weight-overlap" && d.severity == Severity::Error
        })
    );
    assert!(battery_pocket(body(&weight_asm, "bottom")).is_none());

    // Narrow exposed weight whose fasteners fall inside the pocket must block & suppress the cut.
    let mut fastener_exposed_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    fastener_exposed_doc
        .mechanical
        .as_mut()
        .unwrap()
        .bottom_thickness = 3.5;
    fastener_exposed_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 2.0));
    fastener_exposed_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .weights
        .push(WeightBaySpec {
            id: "flat-exp-fastener".into(),
            name: "Flat Exposed Fastener Conflict".into(),
            exposed: true,
            width: 24.0,
            depth: 16.0,
            thickness: 0.8,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
    let fastener_exposed_asm = resolve(&fastener_exposed_doc, &pcb());
    assert!(fastener_exposed_asm.generation_blocked);
    assert!(
        fastener_exposed_asm.diagnostics.iter().any(|d| {
            d.id == "mechanical:battery-weight-overlap" && d.severity == Severity::Error
        }),
        "{:?}",
        fastener_exposed_asm.diagnostics
    );
    assert!(battery_pocket(body(&fastener_exposed_asm, "bottom")).is_none());

    // Wide exposed weight with corner fasteners outside pocket + DFM web margin passes cleanly.
    let mut ok_exposed_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    ok_exposed_doc.mechanical.as_mut().unwrap().bottom_thickness = 3.5;
    let mut small_cell = flat_bat(true, 2.0);
    small_cell.size.x = 18.0;
    small_cell.size.y = 12.0;
    small_cell.cable_exit = Vec2 { x: 40.0, y: 20.0 };
    ok_exposed_doc.mechanical.as_mut().unwrap().battery = Some(small_cell);
    ok_exposed_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .weights
        .push(WeightBaySpec {
            id: "flat-exp-ok".into(),
            name: "Flat Exposed Wide Thick Web".into(),
            exposed: true,
            width: 54.0,
            depth: 34.0,
            thickness: 0.8,
            offset: Vec2 { x: 0.0, y: 0.0 },
        });
    let ok_exposed_asm = resolve(&ok_exposed_doc, &pcb());
    assert!(
        !ok_exposed_asm.generation_blocked,
        "{:?}",
        ok_exposed_asm.diagnostics
    );
    assert!(battery_pocket(body(&ok_exposed_asm, "bottom")).is_some());
    assert_prepares(&ok_exposed_asm);

    // 7. Flat-bottom badge conflicts: breakthrough and thin-web bottom badges block & suppress pocket cut;
    // sufficient-web, disjoint bottom badges, and overlapping top badges pass.
    for (badge_id, thickness) in [("breakthrough-badge", 1.5), ("thin-web-badge", 0.6)] {
        let mut badge_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
        badge_doc.mechanical.as_mut().unwrap().bottom_thickness = 3.0;
        badge_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 6.0));
        badge_doc
            .mechanical
            .as_mut()
            .unwrap()
            .attachments
            .badges
            .push(BadgeSpec {
                id: badge_id.into(),
                name: badge_id.into(),
                side: AttachmentSide::Bottom,
                width: 24.0,
                height: 16.0,
                thickness,
                offset: Vec2 { x: 0.0, y: 0.0 },
            });
        let badge_asm = resolve(&badge_doc, &pcb());
        assert!(badge_asm.generation_blocked, "{badge_id}");
        assert!(
            badge_asm.diagnostics.iter().any(|d| {
                d.id == "mechanical:battery-badge-overlap" && d.severity == Severity::Error
            }),
            "{badge_id}: {:?}",
            badge_asm.diagnostics
        );
        assert!(battery_pocket(body(&badge_asm, "bottom")).is_none());
    }

    let mut ok_badge_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    ok_badge_doc.mechanical.as_mut().unwrap().bottom_thickness = 3.5;
    ok_badge_doc.mechanical.as_mut().unwrap().battery = Some(flat_bat(true, 2.0));
    ok_badge_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .badges
        .extend([
            BadgeSpec {
                id: "ok-bottom-badge".into(),
                name: "Thick-Web Bottom Badge".into(),
                side: AttachmentSide::Bottom,
                width: 24.0,
                height: 16.0,
                thickness: 0.5,
                offset: Vec2 { x: 0.0, y: 0.0 },
            },
            BadgeSpec {
                id: "disjoint-bottom-badge".into(),
                name: "Disjoint Bottom Badge".into(),
                side: AttachmentSide::Bottom,
                width: 8.0,
                height: 8.0,
                thickness: 1.5,
                offset: Vec2 { x: 24.0, y: 0.0 },
            },
            BadgeSpec {
                id: "top-badge".into(),
                name: "Top Badge".into(),
                side: AttachmentSide::Top,
                width: 24.0,
                height: 16.0,
                thickness: 1.5,
                offset: Vec2 { x: 0.0, y: 0.0 },
            },
        ]);
    let ok_badge_asm = resolve(&ok_badge_doc, &pcb());
    assert!(
        !ok_badge_asm.generation_blocked,
        "{:?}",
        ok_badge_asm.diagnostics
    );
    assert!(battery_pocket(body(&ok_badge_asm, "bottom")).is_some());
    assert_prepares(&ok_badge_asm);

    // 8. Strict CNC cutter expansion checks mount & boundary parity across solver and compiler.
    let mut cnc_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    {
        let cfg = cnc_doc.mechanical.as_mut().unwrap();
        cfg.method = PlateMethod::Cnc;
        cfg.bottom_thickness = 3.0;
        let mut proc = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        cfg.part_processes = Some(vec![proc]);
        let mut cell = flat_bat(true, 6.0);
        cell.size = Vec3 {
            x: 20.0,
            y: 12.0,
            z: 6.0,
        };
        cell.cable_exit = Vec2 { x: 38.0, y: 20.0 };
        cfg.battery = Some(cell);
        // Unexpanded keepout y_max = 26.3; CNC expanded pocket y_max = 26.7213.
        // Mount at y = 27.5 with r = 1.0 reaches down to 26.5 -> misses keepout, hits CNC pocket.
        cfg.mounts.push(Mount {
            id: "M_CNC".into(),
            at: Vec2 { x: 30.0, y: 27.5 },
            kind: MountKind::Hole,
            hole_diameter: 2.0,
            boss_diameter: None,
            height: None,
        });
    }
    let cnc_mount_asm = resolve(&cnc_doc, &pcb());
    assert!(cnc_mount_asm.generation_blocked);
    let mount_errors = cnc_mount_asm
        .diagnostics
        .iter()
        .filter(|d| d.id == "mechanical:battery-mount:M_CNC" && d.severity == Severity::Error)
        .count();
    assert_eq!(mount_errors, 1, "{:?}", cnc_mount_asm.diagnostics);
    assert!(battery_pocket(body(&cnc_mount_asm, "bottom")).is_none());

    let mut cnc_edge_doc = cnc_doc;
    {
        let cfg = cnc_edge_doc.mechanical.as_mut().unwrap();
        cfg.mounts.clear();
        let cell = cfg.battery.as_mut().unwrap();
        cell.at = Vec2 { x: 30.0, y: 33.5 };
        cell.cable_exit = Vec2 { x: 38.0, y: 33.5 };
    }
    let cnc_edge_asm = resolve(&cnc_edge_doc, &pcb());
    assert!(cnc_edge_asm.generation_blocked);
    let containment_errors = cnc_edge_asm
        .diagnostics
        .iter()
        .filter(|d| d.id == "mechanical:battery-cable-containment" && d.severity == Severity::Error)
        .count();
    assert_eq!(containment_errors, 1, "{:?}", cnc_edge_asm.diagnostics);
    assert!(battery_pocket(body(&cnc_edge_asm, "bottom")).is_none());

    // 9. Sub-chord CNC fillet badge breakthrough: corner between chord samples blocks resolve and suppresses cut.
    let mut cnc_clean_doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    {
        let cfg = cnc_clean_doc.mechanical.as_mut().unwrap();
        cfg.method = PlateMethod::Cnc;
        cfg.bottom_thickness = 3.0;
        let mut proc = crate::mechanical::default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        cfg.part_processes = Some(vec![proc]);
        let mut cell = flat_bat(true, 6.0);
        cell.size = Vec3 {
            x: 20.0,
            y: 12.0,
            z: 6.0,
        };
        cell.cable_exit = Vec2 { x: 38.0, y: 20.0 };
        cfg.battery = Some(cell);
    }
    let cnc_clean_asm = resolve(&cnc_clean_doc, &pcb());
    assert!(
        !cnc_clean_asm.generation_blocked,
        "{:?}",
        cnc_clean_asm.diagnostics
    );
    let clean_bottom = body(&cnc_clean_asm, "bottom");
    let (clean_ring, _) = battery_pocket(clean_bottom).expect("clean cnc flat pocket");
    let clean_sampled = crate::geometry::tessellate_exact_ring(clean_ring, 0.005);
    let (lo, hi) = contour_bounds(&clean_bottom.contours);
    let frame_center = Vec2 {
        x: (lo.x + hi.x) / 2.0,
        y: (lo.y + hi.y) / 2.0,
    };
    let (arc_center, arc_r) = clean_ring
        .segments
        .iter()
        .find_map(|seg| match *seg {
            RingSegment::Arc { end, center, .. } if center.x > 30.0 && center.y > 20.0 => {
                Some((center, crate::geometry2d::distance(center, end)))
            }
            _ => None,
        })
        .expect("top-right CNC fillet arc");
    let mut arc_angles: Vec<f64> = clean_sampled
        .iter()
        .filter(|&&p| {
            p.x >= arc_center.x - 1e-6
                && p.y >= arc_center.y - 1e-6
                && (crate::geometry2d::distance(arc_center, p) - arc_r).abs() < 1e-2
        })
        .map(|p| (p.y - arc_center.y).atan2(p.x - arc_center.x))
        .collect();
    arc_angles.sort_by(f64::total_cmp);
    let mid_idx = arc_angles.len() / 2 - 1;
    let mid_theta = 0.5 * (arc_angles[mid_idx] + arc_angles[mid_idx + 1]);
    let dir = Vec2 {
        x: mid_theta.cos(),
        y: mid_theta.sin(),
    };
    let make_corner_badge = |id: &str, d_mm: f64| -> (Vec<Vec2>, BadgeSpec) {
        let corner = Vec2 {
            x: arc_center.x + d_mm * dir.x,
            y: arc_center.y + d_mm * dir.y,
        };
        let rect = vec![
            corner,
            Vec2 {
                x: corner.x + 6.0,
                y: corner.y,
            },
            Vec2 {
                x: corner.x + 6.0,
                y: corner.y + 6.0,
            },
            Vec2 {
                x: corner.x,
                y: corner.y + 6.0,
            },
        ];
        let spec = BadgeSpec {
            id: id.into(),
            name: id.into(),
            side: AttachmentSide::Bottom,
            width: 6.0,
            height: 6.0,
            thickness: 1.5,
            offset: Vec2 {
                x: corner.x + 3.0 - frame_center.x,
                y: corner.y + 3.0 - frame_center.y,
            },
        };
        (rect, spec)
    };
    let (sub_chord_rect, sub_chord_spec) = make_corner_badge("cnc-subchord-badge", arc_r - 0.002);
    assert!(
        !crate::geometry2d::overlaps(&clean_sampled, &sub_chord_rect),
        "control premise: sampled chords miss corner between arc steps"
    );
    let mut sub_chord_doc = cnc_clean_doc.clone();
    sub_chord_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .badges
        .push(sub_chord_spec);
    let sub_chord_asm = resolve(&sub_chord_doc, &pcb());
    assert!(sub_chord_asm.generation_blocked);
    assert!(
        sub_chord_asm.diagnostics.iter().any(|d| {
            d.id == "mechanical:battery-badge-overlap" && d.severity == Severity::Error
        }),
        "{:?}",
        sub_chord_asm.diagnostics
    );
    assert!(battery_pocket(body(&sub_chord_asm, "bottom")).is_none());

    // Geometric clear control right outside exact arc (0.002 mm clearance): no badge overlap; pocket cut stays active.
    let (_, clear_arc_spec) = make_corner_badge("cnc-clear-arc-badge", arc_r + 0.002);
    let mut clear_arc_doc = cnc_clean_doc.clone();
    clear_arc_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .badges
        .push(clear_arc_spec);
    let clear_arc_asm = resolve(&clear_arc_doc, &pcb());
    assert!(
        !clear_arc_asm
            .diagnostics
            .iter()
            .any(|d| d.id == "mechanical:battery-badge-overlap"),
        "{:?}",
        clear_arc_asm.diagnostics
    );
    assert!(battery_pocket(body(&clear_arc_asm, "bottom")).is_some());

    // DFM-spaced control (>= 0.8 mm web between badge and pocket): resolves and prepares cleanly.
    let (_, clear_dfm_spec) = make_corner_badge("cnc-clear-dfm-badge", arc_r + 1.0);
    let mut clear_doc = cnc_clean_doc;
    clear_doc
        .mechanical
        .as_mut()
        .unwrap()
        .attachments
        .badges
        .push(clear_dfm_spec);
    let clear_asm = resolve(&clear_doc, &pcb());
    assert!(!clear_asm.generation_blocked, "{:?}", clear_asm.diagnostics);
    assert!(battery_pocket(body(&clear_asm, "bottom")).is_some());
    assert_prepares(&clear_asm);
}

fn overlap_two_piece_doc(edge_clearance_mm: f64) -> ProjectDoc {
    let mut spec = two_piece_spec(4.0, None, None);
    spec.overlap = Some(ShellOverlapSpec {
        drop_mm: 6.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.3,
        edge_clearance_mm,
        seam_gasket: None,
    });
    let mut doc = arch_doc(
        EnclosureArchitecture::TwoPiece { spec },
        ExteriorProfileSpec::default(),
    );
    doc.mechanical.as_mut().unwrap().bottom_thickness = 3.0;
    doc
}

#[test]
fn overlap_edge_clearance_blocks_pockets_undercutting_the_skirt_seat() {
    // A narrow cell hugging the frame edge: its pocket ring clears the shell
    // by a few mm, inside a wide seat web but fine at zero clearance. (The
    // exact web math is unit-tested in tilt; this pins the sculpting gate.)
    let near_edge = |doc: &mut ProjectDoc| {
        doc.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
            at: Vec2 { x: 52.0, y: 20.0 },
            cable_exit: Vec2 { x: 58.0, y: 20.0 },
            size: Vec3 {
                x: 10.0,
                y: 10.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            angle_deg: 0.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: true,
            preset: None,
            placement: BatteryPlacement::Manual,
        });
    };
    // The skirt has 6.3 mm of vertical clearance. Keep the requested web
    // below that limit so the pocket itself is the first failing feature.
    let mut breached = overlap_two_piece_doc(6.0);
    near_edge(&mut breached);
    let blocked = resolve(&breached, &pcb());
    assert!(
        blocked.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:battery-pocket-skirt-clearance"
                && finding.severity == Severity::Error
        }),
        "{:?}",
        blocked.diagnostics
    );
    assert!(blocked.generation_blocked);
    assert!(battery_pocket(body(&blocked, "bottom")).is_none());

    let mut clear = overlap_two_piece_doc(0.0);
    near_edge(&mut clear);
    let cut = resolve(&clear, &pcb());
    assert!(
        !cut.diagnostics
            .iter()
            .any(|finding| { finding.id == "mechanical:battery-pocket-skirt-clearance" }),
        "{:?}",
        cut.diagnostics
    );
    assert!(battery_pocket(body(&cut, "bottom")).is_some());
    assert_prepares(&cut);
}

#[test]
fn tilted_overlap_skirt_clips_to_the_common_offset_underside() {
    // The skirt trim shares the bottom wedge plane exactly (one resolved
    // underside, trim origin riding +edge_clearance): the lower edge is
    // max(parting - drop, height_at(xy) + clearance) at every XY while the
    // flat band and the structural bottom datum stay intact.
    let mut doc = overlap_two_piece_doc(0.5);
    let config = doc.mechanical.as_mut().unwrap();
    config.exterior_profile = angle_profile(5.0);
    // Flat 2.0 mm slab: front underside -4.1, so drop 8 bites 1.4 mm there.
    config.bottom_thickness = 2.0;
    let EnclosureArchitecture::TwoPiece { spec } = &mut config.architecture else {
        panic!("overlap fixture must stay two-piece");
    };
    spec.parting_seam_z = Some(3.0);
    // Drop 8 over the 5° wedge: the shallow front clips up while the deep
    // rear still reaches the drop line.
    spec.overlap.as_mut().unwrap().drop_mm = 8.0;
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let (bottom, top) = (body(&assembly, "bottom"), body(&assembly, "top-case"));
    // Common plane: the trim base equals the bottom wedge clip exactly.
    let (wedge_origin, wedge_normal, _) = clip_plane(bottom, "typing-wedge");
    let wedge = SlopedUnderside::from_plane(*wedge_origin, *wedge_normal).expect("wedge plane");
    let (clip_origin, clip_normal, semantic) = clip_plane(top, "overlap-skirt-clip");
    assert_eq!(*semantic, None);
    assert_eq!(*clip_normal, *wedge_normal);
    assert_close(clip_origin.x, wedge_origin.x);
    assert_close(clip_origin.y, wedge_origin.y);
    assert_close(clip_origin.z, wedge_origin.z + 0.5);
    // One skirt band (deepest corner reaches the drop line), one trim, and no
    // duplicate stock or leaked clips on the decoy bodies.
    let bands: Vec<_> = top
        .body
        .ops
        .iter()
        .filter(|op| op.id().starts_with("overlap-skirt:"))
        .collect();
    assert_eq!(bands.len(), 1);
    match bands[0] {
        BodyOp::Extrude { z_min, z_max, .. } => assert_eq!((*z_min, *z_max), (-5.0, 3.0)),
        op => panic!("expected the skirt ring extrusion, got {op:?}"),
    }
    assert_eq!(
        top.body
            .ops
            .iter()
            .filter(|op| matches!(op, BodyOp::ClipPlane { .. }))
            .count(),
        1,
        "top carries only the skirt trim: {:?}",
        top.body.ops
    );
    for decoy in [bottom, body(&assembly, "plate")] {
        assert!(
            !decoy
                .body
                .ops
                .iter()
                .any(|op| op.id() == "overlap-skirt-clip"),
            "{} must not carry the skirt trim",
            decoy.body.id
        );
    }
    // Structural bottom datum preserved: the exterior minimum on the boundary.
    assert_close(
        bottom.body.z.unwrap(),
        wedge.min_height_over_contours(&bottom.contours),
    );
    // XY-varying edge: front clips above the drop line, rear reaches it.
    let overlap = overlap_spec();
    let (lo, hi) = contour_bounds(&bottom.contours);
    let mid_x = (lo.x + hi.x) / 2.0;
    let edge_at =
        |p: Vec2| crate::mechanical::tilt::clipped_skirt_edge_z_at(p, &wedge, 3.0, &overlap);
    let front = edge_at(Vec2 { x: mid_x, y: lo.y });
    let rear = edge_at(Vec2 { x: mid_x, y: hi.y });
    assert!(
        front > -5.0 + 1.0,
        "shallow front edge {front} must clip above the -5.0 drop line"
    );
    assert_close(rear, -5.0);
    assert_close(front, wedge.height_at(Vec2 { x: mid_x, y: lo.y }) + 0.5);
    assert_prepares(&assembly);
}

fn overlap_spec() -> ShellOverlapSpec {
    ShellOverlapSpec {
        drop_mm: 8.0,
        skirt_thickness_mm: 2.0,
        radial_clearance_mm: 0.3,
        edge_clearance_mm: 0.5,
        seam_gasket: None,
    }
}

#[test]
fn tilted_overlap_pocket_cuts_cleanly_when_the_seat_web_holds() {
    // Interior wedge pockets keep the seat web, so tilt + drop compose.
    let mut doc = overlap_two_piece_doc(1.0);
    doc.mechanical.as_mut().unwrap().exterior_profile = angle_profile(6.0);
    doc.mechanical.as_mut().unwrap().battery = Some(MechanicalBattery {
        at: Vec2 { x: 30.0, y: 20.0 },
        cable_exit: Vec2 { x: 46.0, y: 20.0 },
        size: Vec3 {
            x: 24.0,
            y: 16.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    let assembly = resolve(&doc, &pcb());
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|finding| finding.id == "mechanical:battery-pocket-skirt-clearance"),
        "{:?}",
        assembly.diagnostics
    );
    assert!(battery_pocket(body(&assembly, "bottom")).is_some());
    assert_prepares(&assembly);
}

fn socketed_controller_definition() -> PartDefinition {
    let groups = ["left", "right"]
        .iter()
        .map(|id| SocketContactGroup {
            id: id.to_string(),
            pad_ids: Vec::new(),
            positions: (0..12)
                .map(|row| Vec2 {
                    x: if *id == "left" { -7.62 } else { 7.62 },
                    y: -12.7 + f64::from(row) * 2.54,
                })
                .collect(),
            pitch_mm: 2.54,
            orientation_deg: 90.0,
            spacing_mm: None,
            populated_count: 12,
            construction: SocketConstruction::Strip,
            requirement: SocketRequirement::Required,
        })
        .collect();
    let mut definition = definition("mcu", "controller", None);
    let mut layout_profile = profile("mcu");
    layout_profile.socket_layout = Some(SocketLayout { groups });
    // Profile validation needs access geometry: a socket keepout strip just
    // outside the right housing row (footprint frame), clear of the corridor
    // the cell tucks into.
    layout_profile.clearances = Some(vec![vec![
        Vec2 { x: 9.0, y: -14.0 },
        Vec2 { x: 12.0, y: -14.0 },
        Vec2 { x: 12.0, y: 14.0 },
        Vec2 { x: 9.0, y: 14.0 },
    ]]);
    definition.mechanical_profile = Some(layout_profile);
    definition
}

#[test]
fn under_controller_seated_cell_resolves_without_false_pocket_blocks() {
    // A narrow 1 mm cell seated in a 2.41 mm socket corridor: the MCU-driven
    // floor already clears the thin cell, so no pocket forms and neither the
    // corridor diagnostics nor the socket-hardware pocket gate may fire.
    // (The hardware gate's block branch is unit-tested in wedge.rs.)
    let mut doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    let mut mcu = part_at("mcu", "mcu", 30.0, 20.0);
    mcu.side = Side::Back;
    mcu.set_socket_kind(Some(SocketKind::Assembly {
        pcb: PcbSocketPreset::MillMax315,
        mcu_pin: McuPinPreset::MachinedRoundPin,
    }));
    doc.definitions.push(socketed_controller_definition());
    doc.boards[0].part_ids.push("mcu".into());
    doc.parts.push(mcu);
    let config = doc.mechanical.as_mut().unwrap();
    config.bottom_thickness = 3.0;
    config.battery = Some(MechanicalBattery {
        at: Vec2 { x: 30.0, y: 21.27 },
        cable_exit: Vec2 { x: 30.0, y: 31.27 },
        size: Vec3 {
            x: 8.0,
            y: 16.0,
            z: 1.0,
        },
        cable_width: Some(2.0),
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: true,
        preset: None,
        placement: BatteryPlacement::UnderController {
            part_id: "mcu".into(),
        },
    });
    let assembly = resolve(&doc, &pcb());
    assert!(
        !assembly.diagnostics.iter().any(|finding| {
            finding.id.contains("under-controller") && finding.severity == Severity::Error
        }),
        "{:?}",
        assembly.diagnostics
    );
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        battery_pocket(body(&assembly, "bottom")).is_none(),
        "the thin cell tucks above the MCU-driven floor with nothing to recess",
    );
    assert_prepares(&assembly);
}
