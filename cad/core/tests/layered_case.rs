use boardstudio_cad::{
    ExactModel, GeneratedAnalysisMesh, build_case, export_step, import_step, mesh_profile,
    mesh_profile_for_analysis, qualification::prepare_vendor_analysis,
};
use boardstudio_contracts::{
    CaseFeature, CaseKind, CaseOpening, Mount, MountKind, PreparedCaseAssemblyIR, PreparedCaseIR,
    Vec2, polygon_signed_area,
};
use cgmath::{InnerSpace, Point3};

#[test]
fn core_mechanical_matrix_builds_meshes_and_exports_in_cad() {
    // Captured from CoreEngine::prepare_case in
    // the_mechanical_configuration_matrix_prepares_all_valid_split_cases.
    // These valid rows span the structural variants and both physical orientations.
    let cases: [(serde_json::Value, PreparedCaseAssemblyIR); 8] = serde_json::from_str(
        include_str!("fixtures/layered/mechanical-matrix.prepared.json"),
    )
    .unwrap();

    for (configuration, assembly) in cases {
        assert!(!assembly.bodies.is_empty(), "{configuration}");
        for body in &assembly.bodies {
            let context = format!("{configuration} / {}", body.body.id);
            let model =
                build_case(body).unwrap_or_else(|error| panic!("{context}: build: {error}"));
            let analysis = checked_meshes(&model, &context);
            assert!(
                signed_volume(analysis_triangles(&analysis)) > 0.,
                "{context}"
            );
            let step =
                export_step(&model).unwrap_or_else(|error| panic!("{context}: STEP: {error}"));
            let step = std::str::from_utf8(&step).unwrap();
            assert!(
                step.contains("MANIFOLD_SOLID_BREP(") && step.ends_with("END-ISO-10303-21;\n"),
                "{context}: incomplete STEP solid"
            );
        }
    }
}

#[test]
fn prepared_pcb_round_drill_uses_the_public_case_entrypoint() {
    let input: PreparedCaseIR =
        serde_json::from_str(include_str!("fixtures/layered/pcb-simple.json")).unwrap();
    let model = build_case(&input).expect("prepared PCB with authored round drill");
    let mesh = mesh_profile(&model).expect("complete production mesh");
    assert!(!mesh.positions.is_empty());
    assert_eq!(mesh.positions.len(), mesh.normals.len());
    assert_eq!(mesh.positions.len() % 9, 0);
    assert!(
        mesh.positions
            .iter()
            .chain(&mesh.normals)
            .all(|v| v.is_finite())
    );
    let step = String::from_utf8(export_step(&model).unwrap()).unwrap();
    assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 1);
}

#[test]
fn adoption_cone_checks_only_the_height_band_intersecting_material() {
    let input: PreparedCaseIR =
        serde_json::from_str(include_str!("fixtures/adoption/cone-clipped-height.json")).unwrap();
    let model = build_case(&input).expect("the cone radius is 4 to 2 inside the plate, not 6");
    let analysis = mesh_profile_for_analysis(&model, Some(1e-4)).unwrap();
    assert_eq!(model.cache_complexity().0, 1);
    assert_eq!(analysis.bounds, [[0., 0., 0.], [20., 16., 4.]]);
    let volume = signed_volume(analysis_triangles(&analysis));
    // Plate minus the intersecting frustum: pi*4*(4^2 + 4*2 + 2^2)/3.
    assert!((volume - (1280. - 112. * std::f64::consts::PI / 3.)).abs() < 0.002);
    let step = String::from_utf8(export_step(&model).unwrap()).unwrap();
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert_eq!(step.matches("CONICAL_SURFACE(").count(), 1);
}

fn plate() -> PreparedCaseIR {
    let mut input: PreparedCaseIR =
        serde_json::from_str(include_str!("fixtures/layered/pcb-simple.json")).unwrap();
    input.body.thickness = 2.;
    input.regions[0].mounts.clear();
    input
}

fn tray() -> PreparedCaseIR {
    let mut input = plate();
    input.body.kind = CaseKind::Tray;
    input.body.wall_height = Some(4.);
    input.body.wall_thickness = Some(2.);
    input
}

fn ring<const N: usize>(points: [[f64; 2]; N]) -> Vec<Vec2> {
    points.map(|[x, y]| Vec2 { x, y }).into()
}

fn rectangle(left: f64, bottom: f64, right: f64, top: f64) -> Vec<Vec2> {
    ring([[left, bottom], [right, bottom], [right, top], [left, top]])
}

fn hole(id: &str, x: f64, y: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Hole,
        hole_diameter: 1.,
        boss_diameter: None,
        height: None,
    }
}

fn analysis_triangles(mesh: &GeneratedAnalysisMesh) -> impl Iterator<Item = [[f64; 3]; 3]> + '_ {
    mesh.positions_mm_f64
        .as_chunks::<3>()
        .0
        .as_chunks::<3>()
        .0
        .iter()
        .copied()
}

fn signed_volume(triangles: impl Iterator<Item = [[f64; 3]; 3]>) -> f64 {
    let origin = Point3::new(0., 0., 0.);
    triangles
        .map(|triangle| {
            let [a, b, c] = triangle.map(|point| Point3::from(point) - origin);
            a.dot(b.cross(c)) / 6.
        })
        .sum()
}

fn checked_meshes(model: &ExactModel, context: &str) -> GeneratedAnalysisMesh {
    let render = mesh_profile(model).unwrap_or_else(|error| panic!("{context} render: {error}"));
    let analysis = mesh_profile_for_analysis(model, None)
        .unwrap_or_else(|error| panic!("{context} analysis: {error}"));
    assert!(analysis.mesh_closed_oriented, "{context}");
    assert_eq!(render, analysis.mesh, "{context}");
    assert!(!render.positions.is_empty(), "{context}");
    assert_eq!(render.positions.len(), render.normals.len(), "{context}");
    assert!(
        render
            .positions
            .iter()
            .chain(&render.normals)
            .all(|v| v.is_finite()),
        "{context}"
    );
    analysis
}

#[test]
fn rotated_rectangular_and_concave_trays_keep_their_features() {
    for (shape, outer, cavity) in [
        (
            "rectangle",
            rectangle(0., 0., 28., 24.),
            rectangle(2., 2., 26., 22.),
        ),
        (
            "L-shape",
            ring([
                [0., 0.],
                [28., 0.],
                [28., 12.],
                [16., 12.],
                [16., 24.],
                [0., 24.],
            ]),
            ring([
                [2., 2.],
                [26., 2.],
                [26., 10.],
                [14., 10.],
                [14., 22.],
                [2., 22.],
            ]),
        ),
    ] {
        for angle in [15_f64, 22.5, 37., 45.] {
            let context = format!("{shape} at {angle}°");
            let (sin, cos) = angle.to_radians().sin_cos();
            let rotate = |p: Vec2| Vec2 {
                x: cos * p.x - sin * p.y,
                y: sin * p.x + cos * p.y,
            };
            let rotate_ring = |points: &[Vec2]| points.iter().copied().map(rotate).collect();
            let mut input = tray();
            let region = &mut input.regions[0];
            region.outer = rotate_ring(&outer);
            region.cavities = vec![rotate_ring(&cavity)];
            region.holes = vec![rotate_ring(&rectangle(4., 16., 5., 18.))];
            let mut boss = hole("closure-boss", 8., 8.);
            boss.at = rotate(boss.at);
            boss.kind = MountKind::Boss;
            boss.boss_diameter = Some(4.);
            boss.height = Some(2.);
            region.mounts = vec![boss];
            input.body.openings = Some(vec![CaseOpening {
                points: rotate_ring(&rectangle(-1., 5., 3., 9.)),
                z: 3.,
                height: 2.,
            }]);
            let model = build_case(&input).unwrap_or_else(|error| panic!("{context}: {error}"));
            assert_eq!(model.cache_complexity().0, 1, "{context}");
            let mesh = checked_meshes(&model, &context);
            let volume = signed_volume(analysis_triangles(&mesh));
            // Shell plus boss, minus the rectangular floor hole, bore, and wall opening.
            let expected =
                6. * polygon_signed_area(&outer) - 4. * polygon_signed_area(&cavity) - 20.
                    + 7. * std::f64::consts::PI;
            assert!(
                (volume - expected).abs() < 1.,
                "{context}: {volume} vs {expected}"
            );
            let step = String::from_utf8(
                export_step(&model).unwrap_or_else(|error| panic!("{context}: {error}")),
            )
            .unwrap();
            assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 2, "{context}");
        }
    }
}

#[test]
fn grazing_cutouts_preserve_micro_slivers_in_f64() {
    for gap in [1e-4, 1e-7] {
        let context = format!("{gap:e} mm clearance");
        let mut input = plate();
        let near_wall = 20. - gap;
        let between_cutouts = 16. + gap;
        // The short chords along the rounded top-right corner graze the exterior wall.
        let radius = 0.02;
        let mut rounded = ring([[between_cutouts, 4.], [near_wall, 4.]]);
        rounded.extend((0..=12).map(|step| {
            let angle = f64::from(step) * std::f64::consts::FRAC_PI_2 / 12.;
            Vec2 {
                x: near_wall - radius + radius * angle.cos(),
                y: 10. - radius + radius * angle.sin(),
            }
        }));
        rounded.push(Vec2 {
            x: between_cutouts,
            y: 10.,
        });
        let cutouts = [rectangle(12., 4., 16., 10.), rounded];
        let expected = 2.
            * (320.
                - cutouts
                    .iter()
                    .map(|cutout| polygon_signed_area(cutout))
                    .sum::<f64>());
        input.body.openings = Some(
            cutouts
                .into_iter()
                .map(|points| CaseOpening {
                    points,
                    z: 0.,
                    height: 2.,
                })
                .collect(),
        );
        let model = build_case(&input).unwrap_or_else(|error| panic!("{context}: {error}"));
        let mesh = checked_meshes(&model, &context);
        assert!(
            (signed_volume(analysis_triangles(&mesh)) - expected).abs() < 1e-10,
            "{context}"
        );
        let points = mesh.positions_mm_f64.as_chunks::<3>().0;
        for x in [16., between_cutouts, near_wall, 20.] {
            assert!(points.iter().any(|p| p[0] == x), "{context}: lost x={x}");
        }
        // At the smaller clearance these distinct f64 boundaries share f32 coordinates.
        if gap == 1e-7 {
            assert_eq!(near_wall as f32, 20.);
            assert_eq!(between_cutouts as f32, 16.);
        }
    }
}

#[test]
fn close_seat_and_body_tops_snap_to_the_authored_body_top() {
    for delta in [-1e-8, -1e-14, 1e-14, 1e-8] {
        let mut input = plate();
        let base = 3.;
        let top = base + input.body.thickness;
        input.body.z = Some(base);
        let z = 4.;
        let height = top - z + delta;
        assert_ne!(z + height, top);
        input.body.features = Some(vec![CaseFeature::RoundSeat {
            id: "flush-seat".into(),
            at: Vec2 { x: 10., y: 8. },
            z,
            height,
            diameter: 2.,
        }]);
        let context = format!("seat top offset {delta:e} mm");
        let model = build_case(&input).unwrap_or_else(|error| panic!("{context}: {error}"));
        let mesh = checked_meshes(&model, &context);
        let points = mesh.positions_mm_f64.as_chunks::<3>().0;
        assert!(
            points.iter().all(|p| [base, z, top].contains(&p[2])),
            "{context}"
        );
        assert!(
            points.contains(&[11., 8., top]),
            "{context}: the seat must open through the cap"
        );
    }
}

#[test]
fn collapsed_and_split_prepared_cavities_preserve_the_tray_and_closure_holes() {
    // Offset generation belongs to case preparation. These fixtures supply its zero- and two-cavity outputs.
    let mut collapsed = tray();
    collapsed.body.wall_thickness = Some(5.);
    collapsed.regions[0].outer = rectangle(0., 0., 8., 8.);
    collapsed.regions[0].mounts = vec![hole("closure", 4., 4.)];

    let mut split = tray();
    split.body.wall_thickness = Some(1.1);
    let region = &mut split.regions[0];
    region.outer = ring([
        [0., 0.],
        [10., 0.],
        [10., 4.],
        [20., 4.],
        [20., 0.],
        [30., 0.],
        [30., 10.],
        [20., 10.],
        [20., 6.],
        [10., 6.],
        [10., 10.],
        [0., 10.],
    ]);
    region.cavities = vec![
        rectangle(1.1, 1.1, 8.9, 8.9),
        rectangle(21.1, 1.1, 28.9, 8.9),
    ];
    region.mounts = vec![hole("left-closure", 5., 5.), hole("right-closure", 25., 5.)];

    for (context, input, cylinders, expected) in [
        ("collapsed", collapsed, 1, 384. - 1.5 * std::f64::consts::PI),
        (
            "split",
            split,
            2,
            1320. - 8. * 7.8_f64.powi(2) - std::f64::consts::PI,
        ),
    ] {
        let model = build_case(&input).unwrap_or_else(|error| panic!("{context}: {error}"));
        assert_eq!(model.cache_complexity().0, 1, "{context}");
        checked_meshes(&model, context);
        let mesh = mesh_profile_for_analysis(&model, Some(1e-4)).unwrap();
        assert!(mesh.mesh_closed_oriented, "{context}");
        assert!(
            (signed_volume(analysis_triangles(&mesh)) - expected).abs() < 0.002,
            "{context}"
        );
        let step = String::from_utf8(export_step(&model).unwrap()).unwrap();
        assert_eq!(
            step.matches("CYLINDRICAL_SURFACE(").count(),
            cylinders,
            "{context}"
        );
    }
}

#[test]
fn planar_multi_ring_step_round_trips_and_qualifies() {
    let mut input = plate();
    input.regions[0].holes = vec![rectangle(3., 4., 6., 8.), rectangle(11., 6., 16., 9.)];
    let model = build_case(&input).unwrap();
    let ap214 = String::from_utf8(export_step(&model).unwrap()).unwrap();
    let schema = "FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));";
    assert!(ap214.contains(schema));
    // The same planar entities are valid in both schemas. The exporter writes AP214.
    let ap242 = ap214.replace(
        schema,
        "FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }'));",
    );
    assert_eq!(
        ap214.matches("ADVANCED_BREP_SHAPE_REPRESENTATION(").count(),
        1
    );
    assert_eq!(ap214.matches("FACE_OUTER_BOUND(").count(), 14);
    assert_eq!(ap214.matches("FACE_BOUND(").count(), 4);
    for (context, step) in [("AP214", ap214), ("AP242", ap242)] {
        let imported =
            import_step(step.into_bytes()).unwrap_or_else(|error| panic!("{context}: {error}"));
        assert_eq!(imported.solid_count(), 1, "{context}");
        assert_eq!(imported.occurrence_count(), 1, "{context}");
        assert_eq!(
            imported.bounds(),
            [[0., 0., 0.], [20., 16., 2.]],
            "{context}"
        );
        assert!(imported.accuracy().mesh_closed_oriented, "{context}");
        let volume = signed_volume(
            imported
                .preview_positions_f64()
                .as_chunks::<3>()
                .0
                .iter()
                .copied(),
        );
        assert!((volume - 586.).abs() < 1e-9, "{context}: {volume}");
        let qualified = prepare_vendor_analysis(&imported).unwrap();
        let source = qualified.source_qualification();
        assert!(source.total_bound_mm().is_some(), "{context}: {source:?}");
    }
}
