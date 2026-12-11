use boardstudio_cad::{
    ExactModel, GeneratedAnalysisMesh, build_case, export_step, export_stl, export_stl_with_report,
    import_step, mesh_profile, mesh_profile_for_analysis, mesh_profile_for_export,
    qualification::prepare_vendor_analysis,
};
use boardstudio_contracts::{
    BodyOp, CaseFeature, CaseKind, CaseOpening, ExactRing, ExportMeshOptions, ExportMeshQuality,
    FeatureSemantic, Gasket, Mount, MountKind, PreparedCaseAssemblyIR, PreparedCaseIR, RingSegment,
    StlVerificationReport, Vec2, polygon_signed_area,
};
use cgmath::{InnerSpace, Point3};
use std::collections::HashMap;

#[test]
fn core_mechanical_matrix_builds_meshes_and_exports_in_cad() {
    // Captured from CoreEngine::prepare_case in
    // the_mechanical_configuration_matrix_prepares_all_valid_split_cases.
    // These valid rows span the structural variants and both physical orientations.
    let cases: [(serde_json::Value, PreparedCaseAssemblyIR); 6] = serde_json::from_str(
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
            let (bytes, report) = export_stl_with_report(&model, ExportMeshOptions::default())
                .unwrap_or_else(|error| panic!("{context}: STL: {error}"));
            verify_binary_stl(&bytes, &report);
        }
    }
}

#[test]
fn matrix_housings_preserve_legacy_geometry() {
    // Prepared housing inputs captured from the same matrix before BodyOp lowering.
    let legacy: [(serde_json::Value, Vec<PreparedCaseIR>); 6] = serde_json::from_str(include_str!(
        "fixtures/layered/mechanical-matrix.legacy-housings.json"
    ))
    .unwrap();
    let lowered: Vec<(serde_json::Value, PreparedCaseAssemblyIR)> = serde_json::from_str(
        include_str!("fixtures/layered/mechanical-matrix.prepared.json"),
    )
    .unwrap();
    for (configuration, legacy_bodies) in legacy {
        let (_, assembly) = lowered
            .iter()
            .find(|(key, _)| *key == configuration)
            .unwrap();
        for legacy_body in legacy_bodies {
            let id = &legacy_body.body.id;
            let context = format!("{configuration} / {id}");
            let ops_body = assembly
                .bodies
                .iter()
                .find(|body| body.body.id == *id)
                .unwrap();
            // build_case dispatches to build_regions and build_ops, respectively.
            assert!(legacy_body.body.ops.is_empty(), "{context}");
            assert!(!ops_body.body.ops.is_empty(), "{context}");
            let [legacy, ops] = [&legacy_body, ops_body].map(|body| {
                let model = build_case(body).unwrap_or_else(|error| panic!("{context}: {error}"));
                let mesh = mesh_profile_for_analysis(&model, Some(1e-4))
                    .unwrap_or_else(|error| panic!("{context}: {error}"));
                assert!(mesh.mesh_closed_oriented, "{context}");
                mesh
            });
            for (a, b) in legacy
                .bounds
                .iter()
                .flatten()
                .zip(ops.bounds.iter().flatten())
            {
                assert!((a - b).abs() < 1e-7, "{context}: bound {a} vs {b}");
            }
            let area = |mesh: &GeneratedAnalysisMesh| {
                analysis_triangles(mesh)
                    .map(|triangle| {
                        let [a, b, c] = triangle.map(Point3::from);
                        (b - a).cross(c - a).magnitude() / 2.
                    })
                    .sum::<f64>()
            };
            for (quantity, a, b) in [
                (
                    "volume",
                    signed_volume(analysis_triangles(&legacy)),
                    signed_volume(analysis_triangles(&ops)),
                ),
                ("face area", area(&legacy), area(&ops)),
            ] {
                assert!((a - b).abs() < 1e-3, "{context}: {quantity} {a} vs {b}");
            }
        }
    }
}

#[test]
fn core_cnc_shell_fillet_ops_export_cylindrical_walls_and_manifold_stl() {
    let shells: [PreparedCaseIR; 2] = serde_json::from_str(include_str!(
        "fixtures/layered/cnc-fillet-shells.prepared.json"
    ))
    .unwrap();
    for shell in shells {
        let id = &shell.body.id;
        let cavity = shell
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::SubtractPrism { id, ring, .. } if id.starts_with("cavity:") => Some(ring),
                BodyOp::Extrude { id, holes, .. } if id.starts_with("lower-skirt:") => {
                    holes.first()
                }
                _ => None,
            })
            .unwrap();
        let arcs = cavity
            .segments
            .iter()
            .filter(|segment| matches!(segment, RingSegment::Arc { .. }))
            .count();
        assert_eq!(arcs, 4, "{id}");

        let model = build_case(&shell).unwrap_or_else(|error| panic!("{id}: {error}"));
        let step = String::from_utf8(export_step(&model).unwrap()).unwrap();
        // Four cavity corners and one closure bore.
        assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 5, "{id}");
        let (stl, report) = export_stl_with_report(&model, ExportMeshOptions::default()).unwrap();
        verify_binary_stl(&stl, &report);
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

type StlVertex = [u32; 3];
type StlEdge = [StlVertex; 2];

fn read_stl_vertex(bytes: &[u8]) -> StlVertex {
    std::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..(i + 1) * 4].try_into().unwrap()))
}

fn verify_binary_stl(bytes: &[u8], report: &StlVerificationReport) -> Vec<StlEdge> {
    let (header, contents) = bytes.split_at(80);
    assert!(!header.starts_with(b"solid "));
    assert!(header.starts_with(b"BoardStudio binary STL; units=mm; watertight=true"));
    let count = u32::from_le_bytes(contents[..4].try_into().unwrap());
    assert_eq!(bytes.len(), 84 + 50 * count as usize);
    assert!(count > 0);
    assert_eq!(count, report.triangles);
    let mut edges = HashMap::<StlEdge, [usize; 2]>::new();
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let mut triangles = Vec::new();
    for record in contents[4..].as_chunks::<50>().0 {
        assert_eq!(&record[48..50], &[0, 0]);
        let bits = [12, 24, 36].map(|offset| read_stl_vertex(&record[offset..]));
        let triangle = bits.map(|p| p.map(|v| f64::from(f32::from_bits(v))));
        let [a, b, c] = triangle.map(Point3::from);
        let cross = (b - a).cross(c - a);
        assert!(cross.magnitude2() > 0.);
        let normal = cgmath::Vector3::from(read_stl_vertex(record).map(f32::from_bits));
        let expected = cross.normalize();
        for (actual, expected) in [normal.x, normal.y, normal.z]
            .into_iter()
            .zip([expected.x, expected.y, expected.z])
        {
            assert!((f64::from(actual) - expected).abs() <= f64::from(f32::EPSILON));
        }
        for p in bits {
            for (axis, component) in p.into_iter().enumerate() {
                let value = f64::from(f32::from_bits(component));
                assert!(value.is_finite());
                assert_ne!(component, (-0_f32).to_bits());
                bounds[0][axis] = bounds[0][axis].min(value);
                bounds[1][axis] = bounds[1][axis].max(value);
            }
        }
        for [a, b] in [[bits[0], bits[1]], [bits[1], bits[2]], [bits[2], bits[0]]] {
            assert_ne!(a, b);
            let (key, direction) = if a < b { ([a, b], 0) } else { ([b, a], 1) };
            edges.entry(key).or_default()[direction] += 1;
        }
        triangles.push(triangle);
    }
    assert!(edges.values().all(|&uses| uses == [1, 1]));
    let volume_mm3 = signed_volume(triangles.into_iter());
    assert!(volume_mm3 > 0.);
    assert!((volume_mm3 / 1000. - report.volume_cm3).abs() < 1e-9);
    assert!((0..3).all(|axis| bounds[0][axis] < bounds[1][axis]));
    assert_eq!(bounds, report.bounds_mm);
    assert!(report.watertight_f32 && report.manifold_f32);
    edges.into_keys().collect()
}

fn check_circular_chords(edges: &[StlEdge], center: [f64; 2], radius: f64, z: f64, minimum: usize) {
    let radial = |[x, y, _]: [f64; 3]| (x - center[0]).hypot(y - center[1]);
    let mut chords = 0;
    for edge in edges {
        let [a, b] = edge.map(|v| v.map(|component| f64::from(f32::from_bits(component))));
        if a[2] == z
            && b[2] == z
            && (radial(a) - radius).abs() < 1e-5
            && (radial(b) - radius).abs() < 1e-5
        {
            // Cap triangulation can also connect two distant points on an arc.
            // Only boundary chords have endpoints joined by a wall triangle.
            let [a_bits, b_bits] = *edge;
            let on_wall = edges.iter().any(|[p, q]| {
                (p[..2] == a_bits[..2] && p[2] != a_bits[2] && *q == b_bits)
                    || (p[..2] == b_bits[..2] && p[2] != b_bits[2] && *q == a_bits)
                    || (q[..2] == a_bits[..2] && q[2] != a_bits[2] && *p == b_bits)
                    || (q[..2] == b_bits[..2] && q[2] != b_bits[2] && *p == a_bits)
            });
            if on_wall {
                let midpoint = std::array::from_fn(|i| (a[i] + b[i]) / 2.);
                assert!((radial(midpoint) - radius).abs() <= 0.01);
                chords += 1;
            }
        }
    }
    assert!(
        chords >= minimum,
        "found {chords} wall chords, expected ≥ {minimum}"
    );
}

#[test]
fn standard_print_resolves_holes_bosses_and_cavity_fillets() {
    let standard = ExportMeshQuality::StandardPrint.options();
    let mut plate: PreparedCaseIR =
        serde_json::from_str(include_str!("fixtures/layered/pcb-simple.json")).unwrap();
    plate.body.thickness = 2.;
    plate.body.z = Some(-0.);
    // This radius is large enough for deflection to require more segments than
    // the angular tolerance alone.
    plate.regions[0].outer = rectangle(0., 0., 80., 70.);
    plate.regions[0].mounts[0].at = Vec2 { x: 40., y: 35. };
    plate.regions[0].mounts[0].hole_diameter = 50.;
    let mut tray = tray();
    tray.body.cavity_corner_radius = Some(1.5);
    tray.body.gasket = Some(Gasket {
        inset: 0.125,
        width: 4.,
        depth: 1.,
    });
    tray.regions[0].outer = rectangle(0., 0., 30., 26.);
    // Prepared cavity arrives as 0.005 mm chord samples between tangent lines.
    let rounded = |[[left, bottom], [right, top]]: [[f64; 2]; 2]| {
        let r = 1.5;
        [
            [right - r, top - r],
            [left + r, top - r],
            [left + r, bottom + r],
            [right - r, bottom + r],
        ]
        .into_iter()
        .enumerate()
        .flat_map(|(corner, [cx, cy])| {
            (0..=10).map(move |i| {
                let angle = (corner as f64 + f64::from(i) / 10.) * std::f64::consts::FRAC_PI_2;
                Vec2 {
                    x: cx + r * angle.cos(),
                    y: cy + r * angle.sin(),
                }
            })
        })
        .collect()
    };
    tray.regions[0].cavities = vec![rounded([[6., 6.], [24., 20.]])];
    tray.regions[0].gaskets = vec![boardstudio_contracts::PreparedGasketRegion {
        outer: rounded([[0.125, 0.125], [29.875, 25.875]]),
        holes: vec![rounded([[4.125, 4.125], [25.875, 21.875]])],
    }];
    tray.regions[0].mounts = vec![Mount {
        kind: MountKind::Boss,
        boss_diameter: Some(4.),
        height: Some(2.),
        ..hole("boss", 14., 12.)
    }];

    for (input, expected_bounds) in [
        (plate, [[0., 0., 0.], [80., 70., 2.]]),
        (tray, [[0., 0., 0.], [30., 26., 6.]]),
    ] {
        let model = build_case(&input).unwrap();
        let (bytes, report) = export_stl_with_report(&model, standard).unwrap();
        let edges = verify_binary_stl(&bytes, &report);
        assert_eq!(report.deflection_mm, 0.01);
        assert_eq!(report.bounds_mm, expected_bounds);
        assert_eq!(export_stl(&model, standard).unwrap(), bytes);
        let preview = mesh_profile(&model).unwrap();
        let print = mesh_profile_for_export(&model, standard).unwrap();
        assert_eq!(print.positions.len() / 9, report.triangles as usize);
        assert!(print.positions.len() > preview.positions.len());
        if input.body.kind == CaseKind::Plate {
            check_circular_chords(&edges, [40., 35.], 25., 2., 72);
        } else {
            check_circular_chords(&edges, [14., 12.], 2., 4., 72);
            check_circular_chords(&edges, [14., 12.], 0.5, 4., 72);
            check_circular_chords(&edges, [7.5, 7.5], 1.5, 6., 18);
            let step = String::from_utf8(export_step(&model).unwrap()).unwrap();
            assert!(step.matches("CYLINDRICAL_SURFACE(").count() >= 14);
        }
    }
}

#[test]
fn manufacturing_tessellation_rejects_invalid_options_and_collapsed_stl_facets() {
    let mut input = plate();
    input.body.z = Some(900_000.);
    input.body.thickness = 0.01;
    let model = build_case(&input).unwrap();
    let defaults = ExportMeshOptions::default();
    for value in [0., -0.01, f64::INFINITY, f64::NAN] {
        for options in [
            ExportMeshOptions {
                deflection_mm: value,
                ..defaults
            },
            ExportMeshOptions {
                angular_rad: value,
                ..defaults
            },
        ] {
            assert!(mesh_profile_for_export(&model, options).is_err());
            assert!(export_stl(&model, options).is_err());
        }
    }
    let error = export_stl(&model, defaults).unwrap_err();
    assert!(error.contains("shell 0") && error.contains("triangle") && error.contains("zero area"));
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

fn exact_rect_ring(x0: f64, y0: f64, x1: f64, y1: f64) -> ExactRing {
    ExactRing::from_polygon(&rectangle(x0, y0, x1, y1))
}

fn stadium_channel_ring(cx: f64, cy: f64, length: f64, width: f64, rounded: bool) -> ExactRing {
    let radius = width / 2.0;
    if !rounded {
        return exact_rect_ring(
            cx - length / 2.0,
            cy - radius,
            cx + length / 2.0,
            cy + radius,
        );
    }
    let half_straight = ((length - width) / 2.0).max(0.0);
    let c_neg = Vec2 {
        x: cx - half_straight,
        y: cy,
    };
    let c_pos = Vec2 {
        x: cx + half_straight,
        y: cy,
    };
    let p0 = Vec2 {
        x: c_neg.x,
        y: cy + radius,
    };
    let p1 = Vec2 {
        x: c_neg.x,
        y: cy - radius,
    };
    let p2 = Vec2 {
        x: c_pos.x,
        y: cy - radius,
    };
    let p3 = Vec2 {
        x: c_pos.x,
        y: cy + radius,
    };
    ExactRing {
        start: p0,
        segments: vec![
            RingSegment::Arc {
                end: p1,
                center: c_neg,
                ccw: true,
            },
            RingSegment::Line { end: p2 },
            RingSegment::Arc {
                end: p3,
                center: c_pos,
                ccw: true,
            },
            RingSegment::Line { end: p0 },
        ],
    }
}

fn ops_body_ir(
    id: &str,
    role: boardstudio_contracts::BodyRole,
    ops: Vec<BodyOp>,
) -> PreparedCaseIR {
    PreparedCaseIR {
        revision: 1,
        body: boardstudio_contracts::CaseBody {
            id: id.into(),
            name: id.into(),
            board_id: "board".into(),
            kind: CaseKind::Plate,
            role: Some(role),
            ops,
            ..boardstudio_contracts::CaseBody::default()
        },
        regions: Vec::new(),
    }
}

fn assert_watertight_stl_and_step(
    input: &PreparedCaseIR,
    expected_cylinders: usize,
    context: &str,
) {
    let model = build_case(input).unwrap_or_else(|error| panic!("{context}: build: {error}"));
    checked_meshes(&model, context);
    let analysis = mesh_profile_for_analysis(&model, Some(1e-4)).unwrap();
    assert!(analysis.mesh_closed_oriented, "{context}");
    assert!(
        signed_volume(analysis_triangles(&analysis)) > 0.0,
        "{context}"
    );

    let (stl, report) = export_stl_with_report(&model, ExportMeshOptions::default())
        .unwrap_or_else(|error| panic!("{context}: STL: {error}"));
    verify_binary_stl(&stl, &report);

    let step = String::from_utf8(
        export_step(&model).unwrap_or_else(|error| panic!("{context}: STEP: {error}")),
    )
    .unwrap();
    assert!(
        step.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));"),
        "{context}"
    );
    assert!(
        step.contains("MANIFOLD_SOLID_BREP(") && step.ends_with("END-ISO-10303-21;\n"),
        "{context}: incomplete STEP solid"
    );
    assert!(
        !step.contains("B_SPLINE_SURFACE"),
        "{context}: unexpected NURBS fallback"
    );
    assert_eq!(
        step.matches("CYLINDRICAL_SURFACE(").count(),
        expected_cylinders,
        "{context}: STEP cylindrical surface count"
    );
    if expected_cylinders > 0 {
        assert!(
            step.matches("CIRCLE(").count() >= expected_cylinders * 2,
            "{context}: STEP analytic circles"
        );
    }

    let imported = import_step(step.into_bytes())
        .unwrap_or_else(|error| panic!("{context}: STEP import: {error}"));
    assert_eq!(imported.solid_count(), 1, "{context}");
    assert!(imported.accuracy().mesh_closed_oriented, "{context}");
}

#[test]
fn magnetic_rails_and_discrete_magnets_with_step_rabbet_export_watertight_stl_and_exact_step() {
    let outer = exact_rect_ring(0., 0., 120., 60.);
    let rabbet_outer = exact_rect_ring(-0.2, -0.2, 120.2, 60.2);
    let cavity = exact_rect_ring(2., 2., 118., 58.);
    let window = exact_rect_ring(12., 12., 108., 48.);
    let interior_outer = exact_rect_ring(2., 2., 118., 58.);
    let rail_land = exact_rect_ring(28., 0.05, 92., 9.5);

    let bottom_shell = || {
        vec![
            BodyOp::Extrude {
                id: "bottom-stock:0".into(),
                outer: outer.clone(),
                holes: vec![],
                z_min: -5.6,
                z_max: 4.7,
                semantic: None,
            },
            BodyOp::SubtractPrism {
                id: "cavity:0".into(),
                ring: cavity.clone(),
                z_min: -3.6,
                z_max: 4.7,
                semantic: None,
            },
            BodyOp::StepRabbet {
                id: "alignment-lip:0".into(),
                ring: outer.clone(),
                z_min: 1.7,
                z_max: 4.7,
                inset: 1.0,
                semantic: None,
            },
        ]
    };
    let top_shell = || {
        vec![
            BodyOp::Extrude {
                id: "top-stock:0".into(),
                outer: outer.clone(),
                holes: vec![window.clone()],
                z_min: 1.7,
                z_max: 8.5,
                semantic: None,
            },
            BodyOp::StepRabbet {
                id: "alignment-rabbet:0".into(),
                ring: rabbet_outer.clone(),
                z_min: 1.7,
                z_max: 4.85,
                inset: -1.2,
                semantic: None,
            },
            BodyOp::Extrude {
                id: "alignment-interior:0:0".into(),
                outer: interior_outer.clone(),
                holes: vec![window.clone()],
                z_min: 1.7,
                z_max: 4.85,
                semantic: None,
            },
        ]
    };

    // (a) Bar magnetic rail: square (0 cylinders) and CNC arc-capped stadium (2 cylinders per rail).
    for (label, rounded, expected_cylinders) in [("bar-square", false, 0), ("bar-rounded", true, 2)]
    {
        let mut b_ops = bottom_shell();
        b_ops.push(BodyOp::UnionPrism {
            id: "magnet-rail-land:0".into(),
            ring: rail_land.clone(),
            z_min: -3.6,
            z_max: 1.7,
            allow_exterior: false,
            semantic: None,
        });
        b_ops.push(BodyOp::SubtractPrism {
            id: "magnet-rail-lower:0".into(),
            ring: stadium_channel_ring(60., 6.1, 40., 3.2, rounded),
            z_min: -0.4,
            z_max: 1.7,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
        assert_watertight_stl_and_step(
            &ops_body_ir("bottom", boardstudio_contracts::BodyRole::BottomCase, b_ops),
            expected_cylinders,
            &format!("{label}/bottom"),
        );

        let mut t_ops = top_shell();
        t_ops.push(BodyOp::SubtractPrism {
            id: "magnet-rail-upper:0".into(),
            ring: stadium_channel_ring(60., 6.1, 40., 3.2, rounded),
            z_min: 1.7,
            z_max: 3.8,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
        assert_watertight_stl_and_step(
            &ops_body_ir("top-case", boardstudio_contracts::BodyRole::TopCase, t_ops),
            expected_cylinders,
            &format!("{label}/top-case"),
        );
    }

    // (b) DiscArray magnetic rail: union land + 5 opposed blind circular pockets.
    let disc_xs = [40.0, 50.0, 60.0, 70.0, 80.0];
    let mut disc_b_ops = bottom_shell();
    disc_b_ops.push(BodyOp::UnionPrism {
        id: "magnet-rail-land:0".into(),
        ring: rail_land,
        z_min: -3.6,
        z_max: 1.7,
        allow_exterior: false,
        semantic: None,
    });
    let mut disc_t_ops = top_shell();
    for (i, x) in disc_xs.into_iter().enumerate() {
        disc_b_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-rail-disc-lower:0:{i}"),
            at: Vec2 { x, y: 6.1 },
            radius: 2.6,
            z_min: -0.4,
            z_max: 1.7,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
        disc_t_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-rail-disc-upper:0:{i}"),
            at: Vec2 { x, y: 6.1 },
            radius: 2.6,
            z_min: 1.7,
            z_max: 3.8,
            semantic: Some(FeatureSemantic::MagnetRail),
        });
    }
    assert_watertight_stl_and_step(
        &ops_body_ir(
            "bottom",
            boardstudio_contracts::BodyRole::BottomCase,
            disc_b_ops,
        ),
        disc_xs.len(),
        "disc-array/bottom",
    );
    assert_watertight_stl_and_step(
        &ops_body_ir(
            "top-case",
            boardstudio_contracts::BodyRole::TopCase,
            disc_t_ops,
        ),
        disc_xs.len(),
        "disc-array/top-case",
    );

    // (c) Discrete circular magnet pockets: 4 opposed blind circular pockets + StepRabbet.
    let sites = [(25., 5.5), (95., 5.5), (25., 54.5), (95., 54.5)];
    let mut mag_b_ops = bottom_shell();
    let mut mag_t_ops = top_shell();
    for (i, (x, y)) in sites.into_iter().enumerate() {
        let land_y0 = if y < 30. { 0.05 } else { 51.0 };
        let land_y1 = if y < 30. { 9.0 } else { 59.95 };
        mag_b_ops.push(BodyOp::UnionPrism {
            id: format!("magnet-land:{i}"),
            ring: exact_rect_ring(x - 3.5, land_y0, x + 3.5, land_y1),
            z_min: -3.6,
            z_max: 1.7,
            allow_exterior: false,
            semantic: None,
        });
        mag_b_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-pocket-lower:{i}"),
            at: Vec2 { x, y },
            radius: 1.55,
            z_min: -0.4,
            z_max: 1.7,
            semantic: Some(FeatureSemantic::MagnetPocket),
        });
        mag_t_ops.push(BodyOp::SubtractCylinder {
            id: format!("magnet-pocket-upper:{i}"),
            at: Vec2 { x, y },
            radius: 1.55,
            z_min: 1.7,
            z_max: 3.8,
            semantic: Some(FeatureSemantic::MagnetPocket),
        });
    }
    assert_watertight_stl_and_step(
        &ops_body_ir(
            "bottom",
            boardstudio_contracts::BodyRole::BottomCase,
            mag_b_ops,
        ),
        sites.len(),
        "discrete-magnets/bottom",
    );
    assert_watertight_stl_and_step(
        &ops_body_ir(
            "top-case",
            boardstudio_contracts::BodyRole::TopCase,
            mag_t_ops,
        ),
        sites.len(),
        "discrete-magnets/top-case",
    );
}

#[test]
fn sloped_battery_bays_build_mesh_and_export_in_cad() {
    let cases: Vec<(String, PreparedCaseAssemblyIR)> = serde_json::from_str(include_str!(
        "fixtures/layered/sloped-battery-bays.prepared.json"
    ))
    .unwrap();
    assert_eq!(cases.len(), 4, "expected four sloped battery bay fixtures");

    for (label, assembly) in cases {
        assert!(!assembly.bodies.is_empty(), "{label}");
        for body in &assembly.bodies {
            let context = format!("{label} / {}", body.body.id);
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
            if label == "cnc-compound-filleted" && body.body.id == "bottom" {
                assert!(
                    step.contains("ELLIPSE(") && step.contains("CYLINDRICAL_SURFACE("),
                    "{context}: filleted sloped pocket must export analytic ELLIPSE + CYLINDRICAL_SURFACE"
                );
            }
            let (bytes, report) = export_stl_with_report(&model, ExportMeshOptions::default())
                .unwrap_or_else(|error| panic!("{context}: STL: {error}"));
            verify_binary_stl(&bytes, &report);
        }
    }
}
