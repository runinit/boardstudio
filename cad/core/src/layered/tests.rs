pub(super) use super::brep::{Point3, Vector3};
use super::build::preview_flat_sheet_mesh;
use super::*;
use crate::export_tests::{StepRecords, assert_step_round_trip, id, list, num, step_text};
use crate::test_support::{
    assert_rejected, assert_rejected_all, clip_plane, conical_seat, cross_bore, exact_rect,
    exact_ring, exact_rounded_rect, extrude, extrude_holed, hole_mount, ops_case, plate, rectangle,
    round_seat, step_rabbet, subtract_cone, subtract_cylinder, subtract_prism, union_cylinder,
    union_prism,
};
use crate::{mesh::MeshBuffers, profile::ExactModel};
use boardstudio_contracts::*;
pub(super) use cgmath::prelude::*;
pub(super) use oracle::*;

mod flat_sheet;
mod layered_preview;
mod oracle;

pub(super) type Vector2 = cgmath::Vector2<f64>;

pub(super) fn material(mesh: &PolygonMesh, point: [f64; 3], inside: bool) {
    let target = if inside { 1. } else { 0. };
    let winding = mesh_winding([mesh], Point3::from(point));
    assert!(
        (winding - target).abs() < 1e-8,
        "material {point:?}: winding {winding} != {target}"
    );
}

pub(super) fn mesh_winding<'a>(
    meshes: impl IntoIterator<Item = &'a PolygonMesh>,
    point: Point3,
) -> f64 {
    let angle: f64 = meshes
        .into_iter()
        .flat_map(|mesh| {
            mesh.faces().triangle_iter().map(move |face| {
                let [a, b, c] = face.map(|v| mesh.positions()[v.pos] - point);
                let denominator = a.magnitude() * b.magnitude() * c.magnitude()
                    + a.dot(b) * c.magnitude()
                    + b.dot(c) * a.magnitude()
                    + c.dot(a) * b.magnitude();
                2. * a.dot(b.cross(c)).atan2(denominator)
            })
        })
        .sum();
    angle / (4. * std::f64::consts::PI)
}

pub(super) fn point_bounds(points: impl IntoIterator<Item = Point3>) -> [[f64; 3]; 2] {
    crate::test_support::bounds_of(points.into_iter().map(|p| [p[0], p[1], p[2]]))
}

#[test]
fn compiled_plate_extrude_preview_matches_exact_and_defers_touching_hole() {
    let matrix: Vec<(serde_json::Value, PreparedCaseAssemblyIR)> = serde_json::from_str(
        include_str!("../../tests/fixtures/layered/mechanical-matrix.prepared.json"),
    )
    .unwrap();
    let mut plate = matrix[1]
        .1
        .bodies
        .iter()
        .find(|ir| ir.body.id == "plate")
        .unwrap()
        .clone();
    let region = plate.regions.remove(0);
    let z_min = plate.body.z.unwrap();
    let z_max = z_min + plate.body.thickness;
    // Test the compiled plate's sheet stock in isolation from legacy mount cuts.
    plate.body.mounts = None;
    plate.body.ops = vec![extrude_holed(
        "compiled-plate",
        ExactRing::from_polygon(&region.outer),
        region
            .holes
            .iter()
            .map(|ring| ExactRing::from_polygon(ring))
            .collect(),
        z_min,
        z_max,
    )];

    let preview = preview_flat_sheet_mesh(&plate).unwrap().unwrap();
    let exact =
        crate::profile::mesh_profile(&crate::layered::build_layered_case(&plate).unwrap()).unwrap();
    let measurements = [&preview, &exact].map(|mesh| {
        let triangles = mesh_buffer_triangles(mesh);
        assert!(crate::profile::closed_oriented_shell_triangles(&triangles));
        let volume = crate::profile::shell_signed_volume(triangles.iter().copied());
        assert!(volume > 0.);
        let area = triangles
            .iter()
            .map(|&[a, b, c]| (b - a).cross(c - a).magnitude() / 2.)
            .sum::<f64>();
        (point_bounds(triangles.into_iter().flatten()), area, volume)
    });
    let [
        (fast_bounds, fast_area, fast_volume),
        (exact_bounds, exact_area, exact_volume),
    ] = measurements;
    assert_eq!(fast_bounds, exact_bounds);
    assert!((fast_area - exact_area).abs() < 1e-3);
    assert!((fast_volume - exact_volume).abs() < 1e-3);

    let BodyOp::Extrude { holes, .. } = &mut plate.body.ops[0] else {
        unreachable!()
    };
    let left = region
        .outer
        .iter()
        .map(|p| p.x)
        .fold(f64::INFINITY, f64::min);
    holes.push(ExactRing::from_polygon(&rectangle(left, 0., 2., 2.)));
    assert!(preview_flat_sheet_mesh(&plate).unwrap().is_none());
    let error = crate::layered::build_layered_case(&plate)
        .err()
        .expect("exact builder rejects the touching hole");
    assert!(error.contains("Extrude 'compiled-plate'"), "{error}");
}

pub(super) fn check_solid<'a>(solid: impl std::borrow::Borrow<Solid<'a>>) {
    let solid = solid.borrow();
    Solid::try_new(solid.boundaries()).expect("closed consistently oriented topology");
    assert!(solid.is_geometric_consistent());
}

fn mesh_buffer_triangles(mesh: &MeshBuffers) -> Vec<[Point3; 3]> {
    mesh.positions
        .as_chunks::<9>()
        .0
        .iter()
        .map(|coords| {
            std::array::from_fn(|i| {
                Point3::new(
                    f64::from(coords[i * 3]),
                    f64::from(coords[i * 3 + 1]),
                    f64::from(coords[i * 3 + 2]),
                )
            })
        })
        .collect()
}

fn assert_preview_matches_exact(preview: &MeshBuffers, exact_volume: f64) {
    let triangles = mesh_buffer_triangles(preview);
    assert!(crate::profile::closed_oriented_shell_triangles(&triangles));
    let preview_volume = crate::profile::shell_signed_volume(triangles.into_iter());
    assert!(preview_volume > 0.);
    assert!(
        (preview_volume - exact_volume).abs() <= exact_volume * 0.005,
        "preview volume {preview_volume} vs exact {exact_volume}"
    );
}

fn assert_solid_volumes(model: &ExactModel, expected: &[f64], tolerance: f64) -> Vec<f64> {
    assert_eq!(model.test_solids().len(), expected.len());
    let mut volumes = Vec::with_capacity(expected.len());
    for solid in model.test_solids() {
        assert_eq!(solid.boundaries().len(), 1);
        check_solid(solid);
        volumes.push(
            shell_to_polygon_strict(&solid.boundaries()[0], 1e-3)
                .unwrap()
                .volume(),
        );
    }
    volumes.sort_by(f64::total_cmp);
    for (&actual, &want) in volumes.iter().zip(expected) {
        assert!((actual - want).abs() < tolerance, "{actual} != {want}");
    }
    volumes
}

/// Check the public analysis rolls up exactly the direct shell emission in
/// native face order, so a vendor fallback cannot pass an analytic fixture.
pub(super) fn direct_analysis(model: &ExactModel, target: Option<f64>) -> Vec<Vec<PolygonMesh>> {
    let analysis = crate::profile::mesh_profile_for_analysis(model, target).unwrap();
    assert!(analysis.mesh_closed_oriented);
    assert_eq!(analysis.analysis_error_bound_mm, None);
    assert_eq!(
        analysis.mesh.positions,
        analysis
            .positions_mm_f64
            .iter()
            .map(|&x| x as f32)
            .collect::<Vec<_>>()
    );
    if target.is_none() {
        assert_eq!(crate::profile::mesh_profile(model).unwrap(), analysis.mesh);
    }

    let mut triangles = analysis
        .positions_mm_f64
        .as_chunks::<9>()
        .0
        .iter()
        .zip(&analysis.triangle_face_occurrence_indices);
    let mut occurrences = analysis.source_faces.iter().enumerate();
    let mut solids = Vec::new();
    for (solid_index, (topology, shell)) in model.shells().enumerate() {
        let faces = tessellation::tessellate(
            topology,
            shell,
            analysis.deflection_mm,
            analysis.angular_rad,
        )
        .expect("analytic fixture must use direct tessellation")
        .into_iter()
        .map(|mesh| PolygonMesh::from_triangles(mesh.triangle_points()))
        .collect::<Vec<_>>();
        for (face_index, (poly, face)) in faces.iter().zip(shell).enumerate() {
            let (occurrence, source) = occurrences.next().unwrap();
            assert_eq!(
                (source.solid_index, source.shell_index, source.face_index),
                (solid_index, 0, face_index)
            );
            assert_eq!(
                source.support_kind,
                match face.support {
                    brep::Support::Plane { .. } => "PLANE",
                    brep::Support::Round { .. } => "REVOLUTION_SURFACE",
                }
            );
            assert!(poly.faces().triangle_iter().count() > 0);
            for tri in poly.faces().triangle_iter() {
                let (points, &tag) = triangles.next().unwrap();
                assert_eq!(tag, occurrence);
                assert_eq!(
                    points,
                    tri.map(|v| {
                        let p = poly.positions()[v.pos];
                        [p.x, p.y, p.z]
                    })
                    .as_flattened()
                );
            }
        }
        solids.push(faces);
    }
    assert!(triangles.next().is_none());
    assert!(occurrences.next().is_none());
    solids
}

fn tray_input() -> PreparedCaseIR {
    let mut input = plate();
    make_tray(&mut input);
    input
}

fn make_tray(input: &mut PreparedCaseIR) {
    input.body.kind = CaseKind::Tray;
    input.body.thickness = 2.;
    input.body.wall_height = Some(4.);
    input.regions[0].cavities = vec![rectangle(2., 2., 16., 12.)];
}

fn set_boss(input: &mut PreparedCaseIR, boss_diameter: f64) {
    let mount = &mut input.regions[0].mounts[0];
    mount.kind = MountKind::Boss;
    mount.hole_diameter = 1.;
    mount.boss_diameter = Some(boss_diameter);
    mount.height = Some(3.);
}

fn wall_opening(x: f64, y: f64, w: f64, h: f64, z: f64, height: f64) -> CaseOpening {
    CaseOpening {
        points: rectangle(x, y, w, h),
        z,
        height,
    }
}

fn boss_mount_at(id: &str, x: f64, y: f64, hole: f64, boss: f64, height: f64) -> Mount {
    Mount {
        id: id.into(),
        at: Vec2 { x, y },
        kind: MountKind::Boss,
        hole_diameter: hole,
        boss_diameter: Some(boss),
        height: Some(height),
    }
}

macro_rules! prepared_input {
    ($path:literal) => {
        serde_json::from_str(include_str!($path)).unwrap()
    };
}

#[test]
fn one_periodic_cylindrical_hole_face_is_closed_meshable_and_exact_step() {
    let model = build_layered_case(&plate()).expect("layered through-hole");
    assert_eq!(model.test_solids().len(), 1);
    let solid = &model.test_solids()[0];
    Solid::try_new(solid.boundaries()).expect("closed consistently oriented shell");
    assert!(solid.is_geometric_consistent());
    assert_eq!(
        solid
            .boundaries()
            .iter()
            .flatten()
            .filter(|face| matches!(face.surface(), Surface::RevolutionSurface(_)))
            .count(),
        1
    );
    let mesh = shell_to_polygon_strict(&solid.boundaries()[0], 1e-3)
        .expect("complete periodic face tessellation");
    let expected = 1280. - 4. * std::f64::consts::PI;
    assert!(
        (mesh.volume() - expected).abs() < 0.065,
        "{} != {expected}",
        mesh.volume()
    );
    crate::profile::mesh_profile(&model).expect("production mesh path");
    let step = step_text(&model);
    assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 1, "{step}");
    assert!(!step.contains("B_SPLINE_SURFACE"));
    assert_eq!(StepRecords::parse(&step).named("CIRCLE").count(), 4);
    let imported = assert_step_round_trip(&step, [[0., 0., 0.], [20., 16., 4.]], 7);
    assert!(imported.accuracy().mesh_closed_oriented);
}

#[test]
fn original_round_seat_chain_matches_independent_volume_and_material() {
    let mut input = tray_input();
    input.regions[0].mounts.clear();
    input.regions[0].holes = vec![rectangle(8., 6., 4., 4.)];
    input.body.features = Some(vec![
        CaseFeature::SupportPrism {
            id: "support".into(),
            points: rectangle(3., 3., 3., 3.),
            z: 1.,
            height: 4.,
        },
        round_seat("round", 4.5, 4.5, 3., 4., 1.4),
    ]);
    verify(
        &input,
        1147. - 0.98 * std::f64::consts::PI,
        [[0., 0., 0.], [20., 16., 6.]],
        &[
            ([10., 8., 1.], false),
            ([1., 8., 4.], true),
            ([4., 4., 4.], true),
            ([4.5, 4.5, 4.], false),
            ([4.5, 4.5, 2.], true),
            ([7., 7., 4.], false),
        ],
        1,
        0,
    );
}

fn retain_evidence(name: &str, bytes: &[u8]) {
    if let Some(directory) = std::env::var_os("LAYERED_013_EVIDENCE_OUTPUT") {
        let path = std::path::Path::new(&directory).join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

fn verify(
    input: &PreparedCaseIR,
    expected: f64,
    bounds: [[f64; 3]; 2],
    samples: &[([f64; 3], bool)],
    cylinders: usize,
    cones: usize,
) -> (crate::profile::ExactModel, String) {
    if std::env::var_os("LAYERED_013_EVIDENCE_OUTPUT").is_some() {
        retain_evidence(
            &format!("workloads/verified-{}.json", expected.to_bits()),
            &serde_json::to_vec_pretty(input).unwrap(),
        );
    }
    let model = build_layered_case(input).expect("layered exact case");
    assert_eq!(model.test_solids().len(), 1, "one connected material solid");
    let solid = &model.test_solids()[0];
    check_solid(solid);
    let mesh =
        shell_to_polygon_strict(&solid.boundaries()[0], 1e-3).expect("every exact face meshes");
    assert!(
        (mesh.volume() - expected).abs() < 0.065,
        "volume {} != analytic {expected}",
        mesh.volume()
    );
    let vertices = solid
        .boundaries()
        .iter()
        .flat_map(|shell| shell.vertex_iter())
        .map(|vertex| vertex.point());
    assert_eq!(point_bounds(vertices), bounds, "authored outer bounds");
    for (actual, expected) in point_bounds(mesh.positions().iter().copied())
        .into_iter()
        .flatten()
        .zip(bounds.into_iter().flatten())
    {
        assert!(
            (actual - expected).abs() <= 1e-12,
            "reference mesh bound {actual} != {expected}"
        );
    }
    for &(point, inside) in samples {
        material(&mesh, point, inside);
    }
    crate::profile::mesh_profile(&model).expect("existing production mesh path");
    let step = step_text(&model);
    retain_evidence(
        &format!("fixture-{}.step", expected.to_bits()),
        step.as_bytes(),
    );
    assert_eq!(
        step.matches("CYLINDRICAL_SURFACE(").count(),
        cylinders,
        "exact merged cylinders"
    );
    assert_eq!(
        step.matches("CONICAL_SURFACE(").count(),
        cones,
        "analytic conical support"
    );
    if cones > 0 {
        inspect_cone_step(&step, [10., 8.], 2., 4., 2., 1.);
    } else {
        assert!(!step.contains("B_SPLINE_SURFACE"));
    }
    if cylinders + cones == 0 {
        let facts = crate::step_accuracy::inspect(&step)
            .expect("reused independent 008 planar Part21 checker");
        assert_eq!(facts.len(), 1);
        assert!((facts[0].volume - expected).abs() < 1e-8);
        assert_eq!(facts[0].bounds, bounds);
        for (point, inside) in samples {
            assert_eq!(facts[0].contains(*point), *inside);
        }
    } else {
        assert!(matches!(
            crate::step_accuracy::inspect(&step),
            Err(crate::step_accuracy::Error::Unsupported)
        ));
    }
    (model, step)
}
#[test]
fn boss_through_hole_merges_one_exact_cylinder_across_floor_and_boss() {
    let mut input = tray_input();
    set_boss(&mut input, 4.);
    verify(
        &input,
        1152. + 10.75 * std::f64::consts::PI,
        [[0., 0., 0.], [20., 16., 6.]],
        &[
            ([10., 8., 1.], false),
            ([10., 8., 4.], false),
            ([11., 8., 4.], true),
            ([13., 8., 4.], false),
            ([1., 8., 4.], true),
        ],
        2,
        0,
    );
}
#[test]
fn direct_band_walls_follow_independent_boss_hole_and_cone_sections() {
    let mut boss = tray_input();
    set_boss(&mut boss, 4.);
    let mut cone = plate();
    cone.regions[0].mounts.clear();
    cone.body.features = Some(vec![conical_seat("countersink", 10., 8., 2., 2., 4., 2.)]);
    let is_cone = |input: &PreparedCaseIR| input.body.kind == CaseKind::Plate;
    for (input, exact_volume, test_points) in [
        (
            boss,
            1152. + 10.75 * std::f64::consts::PI,
            [
                ([10., 8., 1.], false),
                ([10., 8., 4.], false),
                ([11., 8., 4.], true),
                ([13., 8., 4.], false),
            ],
        ),
        (
            cone,
            1280. - 14. * std::f64::consts::PI / 3.,
            [
                ([10., 8., 1.], true),
                ([10., 8., 3.], false),
                ([11.7, 8., 2.5], false),
                ([11.7, 8., 3.5], true),
            ],
        ),
    ] {
        let model = crate::layered::build_layered_case(&input).unwrap();
        let coarse = direct_analysis(&model, None);
        let tolerance = 0.0005;
        let fine = direct_analysis(&model, Some(tolerance));
        let [coarse] = coarse.as_slice() else {
            panic!("expected one material solid")
        };
        let [fine] = fine.as_slice() else {
            panic!("expected one material solid")
        };
        let volume = |faces: &[PolygonMesh]| faces.iter().map(PolygonMesh::volume).sum::<f64>();
        let fine_error = (volume(fine) - exact_volume).abs();
        assert!(fine_error < 0.025, "{fine_error}");
        assert!(fine_error < (volume(coarse) - exact_volume).abs());
        for (p, inside) in test_points {
            let expected = if inside { 1. } else { 0. };
            assert!((mesh_winding(fine, Point3::from(p)) - expected).abs() < 1e-8);
        }
        let solids = model.test_solids();
        let shell = &solids[0].boundaries()[0];
        for (mesh, deflection) in [(coarse, 0.1), (fine, tolerance)] {
            for (native, face) in shell.face_iter().zip(mesh) {
                if !matches!(native.surface(), Surface::RevolutionSurface(_)) {
                    continue;
                }
                let radial = |p: Point3| Vector2::new(p.x - 10., p.y - 8.);
                let r = if radial(face.positions()[0]).magnitude() < 1. {
                    0.5
                } else {
                    2.
                };
                let radius = |z| if is_cone(&input) { 3. - z / 2. } else { r };
                for triangle in face.faces().triangle_iter() {
                    let points = triangle.map(|v| face.positions()[v.pos]);
                    for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
                        let (u, v) = (radial(a), radial(b));
                        assert!((u.magnitude() - radius(a.z)).abs() < 1e-12);
                        assert!(u.perp_dot(v).atan2(u.dot(v)).abs() <= 0.5);
                        let midpoint_radius = ((u + v) / 2.).magnitude();
                        assert!((radius((a.z + b.z) / 2.) - midpoint_radius).abs() <= deflection);
                    }
                }
            }
        }
        if is_cone(&input) {
            use crate::qualification::{SourceQualification, prepare_generated_analysis};
            assert!(matches!(
                prepare_generated_analysis(&model, Some(0.01))
                    .unwrap()
                    .source_qualification(),
                SourceQualification::Unknown { .. }
            ));
        }
    }
}

#[test]
fn opening_subdivides_a_boss_arc_and_its_horizontal_caps() {
    let mut input = plate();
    set_boss(&mut input, 6.);
    input.body.openings = Some(vec![wall_opening(11., 4., 4., 8., 5., 1.)]);

    let model = crate::layered::build_layered_case(&input)
        .expect("opening clips the circular wall in one band");
    let solids = direct_analysis(&model, Some(0.0005));
    let [faces] = solids.as_slice() else {
        panic!("expected one material solid");
    };
    // Integrate the right-hand circular segment removed by the one-mm-high opening.
    let removed = 9. * (1_f64 / 3.).acos() - 8_f64.sqrt();
    let expected = 1280. + (27. - 7. * 0.25) * std::f64::consts::PI - removed;
    let actual: f64 = faces.iter().map(|face| face.volume()).sum();
    assert!((actual - expected).abs() < 0.065, "{actual} != {expected}");
    for (probe, expected) in [
        ([12., 8., 4.5], 1.),
        ([12., 8., 5.5], 0.),
        ([12., 8., 6.5], 1.),
        ([10., 8., 5.5], 0.),
        ([9., 8., 5.5], 1.),
    ] {
        assert!((mesh_winding(faces, Point3::from(probe)) - expected).abs() < 1e-8);
    }

    // One sub-angular arc and its chord bound each cap in this thin cut.
    input.body.openings.as_mut().unwrap()[0].points = rectangle(6., 10.95, 8., 4.);
    let thin = crate::layered::build_layered_case(&input).unwrap();
    let direct = direct_analysis(&thin, None);
    assert_eq!(direct.len(), 1);
    assert!(mesh_winding(&direct[0], Point3::new(10., 10.975, 4.5)) > 0.999);
    assert!(mesh_winding(&direct[0], Point3::new(10., 10.975, 5.5)).abs() < 1e-8);
}

#[test]
fn boss_no_wider_than_its_hole_is_rejected() {
    let mut input = plate();
    let mount = &mut input.regions[0].mounts[0];
    mount.kind = MountKind::Boss;
    mount.boss_diameter = Some(mount.hole_diameter);
    mount.height = Some(3.);
    assert_rejected(
        build_layered_case(&input),
        "wider than its hole",
        "boss without a wall was built",
    );
}
#[test]
fn far_near_collinear_hole_is_an_error_not_a_panic() {
    let dx = 11_463_935_597_161.09_f64;
    let dy = 15_139_984_008_548.072_f64;
    let inside_y = f64::from_bits(dy.to_bits() + 1);
    let hole_x = f64::from_bits(dx.to_bits() - 5);
    let lower_y = f64::from_bits(inside_y.to_bits() - 5);
    let upper_y = f64::from_bits(lower_y.to_bits() + 1);
    let v = |x, y| Vec2 { x, y };
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.regions[0].outer = vec![v(0., 0.), v(2. * dx, 2. * dy), v(-2. * dy, 2. * dx)];
    input.regions[0].holes = vec![vec![
        v(dx, inside_y),
        v(hole_x, lower_y),
        v(hole_x, upper_y),
    ]];
    assert_rejected(
        build_layered_case(&input),
        "'plate'",
        "out-of-range ring was built",
    );
}
enum CoordExpectation {
    Reject(&'static [&'static str]),
    PassCoordCheck,
    BuildOk,
}

#[test]
fn coordinate_limits_accept_boundary_and_reject_invalid_inputs() {
    type Case = (&'static str, fn(&mut PreparedCaseIR), CoordExpectation);
    let cases: [Case; 10] = [
        (
            "non-finite ring point",
            |input| input.regions[0].outer[0].x = f64::NAN,
            CoordExpectation::Reject(&[]),
        ),
        (
            "out-of-range hole point",
            |input| {
                input.regions[0].holes = vec![vec![
                    Vec2 { x: 1., y: 1. },
                    Vec2 {
                        x: 2_000_000.,
                        y: 1.,
                    },
                    Vec2 { x: 1., y: 2. },
                ]];
            },
            CoordExpectation::Reject(&["'plate'"]),
        ),
        (
            "non-finite mount",
            |input| input.regions[0].mounts[0].at = Vec2 { x: f64::NAN, y: 8. },
            CoordExpectation::Reject(&["'plate'"]),
        ),
        (
            "out-of-range mount",
            |input| {
                input.regions[0].mounts[0].at = Vec2 {
                    x: 10.,
                    y: 2_000_000.,
                }
            },
            CoordExpectation::Reject(&["'plate'"]),
        ),
        (
            "invalid-seat",
            |input| {
                input.body.features =
                    Some(vec![round_seat("invalid-seat", f64::NAN, 8., 1., 1., 2.)])
            },
            CoordExpectation::Reject(&["plate", "invalid-seat"]),
        ),
        (
            "opening-0",
            |input| {
                input.body.openings = Some(vec![wall_opening(2., 2., 4., 4., 1., f64::INFINITY)])
            },
            CoordExpectation::Reject(&["plate", "opening-0"]),
        ),
        (
            "body-mount",
            |input| {
                input.body.mounts = Some(vec![hole_mount(
                    "body-mount",
                    2. * MAX_COORDINATE_MM,
                    8.,
                    1.,
                )])
            },
            CoordExpectation::Reject(&["plate", "body-mount"]),
        ),
        (
            "invalid-support",
            |input| {
                input.body.features = Some(vec![CaseFeature::SupportPrism {
                    id: "invalid-support".into(),
                    points: rectangle(2., 3., 2., 2.),
                    z: MAX_COORDINATE_MM,
                    height: 1.,
                }])
            },
            CoordExpectation::Reject(&["plate", "invalid-support"]),
        ),
        (
            "mount exactly at limit",
            |input| {
                input.regions[0].outer = rectangle(0., 0., 1_000_000., 16.);
                input.regions[0].mounts[0].at.x = 1_000_000.;
            },
            CoordExpectation::PassCoordCheck,
        ),
        (
            "ring vertex exactly at limit",
            |input| {
                input.regions[0].mounts.clear();
                input.regions[0].outer = rectangle(0., 0., 1_000_000., 16.);
            },
            CoordExpectation::BuildOk,
        ),
    ];
    for (name, mutate, expect) in cases {
        let mut input = plate();
        mutate(&mut input);
        match expect {
            CoordExpectation::Reject([]) => {
                assert!(build_layered_case(&input).is_err(), "{name} was built");
            }
            CoordExpectation::Reject(fragments) => {
                assert_rejected_all(build_layered_case(&input), fragments, name);
            }
            CoordExpectation::PassCoordCheck => {
                // Geometry at the edge may fail for other reasons; only the coordinate check is under test.
                if let Err(error) = build_layered_case(&input) {
                    assert!(!error.contains("not finite or lies beyond"), "{error}");
                }
            }
            CoordExpectation::BuildOk => {
                assert!(build_layered_case(&input).is_ok(), "{name} failed");
            }
        }
    }
}
#[test]
fn round_seat_touching_plate_top_preserves_material_without_boolean() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.features = Some(vec![round_seat("flush-top", 10., 8., 4., 2., 2.)]);
    verify(
        &input,
        1280.,
        [[0., 0., 0.], [20., 16., 4.]],
        &[([10., 8., 3.9], true), ([10., 8., 4.1], false)],
        0,
        0,
    );
}
#[test]
fn countersink_uses_exact_cone_and_independent_frustum_integral() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.features = Some(vec![conical_seat("countersink", 10., 8., 2., 2., 4., 2.)]);
    let (_, step) = verify(
        &input,
        1280. - 14. * std::f64::consts::PI / 3.,
        [[0., 0., 0.], [20., 16., 4.]],
        &[
            ([10., 8., 1.], true),
            ([10., 8., 3.], false),
            ([11.7, 8., 2.5], false),
            ([11.7, 8., 3.5], true),
        ],
        0,
        1,
    );
    use crate::step_accuracy::{Countersink, certify_countersink};
    let bounds = [[0., 0., 0.], [20., 16., 4.]];
    let shape = Countersink {
        bounds,
        center: [10., 8.],
        z: [2., 4.],
        radii: [2., 1.],
    };
    let certificate = certify_countersink(&step, shape).expect("native circular trim certificate");
    assert_eq!(certificate.topology, [16, 20, 8]);
    let volume = 1280. - 14. * std::f64::consts::PI / 3.;
    assert!(certificate.volume[0] <= volume && certificate.volume[1] >= volume);
    let imported = assert_step_round_trip(&step, bounds, 8);
    assert!(imported.accuracy().mesh_closed_oriented);
    let records = StepRecords::parse(&step);
    let (cone, args) = records.named("CONICAL_SURFACE").next().unwrap();
    let radius = format!("#{cone} = CONICAL_SURFACE('', #{}, 1.0,", id(&args[1]));
    let wrong_radius = radius.replace(", 1.0,", ", 1.01,");
    assert_eq!(step.matches(&radius).count(), 1);
    assert!(certify_countersink(&step.replacen(&radius, &wrong_radius, 1), shape).is_err());
    let wrong_units = step.replacen(".RADIAN.", ".STERADIAN.", 1);
    assert!(certify_countersink(&wrong_units, shape).is_err());
}
#[test]
fn cavity_and_wall_opening_keep_exact_horizontal_profile_differences() {
    let mut input = tray_input();
    input.regions[0].mounts.clear();
    input.body.openings = Some(vec![wall_opening(-1., 6., 4., 4., 3., 2.)]);
    verify(
        &input,
        1136.,
        [[0., 0., 0.], [20., 16., 6.]],
        &[
            ([1., 8., 4.], false),
            ([1., 8., 2.5], true),
            ([1., 8., 5.5], true),
            ([3., 8., 4.], false),
            ([19., 8., 4.], true),
            ([10., 8., 1.], true),
        ],
        0,
        0,
    );
}
#[test]
fn cone_crossing_vertical_wall_is_rejected_with_feature_identity() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.features = Some(vec![conical_seat(
        "wall-crossing-seat",
        0.5,
        8.,
        2.,
        2.,
        4.,
        2.,
    )]);
    assert_rejected_all(
        build_layered_case(&input),
        &["wall-crossing-seat", "vertical wall"],
        "cross-wall cone is unsupported",
    );
}

fn ring_island_input() -> PreparedCaseIR {
    prepared_input!("../../tests/fixtures/adoption/opening-ring-island.json")
}

#[test]
fn adoption_clipped_cone_retains_closed_exact_topology_and_native_geometry() {
    let input: PreparedCaseIR =
        prepared_input!("../../tests/fixtures/adoption/cone-clipped-height.json");
    let model = crate::layered::build_layered_case(&input).expect("height-clipped exact cone");
    assert_solid_volumes(&model, &[1280. - 112. * std::f64::consts::PI / 3.], 0.065);
}

#[test]
fn adoption_authored_openings_preserve_segments_and_connected_floor() {
    type Case = (PreparedCaseIR, f64, &'static [([f64; 3], bool)]);
    let cases: [Case; 2] = [
        (
            prepared_input!("../../tests/fixtures/adoption/overlapping-openings-lineage.json"),
            1208.,
            &[
                ([5., 5., 3.], false),
                ([15., 8., 3.], false),
                ([10., 8., 3.], true),
                ([5., 5., 1.], true),
            ],
        ),
        (
            ring_island_input(),
            1116., // Existing independent oracle: 1280 - (48 + 42 - 8) * 2.
            &[
                ([5., 5., 3.], false),
                ([10., 8., 3.], true),
                ([5., 5., 1.], true),
                ([3.5, 11., 3.], false),
            ],
        ),
    ];
    for (input, expected_volume, samples) in cases {
        verify(
            &input,
            expected_volume,
            [[0., 0., 0.], [20., 16., 4.]],
            samples,
            0,
            0,
        );
    }
}

#[test]
fn adoption_ring_island_product_removes_only_the_authored_blind_union() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/adoption-reachability.json"
    ))
    .unwrap();
    let baseline: PreparedCaseIR =
        serde_json::from_value(fixture["baselinePreparedBottom"].clone()).unwrap();
    let product: PreparedCaseIR = serde_json::from_value(
        fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["prototypeId"] == "opening-ring-island")
            .unwrap()["preparedBody"]
            .clone(),
    )
    .unwrap();
    let baseline = crate::layered::build_layered_case(&baseline).unwrap();
    assert_eq!(baseline.test_solids().len(), 1);
    let baseline_volume = shell_to_polygon_strict(&baseline.test_solids()[0].boundaries()[0], 1e-3)
        .unwrap()
        .volume();
    verify(
        &product,
        baseline_volume - 164., // Unchanged independent cutter union: 82 mm² * 2 mm.
        [[-7.502, -7.502, -4.25], [107.502, 77.502, 8.2]],
        &[
            ([10., 8., -2.75], true),
            ([5., 8., -2.75], false),
            ([5., 8., -4.], true),
            ([1., 1., -2.75], true),
        ],
        8,
        0,
    );
}

#[test]
fn adoption_ring_island_through_cut_reports_two_explicit_material_solids() {
    let mut input = ring_island_input();
    for opening in input.body.openings.as_mut().unwrap() {
        opening.z = 0.;
        opening.height = 4.;
    }
    let model =
        crate::layered::build_layered_case(&input).expect("legitimate post-opening material split");
    assert_solid_volumes(&model, &[128., 824.], 1e-8);
    let step = step_text(&model);
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 2);
    assert_eq!(step.matches("CLOSED_SHELL(").count(), 2);
    assert!(!step.contains("B_SPLINE_SURFACE"));
    let facts = crate::step_accuracy::inspect(&step).unwrap();
    assert_eq!(
        facts
            .iter()
            .filter(|solid| solid.contains([10., 8., 2.]))
            .count(),
        1
    );
    assert!(facts.iter().all(|solid| !solid.contains([5., 8., 2.])));
}

#[test]
fn adoption_ring_island_retains_disjoint_cuts_in_either_authoring_order() {
    let mut holes_input = ring_island_input();
    holes_input.regions[0]
        .mounts
        .push(hole_mount("disjoint-round-through-hole", 18., 8., 1.));
    let rect_opening = wall_opening(1., 1., 1., 1., 0., 4.);
    let ring_openings = holes_input.body.openings.clone().unwrap();
    for &(reverse_ring, rectangle_first) in &[(false, true), (true, false)] {
        let mut openings = ring_openings.clone();
        if reverse_ring {
            openings.reverse();
        }
        openings.insert(if rectangle_first { 0 } else { 2 }, rect_opening.clone());
        holes_input.body.openings = Some(openings);
        verify(
            &holes_input,
            1116. - std::f64::consts::PI - 4., // Independent Ø1 × 4 mm bore and 1 × 1 × 4 mm cut.
            [[0., 0., 0.], [20., 16., 4.]],
            &[
                ([18., 8., 3.], false),
                ([18., 8., 1.], false),
                ([19., 8., 3.], true),
                ([1.5, 1.5, 3.], false),
                ([1.5, 1.5, 1.], false),
                ([2.5, 1.5, 3.], true),
                ([10., 8., 3.], true),
                ([5., 8., 3.], false),
                ([5., 8., 1.], true),
            ],
            1,
            0,
        );
    }

    let mut owned_input = ring_island_input();
    owned_input
        .body
        .openings
        .as_mut()
        .unwrap()
        .push(wall_opening(8., 7., 4., 2., 2., 2.));
    for _ in 0..2 {
        verify(
            &owned_input,
            1100., // Original 164 mm³ cut plus an independent 8 mm² * 2 mm island pocket.
            [[0., 0., 0.], [20., 16., 4.]],
            &[
                ([10., 8., 3.], false),
                ([7., 8., 3.], true),
                ([5., 8., 3.], false),
                ([10., 8., 1.], true),
            ],
            0,
            0,
        );
        owned_input.body.openings.as_mut().unwrap().reverse();
    }
}

fn inspect_cone_step(text: &str, center: [f64; 2], low: f64, high: f64, r0: f64, r1: f64) {
    let records = StepRecords::parse(text);
    let [(surface, support)] = records.named("CONICAL_SURFACE").collect::<Vec<_>>()[..] else {
        panic!("expected one conical support");
    };
    let placement = records.args(id(&support[1]), "AXIS2_PLACEMENT_3D");
    let origin = records.xyz(id(&placement[1]), "CARTESIAN_POINT");
    let axis = records.xyz(id(&placement[2]), "DIRECTION");
    assert_eq!(origin, [center[0], center[1], high]);
    assert_eq!(axis, [0., 0., -1.]);
    assert_eq!(num(&support[2]), r1);
    assert!((num(&support[3]).tan() * (high - low) - (r0 - r1)).abs() < 1e-12);
    let radius = |z: f64| r0 + (r1 - r0) * (z - low) / (high - low);
    let (_, face) = records
        .named("ADVANCED_FACE")
        .find(|(_, p)| id(&p[2]) == surface)
        .expect("cone face is actually used");
    assert_eq!(face[3], step_p21::ast::Parameter::Enumeration("F".into()));
    let mut zs = vec![];
    for bound in list(&face[1]) {
        let bound = records.args(id(bound), "FACE_BOUND");
        let wire = records.args(id(&bound[1]), "EDGE_LOOP");
        for oriented in list(&wire[1]) {
            let edge = records.args(
                id(&records.args(id(oriented), "ORIENTED_EDGE")[3]),
                "EDGE_CURVE",
            );
            let circle = records.args(id(&edge[3]), "CIRCLE");
            let placement = records.args(id(&circle[1]), "AXIS2_PLACEMENT_3D");
            let origin = records.xyz(id(&placement[1]), "CARTESIAN_POINT");
            assert_eq!(origin[..2], center);
            assert_eq!(num(&circle[2]), radius(origin[2]));
            for vertex in [&edge[1], &edge[2]] {
                let point = records.xyz(
                    id(&records.args(id(vertex), "VERTEX_POINT")[1]),
                    "CARTESIAN_POINT",
                );
                assert!(
                    ((point[0] - center[0]).hypot(point[1] - center[1]) - radius(point[2])).abs()
                        < 1e-12
                );
                zs.push(point[2]);
            }
        }
    }
    assert_eq!(zs.iter().copied().fold(f64::INFINITY, f64::min), low);
    assert_eq!(zs.iter().copied().fold(f64::NEG_INFINITY, f64::max), high);
}

#[test]
fn authored_close_height_boundaries_are_retained_exactly() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    let low = 4. - 0.0001;
    input.body.features = Some(vec![round_seat("thin-depth", 10., 8., low, 0.0001, 2.)]);
    let model = build_layered_case(&input).expect("authored thin cut");
    let vertices: Vec<_> = model.test_solids()[0]
        .boundaries()
        .iter()
        .flat_map(|s| s.vertex_iter())
        .map(|v| v.point().z)
        .collect();
    assert!(vertices.iter().any(|&z| z.to_bits() == low.to_bits()));
    assert!(vertices.iter().any(|&z| z.to_bits() == 4f64.to_bits()));
    let step = step_text(&model);
    assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 1);
}
#[test]
fn enclosed_void_is_refused_instead_of_emitting_a_second_body() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.features = Some(vec![round_seat("sealed-seat", 10., 8., 1., 1., 2.)]);
    assert_rejected(
        build_layered_case(&input),
        "disconnected",
        "sealed void ownership is outside this prototype",
    );
}

fn cylinder_senses(text: &str) -> Vec<(f64, bool)> {
    use step_p21::ast::Parameter;
    let records = StepRecords::parse(text);
    let mut result = Vec::new();
    for (_, face) in records.named("ADVANCED_FACE") {
        let Some((_, cylinder)) = records
            .named("CYLINDRICAL_SURFACE")
            .find(|(surface, _)| *surface == id(&face[2]))
        else {
            continue;
        };
        let sense = match &face[3] {
            Parameter::Enumeration(v) if v == "T" => true,
            Parameter::Enumeration(v) if v == "F" => false,
            _ => panic!("face same_sense"),
        };
        result.push((num(&cylinder[2]), sense));
    }
    result.sort_by(|a, b| a.0.total_cmp(&b.0));
    result
}
/// Asserts the exact merged-cylinder senses of a built case's STEP text.
#[track_caller]
fn assert_cylinder_senses(
    model: &crate::profile::ExactModel,
    expected: &[(f64, bool)],
    context: &str,
) {
    assert_eq!(
        cylinder_senses(&step_text(model)),
        expected.to_vec(),
        "{context}"
    );
}

#[test]
fn exact_step_cylinder_face_senses_match_holes_and_boss_material() {
    let input = plate();
    let model = build_layered_case(&input).unwrap();
    assert_cylinder_senses(
        &model,
        &[(1., false)],
        "through-hole cylinder must point into its void",
    );
    let mut input = input;
    make_tray(&mut input);
    set_boss(&mut input, 4.);
    let model = build_layered_case(&input).unwrap();
    assert_cylinder_senses(
        &model,
        &[(0.5, false), (2., true)],
        "hole inward, boss exterior outward",
    );
}

#[test]
fn reviewed_authored_mount_order_preserves_later_boss_hole() {
    let mut input = plate();
    input.regions[0].mounts = vec![
        hole_mount("first-hole", 10., 8., 3.),
        boss_mount_at("later-boss", 10., 8., 1., 4., 2.),
    ];
    let model = build_layered_case(&input).expect("authored mixed mount sequence");
    let solid = &model.test_solids()[0];
    let mesh = shell_to_polygon_strict(&solid.boundaries()[0], 1e-3).unwrap();
    assert!(
        (mesh.volume() - (1280. - 1.5 * std::f64::consts::PI)).abs() < 0.065,
        "authored order volume {}",
        mesh.volume()
    );
    assert_cylinder_senses(&model, &[(0.5, false), (1.5, false), (2., true)], "");
}
#[test]
fn reviewed_sealed_opening_is_refused_with_opening_context() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.openings = Some(vec![wall_opening(8., 6., 4., 4., 1., 1.)]);
    assert_rejected_all(
        build_layered_case(&input),
        &["opening-0", "sealed"],
        "sealed void must never become a material body",
    );
}
#[test]
fn reviewed_unrepresentable_positive_span_is_refused_with_feature_context() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.features = Some(vec![round_seat("collapsed-depth", 10., 8., 1., 1e-17, 2.)]);
    assert_rejected_all(
        build_layered_case(&input),
        &["collapsed-depth", "height"],
        "positive authored height cannot disappear",
    );
}
#[test]
fn outward_material_split_by_opening_remains_two_valid_solids() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.openings = Some(vec![wall_opening(8., -1., 4., 18., 0., 4.)]);
    let model = build_layered_case(&input).expect("valid outward split bodies");
    let direct = direct_analysis(&model, None);
    assert_eq!(direct.len(), 2);
    for faces in &direct {
        let volume: f64 = faces.iter().map(|face| face.volume()).sum();
        assert!((volume - 512.).abs() < 1e-8);
        assert!(mesh_winding(faces, Point3::new(10., 8., 2.)).abs() < 1e-8);
    }
    assert_solid_volumes(&model, &[512., 512.], 1e-8);
    let step = step_text(&model);
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 2);
}

mod prepared_geometry;

#[test]
fn near_coincident_feature_and_body_tops_make_one_cap_level() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.z = Some(0.1);
    input.body.thickness = 0.2;
    let top = 0.1_f64 + 0.2;
    let seat_height = 0.1_f64.next_down();
    let seat_top = 0.2 + seat_height;
    assert_ne!(top, seat_top);
    input.body.features = Some(vec![round_seat("open-seat", 10., 8., 0.2, seat_height, 2.)]);
    let model = build_layered_case(&input).unwrap();
    let (_, faces) = model.shells().next().unwrap();
    let caps = faces
        .iter()
        .filter(
            |face| matches!(face.support, brep::Support::Plane { origin, .. } if origin.z > 0.29),
        )
        .filter(|face| face.strips.is_empty())
        .collect::<Vec<_>>();
    assert_eq!(caps.len(), 1);
    assert!(matches!(caps[0].support, brep::Support::Plane { origin, .. } if origin.z == top));
    assert_eq!(caps[0].rings.len(), 2, "seat opens through the top cap");
    assert!(
        crate::profile::mesh_profile_for_analysis(&model, None)
            .unwrap()
            .mesh_closed_oriented
    );
}

#[test]
fn neighboring_mount_hole_stops_at_the_body_even_with_a_tall_boss() {
    let mut input = plate();
    input.regions[0].mounts = vec![
        boss_mount_at("tall", 10., 8., 1., 6., 4.),
        hole_mount("neighbor", 12., 8., 0.5),
    ];
    let model = build_layered_case(&input).unwrap();
    let solid = &model.test_solids()[0];
    let mesh = shell_to_polygon_strict(&solid.boundaries()[0], 1e-3).unwrap();
    material(&mesh, [12., 8., 2.], false);
    material(&mesh, [12., 8., 6.], true);
    material(&mesh, [10., 8., 6.], false);
}

#[test]
fn invalid_outer_ring_is_reported_before_support_ownership() {
    let mut input = plate();
    input.regions[0].outer.swap(1, 2);
    input.body.features = Some(vec![CaseFeature::SupportPrism {
        id: "unrelated-support".into(),
        points: rectangle(3., 3., 2., 2.),
        z: 3.,
        height: 2.,
    }]);
    let error = build_layered_case(&input).err().unwrap();
    assert!(error.contains("plate") && error.contains("Region 0") && error.contains("exterior"));
    assert!(!error.contains("unrelated-support"));
}

#[test]
fn opening_that_clips_a_conical_wall_identifies_both_features() {
    let mut input = plate();
    input.regions[0].mounts.clear();
    input.body.features = Some(vec![conical_seat("taper", 10., 8., 0., 4., 4., 2.)]);
    for (opening, section) in [
        (wall_opening(11.8, 7.5, 1., 1., 0., 1.), "wide bottom"),
        (wall_opening(10.8, 7.5, 1., 1., 3., 1.), "narrow top"),
        (
            wall_opening(10.85, 7.9, 0.25, 0.2, 3., 1.),
            "narrow top with the opening inside the wider disc",
        ),
    ] {
        input.body.openings = Some(vec![opening]);
        assert_rejected_all(
            build_layered_case(&input),
            &["opening-0", "taper", "clips"],
            section,
        );
    }

    for opening in [
        // The bottom clip's XY footprint clears the cone when moved to the top band.
        wall_opening(11.8, 7.5, 1., 1., 3., 1.),
        // An opening wholly inside the narrowest disc leaves the cone intact.
        wall_opening(9.75, 7.75, 0.5, 0.5, 0., 4.),
    ] {
        input.body.openings = Some(vec![opening]);
        let model = build_layered_case(&input).expect("opening leaves the cone intact");
        assert!(
            crate::profile::mesh_profile_for_analysis(&model, None)
                .unwrap()
                .mesh_closed_oriented
        );
        assert_eq!(step_text(&model).matches("CONICAL_SURFACE(").count(), 1);
    }

    input.body.openings = Some(vec![wall_opening(7.5, 5.5, 5., 5., 0., 4.)]);
    verify(
        &input,
        1180.,
        [[0., 0., 0.], [20., 16., 4.]],
        &[
            ([10., 8., 1.], false),
            ([12.25, 8., 3.], false),
            ([13., 8., 1.], true),
        ],
        0,
        0,
    );

    input.body.features = Some(vec![conical_seat("upward-flare", 10., 8., 0., 4., 2., 4.)]);
    assert_rejected_all(
        build_layered_case(&input),
        &["upward-flare", "dimensions"],
        "a conical seat cannot flare upward",
    );
}

fn check_ops_model_volume(model: &ExactModel, expected_volume: f64) -> PolygonMesh {
    assert_eq!(model.test_solids().len(), 1);
    let direct = direct_analysis(model, None);
    assert_eq!(direct.len(), 1);
    let solid = &model.test_solids()[0];
    check_solid(solid);
    let mesh = shell_to_polygon_strict(&solid.boundaries()[0], 1e-3).unwrap();
    assert!(
        (mesh.volume() - expected_volume).abs() < 0.08,
        "volume {} != {expected_volume}",
        mesh.volume()
    );
    let face_count = model.shells().next().unwrap().1.len();
    let step = step_text(model);
    assert_step_round_trip(
        &step,
        point_bounds(mesh.positions().iter().copied()),
        face_count,
    );
    mesh
}

#[test]
fn ops_ordered_csg_cavity_boss_and_bore_respects_authored_order() {
    let base = extrude("base", exact_rect(0., 0., 20., 16.), 0., 4.);
    let cavity = subtract_prism("cavity", exact_rect(4., 4., 16., 12.), 2., 4.);
    let boss = union_cylinder("boss", 10., 8., 2.0, 2., 4.);
    let bore = subtract_cylinder("bore", 10., 8., 0.8, 0., 4.);

    // Order 1: cavity -> boss -> bore keeps the boss standing inside the cavity.
    let model = build_layered_case(&ops_case(
        vec![base.clone(), cavity.clone(), boss.clone(), bore.clone()],
        false,
    ))
    .unwrap();
    let expected =
        1280. - 12. * 8. * 2. + 2. * std::f64::consts::PI * 4.0 - 4. * std::f64::consts::PI * 0.64;
    let mesh = check_ops_model_volume(&model, expected);
    material(&mesh, [10., 8., 3.], false);
    material(&mesh, [11.5, 8., 3.], true);
    material(&mesh, [14., 8., 3.], false);
    assert_cylinder_senses(
        &model,
        &[(0.8, false), (2.0, true)],
        "bore inward, boss outward",
    );

    // Order 2: boss -> cavity -> bore cuts the boss away inside the cavity.
    let cut_order = build_layered_case(&ops_case(vec![base, boss, cavity, bore], false)).unwrap();
    let expected_no_boss = 1280. - 12. * 8. * 2. - 2. * std::f64::consts::PI * 0.64;
    let mesh2 = check_ops_model_volume(&cut_order, expected_no_boss);
    material(&mesh2, [11.5, 8., 3.], false);
    assert_cylinder_senses(&cut_order, &[(0.8, false)], "only lower bore remains");
}

#[test]
fn ops_arc_preserving_exact_ring_emits_analytic_round_faces() {
    let full_circle_hole = ExactRing {
        start: Vec2 { x: 12., y: 8. },
        segments: vec![RingSegment::Arc {
            end: Vec2 { x: 12., y: 8. },
            center: Vec2 { x: 10., y: 8. },
            ccw: true,
        }],
    };
    let model = build_layered_case(&ops_case(
        vec![extrude_holed(
            "rounded-plate",
            exact_rounded_rect(0., 0., 20., 16., 2.0),
            vec![full_circle_hole],
            0.,
            4.,
        )],
        false,
    ))
    .unwrap();
    let expected = 4. * (320. - (16. - 4. * std::f64::consts::PI) - 4. * std::f64::consts::PI);
    check_ops_model_volume(&model, expected);
    let step = step_text(&model);
    assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 5);
    assert!(!step.contains("B_SPLINE_SURFACE"));

    // >180 degree (270 degree) arc ring closed by two straight legs.
    let pac_man = ExactRing {
        start: Vec2 { x: 4., y: 0. },
        segments: vec![
            RingSegment::Arc {
                end: Vec2 { x: 0., y: -4. },
                center: Vec2 { x: 0., y: 0. },
                ccw: true,
            },
            RingSegment::Line {
                end: Vec2 { x: 0., y: 0. },
            },
            RingSegment::Line {
                end: Vec2 { x: 4., y: 0. },
            },
        ],
    };
    let arc_model = build_layered_case(&ops_case(
        vec![extrude("major-arc", pac_man, 0., 2.)],
        false,
    ))
    .unwrap();
    let expected_arc = 2. * (0.75 * std::f64::consts::PI * 16.0);
    check_ops_model_volume(&arc_model, expected_arc);
    assert_eq!(
        step_text(&arc_model)
            .matches("CYLINDRICAL_SURFACE(")
            .count(),
        1
    );

    // Reject open ring and mismatched arc radii (> 1e-5 mm).
    let open = ExactRing {
        start: Vec2 { x: 0., y: 0. },
        segments: vec![
            RingSegment::Line {
                end: Vec2 { x: 4., y: 0. },
            },
            RingSegment::Line {
                end: Vec2 { x: 4., y: 4. },
            },
            RingSegment::Line {
                end: Vec2 { x: 0., y: 1e-3 },
            },
        ],
    };
    let bad_arc = ExactRing {
        start: Vec2 { x: 2., y: 0. },
        segments: vec![
            RingSegment::Arc {
                end: Vec2 { x: 0., y: 2.1 },
                center: Vec2 { x: 0., y: 0. },
                ccw: true,
            },
            RingSegment::Line {
                end: Vec2 { x: 0., y: 0. },
            },
            RingSegment::Line {
                end: Vec2 { x: 2., y: 0. },
            },
        ],
    };
    for (id, ring) in [("open", open), ("bad-arc", bad_arc)] {
        assert!(build_layered_case(&ops_case(vec![extrude(id, ring, 0., 1.)], false)).is_err());
    }
}

#[test]
fn ops_union_prism_allow_exterior_controls_protrusions() {
    let base = extrude("base", exact_rect(0., 0., 20., 16.), 0., 4.);
    let ear = exact_rect(18., 5., 24., 11.);

    let allowed = build_layered_case(&ops_case(
        vec![base.clone(), union_prism("ear", ear.clone(), 0., 2., true)],
        false,
    ))
    .unwrap();
    let mesh = check_ops_model_volume(&allowed, 1280. + 4. * 6. * 2.);
    material(&mesh, [22., 8., 1.], true);
    material(&mesh, [22., 8., 3.], false);

    let forbidden = build_layered_case(&ops_case(
        vec![base, union_prism("ear", ear, 0., 2., false)],
        false,
    ));
    assert_rejected(
        forbidden,
        "allow_exterior=false",
        "protruding UnionPrism must fail",
    );
}

#[test]
fn ops_arbitrary_z_union_cylinders_support_ceiling_boss_and_mid_standoff() {
    let lid = extrude("lid", exact_rect(0., 0., 20., 16.), 6., 8.);
    let ceiling_boss = union_cylinder("ceiling-boss", 5., 8., 1.5, 3., 6.);
    let standoff = union_cylinder("standoff", 15., 8., 1.5, 2., 6.);
    let model = build_layered_case(&ops_case(vec![lid, ceiling_boss, standoff], false)).unwrap();
    let expected = 20. * 16. * 2. + std::f64::consts::PI * 2.25 * (3. + 4.);
    let mesh = check_ops_model_volume(&model, expected);
    material(&mesh, [5., 8., 4.5], true);
    material(&mesh, [5., 8., 2.5], false);
    material(&mesh, [15., 8., 2.5], true);
    material(&mesh, [10., 8., 7.], true);
    assert_eq!(step_text(&model).matches("CYLINDRICAL_SURFACE(").count(), 2);
}

#[test]
fn ops_subtract_cone_supports_both_taper_directions() {
    let base = extrude("plate", exact_rect(0., 0., 20., 16.), 0., 4.);
    let frustum_vol = std::f64::consts::PI * 4. * (9. + 4.5 + 2.25) / 3.;
    let expected = 1280. - frustum_vol;

    for (name, r_bottom, r_top) in [("narrow-up", 3.0, 1.5), ("flare-up", 1.5, 3.0)] {
        let model = build_layered_case(&ops_case(
            vec![
                base.clone(),
                subtract_cone(name, 10., 8., r_bottom, r_top, 0., 4.),
            ],
            false,
        ))
        .unwrap();
        let mesh = check_ops_model_volume(&model, expected);
        material(&mesh, [10., 8., 2.], false);
        material(&mesh, [12.2, 8., 3.5], r_bottom > r_top);
        material(&mesh, [12.2, 8., 0.5], r_top > r_bottom);
        assert_eq!(step_text(&model).matches("CONICAL_SURFACE(").count(), 1);
    }
}

#[test]
fn ops_step_rabbet_supports_positive_inner_lip_and_negative_outer_rim() {
    let rect_outline = exact_rect(0., 0., 20., 16.);
    let base = extrude("base", rect_outline.clone(), 0., 5.);

    // Positive inset -> inner alignment lip (outer 2mm annular strip removed on z=3..5).
    let lip_model = build_layered_case(&ops_case(
        vec![
            base.clone(),
            step_rabbet("inner-lip", rect_outline.clone(), 3., 5., 2.0),
        ],
        false,
    ))
    .unwrap();
    let lip_mesh = check_ops_model_volume(&lip_model, 20. * 16. * 3. + 16. * 12. * 2.);
    material(&lip_mesh, [1., 1., 4.], false);
    material(&lip_mesh, [3., 3., 4.], true);

    // Negative inset -> outer raised rabbet rim (inner pocket removed on z=3..5).
    let rim_model = build_layered_case(&ops_case(
        vec![base, step_rabbet("outer-rim", rect_outline, 3., 5., -2.0)],
        false,
    ))
    .unwrap();
    let rim_mesh = check_ops_model_volume(&rim_model, 20. * 16. * 5. - 16. * 12. * 2.);
    material(&rim_mesh, [1., 1., 4.], true);
    material(&rim_mesh, [10., 8., 4.], false);

    // Arc-preserving rounded rectangle StepRabbet keeps analytic cylindrical corners.
    let rounded = exact_rounded_rect(0., 0., 20., 16., 3.0);
    let rounded_rabbet = build_layered_case(&ops_case(
        vec![
            extrude("rounded-base", rounded.clone(), 0., 4.),
            step_rabbet("rounded-lip", rounded, 2., 4., 1.5),
        ],
        false,
    ))
    .unwrap();
    let step = step_text(&rounded_rabbet);
    assert_eq!(step.matches("CYLINDRICAL_SURFACE(").count(), 8);
    assert!(!step.contains("B_SPLINE_SURFACE"));
    let (_, report) =
        crate::export_stl_with_report(&rounded_rabbet, ExportMeshOptions::default()).unwrap();
    assert!(report.watertight_f32 && report.manifold_f32);
}

#[test]
fn ops_allow_multi_shell_gates_disconnected_extrusions() {
    let left = extrude("left", exact_rect(0., 0., 8., 8.), 0., 4.);
    let right = extrude("right", exact_rect(12., 0., 20., 8.), 0., 4.);

    assert_rejected(
        build_layered_case(&ops_case(vec![left.clone(), right.clone()], false)),
        "allow_multi_shell",
        "disconnected extrusions must fail when allow_multi_shell is false",
    );

    let model = build_layered_case(&ops_case(vec![left, right], true)).unwrap();
    let direct = direct_analysis(&model, None);
    assert_eq!(direct.len(), 2);
    assert_solid_volumes(&model, &[256., 256.], 1e-6);
    assert_eq!(step_text(&model).matches("MANIFOLD_SOLID_BREP(").count(), 2);
}

#[test]
fn ops_reject_constrained_union_without_extrude_mixed_legacy_and_duplicate_ids() {
    // M1: allow_exterior=false without Extrude; M2: mixed ops + legacy; L5: duplicate ids; L2: touching multi-shells.
    let cases = [
        (
            "allow_exterior=false without Extrude must error",
            ops_case(
                vec![
                    union_cylinder("base", 5., 5., 4., 0., 4.),
                    union_prism("protrude", exact_rect(0., 0., 20., 10.), 0., 4., false),
                ],
                false,
            ),
            "requires at least one Extrude",
        ),
        (
            "mixed ops + legacy openings must error",
            {
                let mut mixed = ops_case(
                    vec![extrude("base", exact_rect(0., 0., 20., 10.), 0., 4.)],
                    false,
                );
                mixed.body.openings = Some(vec![wall_opening(2., 2., 4., 4., 0., 4.)]);
                mixed
            },
            "cannot combine BodyOp ops with legacy",
        ),
        (
            "duplicate op ids must error",
            ops_case(
                vec![
                    extrude("same", exact_rect(0., 0., 20., 10.), 0., 4.),
                    subtract_cylinder("same", 10., 5., 2., 0., 4.),
                ],
                false,
            ),
            "Duplicate op id",
        ),
        (
            "touching shells sharing a vertex must be rejected at build time",
            ops_case(
                vec![
                    extrude("a", exact_rect(0., 0., 5., 5.), 0., 3.),
                    extrude("b", exact_rect(5., 5., 10., 10.), 3., 6.),
                ],
                true,
            ),
            "non-manifold vertex",
        ),
    ];
    for (context, case, fragment) in cases {
        assert_rejected(build_layered_case(&case), fragment, context);
    }
}

#[test]
fn check_shell_rejects_inverted_3d_shell_via_divergence_theorem() {
    let mut model = build_layered_case(&plate()).unwrap();
    let (topology, faces) = model.shells().next().unwrap();
    let vol = brep::shell_signed_volume(topology, faces).unwrap();
    assert!(vol > 0.0, "expected positive volume, got {vol}");

    let mut inverted_faces = Vec::new();
    for face in model.regions[0].shells.remove(0) {
        inverted_faces.push(brep::Face {
            forward: !face.forward,
            ..face
        });
    }
    let err = brep::Region::new(model.regions.remove(0).topology, inverted_faces)
        .err()
        .expect("inverted 3D shell must be rejected");
    assert!(err.contains("disconnected sealed void shell"), "{err}");
}

#[test]
fn brep3d_clip_and_cross_bore_validation_and_hollowed_cavity_cut() {
    let base_extrude = extrude("base", exact_rect(0., 0., 40., 30.), 0., 12.);
    let cyl_outer = ExactRing {
        start: Vec2 { x: 20., y: 0. },
        segments: vec![
            RingSegment::Arc {
                end: Vec2 { x: 0., y: 0. },
                center: Vec2 { x: 10., y: 0. },
                ccw: true,
            },
            RingSegment::Arc {
                end: Vec2 { x: 20., y: 0. },
                center: Vec2 { x: 10., y: 0. },
                ccw: true,
            },
        ],
    };

    let rejections = [
        (
            "ClipPlane before Extrude must fail",
            vec![clip_plane("clip-first", [0., 0., 5.], [0., 0., 1.])],
            "requires a base solid",
        ),
        (
            "2.5D op after ClipPlane must fail",
            vec![
                base_extrude.clone(),
                clip_plane("clip", [0., 0., 10.], [0., 0., 1.]),
                subtract_prism("after", exact_rect(5., 5., 15., 15.), 0., 10.),
            ],
            "cannot follow 3D B-rep operations",
        ),
        (
            "ClipPlane removing entire solid must fail",
            vec![
                base_extrude.clone(),
                clip_plane("remove-all", [0., 0., -1.], [0., 0., 1.]),
            ],
            "removes entire solid",
        ),
        (
            "CrossBore missing solid must fail",
            vec![
                base_extrude.clone(),
                cross_bore("miss", [0., 50., 6.], [1., 0., 0.], 2., 5.),
            ],
            "does not pierce",
        ),
        (
            "CrossBore crossing boundary must fail",
            vec![
                base_extrude.clone(),
                cross_bore("edge-cross", [0., 1., 6.], [1., 0., 0.], 2., 5.),
            ],
            "crosses planar face boundary",
        ),
        (
            "CrossBore hitting round cylinder must fail",
            vec![
                extrude("cyl", cyl_outer, 0., 12.),
                cross_bore("hit-round", [20., 0., 6.], [-1., 0., 0.], 2., 5.),
            ],
            "intersects non-planar",
        ),
        (
            "CrossBore hitting oblique face must fail",
            vec![
                base_extrude.clone(),
                clip_plane("slope", [0., 0., 6.], [0., -0.5, 3.0_f64.sqrt() / 2.0]),
                cross_bore("hit-tilted", [20., 5., 15.], [0., 0., -1.], 2., 10.),
            ],
            "non-orthogonal",
        ),
    ];
    for (context, ops, fragment) in rejections {
        assert_rejected(build_layered_case(&ops_case(ops, false)), fragment, context);
    }

    // Oblique ClipPlane cutting into a hollowed tray cavity creates a holed clip-cap face.
    let angle = 15.0_f64.to_radians();
    let hollowed = build_layered_case(&ops_case(
        vec![
            base_extrude,
            subtract_prism("cavity", exact_rect(5., 5., 35., 25.), 4., 12.),
            clip_plane("deep-wedge", [0., 0., 0.], [0., angle.sin(), -angle.cos()]),
        ],
        false,
    ))
    .expect("deep oblique wedge cutting into cavity");
    let (_, stl) = crate::export::export_stl_with_report(
        &hollowed,
        boardstudio_contracts::ExportMeshOptions::default(),
    )
    .unwrap();
    assert!(stl.watertight_f32 && stl.manifold_f32);
    let step = step_text(&hollowed);
    let imported = crate::step::import_step(step.into_bytes()).unwrap();
    assert_eq!(imported.solid_count(), 1);
}

#[test]
fn blind_and_non_blind_seats_enforce_roof_and_drill_bounds() {
    type ValidBlindCase = (
        fn() -> PreparedCaseIR,
        f64,
        [[f64; 3]; 2],
        &'static [([f64; 3], bool)],
        usize,
    );
    let cases: [ValidBlindCase; 3] = [
        (
            || {
                let mut input = plate();
                input.body.features = Some(vec![round_seat("seat:insert", 10., 8., 0., 2., 3.2)]);
                input
                    .body
                    .feature_semantics
                    .insert("seat:insert".into(), FeatureSemantic::HeatSetInsert);
                input
            },
            1280. - 5.12 * std::f64::consts::PI,
            [[0., 0., 0.], [20., 16., 4.]],
            &[
                ([10., 8., 1.], false),
                ([10., 8., 3.], true),
                ([11.7, 8., 1.], true),
                ([1., 1., 1.], true),
            ],
            1,
        ),
        (
            || {
                let mut input = tray_input();
                set_boss(&mut input, 4.);
                input.body.features = Some(vec![round_seat("seat:post", 10., 8., 3.5, 1.5, 2.5)]);
                input
                    .body
                    .feature_semantics
                    .insert("seat:post".into(), FeatureSemantic::TappedHole);
                input
            },
            1152. + 9.65625 * std::f64::consts::PI,
            [[0., 0., 0.], [20., 16., 6.]],
            &[
                ([10., 8., 1.], true),
                ([10., 8., 2.5], true),
                ([10., 8., 4.5], false),
                ([11.5, 8., 4.5], true),
                ([1., 8., 4.], true),
            ],
            2,
        ),
        (
            || {
                let mut input = plate();
                // No blind semantic: a plain pocket keeps its through clearance.
                input.body.features = Some(vec![round_seat("pocket", 10., 8., 2., 2., 4.)]);
                input
            },
            1280. - 10. * std::f64::consts::PI,
            [[0., 0., 0.], [20., 16., 4.]],
            &[
                ([10., 8., 1.], false),
                ([10., 8., 3.], false),
                ([13., 8., 3.], true),
                ([1., 1., 1.], true),
            ],
            2,
        ),
    ];
    for (build, expected, bounds, samples, cylinders) in cases {
        verify(&build(), expected, bounds, samples, cylinders, 0);
    }
}

#[test]
fn blind_seats_violating_solid_roof_are_rejected() {
    type RejectedBlindCase = (
        fn() -> PreparedCaseIR,
        &'static [&'static str],
        &'static str,
    );
    let cases: [RejectedBlindCase; 2] = [
        (
            || {
                let mut input = plate();
                input.body.features = Some(vec![round_seat("seat:deep", 10., 8., 0., 3.5, 3.2)]);
                input
                    .body
                    .feature_semantics
                    .insert("seat:deep".into(), FeatureSemantic::HeatSetInsert);
                input
            },
            &["Blind seat 'seat:deep'", "solid roof"],
            "blind bore must keep 1.5 mm roof",
        ),
        (
            || {
                let mut input = plate();
                input.body.role = Some(boardstudio_contracts::BodyRole::TopCase);
                input.body.z = Some(3.5);
                input.body.thickness = 4.5; // 3.5..8.0 mm
                // Seat at 6.5..8.0 breaks the visible top exterior face despite 3.0 mm below.
                input.body.features =
                    Some(vec![round_seat("seat:top-break", 10., 8., 6.5, 1.5, 3.2)]);
                input
                    .body
                    .feature_semantics
                    .insert("seat:top-break".into(), FeatureSemantic::HeatSetInsert);
                input
            },
            &["Blind seat 'seat:top-break'", "solid roof"],
            "top-case blind seat must not punch through the top exterior bezel",
        ),
    ];
    for (build, fragments, context) in cases {
        assert_rejected_all(build_layered_case(&build()), fragments, context);
    }
}

#[test]
fn choc_top_mount_skirt_bezel_and_blind_seat_form_one_oriented_shell() {
    let outer = exact_rect(-12., -11., 30., 28.);
    let cavity = exact_rect(-9.123, -8.456, 27.123, 25.456);
    // A 4.6 mm bearing pad projects into the opening while three cavity
    // walls continue through the ledge at exactly the same coordinates.
    let window = exact_ring(&[
        (-9.123, -8.456),
        (27.123, -8.456),
        (27.123, 25.456),
        (-9.123, 25.456),
        (-9.123, 10.3),
        (-4.523, 10.3),
        (-4.523, 5.7),
        (-9.123, 5.7),
    ]);
    let mut input = ops_case(
        vec![
            extrude_holed("lower-skirt", outer.clone(), vec![cavity], 3.0, 3.5),
            extrude_holed("top-bezel", outer, vec![window], 3.5, 8.0),
            union_cylinder("blind-boss", -7.0, 8.0, 2.0, 3.5, 8.0),
            subtract_cylinder("seat", -7.0, 8.0, 1.2, 3.5, 6.5),
        ],
        false,
    );
    input.body.id = "top-case".into();
    let model = crate::layered::build_layered_case(&input).expect("Top Mount top-case");
    let solids = model.test_solids();
    assert_eq!(solids.len(), 1);
    check_solid(solids[0]);
    let mesh = shell_to_polygon_strict(&solids[0].boundaries()[0], 1e-3).unwrap();
    material(&mesh, [-7., 8., 4.5], false);
    material(&mesh, [-7., 8., 7.], true);
    material(&mesh, [-5.5, 8., 3.25], false);
    material(&mesh, [-5.5, 8., 4.5], true);
}

#[test]
fn preview_cone_clip_plane_fallback_matches_exact_trim_rejection() {
    let stock = || extrude("stock", exact_rect(0., 0., 40., 30.), 0., 8.);
    let cone = || subtract_cone("countersink", 12., 15., 1., 2., 6., 8.);
    // A plane slicing through the cone envelope must trim a conical face in
    // exact B-rep (brep3d/clip.rs); the faceted preview defers instead.
    let cut = ops_case(
        vec![
            stock(),
            cone(),
            clip_plane("cut", [12., 0., 0.], [1., 0., 0.]),
        ],
        false,
    );
    assert!(crate::layered::preview::build(&cut).unwrap().is_none());
    assert!(
        build_layered_case(&cut)
            .err()
            .unwrap()
            .contains("cannot trim conical surface")
    );
    // A plane that never touches the cone envelope keeps the fast path with
    // preview and exact in agreement.
    let kept = ops_case(
        vec![
            stock(),
            cone(),
            clip_plane("far", [-5., 0., 0.], [-1., 0., 0.]),
        ],
        false,
    );
    let preview = crate::layered::preview::build(&kept)
        .unwrap()
        .expect("far plane keeps the fast preview");
    let exact =
        crate::profile::mesh_profile(&crate::layered::build_layered_case(&kept).unwrap()).unwrap();
    let exact_volume =
        crate::profile::shell_signed_volume(mesh_buffer_triangles(&exact).into_iter());
    assert!(exact_volume > 0.);
    assert_preview_matches_exact(&preview, exact_volume);
}

#[test]
fn preview_step_rabbet_inner_hole_matches_exact() {
    // C-shaped outline whose inward offset pinches the notch shut, trapping a
    // void loop that the exact kernel treats as part of the rabbet cutter.
    let outline = exact_ring(&[
        (0., 0.),
        (40., 0.),
        (40., 18.),
        (16., 18.),
        (16., 22.),
        (40., 22.),
        (40., 40.),
        (0., 40.),
    ]);
    // Dumbbell corridor pinch splits the offset into two islands (multi-outer assign_holes path).
    let dumbbell = exact_ring(&[
        (0., 0.),
        (14., 0.),
        (14., 8.),
        (26., 8.),
        (26., 0.),
        (40., 0.),
        (40., 20.),
        (26., 20.),
        (26., 12.),
        (14., 12.),
        (14., 20.),
        (0., 20.),
    ]);
    type Case = (PreparedCaseIR, f64, &'static [([f64; 3], bool)]);
    let cases: [Case; 2] = [
        (
            ops_case(
                vec![
                    extrude("stock", outline.clone(), 0., 6.),
                    step_rabbet("lip", outline, 4., 6., 6.),
                ],
                false,
            ),
            6846.905106663363,
            &[([28., 20., 5.], false)],
        ),
        (
            ops_case(
                vec![
                    extrude("stock", dumbbell.clone(), 0., 6.),
                    step_rabbet("lip", dumbbell, 4., 6., 3.),
                ],
                false,
            ),
            2883.84,
            &[
                ([20., 10., 5.], false),
                ([7., 10., 5.], true),
                ([33., 10., 5.], true),
            ],
        ),
    ];
    for (input, expected_volume, probes) in cases {
        let preview = crate::layered::preview::build(&input)
            .unwrap()
            .expect("rabbet keeps the fast preview");
        let model = build_layered_case(&input).unwrap();
        let mesh = check_ops_model_volume(&model, expected_volume);
        for &(point, inside) in probes {
            material(&mesh, point, inside);
        }
        assert_preview_matches_exact(&preview, mesh.volume());
    }
}

pub(super) fn stadium_ring(cx: f64, cy: f64, length: f64, width: f64, rounded: bool) -> ExactRing {
    let radius = width / 2.0;
    if !rounded {
        return exact_rect(
            cx - length / 2.0,
            cy - radius,
            cx + length / 2.0,
            cy + radius,
        );
    }
    let half_straight = ((length - width) / 2.0).max(0.0);
    if half_straight <= 1e-6 {
        let p0 = Vec2 {
            x: cx,
            y: cy + radius,
        };
        let p1 = Vec2 {
            x: cx,
            y: cy - radius,
        };
        let center = Vec2 { x: cx, y: cy };
        return ExactRing {
            start: p0,
            segments: vec![
                RingSegment::Arc {
                    end: p1,
                    center,
                    ccw: true,
                },
                RingSegment::Arc {
                    end: p0,
                    center,
                    ccw: true,
                },
            ],
        };
    }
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

#[test]
fn legacy_prism_pocket_subtracts_square_and_stadium_channels_and_validates_blind_roof() {
    for (rounded, expected_area, expected_cylinders) in [
        (false, 20.0 * 3.2, 0usize),
        (true, 3.2 * 16.8 + 1.6 * 1.6 * std::f64::consts::PI, 2usize),
    ] {
        let mut input = tray_input();
        input.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
        input.regions[0].outer = rectangle(0., 0., 40., 24.);
        input.regions[0].cavities = vec![rectangle(2., 2., 36., 20.)];
        input.regions[0].mounts.clear();
        input.body.thickness = 2.0;
        input.body.wall_height = Some(4.0); // stock 0..6
        input.body.features = Some(vec![
            CaseFeature::SupportPrism {
                id: "magnet-rail-land:0".into(),
                points: rectangle(6., 2., 28., 8.),
                z: 2.0,
                height: 4.0,
            },
            CaseFeature::PrismPocket {
                id: "magnet-rail-lower:0".into(),
                ring: stadium_ring(20., 6., 20., 3.2, rounded),
                z: 3.9,
                height: 2.1,
            },
        ]);
        input
            .body
            .feature_semantics
            .insert("magnet-rail-lower:0".into(), FeatureSemantic::MagnetRail);

        // Floor (40*24*2 = 1920) + outer walls ((960 - 36*20)*4 = 960) +
        // rail land (28*8*4 = 896) = 3776 minus pocket 2.1*area.
        let expected_volume = 3776.0 - 2.1 * expected_area;
        let (model, step) = verify(
            &input,
            expected_volume,
            [[0., 0., 0.], [40., 24., 6.]],
            &[
                ([20., 6., 5.0], false),
                ([20., 6., 1.5], true),
                ([20., 3.5, 5.0], true),
            ],
            expected_cylinders,
            0,
        );
        assert!(!step.contains("B_SPLINE_SURFACE"));
        assert_eq!(model.test_solids().len(), 1);
    }

    // Blind MagnetRail and MagnetPocket enforce >= 1.0 mm roof/floor and containment,
    // while invalid PrismPocket coordinates fail validation cleanly.
    let mut bad_floor = tray_input();
    bad_floor.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
    bad_floor.regions[0].outer = rectangle(0., 0., 40., 24.);
    bad_floor.regions[0].mounts.clear();
    bad_floor.body.features = Some(vec![CaseFeature::PrismPocket {
        id: "magnet-rail-lower:thin".into(),
        ring: stadium_ring(20., 6., 20., 3.2, true),
        z: 0.5,
        height: 5.5,
    }]);
    bad_floor
        .body
        .feature_semantics
        .insert("magnet-rail-lower:thin".into(), FeatureSemantic::MagnetRail);
    assert_rejected_all(
        build_layered_case(&bad_floor),
        &["Blind seat 'magnet-rail-lower:thin'", "solid roof"],
        "bottom magnet rail must preserve 1.0 mm floor",
    );

    let mut bad_top_roof = plate();
    bad_top_roof.body.role = Some(boardstudio_contracts::BodyRole::TopCase);
    bad_top_roof.body.z = Some(2.0);
    bad_top_roof.body.thickness = 4.0; // 2..6
    bad_top_roof.regions[0].mounts.clear();
    bad_top_roof.body.features = Some(vec![round_seat(
        "magnet-pocket-upper:0",
        10.,
        8.,
        2.0,
        3.2,
        3.1,
    )]);
    bad_top_roof.body.feature_semantics.insert(
        "magnet-pocket-upper:0".into(),
        FeatureSemantic::MagnetPocket,
    );
    assert_rejected_all(
        build_layered_case(&bad_top_roof),
        &["Blind seat 'magnet-pocket-upper:0'", "solid roof"],
        "top magnet pocket must preserve 1.0 mm roof",
    );

    let mut out_of_stock = tray_input();
    out_of_stock.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
    out_of_stock.regions[0].outer = rectangle(0., 0., 40., 24.);
    out_of_stock.regions[0].mounts.clear();
    out_of_stock.body.features = Some(vec![CaseFeature::PrismPocket {
        id: "magnet-rail-lower:oob".into(),
        ring: stadium_ring(20., 6., 20., 3.2, false),
        z: 4.0,
        height: 3.0, // 4..7 exceeds 0..6
    }]);
    out_of_stock
        .body
        .feature_semantics
        .insert("magnet-rail-lower:oob".into(), FeatureSemantic::MagnetRail);
    assert_rejected_all(
        build_layered_case(&out_of_stock),
        &["Blind pocket 'magnet-rail-lower:oob'", "outside body stock"],
        "magnet rail extending above stock must fail containment",
    );

    let mut bad_coord = plate();
    bad_coord.body.features = Some(vec![CaseFeature::PrismPocket {
        id: "nan-pocket".into(),
        ring: ExactRing {
            start: Vec2 { x: f64::NAN, y: 0. },
            segments: vec![
                RingSegment::Line {
                    end: Vec2 { x: 4., y: 0. },
                },
                RingSegment::Line {
                    end: Vec2 { x: 4., y: 4. },
                },
                RingSegment::Line {
                    end: Vec2 { x: 0., y: 0. },
                },
            ],
        },
        z: 1.0,
        height: 2.0,
    }]);
    assert!(build_layered_case(&bad_coord).is_err());

    // Disjoint multi-region BodyOp containment + reflected rounded stadium manifold build.
    let mut disjoint_short_oob = ops_case(
        vec![
            extrude("tall", exact_rect(0., 0., 40., 40.), 0., 10.),
            extrude("short", exact_rect(60., 0., 100., 40.), 0., 4.),
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:disjoint-oob".into(),
                ring: stadium_ring(80., 20., 20., 3.2, false),
                z_min: 2.0,
                z_max: 5.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
        true,
    );
    disjoint_short_oob.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
    assert!(
        build_layered_case(&disjoint_short_oob)
            .err()
            .unwrap()
            .contains("outside body stock")
    );

    let mut reflected_stadium_body = ops_case(
        vec![
            extrude("stock", exact_rect(-50., 0., -10., 24.), 0., 6.),
            BodyOp::SubtractPrism {
                id: "magnet-rail-lower:reflected".into(),
                ring: stadium_ring(-30., 6., 20., 3.2, true),
                z_min: 3.9,
                z_max: 6.0,
                semantic: Some(FeatureSemantic::MagnetRail),
            },
        ],
        false,
    );
    reflected_stadium_body.body.role = Some(boardstudio_contracts::BodyRole::BottomCase);
    let model = build_layered_case(&reflected_stadium_body).unwrap();
    let expected_area = 3.2 * 16.8 + 1.6 * 1.6 * std::f64::consts::PI;
    check_ops_model_volume(&model, 40.0 * 24.0 * 6.0 - 2.1 * expected_area);
}
