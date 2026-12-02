use crate::test_support::{
    bounds_of, clip_plane, cross_bore, exact_rect, exact_rounded_rect, extrude, extrude_holed,
    ops_case, rectangle as rect_poly, step_rabbet, subtract_cone, subtract_cylinder,
    subtract_prism, union_cylinder,
};
use crate::{ProfileInput, ProfileKind, ProfileRegion, build_profile, export_step};
use boardstudio_contracts::{
    ExportMeshOptions, MAX_COORDINATE_MM, Pose3, StlVerificationReport, Vec2, Vec3,
};
use std::collections::{BTreeMap, BTreeSet};
use step_p21::ast::{EntityInstance, Exchange, Name, Parameter, Record};

pub(crate) struct StepRecords(BTreeMap<u64, Vec<Record>>);

impl StepRecords {
    pub(crate) fn parse(text: &str) -> Self {
        let exchange: Exchange = text.parse().expect("valid independent Part 21 parse");
        Self(
            exchange
                .data
                .into_iter()
                .flat_map(|section| section.entities)
                .map(|entity| match entity {
                    EntityInstance::Simple { id, record } => (id, vec![record]),
                    EntityInstance::Complex { id, subsuper } => (id, subsuper.0),
                })
                .collect(),
        )
    }

    pub(crate) fn named<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Iterator<Item = (u64, &'a [Parameter])> {
        self.0.iter().filter_map(move |(&id, records)| {
            records
                .iter()
                .find(|record| record.name.as_str() == name)
                .map(|record| (id, list(&record.parameter)))
        })
    }

    pub(crate) fn args(&self, id: u64, name: &str) -> &[Parameter] {
        let record = self.0[&id]
            .iter()
            .find(|record| record.name.as_str() == name)
            .unwrap_or_else(|| panic!("required {name} at #{id}"));
        list(&record.parameter)
    }

    pub(crate) fn xyz(&self, id: u64, name: &str) -> [f64; 3] {
        let coordinates = list(&self.args(id, name)[1]);
        assert_eq!(coordinates.len(), 3);
        std::array::from_fn(|axis| num(&coordinates[axis]))
    }
}

pub(crate) fn list(p: &Parameter) -> &[Parameter] {
    match p {
        Parameter::List(p) => p,
        _ => panic!("expected Part 21 list"),
    }
}

pub(crate) fn id(p: &Parameter) -> u64 {
    match p {
        Parameter::Ref(Name::Entity(id)) => *id,
        _ => panic!("expected Part 21 reference"),
    }
}

pub(crate) fn num(p: &Parameter) -> f64 {
    match p {
        Parameter::Real(v) => *v,
        Parameter::Integer(v) => *v as f64,
        _ => panic!("expected Part 21 number"),
    }
}

pub(crate) fn step_text(model: &crate::ExactModel) -> String {
    String::from_utf8(export_step(model).expect("exact STEP export")).unwrap()
}

pub(crate) fn assert_step_round_trip(
    text: &str,
    bounds: [[f64; 3]; 2],
    faces: usize,
) -> crate::ImportedStep {
    let imported = crate::import_step(text.as_bytes().to_vec()).expect("generated STEP round-trip");
    assert_eq!(imported.solid_count(), 1);
    assert_eq!(imported.occurrence_count(), 1);
    assert_eq!(imported.source_faces().len(), faces);
    assert_eq!(imported.face_occurrences().len(), faces);
    assert_eq!(
        imported
            .triangle_faces()
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        faces,
    );
    assert!(imported.accuracy().bounds_from_source_geometry);
    for (actual, expected) in imported
        .bounds()
        .into_iter()
        .flatten()
        .zip(bounds.into_iter().flatten())
    {
        assert!(
            (actual - expected).abs() < 1.0e-6,
            "bound {actual} != {expected}"
        );
    }
    imported
}

#[test]
fn step_holed_caps_label_only_the_exterior_as_outer() {
    let model = crate::build_case(&crate::test_support::plate()).unwrap();
    let text = step_text(&model);
    let records = StepRecords::parse(&text);
    assert_eq!(
        records.named("ADVANCED_BREP_SHAPE_REPRESENTATION").count(),
        1
    );
    let caps = records
        .named("ADVANCED_FACE")
        .filter(|(_, face)| list(&face[1]).len() == 2)
        .filter(|(_, face)| {
            records
                .named("PLANE")
                .any(|(plane, _)| plane == id(&face[2]))
        });
    let mut cap_count = 0;
    for (_, face) in caps {
        let bounds = list(&face[1]);
        let outer = records.args(id(&bounds[0]), "FACE_OUTER_BOUND");
        let inner = records.args(id(&bounds[1]), "FACE_BOUND");
        assert_eq!(list(&records.args(id(&outer[1]), "EDGE_LOOP")[1]).len(), 4);
        assert_eq!(list(&records.args(id(&inner[1]), "EDGE_LOOP")[1]).len(), 2);
        cap_count += 1;
    }
    assert_eq!(cap_count, 2);
    assert_step_round_trip(&text, [[0., 0., 0.], [20., 16., 4.]], 7);
}

fn rectangle(x: f64, y: f64, width: f64, height: f64) -> ProfileRegion {
    ProfileRegion {
        outer: rect_poly(x, y, width, height),
        holes: vec![],
    }
}

fn plate_profile(base_z: f64, thickness: f64, regions: Vec<ProfileRegion>) -> crate::ExactModel {
    build_profile(ProfileInput {
        kind: ProfileKind::Plate,
        base_z,
        thickness,
        wall_height: 0.0,
        regions,
    })
    .unwrap()
}

fn quarter_turn_pose() -> Pose3 {
    Pose3 {
        x_axis: Pose3::IDENTITY.y_axis,
        y_axis: Vec3 {
            x: -1.,
            y: 0.,
            z: 0.,
        },
        ..Pose3::translation(40., -13., 7.)
    }
}

#[test]
fn posed_mesh_and_stl_share_world_geometry_and_keep_stl_watertight() {
    let (sin, cos) = 6_f64.to_radians().sin_cos();
    let pose = Pose3 {
        y_axis: Vec3 {
            x: -cos,
            y: 0.,
            z: sin,
        },
        z_axis: Vec3 {
            x: sin,
            y: 0.,
            z: cos,
        },
        ..quarter_turn_pose()
    };
    let model = plate_profile(0., 2., vec![rectangle(0., 0., 8., 5.)]);
    let options = ExportMeshOptions::default();
    let (_, local_stl) = crate::export_stl_with_report(&model, options).unwrap();
    let model = model.with_pose(pose);
    // A quarter turn about Z after tilting about local X. Extrema come from box corners.
    let world = [
        [40. - cos * 5., -13., 7.],
        [40. + sin * 2., -5., 7. + sin * 5. + cos * 2.],
    ];
    let quantized = world.map(|point| point.map(|coordinate| f64::from(coordinate as f32)));
    let preview = crate::mesh_profile(&model).unwrap();
    let analysis = crate::mesh_profile_for_analysis(&model, None).unwrap();
    assert_eq!(analysis.bounds, world);
    assert!(analysis.mesh_closed_oriented);
    assert_eq!(preview, analysis.mesh);
    assert_eq!(
        bounds_of(
            preview
                .positions
                .as_chunks::<3>()
                .0
                .iter()
                .map(|point| point.map(f64::from))
        ),
        quantized,
    );

    let (bytes, stl) = crate::export_stl_with_report(&model, options).unwrap();
    assert!(stl.watertight_f32 && stl.manifold_f32);
    assert_eq!(stl.triangles, local_stl.triangles);
    assert!((stl.volume_cm3 - local_stl.volume_cm3).abs() * 1000. < 1e-2);
    assert_eq!(stl.bounds_mm, quantized);
    let vertices = bytes[84..].as_chunks::<50>().0.iter().flat_map(|facet| {
        facet[12..48].as_chunks::<12>().0.iter().map(|vertex| {
            [0, 4, 8].map(|offset| {
                f64::from(f32::from_le_bytes(
                    vertex[offset..offset + 4].try_into().unwrap(),
                ))
            })
        })
    });
    assert_eq!(bounds_of(vertices), quantized);

    // Posed generated analysis meshes qualify cleanly as Bounded in body-local space.
    let qualified = crate::qualification::prepare_generated_analysis(&model, None).unwrap();
    assert!(
        matches!(
            qualified.source_qualification(),
            boardstudio_contracts::qualification::SourceQualification::Bounded { .. }
        ),
        "expected Bounded qualification for posed body, got {:?}",
        qualified.source_qualification()
    );
}

#[test]
fn invalid_poses_are_rejected_by_preview_analysis_stl_and_step() {
    let scale = Vec3 {
        x: 2.,
        y: 0.,
        z: 0.,
    };
    let skew = Vec3 {
        x: 1.,
        y: 0.,
        z: 0.,
    };
    let reflection = Vec3 {
        x: 0.,
        y: 0.,
        z: -1.,
    };
    let nonfinite = Vec3 {
        x: f64::NAN,
        y: 0.,
        z: 0.,
    };
    let identity = Pose3::IDENTITY;
    let cases = [
        (
            Pose3 {
                x_axis: scale,
                ..identity
            },
            "unit",
        ),
        (
            Pose3 {
                y_axis: skew,
                ..identity
            },
            "orthogonal",
        ),
        (
            Pose3 {
                z_axis: reflection,
                ..identity
            },
            "right-handed",
        ),
        (
            Pose3 {
                x_axis: nonfinite,
                ..identity
            },
            "finite",
        ),
        (Pose3::translation(0., f64::INFINITY, 0.), "origin"),
        (Pose3::translation(MAX_COORDINATE_MM + 1., 0., 0.), "origin"),
    ];
    for (pose, expected) in cases {
        let model = plate_profile(0., 2., vec![rectangle(0., 0., 8., 5.)]).with_pose(pose);
        for error in [
            crate::mesh_profile(&model).unwrap_err(),
            crate::mesh_profile_for_analysis(&model, None).unwrap_err(),
            crate::export_stl(&model, ExportMeshOptions::default()).unwrap_err(),
            export_step(&model).unwrap_err(),
        ] {
            assert!(error.contains(expected), "{error}");
        }
    }
}

#[test]
fn step_assembly_round_trips_local_breps_at_their_exact_world_placements() {
    let build = || plate_profile(0., 2., vec![rectangle(0., 0., 8., 5.)]);
    let fixed = build();
    let placed = build().with_pose(quarter_turn_pose());
    let bodies = [
        crate::StepBody {
            id: "fixed",
            name: "Fixed",
            model: &fixed,
        },
        crate::StepBody {
            id: "placed",
            name: "Placed",
            model: &placed,
        },
    ];
    for (bodies, world) in [
        (&bodies[..], [[0., -13., 0.], [40., 5., 9.]]),
        (&bodies[1..], [[35., -13., 7.], [40., -5., 9.]]),
    ] {
        let bytes = crate::export_step_bodies(bodies).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        let records = StepRecords::parse(text);
        let (_, assembly) = records.named("SHAPE_REPRESENTATION").next().unwrap();
        let assembly_items = list(&assembly[1]);
        assert_eq!(assembly_items.len(), bodies.len() + 1);
        assert_eq!(
            records.named("NEXT_ASSEMBLY_USAGE_OCCURRENCE").count(),
            bodies.len()
        );
        assert_eq!(
            records.named("ITEM_DEFINED_TRANSFORMATION").count(),
            bodies.len()
        );
        for (relation, args) in records.named("REPRESENTATION_RELATIONSHIP") {
            let child = records.args(id(&args[2]), "ADVANCED_BREP_SHAPE_REPRESENTATION");
            assert_eq!(records.args(id(&args[3]), "SHAPE_REPRESENTATION"), assembly);
            assert_ne!(id(&child[2]), id(&assembly[2]));
            let transform =
                records.args(relation, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION");
            let frames = records.args(id(&transform[0]), "ITEM_DEFINED_TRANSFORMATION");
            assert!(list(&child[1]).contains(&frames[2]));
            assert!(assembly_items[1..].contains(&frames[3]));
        }
        let child_solids = crate::step_accuracy::inspect(&assembly_child_geometry(text)).unwrap();
        assert!(
            child_solids
                .iter()
                .all(|solid| solid.bounds == [[0.; 3], [8., 5., 2.]])
        );
        let imported = crate::import_step(bytes).unwrap();
        assert!(imported.accuracy().bounds_from_source_geometry);
        assert_eq!(imported.bounds(), world);
        assert_eq!(imported.solid_count(), bodies.len());
        assert_eq!(imported.occurrence_count(), bodies.len());
        assert_eq!(imported.source_faces().len(), 6 * bodies.len());
        assert_eq!(imported.face_occurrences().len(), 6 * bodies.len());
    }
}

// The independent direct-solid oracle measures the actual child records in isolation.
// Assembly placement is authenticated separately by importing the original STEP.
fn assembly_child_geometry(text: &str) -> String {
    let records = StepRecords::parse(text);
    let mut removed: BTreeSet<_> = [
        "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION",
        "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION",
        "ITEM_DEFINED_TRANSFORMATION",
        "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
    ]
    .into_iter()
    .flat_map(|name| records.named(name).map(|(entity, _)| entity))
    .collect();
    for (shape, args) in records.named("PRODUCT_DEFINITION_SHAPE") {
        if removed.contains(&id(&args[2])) {
            removed.insert(shape);
        }
    }
    for (assembly_rep, _) in records.named("SHAPE_REPRESENTATION") {
        let (sdr, args) = records
            .named("SHAPE_DEFINITION_REPRESENTATION")
            .find(|(_, args)| id(&args[1]) == assembly_rep)
            .unwrap();
        let shape = id(&args[0]);
        let definition = id(&records.args(shape, "PRODUCT_DEFINITION_SHAPE")[2]);
        let formation = id(&records.args(definition, "PRODUCT_DEFINITION")[2]);
        let product = id(&records.args(formation, "PRODUCT_DEFINITION_FORMATION")[2]);
        removed.extend([assembly_rep, sdr, shape, definition, formation, product]);
    }
    text.split_inclusive('\n')
        .filter(|line| {
            !line
                .strip_prefix('#')
                .and_then(|line| line.split_once(" = "))
                .and_then(|(id, _)| id.parse::<u64>().ok())
                .is_some_and(|id| removed.contains(&id))
        })
        .collect()
}

#[test]
fn exact_step_exports_one_mm_solid() {
    let model = plate_profile(4.0, 2.0, vec![rectangle(3.0, -5.0, 20.0, 10.0)]);
    let text = step_text(&model);
    assert_eq!(text, step_text(&model), "AP214 output is deterministic");
    assert!(text.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN'))"));
    assert_eq!(
        StepRecords::parse(&text)
            .named("MANIFOLD_SOLID_BREP")
            .count(),
        1
    );
    assert!(text.contains("SI_UNIT(.MILLI.,.METRE.)"));
}

#[test]
fn named_step_keeps_body_identity_and_all_disconnected_solids() {
    use crate::{StepBody, export_step_bodies};
    let build = |regions| plate_profile(4.0, 2.0, regions);
    let first = build(vec![rectangle(3.0, -5.0, 20.0, 10.0)]);
    let second = build(vec![
        rectangle(40.0, 0.0, 4.0, 3.0),
        rectangle(50.0, 0.0, 4.0, 3.0),
    ]);
    let bytes = export_step_bodies(&[
        StepBody {
            id: "first",
            name: "Plate's first body",
            model: &first,
        },
        StepBody {
            id: "second",
            name: "two islands",
            model: &second,
        },
    ])
    .expect("named exact bodies export successfully");
    let text = std::str::from_utf8(&bytes).unwrap();
    let records = StepRecords::parse(text);
    let products: Vec<_> = records
        .named("PRODUCT")
        .map(|(_, p)| (&p[0], &p[1]))
        .collect();
    assert_eq!(
        products,
        [
            ("assembly", "BoardStudio Assembly"),
            ("first", "Plate's first body"),
            ("second", "two islands")
        ]
        .map(|(id, name)| (Parameter::String(id.into()), Parameter::String(name.into())))
        .iter()
        .map(|(id, name)| (id, name))
        .collect::<Vec<_>>()
    );
    assert_eq!(records.named("MANIFOLD_SOLID_BREP").count(), 3);
    let child_geometry = assembly_child_geometry(text);
    assert_eq!(
        crate::step_accuracy::product_solid_counts(&child_geometry).unwrap(),
        vec![
            ("first".into(), "Plate's first body".into(), 1),
            ("second".into(), "two islands".into(), 2),
        ]
    );
    let solids = crate::step_accuracy::inspect(&child_geometry).unwrap();
    assert_eq!(
        solids.iter().map(|s| s.volume).collect::<Vec<_>>(),
        vec![400.0, 24.0, 24.0]
    );
    assert_eq!(solids[1].bounds, [[40.0, 0.0, 4.0], [44.0, 3.0, 6.0]]);
    assert_eq!(solids[2].bounds, [[50.0, 0.0, 4.0], [54.0, 3.0, 6.0]]);
}

#[test]
fn raw_step_measures_exact_hole_material_bounds_and_closed_topology() {
    let mut region = rectangle(3.0, -5.0, 20.0, 10.0);
    region.holes.push(rectangle(8.0, -3.0, 4.0, 5.0).outer);
    let model = plate_profile(4.0, 2.0, vec![region]);
    let step = step_text(&model);
    let solids =
        crate::step_accuracy::inspect(&step).expect("independent planar B-rep measurement");
    assert_eq!(solids.len(), 1);
    let solid = &solids[0];
    // Analytic: (20*10 - 4*5)*2 = 360 mm3.
    assert!((solid.volume - 360.0).abs() < 0.1);
    assert_eq!(solid.bounds, [[3.0, -5.0, 4.0], [23.0, 5.0, 6.0]]);
    assert_eq!((solid.vertices, solid.edges, solid.faces), (16, 24, 10));
    assert!(solid.contains([4.0, -4.0, 5.0]));
    assert!(
        !solid.contains([10.0, 0.0, 5.0]),
        "through-hole contains no material"
    );
    assert!(
        !solid.contains([4.0, -4.0, 7.0]),
        "no material above the exact top face"
    );
}

fn control_step() -> String {
    let outer = [
        (10.0, 0.0),
        (30.0, 0.0),
        (30.0, 30.0),
        (0.0, 30.0),
        (0.0, 10.0),
        (10.0, 10.0),
    ]
    .map(|(x, y)| Vec2 { x, y })
    .into();
    let model = plate_profile(
        0.0,
        2.0,
        vec![ProfileRegion {
            outer,
            holes: vec![rectangle(15.0, 15.0, 5.0, 5.0).outer],
        }],
    );
    step_text(&model)
}

fn expected(id: &str) -> serde_json::Value {
    let all: serde_json::Value =
        serde_json::from_str(include_str!("../../test/fixtures/step-expectations.json")).unwrap();
    all["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == id)
        .unwrap()
        .clone()
}

#[test]
fn deleted_corner_and_cutout_keep_existing_independent_acceptance() {
    let solids = crate::step_accuracy::inspect(&control_step()).unwrap();
    let want = expected("deleted-corner-and-cutout");
    let amount = &want["expect"]["volume"];
    assert!(
        (solids[0].volume - amount["value"].as_f64().unwrap()).abs()
            <= amount["tolerance"].as_f64().unwrap()
    );
    assert_eq!(solids[0].bounds, [[0.0, 0.0, 0.0], [30.0, 30.0, 2.0]]);
    assert!(
        !solids[0].contains([5.0, 5.0, 1.0]),
        "deleted corner stays absent"
    );
    assert!(
        !solids[0].contains([17.0, 17.0, 1.0]),
        "authored cutout stays absent"
    );
    assert!(solids[0].contains([25.0, 5.0, 1.0]));
}

#[test]
fn prepared_holed_plate_keeps_the_kernel_acceptance_reference() {
    let mut region = rectangle(-0.5, -0.5, 21.0, 21.0);
    region.holes.push(rectangle(5.5, 5.5, 9.0, 9.0).outer);
    let model = plate_profile(0.0, 2.0, vec![region]);
    let bytes = export_step(&model).unwrap();
    let solids = crate::step_accuracy::inspect(std::str::from_utf8(&bytes).unwrap()).unwrap();
    let want = expected("holed-plate-export");
    let amount = &want["expect"]["volume"];
    assert_eq!(solids.len(), 1);
    assert!(
        (solids[0].volume - amount["value"].as_f64().unwrap()).abs()
            <= amount["tolerance"].as_f64().unwrap()
    );
    assert_eq!(solids[0].bounds, [[-0.5, -0.5, 0.0], [20.5, 20.5, 2.0]]);
    assert!(!solids[0].contains([10.0, 10.0, 1.0]));
    assert!(solids[0].contains([0.0, 0.0, 1.0]));
}

#[test]
fn offset_products_keep_existing_compound_volume_and_placements() {
    use crate::{StepBody, export_step_bodies};
    let model = |z| plate_profile(z, 2.0, vec![rectangle(0.0, 0.0, 20.0, 20.0)]);
    let lower = model(0.0);
    let upper = model(8.0);
    let bytes = export_step_bodies(&[
        StepBody {
            id: "plate-0",
            name: "lower",
            model: &lower,
        },
        StepBody {
            id: "plate-1",
            name: "upper",
            model: &upper,
        },
    ])
    .unwrap();
    let child_geometry = assembly_child_geometry(std::str::from_utf8(&bytes).unwrap());
    let solids = crate::step_accuracy::inspect(&child_geometry).unwrap();
    let want = expected("compound-two-offset-plates");
    let amount = &want["expect"]["volume"];
    assert_eq!(
        solids.len(),
        want["baseline"]["solids"].as_u64().unwrap() as usize
    );
    assert!(
        (solids.iter().map(|s| s.volume).sum::<f64>() - amount["value"].as_f64().unwrap()).abs()
            <= amount["tolerance"].as_f64().unwrap()
    );
    assert_eq!(solids[0].bounds, [[0.0; 3], [20.0, 20.0, 2.0]]);
    assert_eq!(solids[1].bounds, [[0.0, 0.0, 8.0], [20.0, 20.0, 10.0]]);
    assert!(
        !solids.iter().any(|s| s.contains([10.0, 10.0, 5.0])),
        "placement gap remains empty"
    );
}

fn map_points(step: &str, transform: impl Fn([f64; 3]) -> [f64; 3]) -> String {
    const OPEN: &str = "CARTESIAN_POINT(";
    let mut changed = 0;
    let result = step
        .lines()
        .map(|line| {
            let Some(args) = line.find(OPEN).map(|i| i + OPEN.len()) else {
                return line.to_owned();
            };
            let start = line[args..].find('(').unwrap() + args + 1;
            let end = line[start..].find(')').unwrap() + start;
            let coordinates = line[start..end]
                .split(',')
                .map(|s| s.trim().parse::<f64>().unwrap())
                .collect::<Vec<_>>();
            if coordinates.len() != 3 {
                return line.to_owned();
            }
            changed += 1;
            let [x, y, z] = transform(coordinates.try_into().unwrap());
            format!(
                "{}{x:.17E},{y:.17E},{z:.17E}{}",
                &line[..start],
                &line[end..]
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert!(changed > 0, "control must actually rewrite geometry");
    result
}

#[test]
fn empty_body_geometry_is_refused_without_silently_dropping_identity() {
    use crate::{ExactModel, StepBody, export_step_bodies};
    let empty = ExactModel::empty();
    assert!(export_step(&empty).is_err());
    assert!(export_step_bodies(&[]).is_err());
    assert!(
        export_step_bodies(&[StepBody {
            id: "empty",
            name: "empty body",
            model: &empty
        }])
        .is_err()
    );
}

#[test]
fn caller_identity_is_encoded_as_part21_strings() {
    use crate::{StepBody, export_step_bodies};
    let model = plate_profile(0.0, 2.0, vec![rectangle(0.0, 0.0, 2.0, 1.0)]);
    let bytes = export_step_bodies(&[StepBody {
        id: "plate's",
        name: "Ω\\name\n",
        model: &model,
    }])
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.contains(r"PRODUCT('plate''s', '\X4\000003A9\X0\\\name\X\0A'"));
    assert!(text.parse::<Exchange>().is_ok());
}

fn ring(value: &serde_json::Value) -> Vec<Vec2> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|point| Vec2 {
            x: point[0].as_f64().unwrap(),
            y: point[1].as_f64().unwrap(),
        })
        .collect()
}

#[test]
fn current_profiles_export_all_concavity_holes_and_separate_regions() {
    let concave: serde_json::Value = serde_json::from_str(include_str!(
        "../tests/fixtures/profile-topology/rotated-concave.json"
    ))
    .unwrap();
    let holes: serde_json::Value = serde_json::from_str(include_str!(
        "../tests/fixtures/profile-topology/multi-hole-region.json"
    ))
    .unwrap();
    let split: serde_json::Value = serde_json::from_str(include_str!(
        "../tests/fixtures/profile-topology/split-regions.json"
    ))
    .unwrap();
    let cases = [
        (
            ProfileKind::Tray,
            vec![ProfileRegion {
                outer: ring(&concave["outer"]),
                holes: vec![],
            }],
            vec![81000.0],
        ),
        (
            ProfileKind::Plate,
            vec![ProfileRegion {
                outer: ring(&holes["outer"]),
                holes: holes["holes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(ring)
                    .collect(),
            }],
            vec![19280.0],
        ),
        (
            ProfileKind::Lid,
            split["islands"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| ProfileRegion {
                    outer: ring(r),
                    holes: vec![],
                })
                .collect(),
            vec![35000.0, 35000.0],
        ),
    ];
    for (kind, mut regions, expected_volumes) in cases {
        for region in &mut regions {
            region.outer.reverse();
            for hole in &mut region.holes {
                hole.reverse();
            }
        }
        let model = build_profile(ProfileInput {
            kind,
            base_z: 4.0,
            thickness: 2.0,
            wall_height: 3.0,
            regions,
        })
        .unwrap();
        let bytes = export_step(&model).unwrap();
        let solids = crate::step_accuracy::inspect(std::str::from_utf8(&bytes).unwrap()).unwrap();
        assert_eq!(solids.len(), expected_volumes.len());
        for (solid, expected) in solids.iter().zip(expected_volumes) {
            assert!(
                (solid.volume - expected).abs() <= 0.1,
                "{} != {expected}",
                solid.volume
            );
        }
        if kind == ProfileKind::Plate {
            assert_eq!(
                solids[0].faces, 146,
                "all35 through-holes retain their side faces"
            );
            assert!(!solids[0].contains([15.0, 15.0, 5.0]));
        }
    }
}

fn edit_record(step: &str, entity: u64, from: &str, to: &str) -> String {
    let prefix = format!("#{entity} = ");
    let record = step.lines().find(|line| line.starts_with(&prefix)).unwrap();
    assert!(record.contains(from), "control must edit {record}");
    step.replacen(record, &record.replacen(from, to, 1), 1)
}

fn replace_record(step: &str, entity: u64, contents: &str) -> String {
    let prefix = format!("#{entity} = ");
    let old = step
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap();
    assert_ne!(old, contents);
    edit_record(step, entity, old, contents)
}

#[test]
fn original_standoff_keeps_authored_96_gon_drill_and_existing_tolerances() {
    use crate::{StepBody, export_step_bodies};
    let polygon = |radius: f64| -> Vec<Vec2> {
        (0..96)
            .map(|index| {
                let angle = index as f64 / 96.0 * std::f64::consts::TAU;
                Vec2 {
                    x: radius * angle.cos(),
                    y: radius * angle.sin(),
                }
            })
            .collect()
    };
    let model = |drill| {
        plate_profile(
            0.0,
            3.0,
            vec![ProfileRegion {
                outer: polygon(3.0),
                holes: vec![polygon(drill)],
            }],
        )
    };
    let correct = model(1.4);
    let bytes = export_step_bodies(&[StepBody {
        id: "module-standoff/module-1/mh1",
        name: "PCB standoff",
        model: &correct,
    }])
    .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    let solids = crate::step_accuracy::inspect(text).unwrap();
    let want = expected("module-standoff-annulus");
    assert_eq!(
        solids.len(),
        want["expect"]["solids"].as_u64().unwrap() as usize
    );
    let amount = &want["expect"]["volume"];
    assert!(
        (solids[0].volume - amount["value"].as_f64().unwrap()).abs()
            <= amount["tolerance"].as_f64().unwrap()
    );
    assert!((solids[0].volume - want["baseline"]["volume"].as_f64().unwrap()).abs() <= 0.1);
    let bounds = &want["expect"]["bounds"];
    for (i, key) in ["min", "max"].into_iter().enumerate() {
        for axis in 0..3 {
            assert!(
                (solids[0].bounds[i][axis] - bounds[key][axis].as_f64().unwrap()).abs()
                    <= bounds["tolerance"].as_f64().unwrap()
            );
        }
    }
    assert_eq!(
        solids[0].faces, 194,
        "all96 outer and96 inner planar sides survive"
    );
    assert!(!solids[0].contains([0.0, 0.0, 1.5]));
    assert!(solids[0].contains([2.0, 0.0, 1.5]));
    assert!(!text.contains("B_SPLINE_CURVE(") && !text.contains("CIRCLE("));
    assert_eq!(
        crate::step_accuracy::product_solid_counts(text).unwrap(),
        vec![(
            "module-standoff/module-1/mh1".into(),
            "PCB standoff".into(),
            1
        )]
    );
    let edited = export_step(&model(1.3)).unwrap();
    let edited = crate::step_accuracy::inspect(std::str::from_utf8(&edited).unwrap()).unwrap();
    assert!(
        (edited[0].volume - amount["value"].as_f64().unwrap()).abs()
            > amount["tolerance"].as_f64().unwrap(),
        "a valid but wrong authored drill cannot reuse the original geometry"
    );
}

#[test]
fn original_holed_and_large_plate_manifests_keep_all_authored_holes() {
    use crate::{StepBody, export_step_bodies};
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../test/fixtures/manifest.json")).unwrap();
    let followup: serde_json::Value =
        serde_json::from_str(include_str!("../../test/fixtures/followup-manifest.json")).unwrap();
    for (id, input, expected_holes) in [
        (
            "holed-plate",
            include_str!("../../test/fixtures/holed-plate.json"),
            24,
        ),
        (
            "large-plate",
            include_str!("../../test/fixtures/large-plate.json"),
            96,
        ),
    ] {
        let input: serde_json::Value = serde_json::from_str(input).unwrap();
        let bodies = input["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 1);
        let body = &bodies[0]["body"];
        assert_eq!(body["kind"], "plate");
        assert_eq!(body["clearance"].as_f64().unwrap(), 0.0);
        let contours = bodies[0]["contours"].as_array().unwrap();
        let points = |contour: &serde_json::Value| -> Vec<Vec2> {
            contour["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| Vec2 {
                    x: p["x"].as_f64().unwrap(),
                    y: p["y"].as_f64().unwrap(),
                })
                .collect()
        };
        let outers: Vec<_> = contours.iter().filter(|c| c["hole"] == false).collect();
        assert_eq!(outers.len(), 1);
        let holes: Vec<_> = contours
            .iter()
            .filter(|c| c["hole"] == true)
            .map(points)
            .collect();
        assert_eq!(holes.len(), expected_holes);
        let model = plate_profile(
            0.0,
            body["thickness"].as_f64().unwrap(),
            vec![ProfileRegion {
                outer: points(outers[0]),
                holes,
            }],
        );
        let bytes = export_step_bodies(&[StepBody {
            id: body["id"].as_str().unwrap(),
            name: body["name"].as_str().unwrap(),
            model: &model,
        }])
        .unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        let solids = crate::step_accuracy::inspect(text).unwrap();
        let want = manifest["fixtures"]
            .as_array()
            .unwrap()
            .iter()
            .chain(followup["fixtures"].as_array().unwrap())
            .find(|f| f["id"] == id)
            .unwrap();
        assert_eq!(
            solids.len(),
            want["expectedSolids"].as_u64().unwrap() as usize
        );
        assert!((solids[0].volume - want["expectedVolume"].as_f64().unwrap()).abs() <= 0.1);
        for bound in 0..2 {
            for axis in 0..3 {
                assert!(
                    (solids[0].bounds[bound][axis]
                        - want["expectedBounds"][bound][axis].as_f64().unwrap())
                    .abs()
                        <= 0.01
                );
            }
        }
        assert_eq!(solids[0].faces, 6 + expected_holes * 4);
        for contour in contours.iter().filter(|c| c["hole"] == true) {
            let points = points(contour);
            let center = points.iter().fold([0.0, 0.0], |a, p| {
                [
                    a[0] + p.x / points.len() as f64,
                    a[1] + p.y / points.len() as f64,
                ]
            });
            assert!(!solids[0].contains([center[0], center[1], 1.0]));
        }
        assert!(solids[0].contains([1.0, 1.0, 1.0]));
        assert_eq!(
            crate::step_accuracy::product_solid_counts(text).unwrap(),
            vec![(
                body["id"].as_str().unwrap().into(),
                body["name"].as_str().unwrap().into(),
                1
            )]
        );
    }
}

// Source-derived complete trim expectations replace the rejected general prism WIP.
mod fixture_exports;

#[test]
fn body_ops_exact_ring_and_posed_assembly_roundtrip() {
    let outer = exact_rounded_rect(0.0, 0.0, 40.0, 20.0, 4.0);
    let cavity = exact_rounded_rect(3.0, 3.0, 37.0, 17.0, 2.0);
    let mut base_ir = ops_case(
        vec![
            extrude("shell", outer.clone(), 0.0, 10.0),
            subtract_prism("cavity", cavity, 3.0, 10.0),
            union_cylinder("boss", 20.0, 10.0, 3.0, 3.0, 8.0),
            subtract_cylinder("bore", 20.0, 10.0, 1.2, 3.0, 8.0),
            step_rabbet("lip", outer, 8.5, 10.0, 1.2),
        ],
        false,
    );
    base_ir.body.id = "bottom-ops".into();
    base_ir.body.name = "Bottom Ops".into();
    base_ir.body.thickness = 10.0;

    // Tilted flush weight (6 deg around X, translated to (10, 5, -2)).
    let angle = 6.0_f64.to_radians();
    let (s, c) = angle.sin_cos();
    let mut weight_ir = ops_case(
        vec![extrude(
            "weight",
            exact_rect(0.0, 0.0, 20.0, 10.0),
            0.0,
            2.0,
        )],
        false,
    );
    weight_ir.body.id = "weight-ops".into();
    weight_ir.body.name = "Weight".into();
    weight_ir.body.thickness = 2.0;
    weight_ir.body.pose = Pose3 {
        origin: Vec3 {
            x: 10.0,
            y: 5.0,
            z: -2.0,
        },
        x_axis: Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        y_axis: Vec3 { x: 0.0, y: c, z: s },
        z_axis: Vec3 {
            x: 0.0,
            y: -s,
            z: c,
        },
    };

    let bottom_model = crate::build_case(&base_ir).expect("build bottom ops");
    let weight_model = crate::build_case(&weight_ir).expect("build weight ops");

    // Watertight STL verification on both models.
    let (_, bottom_stl) =
        crate::export_stl_with_report(&bottom_model, ExportMeshOptions::default())
            .expect("bottom STL");
    assert!(bottom_stl.watertight_f32 && bottom_stl.manifold_f32);
    let (_, weight_stl) =
        crate::export_stl_with_report(&weight_model, ExportMeshOptions::default())
            .expect("weight STL");
    assert!(weight_stl.watertight_f32 && weight_stl.manifold_f32);
    assert!(
        (weight_stl.volume_cm3 - 0.4).abs() < 1e-3,
        "20x10x2 mm weight should preserve 0.4 cm^3 under Pose3, got {}",
        weight_stl.volume_cm3
    );

    // Multi-body STEP AP214 assembly with analytic cylindrical surfaces and explicit placement.
    let step_bytes = crate::export_step_bodies(&[
        crate::StepBody {
            id: "bottom-ops",
            name: "Bottom Ops",
            model: &bottom_model,
        },
        crate::StepBody {
            id: "weight-ops",
            name: "Weight",
            model: &weight_model,
        },
    ])
    .expect("STEP AP214 assembly");
    let step_text = std::str::from_utf8(&step_bytes).unwrap();
    assert!(step_text.contains("CYLINDRICAL_SURFACE"));
    assert!(step_text.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE"));
    assert!(step_text.contains("ITEM_DEFINED_TRANSFORMATION"));

    let imported = crate::import_step(step_bytes).expect("re-import STEP assembly");
    let bounds = imported.bounds();
    assert!(
        bounds[0][2] < -1.9,
        "tilted weight below z=-1.9: {:?}",
        bounds
    );
    assert!(
        (bounds[1][2] - 10.0).abs() < 0.05,
        "top at z=10: {:?}",
        bounds
    );
}

fn ops_model(ops: Vec<boardstudio_contracts::BodyOp>) -> crate::ExactModel {
    let mut ir = ops_case(ops, false);
    ir.body.id = "tier-b".into();
    ir.body.name = "Tier B".into();
    ir.body.kind = boardstudio_contracts::CaseKind::Tray;
    ir.body.thickness = 20.0;
    crate::build_case(&ir).expect("build tier-b ops")
}

#[track_caller]
fn assert_stl_and_step_roundtrip(
    model: &crate::ExactModel,
    options: ExportMeshOptions,
    expected_solids: usize,
    expected_bounds: Option<[[f64; 3]; 2]>,
    expected_faces: Option<usize>,
) -> (StlVerificationReport, String, crate::ImportedStep) {
    let (_, stl) = crate::export_stl_with_report(model, options).unwrap();
    assert!(stl.watertight_f32 && stl.manifold_f32);
    let step = step_text(model);
    let imported = if let Some(faces) = expected_faces {
        assert_step_round_trip(
            &step,
            expected_bounds.expect("bounds for face check"),
            faces,
        )
    } else {
        let imported = crate::import_step(step.as_bytes().to_vec()).expect("STEP round-trip");
        assert_eq!(imported.solid_count(), expected_solids);
        if let Some(expected_bounds) = expected_bounds {
            for (actual, expected) in imported
                .bounds()
                .into_iter()
                .flatten()
                .zip(expected_bounds.into_iter().flatten())
            {
                assert!(
                    (actual - expected).abs() < 1e-6,
                    "bound {actual} != {expected}"
                );
            }
        }
        imported
    };
    (stl, step, imported)
}

#[test]
fn clip_plane_typing_angle_wedge_rectangular_and_rounded_tray_round_trip() {
    let angle = 6.0_f64.to_radians();
    let clip_wedge = clip_plane(
        "wedge-6deg",
        [0.0, 0.0, 0.0],
        [0.0, angle.sin(), -angle.cos()],
    );

    // 1. Rectangular tray with 6-degree underside wedge.
    let rect_base_ops = vec![
        extrude("outer", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        subtract_prism("cavity", exact_rect(6.0, 6.0, 94.0, 54.0), 8.0, 20.0),
    ];
    let unclipped_rect = ops_model(rect_base_ops.clone());
    let (_, unclipped_stl) =
        crate::export_stl_with_report(&unclipped_rect, ExportMeshOptions::default()).unwrap();

    let mut rect_wedge_ops = rect_base_ops;
    rect_wedge_ops.push(clip_wedge.clone());
    let rect_wedge = ops_model(rect_wedge_ops);
    let (rect_stl, _, _) = assert_stl_and_step_roundtrip(
        &rect_wedge,
        ExportMeshOptions::default(),
        1,
        Some([[0.0, 0.0, 0.0], [100.0, 60.0, 20.0]]),
        Some(11),
    );
    let expected_removed_mm3 = 100.0 * 0.5 * 60.0 * (60.0 * angle.tan());
    let actual_removed_mm3 = (unclipped_stl.volume_cm3 - rect_stl.volume_cm3) * 1000.0;
    assert!(
        (actual_removed_mm3 - expected_removed_mm3).abs() < 0.5,
        "rect wedge removed {actual_removed_mm3} != {expected_removed_mm3}"
    );

    // 2. Rounded-corner tray with 6-degree underside wedge -> emits ELLIPSE( in STEP.
    let round_base_ops = vec![
        extrude(
            "outer",
            exact_rounded_rect(0.0, 0.0, 100.0, 60.0, 8.0),
            0.0,
            20.0,
        ),
        subtract_prism("cavity", exact_rect(10.0, 10.0, 90.0, 50.0), 8.0, 20.0),
    ];
    let unclipped_round = ops_model(round_base_ops.clone());
    let (_, unclipped_round_stl) =
        crate::export_stl_with_report(&unclipped_round, ExportMeshOptions::default()).unwrap();

    let mut round_wedge_ops = round_base_ops;
    round_wedge_ops.push(clip_wedge);
    let round_wedge = ops_model(round_wedge_ops);
    let (round_stl, round_step, _) = assert_stl_and_step_roundtrip(
        &round_wedge,
        ExportMeshOptions::default(),
        1,
        Some([[0.0, 0.0, 0.0], [100.0, 60.0, 20.0]]),
        Some(15),
    );
    let round_area = 100.0 * 60.0 - (4.0 - std::f64::consts::PI) * 8.0 * 8.0;
    let expected_round_removed = round_area * (30.0 * angle.tan());
    let actual_round_removed = (unclipped_round_stl.volume_cm3 - round_stl.volume_cm3) * 1000.0;
    assert!(
        (actual_round_removed - expected_round_removed).abs() < 1.0,
        "rounded wedge removed {actual_round_removed} != {expected_round_removed}"
    );
    assert!(
        round_step.contains("ELLIPSE("),
        "rounded tray clipped obliquely must emit analytic ELLIPSE in STEP"
    );
}

#[test]
fn clip_plane_exterior_chamfers_and_front_cherry_lip() {
    let s45 = std::f64::consts::FRAC_1_SQRT_2;
    let model = ops_model(vec![
        extrude("outer", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        subtract_prism("cavity", exact_rect(6.0, 6.0, 94.0, 54.0), 5.0, 20.0),
        clip_plane("bottom-front-chamfer", [0.0, 2.0, 0.0], [0.0, -s45, -s45]),
        clip_plane("top-back-chamfer", [0.0, 58.0, 20.0], [0.0, s45, s45]),
        clip_plane(
            "front-cherry-lip",
            [0.0, 0.0, 17.0],
            [0.0, -0.5, 3.0_f64.sqrt() / 2.0],
        ),
    ]);
    assert_stl_and_step_roundtrip(
        &model,
        ExportMeshOptions::default(),
        1,
        Some([[0.0, 0.0, 0.0], [100.0, 60.0, 20.0]]),
        None,
    );
}

#[test]
fn cross_bore_blind_and_through_planar_wall_round_trip() {
    let base_ops = vec![
        extrude("outer", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 16.0),
        subtract_prism("cavity", exact_rect(6.0, 6.0, 94.0, 54.0), 4.0, 16.0),
    ];
    let fine = ExportMeshOptions {
        deflection_mm: 0.0002,
        angular_rad: 0.04,
    };
    let base = ops_model(base_ops.clone());
    let (_, base_stl) = crate::export_stl_with_report(&base, fine).unwrap();
    let (base_top, base_faces) = base.shells().next().unwrap();
    let base_exact_vol = crate::layered::brep::shell_signed_volume(base_top, base_faces).unwrap();

    let mut bore_ops = base_ops;
    bore_ops.push(cross_bore(
        "blind-side-bore",
        [0.0, 20.0, 10.0],
        [1.0, 0.0, 0.0],
        2.0,
        3.5,
    ));
    bore_ops.push(cross_bore(
        "through-side-bore",
        [0.0, 40.0, 10.0],
        [1.0, 0.0, 0.0],
        1.5,
        7.0,
    ));

    let bored = ops_model(bore_ops);
    let (bored_stl, step, _) = assert_stl_and_step_roundtrip(
        &bored,
        fine,
        1,
        Some([[0.0, 0.0, 0.0], [100.0, 60.0, 16.0]]),
        Some(14),
    );

    let expected_removed = std::f64::consts::PI * (2.0 * 2.0 * 3.5 + 1.5 * 1.5 * 6.0);
    let (bored_top, bored_faces) = bored.shells().next().unwrap();
    let bored_exact_vol =
        crate::layered::brep::shell_signed_volume(bored_top, bored_faces).unwrap();
    assert!(
        ((base_exact_vol - bored_exact_vol) - expected_removed).abs() < 1e-10,
        "exact volume reduction {} != {expected_removed}",
        base_exact_vol - bored_exact_vol
    );
    let actual_removed_stl = (base_stl.volume_cm3 - bored_stl.volume_cm3) * 1000.0;
    assert!(
        (actual_removed_stl - expected_removed).abs() < 0.05,
        "cross-bore STL removed {actual_removed_stl} != {expected_removed}"
    );
    assert!(step.contains("CYLINDRICAL_SURFACE("));
    assert!(step.contains("CIRCLE("));
}

#[test]
fn multi_shell_clip_plane_and_cross_bore_preserve_all_shells() {
    let mut ir = ops_case(
        vec![
            extrude("left-half", exact_rect(0.0, 0.0, 40.0, 50.0), 0.0, 14.0),
            extrude("right-half", exact_rect(60.0, 0.0, 100.0, 50.0), 0.0, 14.0),
            // Oblique wedge clipping both shells cleanly.
            clip_plane(
                "wedge",
                [50.0, 0.0, 4.0],
                [
                    0.0,
                    -(5.0_f64.to_radians().sin()),
                    -(5.0_f64.to_radians().cos()),
                ],
            ),
            // Side-wall clip affecting ONLY the right shell (left shell is untouched).
            clip_plane(
                "right-top-chamfer",
                [98.0, 25.0, 14.0],
                [
                    std::f64::consts::FRAC_1_SQRT_2,
                    0.0,
                    std::f64::consts::FRAC_1_SQRT_2,
                ],
            ),
            // CrossBore piercing ONLY the left shell (right shell must survive untouched).
            cross_bore(
                "left-only-bore",
                [0.0, 25.0, 9.0],
                [1.0, 0.0, 0.0],
                1.5,
                4.0,
            ),
        ],
        true,
    );
    ir.body.id = "multi-3d".into();
    ir.body.name = "Multi 3D".into();
    ir.body.thickness = 14.0;
    let model = crate::build_case(&ir).expect("multi-shell 3D ops build");
    assert_eq!(model.shells().count(), 2, "both split shells must survive");
    assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 2, None, None);
}

#[test]
fn four_edge_top_chamfers_and_wedged_sloped_bottom_chamfers_watertight() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let theta = 6.0_f64.to_radians();
    let (sin, cos) = theta.sin_cos();
    let tan = theta.tan();
    let z_front = 0.0;
    let cy = 30.0;
    let mid_z = z_front - cy * tan;
    let z_rear = z_front - 60.0 * tan;

    // Matches the exact ClipPlane sequence Core's sculpting compiler emits:
    // typing wedge + 4 adjacent top chamfers + 2 sloped left/right bottom chamfers.
    let model = ops_model(vec![
        extrude(
            "floor",
            exact_rect(0.0, 0.0, 100.0, 60.0),
            z_rear - 1.0,
            4.0,
        ),
        extrude_holed(
            "walls",
            exact_rect(0.0, 0.0, 100.0, 60.0),
            vec![exact_rect(5.0, 5.0, 95.0, 55.0)],
            4.0,
            16.0,
        ),
        clip_plane("typing-wedge", [50.0, 0.0, z_front], [0.0, -sin, -cos]),
        clip_plane("chamfer:top:front", [50.0, 1.0, 16.0], [0.0, -h, h]),
        clip_plane("chamfer:top:rear", [50.0, 59.0, 16.0], [0.0, h, h]),
        clip_plane("chamfer:top:left", [1.0, 30.0, 16.0], [-h, 0.0, h]),
        clip_plane("chamfer:top:right", [99.0, 30.0, 16.0], [h, 0.0, h]),
        clip_plane(
            "chamfer:bottom:left",
            [1.0, cy, mid_z],
            [-h, -h * sin, -h * cos],
        ),
        clip_plane(
            "chamfer:bottom:right",
            [99.0, cy, mid_z],
            [h, -h * sin, -h * cos],
        ),
    ]);
    assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
}

#[test]
fn stacked_periodic_cylinder_and_cone_split_by_oblique_clip_plane() {
    // Coaxial bottom-entry bore + countersink cone sharing a periodic circular seam at z=4.0,
    // obliquely clipped across the lower cylinder while the cone stays untouched above.
    let model = ops_model(vec![
        extrude("block", exact_rect(0.0, 0.0, 40.0, 40.0), 0.0, 12.0),
        subtract_cylinder("bore-lower", 20.0, 20.0, 2.0, 0.0, 4.0),
        subtract_cone("countersink", 20.0, 20.0, 2.0, 4.0, 4.0, 6.0),
        subtract_cylinder("bore-upper", 20.0, 20.0, 4.0, 6.0, 12.0),
        clip_plane(
            "oblique-wedge",
            [20.0, 0.0, 3.0],
            [
                0.0,
                -(4.0_f64.to_radians().sin()),
                -(4.0_f64.to_radians().cos()),
            ],
        ),
    ]);
    let (_, step, _) =
        assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
    assert!(step.contains("ELLIPSE("));
    assert!(step.contains("CONICAL_SURFACE("));
}

#[test]
fn cross_bore_rejects_tilted_face_at_rim_overhang() {
    // 45-degree chamfer at x=4..6 on the top edge (normal = (+h, 0, +h)), while a
    // blind horizontal bore from x=0 along +X stops at depth=4.5: centerline hits the
    // plane at t_hit=5.0 (> depth=4.5!), yet the top of the bore rim (z=9+2=11) hits
    // the 45-degree chamfer at x=3.0 (< depth=4.5)!
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mut ir = ops_case(
        vec![
            extrude("block", exact_rect(0.0, 0.0, 20.0, 20.0), 0.0, 12.0),
            clip_plane("oblique", [4.0, 10.0, 10.0], [h, 0.0, h]),
            cross_bore(
                "rim-grazing-bore",
                [0.0, 10.0, 9.0],
                [1.0, 0.0, 0.0],
                2.0,
                4.5,
            ),
        ],
        false,
    );
    ir.body.id = "tilted-rim".into();
    ir.body.name = "Tilted Rim".into();
    ir.body.thickness = 12.0;
    crate::test_support::assert_rejected(
        crate::build_case(&ir),
        "non-orthogonal planar face",
        "expected non-orthogonal rim hit to fail",
    );
}

#[test]
fn lowered_lid_matches_legacy_lid_volume_and_accepts_top_chamfers() {
    use boardstudio_contracts::{CaseBody, CaseKind, PreparedCaseIR, PreparedCaseRegion};
    // Legacy Lid: base=2.0, wall_height=8.0 (z=2..10), roof thickness=3.0 (z=10..13).
    let legacy_ir = PreparedCaseIR {
        revision: 1,
        body: CaseBody {
            id: "legacy-lid".into(),
            name: "Legacy Lid".into(),
            board_id: "board".into(),
            kind: CaseKind::Lid,
            z: Some(2.0),
            thickness: 3.0,
            wall_height: Some(8.0),
            wall_thickness: Some(4.0),
            ..CaseBody::default()
        },
        regions: vec![PreparedCaseRegion {
            outer: rect_poly(0.0, 0.0, 80.0, 40.0),
            holes: vec![rect_poly(10.0, 10.0, 60.0, 20.0)],
            cavities: vec![rect_poly(4.0, 4.0, 72.0, 32.0)],
            gaskets: vec![],
            mounts: vec![],
        }],
    };
    let legacy = crate::build_case(&legacy_ir).expect("build legacy lid");
    let (lt, lf) = legacy.shells().next().unwrap();
    let legacy_vol = crate::layered::brep::shell_signed_volume(lt, lf).unwrap();

    // Lowered Lid ops emitted by sculpting.rs: walls at z=2..10, roof slab at z=10..13.
    let lowered_ops = vec![
        extrude_holed(
            "sculpt:slab:0",
            exact_rect(0.0, 0.0, 80.0, 40.0),
            vec![exact_rect(10.0, 10.0, 70.0, 30.0)],
            10.0,
            13.0,
        ),
        extrude_holed(
            "sculpt:wall:0",
            exact_rect(0.0, 0.0, 80.0, 40.0),
            vec![exact_rect(4.0, 4.0, 76.0, 36.0)],
            2.0,
            10.0,
        ),
    ];
    let lowered = ops_model(lowered_ops.clone());
    let (nt, nf) = lowered.shells().next().unwrap();
    let lowered_vol = crate::layered::brep::shell_signed_volume(nt, nf).unwrap();
    assert!(
        (legacy_vol - lowered_vol).abs() < 1e-9,
        "lowered lid volume {lowered_vol} != legacy lid volume {legacy_vol}"
    );
    let legacy_bounds = crate::import_step(step_text(&legacy).into_bytes())
        .unwrap()
        .bounds();
    let lowered_bounds = crate::import_step(step_text(&lowered).into_bytes())
        .unwrap()
        .bounds();
    assert_eq!(legacy_bounds, lowered_bounds);

    // Now apply 4 top chamfers at z=13.0 and verify watertight STL & STEP round-trip.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mut chamfered_ops = lowered_ops;
    for (edge, origin, normal) in [
        ("front", [40.0, 1.0, 13.0], [0.0, -h, h]),
        ("rear", [40.0, 39.0, 13.0], [0.0, h, h]),
        ("left", [1.0, 20.0, 13.0], [-h, 0.0, h]),
        ("right", [79.0, 20.0, 13.0], [h, 0.0, h]),
    ] {
        chamfered_ops.push(clip_plane(&format!("chamfer:top:{edge}"), origin, normal));
    }
    let chamfered = ops_model(chamfered_ops);
    assert_stl_and_step_roundtrip(&chamfered, ExportMeshOptions::default(), 1, None, None);
}
