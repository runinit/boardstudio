//! Viewport-local geometry for the interval before accepted exact CAD is ready.

use crate::case_generation_lifecycle::CaseSceneFidelity;
use crate::draft_mesh::{
    extruded_polygon_mesh, hollow_rim_mesh, is_strict_inset, merge_draft_meshes, sloped_prism_mesh,
};
use crate::runtime::CadScene;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{
    BodyOp, BodyRole, CaseIR, Contour, FeatureSemantic, MechanicalAssembly, PreparedCaseAssemblyIR,
    Vec2, polygon_contains, polygon_signed_area,
};
use boardstudio_web_host::cad_jobs::{CadBodyMesh, CadResult};
use std::rc::Rc;

pub(crate) fn build_draft_case_scene(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    assembly: Rc<MechanicalAssembly>,
    contours: &[Contour],
) -> Option<Rc<CadScene>> {
    let _span = boardstudio_web_runtime::perf::PerfSpan::new("bs:draft_case_scene");
    if assembly.case.bodies.is_empty() {
        return None;
    }
    let revision = snapshot.document.revision;
    let bodies = assembly
        .case
        .bodies
        .iter()
        .map(|ir| draft_body(ir, contours))
        .collect::<Option<Vec<_>>>()?;
    Some(Rc::new(CadScene {
        scope: scope.clone(),
        token: snapshot.token,
        snapshot: snapshot.clone(),
        result: CadResult {
            revision,
            bodies,
            ..CadResult::default()
        },
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision,
            bodies: Vec::new(),
        }),
        physical_fingerprint: None,
        mechanical: Some(assembly),
        fidelity: CaseSceneFidelity::Draft,
        contours: contours.to_vec().into(),
    }))
}

fn draft_body(ir: &CaseIR, board_contours: &[Contour]) -> Option<CadBodyMesh> {
    let body = &ir.body;
    let contours = if ir.contours.iter().any(|contour| !contour.hole) {
        &ir.contours
    } else {
        board_contours
    };
    let role = body.effective_role();
    let base = body.z.unwrap_or(0.0);
    let wall = body.wall_height.unwrap_or(0.0).max(0.0);
    // A top case or integrated plate hangs its walls below the roof slab; every
    // other body raises them from its slab.
    let hanging_walls = matches!(role, BodyRole::Plate | BodyRole::TopCase);
    let slab_base = if hanging_walls { base + wall } else { base };
    let slab_top = slab_base + body.thickness;
    // A flat sheet bottom reports the stack's wall height, but its stock stops
    // at the floor.
    let flat_sheet = role == BodyRole::BottomCase
        && body
            .ops
            .iter()
            .filter_map(|op| match op {
                BodyOp::Extrude { z_max, .. } => Some(*z_max),
                _ => None,
            })
            .reduce(f64::max)
            .is_some_and(|top| top <= slab_top + 1e-7);
    let has_rim = wall > 0.0 && !flat_sheet;
    let open_slab = matches!(role, BodyRole::TopCase | BodyRole::MidLayer);
    let pose = (!body.pose.is_identity()).then_some(body.pose);
    let wedge = body.ops.iter().find_map(|op| match op {
        BodyOp::ClipPlane {
            origin,
            normal,
            semantic: Some(FeatureSemantic::TypingWedge),
            ..
        } => Some((*origin, *normal)),
        _ => None,
    });
    let mut prisms = Vec::new();

    for outer in contours.iter().filter(|contour| !contour.hole) {
        let ring = &outer.points;
        // Keep the main opening in a bezel or frame. Small fabrication cutouts
        // and the exact shell's CSG features arrive with the exact scene.
        let opening = contours
            .iter()
            .filter(|contour| (has_rim || open_slab) && contour.hole)
            .map(|contour| contour.points.as_slice())
            .filter(|hole| hole.first().is_some_and(|&p| polygon_contains(ring, p)))
            .map(|hole| (polygon_signed_area(hole).abs(), hole))
            .max_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, hole)| hole);
        let slab = if let Some(plane) = wedge {
            sloped_prism_mesh(ring, slab_top, plane, pose)
        } else if open_slab && let Some(opening) = opening {
            hollow_rim_mesh(ring, opening, slab_base, slab_top, pose)
        } else {
            None
        };
        prisms.push(slab.or_else(|| extruded_polygon_mesh(ring, slab_base, slab_top, pose))?);

        if has_rim {
            let inset = body
                .wall_thickness
                .and_then(|width| inset_ring(ring, width));
            let cavity = inset.as_deref().or(opening).unwrap_or_default();
            let (low, high) = if hanging_walls {
                (base, slab_base)
            } else {
                (slab_top, slab_top + wall)
            };
            prisms.push(
                hollow_rim_mesh(ring, cavity, low, high, pose)
                    .or_else(|| extruded_polygon_mesh(ring, low, high, pose))?,
            );
        }
    }
    let (all_positions, all_normals, edge_starts, edge_ends) = merge_draft_meshes(prisms);
    if all_positions.is_empty() {
        return None;
    }
    Some(CadBodyMesh {
        id: body.id.clone(),
        name: body.name.clone(),
        positions: all_positions.into(),
        normals: all_normals.into(),
        edge_starts: Some(edge_starts.into()),
        edge_ends: Some(edge_ends.into()),
    })
}

/// Intersect the adjacent offset lines at each corner. A collapsed draft
/// inset falls back to an authored opening or solid stock.
fn inset_ring(ring: &[Vec2], width: f64) -> Option<Vec<Vec2>> {
    let ring = if ring.first() == ring.last() && !ring.is_empty() {
        &ring[..ring.len() - 1]
    } else {
        ring
    };
    let area = polygon_signed_area(ring);
    if area == 0.0 || !area.is_finite() || !width.is_finite() || width <= 0.0 {
        return None;
    }
    let normal = |a: Vec2, b: Vec2| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = dx.hypot(dy);
        (length > 0.0).then(|| {
            let gain = area.signum() / length;
            Vec2 {
                x: -dy * gain,
                y: dx * gain,
            }
        })
    };
    let n = ring.len();
    let inset = (0..n)
        .map(|i| {
            let p = ring[i];
            let a = normal(ring[(i + n - 1) % n], p)?;
            let b = normal(p, ring[(i + 1) % n])?;
            let scale = width / (1.0 + a.x * b.x + a.y * b.y);
            let q = Vec2 {
                x: p.x + scale * (a.x + b.x),
                y: p.y + scale * (a.y + b.y),
            };
            (q.x.is_finite() && q.y.is_finite()).then_some(q)
        })
        .collect::<Option<Vec<_>>>()?;
    let inset_area = polygon_signed_area(&inset);
    (inset_area * area > 0.0
        && inset_area.abs() < area.abs()
        && (0..n).all(|i| {
            let j = (i + 1) % n;
            // Past collapse, corresponding edges can point backwards even if
            // the polygon still appears to have the same winding.
            (ring[j].x - ring[i].x) * (inset[j].x - inset[i].x)
                + (ring[j].y - ring[i].y) * (inset[j].y - inset[i].y)
                > 0.0
        })
        && is_strict_inset(ring, &inset))
    .then_some(inset)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draft_mesh::{analytic_edge_set, triangle_feature_edge_set};
    use boardstudio_application::{CoreEngine, SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{EnclosureArchitecture, TwoPieceSpec};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config, empty_scene};
    use std::sync::Arc;

    /// Merged analytic edges must equal triangle extraction over the
    /// concatenated body soup (quantized undirected set).
    fn assert_body_edges_match(mesh: &CadBodyMesh) {
        let starts = mesh.edge_starts.as_ref().unwrap();
        let ends = mesh.edge_ends.as_ref().unwrap();
        assert_eq!(starts.len(), ends.len());
        assert!(starts.len().is_multiple_of(3));
        assert!(starts.iter().chain(ends.iter()).all(|v| v.is_finite()));
        assert_eq!(
            analytic_edge_set(starts, ends),
            triangle_feature_edge_set(&mesh.positions),
            "body {}",
            mesh.id,
        );
    }

    fn rect_contour(x0: f64, y0: f64, x1: f64, y1: f64, hole: bool) -> Contour {
        Contour {
            points: vec![
                Vec2 { x: x0, y: y0 },
                Vec2 { x: x1, y: y0 },
                Vec2 { x: x1, y: y1 },
                Vec2 { x: x0, y: y1 },
            ],
            hole,
        }
    }

    fn draft_case_ir(
        id: &str,
        role: BodyRole,
        thickness: f64,
        z: f64,
        wall_height: f64,
        wall_thickness: Option<f64>,
        contours: Vec<Contour>,
    ) -> CaseIR {
        use boardstudio_model::model::CaseBody;
        CaseIR {
            revision: 3,
            body: CaseBody {
                id: id.into(),
                name: id.into(),
                board_id: "board".into(),
                role: Some(role),
                thickness,
                clearance: 0.0,
                z: Some(z),
                wall_height: Some(wall_height),
                wall_thickness,
                ..Default::default()
            },
            contours,
        }
    }

    #[test]
    fn draft_bodies_carry_edges_matching_triangle_extraction() {
        use boardstudio_model::model::{BodyOp, FeatureSemantic, Pose3, Vec3};
        let outer = rect_contour(0., 0., 10., 10., false);
        let opening = rect_contour(2., 2., 8., 8., true);
        // Plate: single solid slab, no rim.
        let plate = draft_case_ir(
            "plate",
            BodyRole::Plate,
            2.,
            0.,
            0.,
            None,
            vec![outer.clone()],
        );
        let mesh = draft_body(&plate, &[]).unwrap();
        assert_eq!(mesh.edge_starts.as_ref().unwrap().len(), 12 * 3);
        assert_body_edges_match(&mesh);
        // Solid tray: slab + solid rim share one triangulation, so the
        // coincident interface diagonals crease and must be emitted.
        let tray = draft_case_ir(
            "tray",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            None,
            vec![outer.clone()],
        );
        let mesh = draft_body(&tray, &[]).unwrap();
        assert_eq!(mesh.edge_starts.as_ref().unwrap().len(), 21 * 3);
        assert_body_edges_match(&mesh);
        // Tray with a real rim wall: slab + hollow rim, deduped interface.
        let rimmed = draft_case_ir(
            "rimmed",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            Some(1.0),
            vec![outer.clone()],
        );
        assert_body_edges_match(&draft_body(&rimmed, &[]).unwrap());
        // Lid: slab on top of its rim.
        let lid = draft_case_ir(
            "lid",
            BodyRole::TopCase,
            2.,
            0.,
            4.,
            Some(1.0),
            vec![outer.clone()],
        );
        assert_body_edges_match(&draft_body(&lid, &[]).unwrap());
        // Open bezel over an authored opening (collapsed inset falls back to
        // the opening, so slab and rim coincide and crease their diagonals).
        let mut bezel = draft_case_ir(
            "bezel",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            Some(6.0),
            vec![outer.clone(), opening.clone()],
        );
        bezel.body.role = Some(BodyRole::TopCase);
        assert_body_edges_match(&draft_body(&bezel, &[]).unwrap());
        // Sloped typing-wedge tray.
        let mut wedge = draft_case_ir(
            "wedge",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            Some(1.0),
            vec![outer.clone()],
        );
        wedge.body.ops = vec![BodyOp::ClipPlane {
            id: "typing-wedge".into(),
            origin: Vec3 {
                x: 0.,
                y: 0.,
                z: 1.,
            },
            normal: Vec3 {
                x: 0.,
                y: -0.05,
                z: -1.,
            },
            semantic: Some(FeatureSemantic::TypingWedge),
        }];
        assert_body_edges_match(&draft_body(&wedge, &[]).unwrap());
        // Posed tray: rotated frame plus translation.
        let mut posed = draft_case_ir(
            "posed",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            Some(1.0),
            vec![outer],
        );
        let (sin, cos) = 30f64.to_radians().sin_cos();
        posed.body.pose = Pose3 {
            origin: Vec3 {
                x: 10.,
                y: -5.,
                z: 3.,
            },
            x_axis: Vec3 {
                x: cos,
                y: sin,
                z: 0.,
            },
            y_axis: Vec3 {
                x: -sin,
                y: cos,
                z: 0.,
            },
            z_axis: Vec3 {
                x: 0.,
                y: 0.,
                z: 1.,
            },
        };
        assert_body_edges_match(&draft_body(&posed, &[]).unwrap());
        // Two disjoint outer contours append two slab+rim stacks.
        let split = draft_case_ir(
            "split",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            Some(1.0),
            vec![
                rect_contour(0., 0., 6., 6., false),
                rect_contour(8., 0., 14., 6., false),
            ],
        );
        assert_body_edges_match(&draft_body(&split, &[]).unwrap());
    }

    #[test]
    fn flat_sheet_bottom_draws_no_rim_despite_its_stack_wall_height() {
        let outer = rect_contour(0., 0., 10., 10., false);
        let mut sheet = draft_case_ir(
            "sheet",
            BodyRole::BottomCase,
            2.,
            0.,
            4.,
            Some(1.0),
            vec![outer.clone()],
        );
        let stock = |z_max| BodyOp::Extrude {
            id: "shell-stock:0".into(),
            outer: boardstudio_model::model::ExactRing::from_polygon(&outer.points),
            holes: vec![],
            z_min: 0.,
            z_max,
            semantic: None,
        };
        sheet.body.ops = vec![stock(2.)];
        let mesh = draft_body(&sheet, &[]).unwrap();
        assert_eq!(mesh.edge_starts.as_ref().unwrap().len(), 12 * 3);
        // A tray's stock rises past its floor slab, so the same body keeps a rim.
        sheet.body.ops = vec![stock(6.)];
        let mesh = draft_body(&sheet, &[]).unwrap();
        assert!(mesh.edge_starts.as_ref().unwrap().len() > 12 * 3);
    }

    #[test]
    fn inset_rejects_a_collapsed_neck_while_preserving_a_valid_concave_wall() {
        let mut ring = [
            [0., 0.],
            [4., 0.],
            [4., 1.5],
            [8., 1.5],
            [8., 0.],
            [12., 0.],
            [12., 4.],
            [8., 4.],
            [8., 2.5],
            [4., 2.5],
            [4., 4.],
            [0., 4.],
        ]
        .map(|[x, y]| Vec2 { x, y });
        for _ in 0..2 {
            let inset = inset_ring(&ring, 0.25).expect("wall leaves an open neck");
            assert_eq!(inset.len(), ring.len());
            assert!(inset.iter().all(|&point| polygon_contains(&ring, point)));
            assert!(
                inset_ring(&ring, 0.75).is_none(),
                "inset edges cross at the neck"
            );
            ring.reverse();
        }
    }

    #[test]
    fn configured_bodies_keep_draft_identity_foam_visibility_and_typing_wedge() {
        // The legacy v1 gasket fixture cannot parse under the v10
        // single-authority model (Wave 2A fixture migration owns that file),
        // so build the equivalent plate-tab gasket directly: 100x70 mm
        // outline, curated Poron-strip screws, no foam layers.
        let contours: Vec<Contour> = vec![rect_contour(0., 0., 100., 70., false)];
        let gasket_doc = TestDoc::new("gasket-draft")
            .board("board", &[])
            .rect_outline("board", Vec2 { x: 50., y: 35. }, Vec2 { x: 100., y: 70. })
            .with(|doc| {
                let mut configuration = default_mech_config("board");
                configuration.architecture = EnclosureArchitecture::plate_tab_gasket_default();
                configuration.plate_foam_thickness = 0.;
                configuration.bottom_foam_thickness = 0.;
                doc.mechanical = Some(configuration);
            })
            .build();
        let two_piece = EnclosureArchitecture::TwoPiece {
            spec: TwoPieceSpec {
                bezel_top_height: 8.0,
                bezel_margin: 4.0,
                bezel_overhang: 0.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            },
        };
        for (gasket, architecture, tilt, foam) in [
            (false, None, 0., true),
            (true, None, 0., false),
            (false, Some(two_piece.clone()), 7., true),
            (false, Some(two_piece), 0., false),
        ] {
            let document = if gasket {
                gasket_doc.clone()
            } else {
                TestDoc::new("case-draft")
                    .board("board", &[])
                    .with(|doc| {
                        let mut configuration = default_mech_config("board");
                        if let Some(arch) = architecture {
                            configuration.architecture = arch;
                        }
                        configuration.exterior_profile.typing_angle_deg = tilt;
                        configuration.plate_foam_thickness = if foam { 2. } else { 0. };
                        configuration.bottom_foam_thickness = if foam { 1. } else { 0. };
                        doc.mechanical = Some(configuration);
                    })
                    .build()
            };
            let snapshot = AcceptedSnapshot {
                token: SnapshotToken(7),
                session_epoch: SessionEpoch(1),
                scene: empty_scene(document.revision),
                document: Arc::new(document),
            };
            let scope = Scope {
                session_epoch: snapshot.session_epoch,
                scope_epoch: 0,
                document_id: snapshot.document.id.clone(),
                board_id: "board".into(),
                instance_id: None,
            };
            let assembly = CoreEngine::resolve_mechanical(&snapshot.document, &contours);
            let draft =
                build_draft_case_scene(&snapshot, &scope, Rc::new(assembly.clone()), &contours)
                    .unwrap();
            assert!(draft.is_draft());
            assert_eq!(draft.scope, scope);
            assert_eq!(draft.token, snapshot.token);
            assert_eq!(draft.result.revision, snapshot.document.revision);
            assert_eq!(draft.prepared.revision, snapshot.document.revision);
            assert!(draft.prepared.bodies.is_empty());
            assert!(draft.physical_fingerprint.is_none());
            assert_eq!(draft.result.bodies.len(), assembly.case.bodies.len());
            let draft_irs = &draft.mechanical.as_ref().unwrap().case.bodies;
            for ((mesh, ir), draft_ir) in draft
                .result
                .bodies
                .iter()
                .zip(&assembly.case.bodies)
                .zip(draft_irs)
            {
                assert_eq!(mesh.id, ir.body.id);
                assert_eq!(draft_ir.body.explosion_group, ir.body.explosion_group);
                assert!(!mesh.positions.is_empty());
                assert_eq!(mesh.positions.len(), mesh.normals.len());
                assert!(
                    mesh.positions
                        .iter()
                        .chain(mesh.normals.iter())
                        .all(|v| v.is_finite())
                );
            }
            let has = |id| draft.result.bodies.iter().any(|mesh| mesh.id == id);
            assert!(has("bottom") && has("plate"));
            assert_eq!(has("plate-foam"), foam);
            assert_eq!(has("bottom-foam"), foam);
            if gasket {
                assert!(
                    draft_irs
                        .iter()
                        .any(|ir| ir.body.effective_role() == BodyRole::GasketElement)
                );
            }
            if has("top-case") {
                let bottom = draft
                    .result
                    .bodies
                    .iter()
                    .find(|body| body.id == "bottom")
                    .unwrap();
                assert_eq!(
                    bottom
                        .normals
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .any(|n| n[2] < 0. && n[1].abs() > 0.01),
                    tilt > 0.
                );
            } else {
                assert_eq!(tilt, 0.);
            }
        }
    }

    fn min_vertex_z(mesh: &CadBodyMesh) -> f64 {
        mesh.positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|v| f64::from(v[2]))
            .fold(f64::INFINITY, f64::min)
    }

    /// Height of the plane `{ p : dot(p - origin, normal) = 0 }` at world XY.
    fn plane_height(
        origin: boardstudio_model::model::Vec3,
        normal: boardstudio_model::model::Vec3,
        x: f64,
        y: f64,
    ) -> f64 {
        origin.z - ((x - origin.x) * normal.x + (y - origin.y) * normal.y) / normal.z
    }

    fn tented_draft_scene(
        typing_angle_deg: f64,
        tenting_angle_deg: f64,
        battery: Option<boardstudio_model::model::MechanicalBattery>,
    ) -> (Rc<CadScene>, MechanicalAssembly, Vec<Contour>) {
        let contours = vec![rect_contour(0.0, 0.0, 120.0, 80.0, false)];
        let document = TestDoc::new("tented-draft")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 120.0, y: 80.0 })
            .with(|doc| {
                let mut configuration = default_mech_config("board");
                configuration.exterior_profile.typing_angle_deg = typing_angle_deg;
                configuration.exterior_profile.tenting_angle_deg = tenting_angle_deg;
                configuration.battery = battery;
                doc.mechanical = Some(configuration);
            })
            .build();
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(9),
            session_epoch: SessionEpoch(1),
            scene: empty_scene(document.revision),
            document: Arc::new(document),
        };
        let scope = Scope {
            session_epoch: snapshot.session_epoch,
            scope_epoch: 0,
            document_id: snapshot.document.id.clone(),
            board_id: "board".into(),
            instance_id: None,
        };
        let assembly = CoreEngine::resolve_mechanical(&snapshot.document, &contours);
        let scene = build_draft_case_scene(&snapshot, &scope, Rc::new(assembly.clone()), &contours)
            .expect("tented draft scene builds");
        (scene, assembly, contours)
    }

    #[test]
    fn tented_and_compound_undersides_drop_the_draft_bottom_shell_along_the_plane() {
        use boardstudio_model::model::{MechanicalBattery, Vec3};

        let (flat, _, _) = tented_draft_scene(0.0, 0.0, None);
        let flat_bottom = flat
            .result
            .bodies
            .iter()
            .find(|body| body.id == "bottom")
            .expect("flat case carries a bottom shell");
        let flat_min = min_vertex_z(flat_bottom);

        for (typing, tenting) in [(0.0, 8.0), (0.0, -8.0), (6.0, 8.0)] {
            let battery = (typing > 0.0).then_some(MechanicalBattery {
                cable_width: Some(2.0),
                size: Vec3 {
                    x: 30.0,
                    y: 20.0,
                    z: 6.0,
                },
                at: Vec2 { x: 60.0, y: 40.0 },
                cable_exit: Vec2 { x: 77.0, y: 40.0 },
                angle_deg: 0.0,
                recess_in_wedge: true,
                follow_underside: true,
                preset: None,
            });
            let (scene, assembly, _) = tented_draft_scene(typing, tenting, battery);
            assert!(scene.is_draft());
            assert_eq!(scene.result.bodies.len(), assembly.case.bodies.len());
            for (mesh, ir) in scene.result.bodies.iter().zip(&assembly.case.bodies) {
                assert_eq!(mesh.id, ir.body.id);
                assert!(!mesh.positions.is_empty(), "body {} is empty", mesh.id);
                assert_eq!(mesh.positions.len(), mesh.normals.len());
                assert!(
                    mesh.positions
                        .iter()
                        .chain(mesh.normals.iter())
                        .all(|v| v.is_finite())
                );
            }

            let bottom_ir = scene
                .mechanical
                .as_ref()
                .expect("draft keeps the resolved assembly")
                .case
                .bodies
                .iter()
                .find(|ir| ir.body.id == "bottom")
                .expect("bottom shell IR");
            let (origin, normal) = bottom_ir
                .body
                .ops
                .iter()
                .find_map(|op| match op {
                    BodyOp::ClipPlane {
                        origin,
                        normal,
                        semantic: Some(FeatureSemantic::TypingWedge),
                        ..
                    } => Some((*origin, *normal)),
                    _ => None,
                })
                .expect("tilted bottom carries a typing-wedge clip");
            assert!(normal.z < 0.0, "clip plane faces downward");

            let bottom = scene
                .result
                .bodies
                .iter()
                .find(|body| body.id == "bottom")
                .expect("draft bottom shell");
            let corners: Vec<(f64, f64)> = bottom
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|v| (f64::from(v[0]), f64::from(v[1])))
                .collect();
            let actual_min = min_vertex_z(bottom);
            let expected_min = corners
                .iter()
                .map(|&(x, y)| plane_height(origin, normal, x, y))
                .fold(f64::INFINITY, f64::min);
            assert!(
                (actual_min - expected_min).abs() < 1e-2,
                "typing {typing} tenting {tenting}: bottom {actual_min} vs plane {expected_min}"
            );
            assert!(
                actual_min < flat_min - 1e-3,
                "typing {typing} tenting {tenting}: expected the underside to drop below {flat_min}"
            );

            let min_x = corners
                .iter()
                .map(|&(x, _)| x)
                .fold(f64::INFINITY, f64::min);
            let max_x = corners
                .iter()
                .map(|&(x, _)| x)
                .fold(f64::NEG_INFINITY, f64::max);
            let center_y = corners.iter().map(|&(_, y)| y).fold(0.0, f64::max) * 0.5;
            let left = plane_height(origin, normal, min_x, center_y);
            let right = plane_height(origin, normal, max_x, center_y);
            if tenting > 0.0 {
                assert!(right < left, "positive tenting drops toward +x");
            } else {
                assert!(right > left, "negative tenting drops toward -x");
            }
        }
    }
}
