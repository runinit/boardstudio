use super::*;
use crate::geometry2d::contour_bounds;
use crate::mechanical::{plate_case_ir, resolve};
use crate::test_support::{configuration, rectangle, switch_document};
use std::f64::consts::FRAC_1_SQRT_2;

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
    let mut doc = switch_document(vec![], vec![]);
    let mut config = configuration("board");
    config.architecture = Some(EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 4.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
        },
    });
    config.exterior_profile = profile;
    doc.mechanical = Some(config);
    doc
}

fn body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
    assembly
        .case
        .bodies
        .iter()
        .find(|shell| shell.body.id == id)
        .unwrap()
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
fn ops_lowering_translates_every_feature_variant_and_bounds_blind_drills() {
    let mut shell = plate_case_ir(
        0,
        "bottom",
        "Bottom case",
        "board",
        Some(-6.0),
        2.0,
        vec![rectangle(0.0, 0.0, 60.0, 40.0)],
    );
    shell.body.kind = CaseKind::Tray;
    shell.body.wall_height = Some(8.0);
    shell.body.wall_thickness = Some(2.0);
    shell.body.mounts = Some(vec![Mount {
        id: "post".into(),
        at: Vec2 { x: 10.0, y: 10.0 },
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(6.0),
        height: Some(4.4),
    }]);
    shell.body.features = Some(vec![
        CaseFeature::RoundSeat {
            id: "seat:post".into(),
            at: Vec2 { x: 10.0, y: 10.0 },
            z: -4.0,
            height: 2.0,
            diameter: 3.2,
        },
        CaseFeature::ConicalSeat {
            id: "cone".into(),
            at: Vec2 { x: 30.0, y: 20.0 },
            z: -6.0,
            height: 1.0,
            diameter: 4.0,
            end_diameter: 2.2,
        },
        CaseFeature::SupportPrism {
            id: "rib".into(),
            points: vec![
                Vec2 { x: 40.0, y: 10.0 },
                Vec2 { x: 44.0, y: 10.0 },
                Vec2 { x: 44.0, y: 14.0 },
                Vec2 { x: 40.0, y: 14.0 },
            ],
            z: -4.0,
            height: 1.0,
        },
    ]);
    shell
        .body
        .feature_semantics
        .insert("seat:post".into(), FeatureSemantic::HeatSetInsert);
    ensure_ops_shell(&mut shell).unwrap();
    let ops = &shell.body.ops;
    assert!(
        ops.iter()
            .any(|op| matches!(op, BodyOp::UnionCylinder { id, .. } if id == "boss:post")),
        "boss union stays: {ops:?}"
    );
    assert!(
        !ops.iter()
            .any(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id == "hole:post")),
        "blind drill suppressed: {ops:?}"
    );
    assert!(
        ops.iter().any(
            |op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("seat:post"))
        ),
        "round seat lowers: {ops:?}"
    );
    assert!(
        ops.iter()
            .any(|op| matches!(op, BodyOp::SubtractCone { id, .. } if id.starts_with("cone"))),
        "conical seat lowers: {ops:?}"
    );
    assert!(
        ops.iter()
            .any(|op| matches!(op, BodyOp::UnionPrism { id, .. } if id.starts_with("rib"))),
        "support prism lowers: {ops:?}"
    );
    assert!(
        shell.body.mounts.is_none() && shell.body.features.is_none(),
        "lowered shells keep zero mixed legacy fields"
    );
}

#[test]
fn default_profile_leaves_every_body_untouched() {
    let doc = tray_doc(ExteriorProfileSpec::default(), vec![]);
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    for shell in &assembly.case.bodies {
        assert!(
            shell.body.ops.is_empty(),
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
    assert!(
        bottom.body.mounts.is_none()
            && bottom.body.features.is_none()
            && bottom.body.openings.is_none(),
        "lowered shells keep zero mixed legacy fields"
    );
    let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    let theta = 6.0f64.to_radians();
    assert!((normal.x - 0.0).abs() < 1e-9, "normal = {normal:?}");
    assert!((normal.y + theta.sin()).abs() < 1e-9, "normal = {normal:?}");
    assert!((normal.z + theta.cos()).abs() < 1e-9, "normal = {normal:?}");
    // Sign check: a kept point on the rear plane scores `<= 0` while a
    // point below the front plane (removed wedge) scores `> 0`.
    let (lo, hi) = contour_bounds(&bottom.contours);
    let dot = |p: Vec3| {
        (p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y + (p.z - origin.z) * normal.z
    };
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
    assert!(dot(rear_bottom) <= 1e-9, "rear bottom must be kept");
    assert!(dot(front_below) > 0.0, "below-front must be removed");
    assert!(crate::case::prepare(&assembly.case).is_ok());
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
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:typing-wedge-chin" && finding.severity == Severity::Warning
        }),
        "{:?}",
        assembly.diagnostics
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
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
    assert!((z_axis.x - 0.0).abs() < 1e-9);
    assert!((z_axis.y - theta.sin()).abs() < 1e-9);
    assert!((z_axis.z - theta.cos()).abs() < 1e-9);
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

#[test]
fn top_and_bottom_chamfers_cut_four_symmetric_edges() {
    let doc = two_piece_doc(ExteriorProfileSpec {
        top_chamfer_mm: 1.0,
        bottom_chamfer_mm: 1.0,
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    for (id, prefix) in [("top-case", "chamfer:top"), ("bottom", "chamfer:bottom")] {
        let shell = body(&assembly, id);
        for edge in ["front", "rear", "left", "right"] {
            let (_, _, semantic) = clip_plane(shell, &format!("{prefix}:{edge}"));
            assert_eq!(*semantic, Some(FeatureSemantic::ExteriorChamfer));
        }
    }
    // An oversized chamfer clamps to the wall instead of piercing it.
    let doc = two_piece_doc(ExteriorProfileSpec {
        top_chamfer_mm: 10.0,
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:exterior-chamfer-clamp"
                && finding.severity == Severity::Warning
        }),
        "{:?}",
        assembly.diagnostics
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

#[test]
fn sloped_bottoms_skip_front_and_rear_chamfers() {
    let doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 6.0,
            bottom_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let ids: Vec<&str> = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::ClipPlane { id, .. } if id.starts_with("chamfer:bottom") => Some(id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec!["chamfer:bottom:left", "chamfer:bottom:right"]);
    assert!(crate::case::prepare(&assembly.case).is_ok());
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
    assert!((origin.y - (lo.y + 2.0)).abs() < 1e-9);
    assert!((normal.x - 0.0).abs() < 1e-9);
    assert!((normal.y + angle.sin()).abs() < 1e-9);
    assert!((normal.z - angle.cos()).abs() < 1e-9);
    let dot = |p: Vec3| {
        (p.x - origin.x) * normal.x + (p.y - origin.y) * normal.y + (p.z - origin.z) * normal.z
    };
    let cx = origin.x;
    let top_z = origin.z;
    // Front-top corner is removed; the bezel face and interior stay.
    assert!(
        dot(Vec3 {
            x: cx,
            y: lo.y,
            z: top_z
        }) > 0.0
    );
    assert!(
        dot(Vec3 {
            x: cx,
            y: lo.y + 3.0,
            z: top_z - 1.0
        }) < 0.0
    );
    assert!(
        dot(Vec3 {
            x: cx,
            y: lo.y,
            z: top_z - 5.0
        }) < 0.0
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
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
            assert!((axis.z - 0.0).abs() < 1e-9, "bore must be horizontal");
            assert!((*radius - 1.1).abs() < 1e-9);
            assert!(
                (*depth - 1.5).abs() < 1e-9,
                "blind depth stays inside 2 mm wall"
            );
            match side {
                AttachmentSide::Left => {
                    assert!((axis.x - 1.0).abs() < 1e-9);
                    assert!((origin.x - lo.x).abs() < 1e-9);
                }
                AttachmentSide::Front => {
                    assert!((axis.y - 1.0).abs() < 1e-9);
                    assert!((origin.y - lo.y).abs() < 1e-9);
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
        assert!((along[0] - 0.25).abs() < 1e-9, "{along:?}");
        assert!((along[1] - 0.75).abs() < 1e-9, "{along:?}");
        assert!(crate::case::prepare(&assembly.case).is_ok());
    }
}

#[test]
fn lower_skirt_lid_lowering_keeps_walls_below_roof() {
    let doc = two_piece_doc(ExteriorProfileSpec {
        top_chamfer_mm: 1.0,
        ..ExteriorProfileSpec::default()
    });
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let top = body(&assembly, "top-case");
    assert_eq!(top.body.kind, CaseKind::Lid);
    let slab = top
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::Extrude {
                id, z_min, z_max, ..
            } if id.starts_with("sculpt:slab:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .expect("lowered lid must have a roof slab Extrude");
    let wall = top
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::Extrude {
                id, z_min, z_max, ..
            } if id.starts_with("sculpt:wall:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .expect("lowered lid must have a skirt wall Extrude");
    assert!(
        wall.1 <= slab.0 + 1e-9,
        "Lid walls {wall:?} must sit below roof slab {slab:?}"
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

#[test]
fn typing_wedge_extends_bottom_entry_holes_and_removes_buried_exposed_weight_pocket() {
    let mut doc = two_piece_doc(ExteriorProfileSpec {
        typing_angle_deg: 6.0,
        ..ExteriorProfileSpec::default()
    });
    let config = doc.mechanical.as_mut().unwrap();
    config.closure_mounts = Some(vec![Mount {
        id: "closure-1".into(),
        at: Vec2 { x: 4.0, y: 20.0 },
        kind: MountKind::Hole,
        hole_diameter: 2.2,
        boss_diameter: Some(5.0),
        height: None,
    }]);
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
    let z_rear = bottom.body.z.unwrap();
    // Bottom-entry closure screw hole extends all the way through the rear wedge stock.
    let hole_z_min = bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::SubtractCylinder { id, z_min, .. } if id.contains("closure-1") => Some(*z_min),
            _ => None,
        })
        .expect("closure hole must exist");
    assert!(
        hole_z_min <= z_rear - 1.0 + 1e-6,
        "hole z_min {hole_z_min} must extend below z_rear {z_rear}"
    );
    // Horizontal exposed weight pocket is removed with a warning rather than buried.
    assert!(
        !bottom.body.ops.iter().any(|op| matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::WeightPocket),
                ..
            }
        )),
        "buried horizontal exposed weight pocket must be removed"
    );
    assert!(
        assembly
            .diagnostics
            .iter()
            .any(|f| f.id == "mechanical:typing-wedge-exposed-weight"),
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
    let sd = (world_top.x - origin.x) * normal.x
        + (world_top.y - origin.y) * normal.y
        + (world_top.z - origin.z) * normal.z;
    assert!(
        sd.abs() < 1e-6,
        "exposed weight top face must lie on wedge plane (sd={sd})"
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
}

#[test]
fn wedged_bottom_chamfers_follow_sloped_underside_plane() {
    let doc = tray_doc(
        ExteriorProfileSpec {
            typing_angle_deg: 7.0,
            bottom_chamfer_mm: 1.0,
            ..ExteriorProfileSpec::default()
        },
        vec![],
    );
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let bottom = body(&assembly, "bottom");
    let (w_orig, _, _) = clip_plane(bottom, "typing-wedge");
    let (lo, hi) = contour_bounds(&bottom.contours);
    let theta = 7.0f64.to_radians();
    let (sin, cos) = theta.sin_cos();
    let tan = theta.tan();
    let sloped_z = |y: f64| w_orig.z - (y - lo.y) * tan;

    for (edge, edge_x, nx) in [
        ("left", lo.x, -FRAC_1_SQRT_2),
        ("right", hi.x, FRAC_1_SQRT_2),
    ] {
        let (orig, normal, _) = clip_plane(bottom, &format!("chamfer:bottom:{edge}"));
        assert!((normal.x - nx).abs() < 1e-9);
        assert!((normal.y + FRAC_1_SQRT_2 * sin).abs() < 1e-9);
        assert!((normal.z + FRAC_1_SQRT_2 * cos).abs() < 1e-9);
        let sd = |y: f64| {
            let p = Vec3 {
                x: edge_x,
                y,
                z: sloped_z(y),
            };
            (p.x - orig.x) * normal.x + (p.y - orig.y) * normal.y + (p.z - orig.z) * normal.z
        };
        assert!(
            (sd(lo.y) - sd(hi.y)).abs() < 1e-9,
            "chamfer depth must stay uniform from front {} to rear {}",
            sd(lo.y),
            sd(hi.y)
        );
        assert!(sd(lo.y) > 0.5, "bottom sloped edge must be clipped");
    }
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
    assert!(bottom.body.cavity_corner_radius.is_some());
    let wall_holes = bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::Extrude { id, holes, .. } if id.starts_with("sculpt:wall:") => Some(holes),
            _ => None,
        })
        .expect("CNC sculpted tray must have wall Extrude");
    assert!(
        wall_holes.iter().any(|ring| ring.segments.len() > 4),
        "CNC cavity corner fillet must be preserved in lowered wall hole"
    );
    assert!(crate::case::prepare(&assembly.case).is_ok());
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
    config.architecture = Some(architecture);
    config.exterior_profile = profile;
    doc.mechanical = Some(config);
    doc
}

fn mount_two_piece() -> TwoPieceSpec {
    TwoPieceSpec {
        bezel_top_height: 8.0,
        bezel_margin: 4.0,
        parting_seam_z: None,
        lip: None,
        blocker: None,
    }
}

fn sandwich_layers() -> Vec<StackLayerSpec> {
    [
        ("base", StackLayerKind::ClosedPlate, 3.0),
        ("mid", StackLayerKind::OpenMidFrame, 8.1),
        ("plate", StackLayerKind::SwitchPlate, 1.5),
        ("bezel", StackLayerKind::OpenMidFrame, 3.0),
    ]
    .into_iter()
    .map(|(id, kind, thickness)| StackLayerSpec {
        id: id.into(),
        name: id.into(),
        kind,
        thickness,
        inset: None,
    })
    .collect()
}

fn gasket_fixture_doc(
    profile: ExteriorProfileSpec,
    carrier: GasketCarrier,
    closure: Option<CaseClosureSpec>,
) -> (ProjectDoc, Vec<Contour>) {
    let input: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
    ))
    .unwrap();
    let mut document: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
    let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
    let config = document.mechanical.as_mut().unwrap();
    config.architecture = Some(EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier,
        plate_mode: PlateMode::Plated,
        compression: Some(GasketCompressionSpec::poron_default()),
        closure,
        two_piece: None,
    });
    config.exterior_profile = profile;
    (document, contours)
}

/// Exact typing-wedge contract shared by every architecture: the wedge
/// plane passes through the front base (`z_front == flat_base`) and drops
/// to `z_rear` at the rear edge, the floor/mating interface
/// (`body.z + thickness == flat_top`) never moves, the front floor never
/// thins, stock extends 1 mm below the rear corner for the clip, and the
/// lowered `BodyOp` body carries zero legacy fields with empty prepared
/// cavities.
#[track_caller]
fn assert_typing_wedge(
    assembly: &MechanicalAssembly,
    angle_deg: f64,
    flat_base: f64,
    flat_top: f64,
    label: &str,
) {
    assert!(
        !assembly.generation_blocked,
        "{label} @{angle_deg}: {:?}",
        assembly.diagnostics
    );
    assert!(
        assembly
            .diagnostics
            .iter()
            .all(|finding| finding.id != "mechanical:sculpting-lower"),
        "{label} @{angle_deg} skipped the wedge: {:?}",
        assembly.diagnostics
    );
    let prepared = crate::case::prepare(&assembly.case)
        .unwrap_or_else(|error| panic!("{label} @{angle_deg} prepare: {error}"));
    for (shell, prep) in assembly.case.bodies.iter().zip(&prepared.bodies) {
        if shell.body.ops.is_empty() {
            continue;
        }
        assert!(
            shell
                .body
                .mounts
                .as_ref()
                .is_none_or(|mounts| mounts.is_empty())
                && shell
                    .body
                    .features
                    .as_ref()
                    .is_none_or(|features| features.is_empty())
                && shell
                    .body
                    .openings
                    .as_ref()
                    .is_none_or(|openings| openings.is_empty()),
            "{label} @{angle_deg}: {} mixes BodyOp ops with legacy fields",
            shell.body.id
        );
        assert!(
            prep.regions.iter().all(|region| region.cavities.is_empty()),
            "{label} @{angle_deg}: {} prepared cavities must stay empty for BodyOp bodies",
            shell.body.id
        );
    }
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|shell| shell.body.effective_role() == BodyRole::BottomCase)
        .unwrap_or_else(|| panic!("{label} @{angle_deg}: missing BottomCase"));
    let (origin, normal, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    let theta = angle_deg.to_radians();
    assert!((normal.x - 0.0).abs() < 1e-9, "{label} normal = {normal:?}");
    assert!(
        (normal.y + theta.sin()).abs() < 1e-9,
        "{label} normal = {normal:?}"
    );
    assert!(
        (normal.z + theta.cos()).abs() < 1e-9,
        "{label} normal = {normal:?}"
    );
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
            doc.mechanical.as_mut().unwrap().tray_profile = Some(TrayProfile::LowProfile);
            (doc, pcb())
        }),
        ("top-mount", |profile| {
            (
                arch_doc(
                    EnclosureArchitecture::TopMount {
                        two_piece: mount_two_piece(),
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
                        two_piece: mount_two_piece(),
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
                        two_piece: mount_two_piece(),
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
                        layers: sandwich_layers(),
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
                Some(CaseClosureSpec::Screws { hardware_id: None }),
            )
        }),
        ("gasket-pcb-screws", |profile| {
            gasket_fixture_doc(
                profile,
                GasketCarrier::Pcb,
                Some(CaseClosureSpec::Screws { hardware_id: None }),
            )
        }),
        ("gasket-pcb-magnets", |profile| {
            gasket_fixture_doc(
                profile,
                GasketCarrier::Pcb,
                Some(CaseClosureSpec::Magnets {
                    diameter_mm: 3.0,
                    depth_mm: 2.1,
                    step_height_mm: 3.0,
                    radial_clearance_mm: 0.15,
                    min_per_half: 4,
                }),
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
        let flat_bottom = flat
            .case
            .bodies
            .iter()
            .find(|shell| shell.body.effective_role() == BodyRole::BottomCase)
            .unwrap_or_else(|| panic!("{label} flat: missing BottomCase"));
        let flat_base = flat_bottom.body.z.unwrap();
        let flat_top = flat_base + flat_bottom.body.thickness;
        for angle in [4.5, 6.0, 8.0, 12.0] {
            let (doc, contours) = build(angle_profile(angle));
            let assembly = resolve(&doc, &contours);
            assert_typing_wedge(&assembly, angle, flat_base, flat_top, label);
        }
    }
}

#[test]
fn sandwich_typing_wedge_warns_that_the_bottom_plate_leaves_flat_sheet() {
    let doc = arch_doc(
        EnclosureArchitecture::Sandwich {
            layers: sandwich_layers(),
        },
        angle_profile(6.0),
    );
    let assembly = resolve(&doc, &pcb());
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    assert!(
        assembly.diagnostics.iter().any(|finding| {
            finding.id == "mechanical:typing-wedge-sandwich"
                && finding.severity == Severity::Warning
        }),
        "{:?}",
        assembly.diagnostics
    );
    let bottom = body(&assembly, "bottom");
    let (_, _, semantic) = clip_plane(bottom, "typing-wedge");
    assert_eq!(*semantic, Some(FeatureSemantic::TypingWedge));
    assert!(crate::case::prepare(&assembly.case).is_ok());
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
    let assembly = resolve(&doc, &halves);
    assert_typing_wedge(&assembly, 6.5, flat_base, flat_top, "split-tray");
    let bottom = body(&assembly, "bottom");
    assert!(
        bottom.body.allow_multi_shell,
        "split halves must lower with allow_multi_shell preserved"
    );
    let slabs: Vec<(f64, f64)> = bottom
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::Extrude {
                id, z_min, z_max, ..
            } if id.starts_with("sculpt:slab:") => Some((*z_min, *z_max)),
            _ => None,
        })
        .collect();
    assert_eq!(slabs.len(), 2, "one slab per half: {:?}", bottom.body.ops);
    assert_eq!(
        slabs[0], slabs[1],
        "both halves share identical wedge stock bounds"
    );
    let prepared = crate::case::prepare(&assembly.case).unwrap();
    let prepared_bottom = prepared
        .bodies
        .iter()
        .find(|prep| prep.body.id == "bottom")
        .unwrap();
    assert_eq!(prepared_bottom.regions.len(), 2);
}
