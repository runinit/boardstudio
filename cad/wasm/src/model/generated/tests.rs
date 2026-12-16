use super::*;

#[test]
fn stl_export_uses_requested_tolerances_and_keeps_warm_preview() {
    use boardstudio_contracts::ExportMeshQuality;
    use std::rc::Rc;

    let ir: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/layered/pcb-simple.json"
    ))
    .unwrap();
    let (stl, standard) = export_stl_body_data(&ir, ExportMeshOptions::default()).unwrap();
    assert_eq!(
        u32::from_le_bytes(stl[80..84].try_into().unwrap()),
        standard.triangles
    );
    let warm = preview_body_data(&ir, "stl-control", |_| Ok(())).unwrap().0;
    let (_, fine) = export_stl_body_data(&ir, ExportMeshQuality::Fine.options()).unwrap();
    assert!(fine.triangles > standard.triangles);
    assert_eq!(fine.deflection_mm, 0.005);
    let (again, exact) =
        preview_body_data(&ir, "stl-control", |phase| panic!("unexpected {phase}")).unwrap();
    assert!(exact);
    assert!(Rc::ptr_eq(&warm, &again));
}

#[test]
fn generated_analysis_keeps_body_geometry_and_face_tags_without_certification() {
    let ir = holed_plate();
    let display = preview_body_data(&ir, "", |_| Ok(())).unwrap().0;
    let analysis =
        generated_body_analysis_data(&ir, GeneratedBodyAnalysisOptions::default()).unwrap();
    assert_eq!(analysis.deflection_mm, 0.1);
    assert_eq!(analysis.analysis_error_bound_mm, None);
    assert_eq!(analysis.mesh.positions, display.positions);
    assert_eq!(analysis.positions_mm_f64.len(), display.positions.len());
    assert_eq!(
        analysis.triangle_face_occurrence_indices.len(),
        display.positions.len() / 9
    );
    let tags = &analysis.triangle_face_occurrence_indices;
    for index in 0..analysis.source_faces.len() {
        assert!(
            tags.contains(&index),
            "every generated face must have triangles"
        );
    }
    assert!(tags.iter().all(|tag| *tag < analysis.source_faces.len()));
    let refined = generated_body_analysis_data(
        &ir,
        GeneratedBodyAnalysisOptions {
            target_deflection_mm: Some(0.01),
        },
    )
    .unwrap();
    assert_eq!(refined.deflection_mm, 0.01);
    assert_eq!(refined.analysis_error_bound_mm, None);
    for target in [0.0, -0.01, f64::NAN, f64::INFINITY] {
        assert!(
            generated_body_analysis_data(
                &ir,
                GeneratedBodyAnalysisOptions {
                    target_deflection_mm: Some(target)
                }
            )
            .is_err()
        );
    }
}

#[test]
fn generated_pcb_analysis_uses_authored_circle_and_refines_only_when_requested() {
    let input: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/pcb-source/circle-tracer.json"
    ))
    .unwrap();
    let ordinary =
        generated_body_analysis_data(&input, GeneratedBodyAnalysisOptions::default()).unwrap();
    let refined = generated_body_analysis_data(
        &input,
        GeneratedBodyAnalysisOptions {
            target_deflection_mm: Some(0.01),
        },
    )
    .unwrap();
    assert!(refined.positions_mm_f64.len() > ordinary.positions_mm_f64.len());
    for mesh in [ordinary, refined] {
        assert_eq!(mesh.analysis_error_bound_mm, None);
        for point in mesh.positions_mm_f64.as_chunks::<3>().0 {
            assert!(((point[0] - 10.0).hypot(point[1] - 8.0)) <= 2.0 + 1e-12);
        }
        assert!(
            mesh.source_faces
                .iter()
                .any(|face| face.support_kind == "REVOLUTION_SURFACE")
        );
    }
}

fn step_products(text: &str) -> Vec<(String, String)> {
    use step_p21::ast::{EntityInstance, Exchange, Parameter};
    let parsed: Exchange = text.parse().expect("independent Part21 syntax parser");
    parsed
        .data
        .iter()
        .flat_map(|section| &section.entities)
        .filter_map(|entity| {
            let EntityInstance::Simple { record, .. } = entity else {
                return None;
            };
            if record.name != "PRODUCT" {
                return None;
            }
            let Parameter::List(args) = &record.parameter else {
                panic!("product parameters");
            };
            let (Parameter::String(id), Parameter::String(name)) = (&args[0], &args[1]) else {
                panic!("product identity");
            };
            Some((id.clone(), name.clone()))
        })
        .collect()
}

type Polygon = Vec<boardstudio_contracts::Vec2>;

/// The holed-plate fixture's outer and hole contours.
fn holed_plate_contours() -> (Polygon, Vec<Polygon>) {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../../test/fixtures/holed-plate.json")).unwrap();
    let contours = fixture["bodies"][0]["contours"].as_array().unwrap();
    let points = |c: &serde_json::Value| serde_json::from_value(c["points"].clone()).unwrap();
    let outer = points(contours.iter().find(|c| c["hole"] == false).unwrap());
    let holes = contours
        .iter()
        .filter(|c| c["hole"] == true)
        .map(points)
        .collect();
    (outer, holes)
}

/// The holed-plate fixture body, re-authored as one 2 mm `Extrude` of `outer` and `holes`.
fn plate_ir(outer: &[boardstudio_contracts::Vec2], holes: &[Polygon]) -> PreparedCaseIR {
    use boardstudio_contracts::{BodyOp, BodyRole, ExactRing};
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../../test/fixtures/holed-plate.json")).unwrap();
    let body = &fixture["bodies"][0];
    let mut ir: PreparedCaseIR = serde_json::from_value(
        serde_json::json!({"revision": body["revision"], "body": body["body"], "regions": []}),
    )
    .unwrap();
    assert_eq!(ir.body.role, BodyRole::Plate);
    ir.body.ops = vec![BodyOp::Extrude {
        id: "stock".into(),
        outer: ExactRing::from_polygon(outer),
        holes: holes
            .iter()
            .map(|hole| ExactRing::from_polygon(hole))
            .collect(),
        z_min: 0.,
        z_max: ir.body.thickness,
        semantic: None,
    }];
    ir
}

fn holed_plate() -> PreparedCaseIR {
    let (outer, holes) = holed_plate_contours();
    plate_ir(&outer, &holes)
}

/// Move the stock extrude to `z..z + thickness`, keeping the body fields in step.
fn set_stock_span(ir: &mut PreparedCaseIR, z: f64, thickness: f64) {
    let boardstudio_contracts::BodyOp::Extrude { z_min, z_max, .. } = &mut ir.body.ops[0] else {
        panic!("stock extrude");
    };
    (*z_min, *z_max) = (z, z + thickness);
    ir.body.z = Some(z);
    ir.body.thickness = thickness;
}

/// Flip the stock ring's first coordinate to -0 without changing geometry.
fn sign_flip_zero(ir: &mut PreparedCaseIR) {
    let boardstudio_contracts::BodyOp::Extrude { outer, .. } = &mut ir.body.ops[0] else {
        panic!("stock extrude");
    };
    assert_eq!(outer.start.x, 0.);
    outer.start.x = -0.;
}

fn mesh_volume(mesh: &MeshData) -> f64 {
    mesh.positions
        .as_chunks::<9>()
        .0
        .iter()
        .map(|t| {
            let t: Vec<_> = t.iter().map(|&x| f64::from(x)).collect();
            (t[0] * (t[4] * t[8] - t[5] * t[7])
                + t[1] * (t[5] * t[6] - t[3] * t[8])
                + t[2] * (t[3] * t[7] - t[4] * t[6]))
                / 6.
        })
        .sum()
}

#[test]
fn exact_consumers_reuse_exact_sheet_entries() {
    assert_upgrades(&holed_plate(), Some(14400.));
}

#[test]
fn exact_consumers_reuse_exact_layered_case_entries() {
    use boardstudio_contracts::{BodyOp, ExactRing, Vec3};

    let pair: PreparedCaseAssemblyIR = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/layered/gasketed-pair.prepared.json"
    ))
    .unwrap();
    let tray = &pair.bodies[0];
    assert_upgrades(tray, None);

    let mut two_piece = plain_plate();
    let (outer, holes) = holed_plate_contours();
    let outer = ExactRing::from_polygon(&outer);
    let pocket = ExactRing::from_polygon(&holes[0]);
    two_piece.body.ops = vec![
        BodyOp::Extrude {
            id: "stock".into(),
            outer: outer.clone(),
            holes: vec![],
            z_min: 0.,
            z_max: 5.,
            semantic: None,
        },
        BodyOp::SubtractPrism {
            id: "pocket".into(),
            ring: pocket,
            z_min: 2.,
            z_max: 5.,
            semantic: None,
        },
        BodyOp::StepRabbet {
            id: "rabbet".into(),
            ring: outer,
            z_min: 4.,
            z_max: 5.,
            inset: 1.,
            semantic: None,
        },
        BodyOp::ClipPlane {
            id: "clip".into(),
            origin: Vec3 {
                x: 0.,
                y: 0.,
                z: 0.1,
            },
            normal: Vec3 {
                x: 0.,
                y: 0.01,
                z: -1.,
            },
            semantic: None,
        },
    ];
    assert_upgrades(&two_piece, None);
}

fn assert_upgrades(body: &PreparedCaseIR, analytic_volume: Option<f64>) {
    for (index, operation) in ["exact", "step", "stl", "analysis"].into_iter().enumerate() {
        let mut ir = body.clone();
        // STL and analysis look up geometry without a scope.
        ir.body.pose = boardstudio_contracts::Pose3::translation(index as f64, 0., 0.);
        let model = boardstudio_cad::build_case(&ir).unwrap();
        let exact_mesh = boardstudio_cad::mesh_profile(&model).unwrap();
        let assembly = PreparedCaseAssemblyIR {
            revision: ir.revision,
            bodies: vec![ir.clone()],
        };
        let keys = &[operation.to_owned()];
        let cold_step = || {
            boardstudio_cad::export_step_bodies(&[boardstudio_cad::StepBody {
                id: &ir.body.id,
                name: &ir.body.name,
                model: &model,
            }])
            .unwrap()
        };

        // Exact-only: the first preview builds the exact model and tessellates it.
        let (mesh, exact) = preview_body_data(&ir, operation, |_| Ok(())).unwrap();
        assert!(exact, "{operation}");
        let volume = mesh_volume(&mesh);
        assert!(volume > 0.);
        if let Some(want) = analytic_volume {
            assert!((volume - want).abs() < 1e-5);
        }
        let warm = cache::body(&ir, operation, true, &mut |phase| {
            panic!("unexpected {phase}")
        })
        .unwrap();
        assert!(warm.model.is_some(), "{operation}");
        assert!(std::rc::Rc::ptr_eq(&mesh, warm.mesh.as_ref().unwrap()));

        match operation {
            "exact" => {
                let result = full_assembly_data(&assembly, keys).unwrap();
                assert_eq!(result.mesh.positions, exact_mesh.positions);
                assert_eq!(result.mesh.normals, exact_mesh.normals);
                assert_eq!(result.step, cold_step());
            }
            "step" => {
                let (_, actual) = step_only_data(&assembly, keys).unwrap();
                assert_eq!(actual, cold_step());
            }
            "stl" => {
                let options = ExportMeshOptions::default();
                let actual = export_stl_body_data(&ir, options).unwrap();
                let expected = boardstudio_cad::export_stl_with_report(&model, options).unwrap();
                assert_eq!(actual, expected);
            }
            _ => {
                let options = GeneratedBodyAnalysisOptions::default();
                let expected = boardstudio_cad::mesh_profile_for_analysis(
                    &model,
                    options.target_deflection_mm,
                )
                .unwrap();
                assert_eq!(
                    generated_body_analysis_data(&ir, options).unwrap(),
                    expected
                );
            }
        }
        let exact = if operation == "step" {
            // Cold STEP exports never publish, so the exact consumer builds on demand.
            cache::body(&ir, operation, false, &mut |_| Ok(())).unwrap()
        } else {
            cache::body(&ir, operation, false, &mut |phase| {
                panic!("upgrade missed: {phase}")
            })
            .unwrap()
        };
        assert!(exact.model.is_some());
        assert!(std::rc::Rc::ptr_eq(&warm, &exact), "{operation}");
        let (display, exact) = preview_body_data(&ir, operation, |_| Ok(())).unwrap();
        assert!(exact, "{operation}");
        assert_eq!(display.positions, exact_mesh.positions);
        assert_eq!(display.normals, exact_mesh.normals);
        assert!(std::rc::Rc::ptr_eq(&mesh, &display));
    }
}

#[test]
fn generated_case_facade_preserves_holed_plate_analytic_material_and_step() {
    let plate = holed_plate();
    let assembly = PreparedCaseAssemblyIR {
        revision: plate.revision,
        bodies: vec![plate],
    };
    let result = full_assembly_data(&assembly, &[String::new()])
        .expect("existing prepared plate builds through exact assembly facade");
    assert_eq!(result.revision, 1);
    assert!((mesh_volume(&result.mesh) - 14400.).abs() < 1e-5);
    assert_eq!(result.mesh.positions.len(), result.mesh.normals.len());
    let bounds: [[_; 3]; 2] = [
        std::array::from_fn(|axis| {
            result
                .mesh
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[axis])
                .fold(f32::INFINITY, f32::min)
        }),
        std::array::from_fn(|axis| {
            result
                .mesh
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|p| p[axis])
                .fold(f32::NEG_INFINITY, f32::max)
        }),
    ];
    assert_eq!(bounds, [[0., 0., 0.], [120., 80., 2.]]);
    let step = String::from_utf8(result.step).unwrap();
    assert_eq!(
        step_products(&step),
        [("holed-plate".into(), "holed-plate".into())]
    );
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert!(step.contains("MILLI"));
}

#[test]
fn preview_reuses_geometry_across_revisions_and_body_identity() {
    let first = holed_plate();
    let mut renamed = first.clone();
    renamed.revision = 77;
    renamed.body.id = "renamed".into();
    renamed.body.name = "Renamed body".into();
    let mut phases = Vec::new();
    let (a, _) = preview_body_data(&first, "same-scope", |phase| {
        phases.push(phase);
        Ok(())
    })
    .unwrap();
    let (b, _) = preview_body_data(&renamed, "same-scope", |phase| {
        phases.push(phase);
        Ok(())
    })
    .unwrap();
    assert!(
        std::rc::Rc::ptr_eq(&a, &b),
        "unchanged exact geometry reuses its retained mesh"
    );
    assert_eq!(phases, ["building", "tessellating"]);
}

#[test]
fn generated_assembly_keeps_body_order_names_revision_and_combined_material() {
    let mut ir: PreparedCaseAssemblyIR = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/layered/gasketed-pair.prepared.json"
    ))
    .unwrap();
    ir.revision = 42;
    for body in &mut ir.bodies {
        body.revision = 42;
    }
    ir.bodies[0].body.id = "bottom".into();
    ir.bodies[0].body.name = "Bottom's tray".into();
    ir.bodies[1].body.id = "top".into();
    ir.bodies[1].body.name = "Top lid".into();
    let local = preview_body_data(&ir.bodies[1], "", |_| Ok(())).unwrap().0;
    ir.bodies[1].body.pose = boardstudio_contracts::Pose3::translation(100., 0., 0.);
    let empty_keys = [String::new(), String::new()];
    let (revision, cached_step) = step_only_data(&ir, &empty_keys).unwrap();
    let result = full_assembly_data(&ir, &empty_keys).unwrap();
    assert_eq!(result.revision, 42);
    assert_eq!(revision, result.revision);
    assert_eq!(cached_step, result.step);
    assert_eq!(
        boardstudio_cad::import_step(cached_step).unwrap().bounds(),
        [[0., 0., 0.], [160., 40., 20.]],
    );
    assert!((mesh_volume(&result.mesh) - 18244.).abs() < 1e-5);
    let bodies = result.bodies.unwrap();
    assert_eq!(
        bodies
            .iter()
            .map(|b| (b.id.as_str(), b.name.as_str()))
            .collect::<Vec<_>>(),
        [("bottom", "Bottom's tray"), ("top", "Top lid")]
    );
    for (body, expected_z) in bodies.iter().zip([[0., 8.], [12., 20.]]) {
        assert!((mesh_volume(&body.mesh) - 9122.).abs() < 1e-5);
        let low = body
            .mesh
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[2])
            .fold(f32::INFINITY, f32::min);
        let high = body
            .mesh
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[2])
            .fold(f32::NEG_INFINITY, f32::max);
        assert_eq!([low, high], expected_z);
    }
    assert_eq!(
        result.mesh.positions.len(),
        bodies.iter().map(|b| b.mesh.positions.len()).sum::<usize>()
    );
    assert_eq!(bodies[1].mesh.positions.len(), local.positions.len());
    for (world, local) in bodies[1]
        .mesh
        .positions
        .as_chunks::<3>()
        .0
        .iter()
        .zip(local.positions.as_chunks::<3>().0)
    {
        assert_eq!(*world, [local[0] + 100., local[1], local[2]]);
    }
    let step = String::from_utf8(result.step).unwrap();
    assert_eq!(
        step_products(&step),
        [
            ("assembly".into(), "BoardStudio Assembly".into()),
            ("bottom".into(), "Bottom's tray".into()),
            ("top".into(), "Top lid".into())
        ]
    );
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 2);
}

#[test]
fn cold_step_only_exports_reuse_warm_models_without_eviction() {
    let body = holed_plate();
    // Warm a preview entry that a cold manufacturing export must not displace.
    let warm = preview_body_data(&body, "step-evict-control", |_| Ok(()))
        .unwrap()
        .0;
    let mut cold = holed_plate();
    cold.body.z = Some(7.);
    cold.body.id = "cold-step".into();
    cold.body.name = "Cold Step".into();
    let ir = PreparedCaseAssemblyIR {
        revision: cold.revision,
        bodies: vec![cold.clone()],
    };
    let key = "cold-step".to_string();
    let (revision, bytes) = step_only_data(&ir, std::slice::from_ref(&key)).unwrap();
    assert_eq!(revision, cold.revision);
    assert!(!bytes.is_empty());
    let expected = boardstudio_cad::export_step_bodies(&[boardstudio_cad::StepBody {
        id: &cold.body.id,
        name: &cold.body.name,
        model: &boardstudio_cad::build_case(&cold).unwrap(),
    }])
    .unwrap();
    assert_eq!(bytes, expected);
    // The warm preview entry survives the cold export without rebuilding.
    let retained = cache::body(&body, "step-evict-control", false, &mut |phase| {
        panic!("cold STEP evicted a warm preview at {phase}")
    })
    .unwrap();
    assert!(std::rc::Rc::ptr_eq(&warm, retained.mesh.as_ref().unwrap()));
    // The cold export published nothing: the same geometry still builds on demand.
    let mut phases = Vec::new();
    cache::body(&cold, &key, false, &mut |phase| {
        phases.push(phase);
        Ok(())
    })
    .unwrap();
    assert_eq!(phases, ["building"]);
}

#[test]
fn warm_hits_share_geometry_without_rebuilding() {
    let body = holed_plate();
    let scope = "zero-clone-hit";
    let first = preview_body_data(&body, scope, |_| Ok(())).unwrap().0;
    // Identity-only edits plus signed zero must hit the same entry without work.
    let mut edited = body.clone();
    edited.revision = 99;
    edited.body.id = "new-id".into();
    edited.body.name = "New name".into();
    edited.body.board_id = "another-board".into();
    edited.body.material_id = Some("brass".into());
    sign_flip_zero(&mut edited);
    assert!(cache::same_geometry(&body, &edited));
    let second = preview_body_data(&edited, scope, |phase| panic!("unexpected {phase}"))
        .unwrap()
        .0;
    assert!(std::rc::Rc::ptr_eq(&first, &second));
    assert_eq!(
        cache::estimated_ir_bytes(&body),
        cache::estimated_ir_bytes(&body.clone())
    );
    assert!(cache::estimated_ir_bytes(&body) > 0);
    // Geometry edits must miss and build a distinct entry.
    let mut changed = body.clone();
    changed.body.thickness = 3.;
    assert!(!cache::same_geometry(&body, &changed));
    let third = preview_body_data(&changed, scope, |_| Ok(())).unwrap().0;
    assert!(!std::rc::Rc::ptr_eq(&first, &third));
}

#[test]
fn analysis_reuses_exact_geometry_across_visual_identity_and_signed_zero() {
    let body = holed_plate();
    let scope = "mesh-source-scope";
    let mesh = preview_body_data(&body, scope, |_| Ok(())).unwrap().0;
    let preview = cache::body(&body, scope, false, &mut |_| Ok(())).unwrap();
    let mut edited = body;
    edited.body.board_id = "another-board".into();
    edited.body.material_id = Some("brass".into());
    sign_flip_zero(&mut edited);
    let analysis = cache::analysis_body(&edited).unwrap();
    assert!(std::rc::Rc::ptr_eq(
        preview.model.as_ref().unwrap(),
        analysis.model.as_ref().unwrap()
    ));
    let reused = preview_body_data(&edited, scope, |_| panic!("expected warm mesh"))
        .unwrap()
        .0;
    assert!(std::rc::Rc::ptr_eq(&mesh, &reused));
    edited.body.z = Some(f64::NAN);
    assert!(cache::analysis_body(&edited).is_err());
}

#[test]
fn cold_analysis_supplies_the_exact_model_for_preview_tessellation() {
    use std::rc::Rc;

    let body = holed_plate();
    let analysis = cache::analysis_body(&body).unwrap();
    assert!(analysis.mesh.is_none());

    // Cold unscoped analysis stores its model under the empty scope.
    let mut phases = Vec::new();
    let (mesh, _, timing) = preview_body_data_timed(&body, "", |phase| {
        phases.push(phase);
        Ok(())
    })
    .unwrap();
    assert_eq!(phases, ["tessellating"]);
    assert!(!timing.cache_hit);
    let (warm, timing) =
        cache::body_timed(&body, "", true, &mut |phase| panic!("unexpected {phase}")).unwrap();
    assert!(timing.cache_hit);
    assert!(Rc::ptr_eq(
        analysis.model.as_ref().unwrap(),
        warm.model.as_ref().unwrap()
    ));
    assert!(Rc::ptr_eq(&mesh, warm.mesh.as_ref().unwrap()));
}

#[test]
fn unscoped_exact_consumers_reuse_exact_geometry() {
    let body = holed_plate();
    let exact = cache::body(&body, "a", false, &mut |_| Ok(())).unwrap();
    assert!(exact.model.is_some());

    // Every scoped preview carries the exact model, so unscoped exact
    // consumers resolve to the newest exact entry for the same geometry.
    let scoped = cache::body(&body, "b", true, &mut |_| Ok(())).unwrap();
    let model = scoped.model.as_ref().unwrap();
    assert!(!std::rc::Rc::ptr_eq(exact.model.as_ref().unwrap(), model));
    let analysis = cache::analysis_body(&body).unwrap();
    assert!(std::rc::Rc::ptr_eq(model, analysis.model.as_ref().unwrap()));

    assert!(std::rc::Rc::ptr_eq(
        model,
        &cache::manufacturing_model(&body).unwrap()
    ));
}

#[test]
fn caller_key_cannot_override_geometry_or_scope_identity() {
    let first = holed_plate();
    let mut changed = first.clone();
    set_stock_span(&mut changed, 0., 3.);
    let a = preview_body_data(&first, "untrusted-key", |_| Ok(()))
        .unwrap()
        .0;
    let b = preview_body_data(&changed, "untrusted-key", |_| Ok(()))
        .unwrap()
        .0;
    assert!(!std::rc::Rc::ptr_eq(&a, &b));
    assert!((mesh_volume(&b) - 21600.).abs() < 1e-5);
    let c = preview_body_data(&first, "other-scope", |_| Ok(()))
        .unwrap()
        .0;
    assert!(!std::rc::Rc::ptr_eq(&a, &c));
}

#[test]
fn failed_mesh_progress_does_not_publish_and_the_same_input_can_retry() {
    let body = holed_plate();
    let error = preview_body_data(&body, "retry-scope", |phase| {
        if phase == "tessellating" {
            Err("callback stopped this mesh".into())
        } else {
            Ok(())
        }
    })
    .err()
    .unwrap();
    assert_eq!(error, "callback stopped this mesh");
    let mut phases = Vec::new();
    let (mesh, _) = preview_body_data(&body, "retry-scope", |phase| {
        phases.push(phase);
        Ok(())
    })
    .unwrap();
    assert_eq!(phases, ["building", "tessellating"]);
    assert!((mesh_volume(&mesh) - 14400.).abs() < 1e-5);
}

#[test]
fn cached_export_attaches_current_body_identity_without_copying_exact_geometry() {
    let body = holed_plate();
    let key = "identity-export".to_string();
    preview_body_data(&body, &key, |_| Ok(())).unwrap();
    let before = cache::body(&body, &key, false, &mut |_| Ok(())).unwrap();
    let mut renamed = body.clone();
    renamed.revision = 99;
    renamed.body.id = "new-id".into();
    renamed.body.name = "New body's name".into();
    let ir = PreparedCaseAssemblyIR {
        revision: 99,
        bodies: vec![renamed.clone()],
    };
    let result = full_assembly_data(&ir, std::slice::from_ref(&key)).unwrap();
    assert_eq!(result.revision, 99);
    let bodies = result.bodies.unwrap();
    assert_eq!(
        (bodies[0].id.as_str(), bodies[0].name.as_str()),
        ("new-id", "New body's name")
    );
    let step = String::from_utf8(result.step).unwrap();
    assert_eq!(
        step_products(&step),
        [("new-id".into(), "New body's name".into())]
    );
    let after = cache::body(&renamed, &key, false, &mut |_| Ok(())).unwrap();
    assert!(std::rc::Rc::ptr_eq(
        before.model.as_ref().unwrap(),
        after.model.as_ref().unwrap()
    ));
}

#[test]
fn stale_assembly_and_unsafe_revision_fail_even_with_warm_cache() {
    let body = holed_plate();
    let key = "revision-scope".to_string();
    preview_body_data(&body, &key, |_| Ok(())).unwrap();
    let mut assembly = PreparedCaseAssemblyIR {
        revision: 2,
        bodies: vec![body.clone()],
    };
    assert!(
        full_assembly_data(&assembly, std::slice::from_ref(&key))
            .err()
            .unwrap()
            .contains("stale body revision")
    );
    assert!(
        step_only_data(&assembly, std::slice::from_ref(&key))
            .err()
            .unwrap()
            .contains("stale body revision")
    );
    assembly.bodies[0].revision = 2;
    assert_eq!(
        full_assembly_data(&assembly, std::slice::from_ref(&key))
            .unwrap()
            .revision,
        2
    );
    let mut unsafe_body = body;
    unsafe_body.revision = 9_007_199_254_740_992;
    let error = preview_body_data(&unsafe_body, &key, |_| {
        panic!("invalid revision cannot start construction")
    })
    .err()
    .unwrap();
    assert_eq!(error, "Invalid CAD revision");
    assert!(
        full_assembly_data(&assembly, &[])
            .err()
            .unwrap()
            .contains("Invalid CAD cache keys")
    );
    let empty = PreparedCaseAssemblyIR {
        revision: 1,
        bodies: vec![],
    };
    assert!(step_only_data(&empty, &[]).is_err());
}

fn plain_plate() -> PreparedCaseIR {
    plate_ir(&holed_plate_contours().0, &[])
}

#[test]
fn body_cache_keeps_sixty_four_recent_entries_and_releases_the_evicted_model() {
    let body = plain_plate();
    let entry = cache::body(&body, "lru0", false, &mut |_| Ok(())).unwrap();
    let weak = std::rc::Rc::downgrade(entry.model.as_ref().unwrap());
    drop(entry);
    for i in 1..64 {
        cache::body(&body, &format!("lru{i}"), false, &mut |_| Ok(())).unwrap();
    }
    assert!(
        weak.upgrade().is_some(),
        "the entry limit must permit64 inexpensive bodies"
    );
    cache::body(&body, "lru64", false, &mut |_| Ok(())).unwrap();
    assert!(
        weak.upgrade().is_none(),
        "the65th entry releases the least recently used model"
    );
}

#[test]
fn an_assembly_retains_all_models_while_its_cache_evicts_earlier_bodies() {
    let mut ir = PreparedCaseAssemblyIR {
        revision: 1,
        bodies: Vec::new(),
    };
    let mut keys = Vec::new();
    for i in 0..65 {
        let mut body = plain_plate();
        set_stock_span(&mut body, i as f64 * 3., 2.);
        body.body.id = format!("body-{i}");
        body.body.name = format!("Body{i}");
        ir.bodies.push(body);
        keys.push(format!("assembly-lru-{i}"));
    }
    let result = full_assembly_data(&ir, &keys).unwrap();
    assert!((mesh_volume(&result.mesh) - 1_248_000.).abs() < 1e-5);
    let bodies = result.bodies.unwrap();
    assert_eq!(bodies.len(), 65);
    let last = bodies[64].mesh.positions.as_chunks::<3>().0;
    assert_eq!(
        last.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min),
        192.
    );
    assert_eq!(
        last.iter().map(|p| p[2]).fold(f32::NEG_INFINITY, f32::max),
        194.
    );
    let step = String::from_utf8(result.step).unwrap();
    assert!(step.contains("PRODUCT('body-0', 'Body0'"));
    assert!(step.contains("PRODUCT('body-64', 'Body64'"));
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 65);
}

#[test]
fn the_solid_budget_refuses_to_retain_a_257_component_model() {
    use boardstudio_contracts::{BodyOp, ExactRing};
    let (outer, _) = holed_plate_contours();
    let mut body = plain_plate();
    body.body.ops = (0..257)
        .map(|i| {
            let mut next = outer.clone();
            for p in &mut next {
                p.x += i as f64 * 200.;
            }
            BodyOp::Extrude {
                id: format!("stock-{i}"),
                outer: ExactRing::from_polygon(&next),
                holes: vec![],
                z_min: 0.,
                z_max: body.body.thickness,
                semantic: None,
            }
        })
        .collect();
    body.body.allow_multi_shell = true;
    let entry = cache::body(&body, "solid-budget", false, &mut |_| Ok(())).unwrap();
    assert!(
        entry.exact_model().unwrap().cache_complexity().0 > 256,
        "257 physical solids exceed the solid budget"
    );
    let weak = std::rc::Rc::downgrade(entry.model.as_ref().unwrap());
    drop(entry);
    assert!(
        weak.upgrade().is_none(),
        "models exceeding256 physical solids are not retained"
    );
}

fn dense_plate(vertices: usize) -> PreparedCaseIR {
    let outer: Polygon = (0..vertices)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / vertices as f64;
            boardstudio_contracts::Vec2 {
                x: 20. * a.cos(),
                y: 20. * a.sin(),
            }
        })
        .collect();
    plate_ir(&outer, &[])
}

#[test]
fn dense_exact_body_above_the_old_budget_hits_on_immediate_repeat() {
    let body = dense_plate(1_180);
    let entry = cache::body(&body, "dense", true, &mut |_| Ok(())).unwrap();
    assert!(entry.exact_model().unwrap().cache_complexity().1 > 8_192);
    let warm = cache::body(&body, "dense", true, &mut |phase| {
        panic!("unexpected {phase}")
    })
    .unwrap();
    assert!(std::rc::Rc::ptr_eq(&entry, &warm));
}

#[test]
fn the_entry_topology_ceiling_refuses_to_retain_an_oversized_exact_polygon() {
    let body = dense_plate(4_700);
    let entry = cache::body(&body, "topology-budget", false, &mut |_| Ok(())).unwrap();
    assert!(entry.exact_model().unwrap().cache_complexity().1 > 32_768);
    let weak = std::rc::Rc::downgrade(entry.model.as_ref().unwrap());
    drop(entry);
    assert!(
        weak.upgrade().is_none(),
        "a model may not consume more than half the total topology budget"
    );
}

#[test]
fn geometry_key_storage_counts_against_the_64_mib_retention_limit() {
    let body = plain_plate();
    let warm = cache::body(&body, "warm-before-oversized", false, &mut |_| Ok(())).unwrap();
    let scope = "x".repeat(64 * 1024 * 1024);
    let entry = cache::body(&body, &scope, false, &mut |_| Ok(())).unwrap();
    let weak = std::rc::Rc::downgrade(entry.model.as_ref().unwrap());
    drop(entry);
    assert!(
        weak.upgrade().is_none(),
        "a key alone cannot exceed the cache memory budget"
    );
    let retained = cache::body(&body, "warm-before-oversized", false, &mut |phase| {
        panic!("oversized insertion evicted a previously cached body at {phase}");
    })
    .unwrap();
    assert!(std::rc::Rc::ptr_eq(&warm, &retained));
}

#[test]
fn pcb_source_body_changes_cannot_reuse_a_polygon_only_cache_entry() {
    let input: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/pcb-source/circle-tracer.json"
    ))
    .unwrap();
    let first = preview_body_data(&input, "source-pcb", |_| Ok(()))
        .unwrap()
        .0;
    // An inscribed mesh with the written 0.5 rad angular limit lies outside
    // radius r*cos(0.25). This checks source-circle material, not the diamond projection.
    let check_volume = |mesh: &MeshData, radius: f64| {
        let exact = 2.0 * std::f64::consts::PI * radius * radius;
        let lower = exact * 0.25_f64.cos().powi(2);
        let actual = mesh_volume(mesh);
        assert!(
            (lower - 1e-3..=exact + 1e-3).contains(&actual),
            "authored radius {radius}: expected volume band [{lower}, {exact}], got {actual}"
        );
    };
    check_volume(&first, 2.0);
    let mut changed = input.clone();
    let primitive = &mut changed.body.pcb_source.as_mut().unwrap().contours[0].primitives[0];
    let boardstudio_contracts::MechanicalShape::Circle { end, .. } = &mut primitive.geometry else {
        panic!("source fixture must retain its authored circle");
    };
    end.x = 11.0;
    primitive.curve_support.as_mut().unwrap().radius_mm = 1.0;
    let second = preview_body_data(&changed, "source-pcb", |_| Ok(()))
        .unwrap()
        .0;
    assert!(!std::rc::Rc::ptr_eq(&first, &second));
    check_volume(&second, 1.0);
    let mut renamed = input;
    renamed.revision = 2;
    renamed.body.id = "renamed-source-pcb".into();
    renamed.body.name = "Renamed source PCB".into();
    let reused = preview_body_data(&renamed, "source-pcb", |_| Ok(()))
        .unwrap()
        .0;
    assert!(std::rc::Rc::ptr_eq(&first, &reused));
}

#[test]
fn repeat_manufacturing_exports_hit_export_cache_without_rebuilding() {
    let mut body = holed_plate();
    body.body.z = Some(11.0);
    body.body.id = "export-cache-hit".into();
    body.body.name = "Export Cache Hit".into();

    let (first_model, first_timing) = cache::manufacturing_model_timed(&body).unwrap();
    assert!(!first_timing.cache_hit);

    // Identity-only changes still hit EXPORT_CACHE with the exact same Rc<ExactModel>.
    let mut renamed = body.clone();
    renamed.revision = 5;
    renamed.body.id = "export-cache-hit-renamed".into();
    renamed.body.name = "Export Cache Hit Renamed".into();
    let (second_model, second_timing) = cache::manufacturing_model_timed(&renamed).unwrap();
    assert!(second_timing.cache_hit);
    assert_eq!(second_timing.build_ms, 0.0);
    assert!(std::rc::Rc::ptr_eq(&first_model, &second_model));

    // STEP-only and STL exports for the same geometry also hit EXPORT_CACHE and produce identical bytes.
    let assembly = PreparedCaseAssemblyIR {
        revision: body.revision,
        bodies: vec![body.clone()],
    };
    let keys = ["export-cache-key".to_string()];
    let (rev_a, step_a, step_timing_a) = step_only_data_timed(&assembly, &keys).unwrap();
    let (rev_b, step_b, step_timing_b) = step_only_data_timed(&assembly, &keys).unwrap();
    assert_eq!(rev_a, rev_b);
    assert_eq!(step_a, step_b);
    assert!(step_timing_a.bodies[0].cache_hit);
    assert_eq!(step_timing_a.bodies[0].build_ms, 0.0);
    assert!(step_timing_b.bodies[0].cache_hit);
    assert_eq!(step_timing_b.bodies[0].build_ms, 0.0);

    let options = ExportMeshOptions::default();
    let (stl_a, report_a, stl_timing_a) = export_stl_body_data_timed(&body, options).unwrap();
    let (stl_b, report_b, stl_timing_b) = export_stl_body_data_timed(&body, options).unwrap();
    assert_eq!(stl_a, stl_b);
    assert_eq!(report_a, report_b);
    assert!(stl_timing_a.cache_hit);
    assert_eq!(stl_timing_a.build_ms, 0.0);
    assert!(stl_timing_b.cache_hit);
    assert_eq!(stl_timing_b.build_ms, 0.0);
}

#[test]
fn export_cache_misses_on_geometry_edit_and_stays_invisible_to_body_and_analysis() {
    let mut body = holed_plate();
    body.body.z = Some(13.0);
    body.body.id = "export-isolated".into();

    let (first_model, first_timing) = cache::manufacturing_model_timed(&body).unwrap();
    assert!(!first_timing.cache_hit);

    // Geometry edit misses EXPORT_CACHE and builds a distinct ExactModel.
    let mut edited = body.clone();
    edited.body.thickness = 3.5;
    let (edited_model, edited_timing) = cache::manufacturing_model_timed(&edited).unwrap();
    assert!(!edited_timing.cache_hit);
    assert!(!std::rc::Rc::ptr_eq(&first_model, &edited_model));

    // EXPORT_CACHE is invisible to preview_body_data (still builds the exact mesh).
    let mut mesh_phases = Vec::new();
    let mesh_entry = preview_body_data(&body, "export-invisible-mesh", &mut |phase| {
        mesh_phases.push(phase);
        Ok(())
    })
    .unwrap()
    .0;
    assert_eq!(mesh_phases, ["building", "tessellating"]);
    assert!(!mesh_entry.positions.is_empty());

    // EXPORT_CACHE is invisible to analysis_body (builds a distinct ExactModel in CACHE).
    let analysis_entry = cache::analysis_body(&edited).unwrap();
    assert!(!std::rc::Rc::ptr_eq(
        &edited_model,
        analysis_entry.model.as_ref().unwrap()
    ));

    // EXPORT_CACHE is invisible to cache::body (still runs "building" on a fresh scope).
    let mut body_phases = Vec::new();
    let exact_entry = cache::body(&body, "export-invisible-exact", false, &mut |phase| {
        body_phases.push(phase);
        Ok(())
    })
    .unwrap();
    assert_eq!(body_phases, ["building"]);
    assert!(!std::rc::Rc::ptr_eq(
        &first_model,
        exact_entry.model.as_ref().unwrap()
    ));
}
