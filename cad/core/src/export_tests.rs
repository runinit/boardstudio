use crate::export::export_step;
use crate::test_support::{ProfileInput, ProfileKind, ProfileRegion, build_profile};
use crate::test_support::{
    bounds_of, clip_plane, cross_bore, exact_rect, exact_ring, exact_rounded_rect, extrude,
    extrude_holed, ops_case, perimeter_chamfer, perimeter_chamfer_with_normal,
    rectangle as rect_poly, step_rabbet, subtract_cone, subtract_cylinder, subtract_prism,
    union_cylinder,
};
use boardstudio_contracts::{
    ExportMeshOptions, FeatureSemantic, MAX_COORDINATE_MM, Pose3, StlVerificationReport, Vec2, Vec3,
};
mod helpers;
pub(crate) use helpers::*;
use step_p21::ast::{Exchange, Parameter};

#[test]
fn step_holed_caps_label_only_the_exterior_as_outer() {
    let model = crate::layered::build_layered_case(&crate::test_support::plate()).unwrap();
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

fn plate_profile(
    base_z: f64,
    thickness: f64,
    regions: Vec<ProfileRegion>,
) -> crate::profile::ExactModel {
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
    let (_, local_stl) = crate::export::export_stl_with_report(&model, options).unwrap();
    let model = model.with_pose(pose);
    // A quarter turn about Z after tilting about local X. Extrema come from box corners.
    let world = [
        [40. - cos * 5., -13., 7.],
        [40. + sin * 2., -5., 7. + sin * 5. + cos * 2.],
    ];
    let quantized = world.map(|point| point.map(|coordinate| f64::from(coordinate as f32)));
    let preview = crate::profile::mesh_profile(&model).unwrap();
    let analysis = crate::profile::mesh_profile_for_analysis(&model, None).unwrap();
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

    let (bytes, stl) = crate::export::export_stl_with_report(&model, options).unwrap();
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
            crate::profile::mesh_profile(&model).unwrap_err(),
            crate::profile::mesh_profile_for_analysis(&model, None).unwrap_err(),
            crate::export::export_stl(&model, ExportMeshOptions::default()).unwrap_err(),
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
        crate::export::StepBody {
            id: "fixed",
            name: "Fixed",
            model: &fixed,
        },
        crate::export::StepBody {
            id: "placed",
            name: "Placed",
            model: &placed,
        },
    ];
    for (bodies, world) in [
        (&bodies[..], [[0., -13., 0.], [40., 5., 9.]]),
        (&bodies[1..], [[35., -13., 7.], [40., -5., 9.]]),
    ] {
        let bytes = crate::export::export_step_bodies(bodies).unwrap();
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
        let imported = crate::step::import_step(bytes).unwrap();
        assert!(imported.accuracy().bounds_from_source_geometry);
        assert_eq!(imported.bounds(), world);
        assert_eq!(imported.solid_count(), bodies.len());
        assert_eq!(imported.occurrence_count(), bodies.len());
        assert_eq!(imported.source_faces().len(), 6 * bodies.len());
        assert_eq!(imported.face_occurrences().len(), 6 * bodies.len());
    }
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
    use crate::export::{StepBody, export_step_bodies};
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
    use crate::export::{StepBody, export_step_bodies};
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

#[test]
fn empty_body_geometry_is_refused_without_silently_dropping_identity() {
    use crate::export::{StepBody, export_step_bodies};
    use crate::profile::ExactModel;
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
    use crate::export::{StepBody, export_step_bodies};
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

#[test]
fn original_standoff_keeps_authored_96_gon_drill_and_existing_tolerances() {
    use crate::export::{StepBody, export_step_bodies};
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
    use crate::export::{StepBody, export_step_bodies};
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
        assert_eq!(body["role"], "plate");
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

    let bottom_model = crate::layered::build_layered_case(&base_ir).expect("build bottom ops");
    let weight_model = crate::layered::build_layered_case(&weight_ir).expect("build weight ops");

    // Watertight STL verification on both models.
    let (_, bottom_stl) =
        crate::export::export_stl_with_report(&bottom_model, ExportMeshOptions::default())
            .expect("bottom STL");
    assert!(bottom_stl.watertight_f32 && bottom_stl.manifold_f32);
    let (_, weight_stl) =
        crate::export::export_stl_with_report(&weight_model, ExportMeshOptions::default())
            .expect("weight STL");
    assert!(weight_stl.watertight_f32 && weight_stl.manifold_f32);
    assert!(
        (weight_stl.volume_cm3 - 0.4).abs() < 1e-3,
        "20x10x2 mm weight should preserve 0.4 cm^3 under Pose3, got {}",
        weight_stl.volume_cm3
    );

    // Multi-body STEP AP214 assembly with analytic cylindrical surfaces and explicit placement.
    let step_bytes = crate::export::export_step_bodies(&[
        crate::export::StepBody {
            id: "bottom-ops",
            name: "Bottom Ops",
            model: &bottom_model,
        },
        crate::export::StepBody {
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

    let imported = crate::step::import_step(step_bytes).expect("re-import STEP assembly");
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

fn ops_model(ops: Vec<boardstudio_contracts::BodyOp>) -> crate::profile::ExactModel {
    let mut ir = ops_case(ops, false);
    ir.body.id = "tier-b".into();
    ir.body.name = "Tier B".into();
    ir.body.role = boardstudio_contracts::BodyRole::BottomCase;
    ir.body.thickness = 20.0;
    crate::layered::build_layered_case(&ir).expect("build tier-b ops")
}

#[track_caller]
fn assert_stl_and_step_roundtrip(
    model: &crate::profile::ExactModel,
    options: ExportMeshOptions,
    expected_solids: usize,
    expected_bounds: Option<[[f64; 3]; 2]>,
    expected_faces: Option<usize>,
) -> (StlVerificationReport, String, crate::step::ImportedStep) {
    let (_, stl) = crate::export::export_stl_with_report(model, options).unwrap();
    assert!(stl.watertight_f32 && stl.manifold_f32);
    let step = step_text(model);
    let imported = if let Some(faces) = expected_faces {
        assert_step_round_trip(
            &step,
            expected_bounds.expect("bounds for face check"),
            faces,
        )
    } else {
        let imported = crate::step::import_step(step.as_bytes().to_vec()).expect("STEP round-trip");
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
        crate::export::export_stl_with_report(&unclipped_rect, ExportMeshOptions::default())
            .unwrap();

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
        crate::export::export_stl_with_report(&unclipped_round, ExportMeshOptions::default())
            .unwrap();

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
fn clip_plane_typing_angle_recessed_rotated_battery_pocket() {
    let angle = 6.0_f64.to_radians();
    let (sin, cos) = 20.0_f64.to_radians().sin_cos();
    let (cx, cy) = (50.0, 30.0);
    let (hx, hy) = (15.0, 10.0);
    let corners = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)]
        .map(|(x, y)| (cx + x * cos - y * sin, cy + x * sin + y * cos));
    // A yawed battery pocket cut before the typing-wedge clip: the 2.5D cut
    // must lower into the floor and the 3D clip must close the solid cleanly.
    let model = ops_model(vec![
        extrude("outer", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        subtract_prism("cavity", exact_rect(6.0, 6.0, 94.0, 54.0), 8.0, 20.0),
        boardstudio_contracts::BodyOp::SubtractPrism {
            id: "battery-pocket".into(),
            ring: exact_ring(&corners),
            z_min: 2.0,
            z_max: 10.0,
            semantic: Some(FeatureSemantic::BatteryPocket),
        },
        clip_plane(
            "typing-wedge",
            [0.0, 0.0, 0.0],
            [0.0, angle.sin(), -angle.cos()],
        ),
    ]);
    let (top, faces) = model.shells().next().expect("battery wedge shell");
    let volume = crate::layered::brep::shell_signed_volume(top, faces).expect("exact volume");
    assert!(volume > 0.0, "recessed pocket solid must stay positive");
    let (stl, step, _) = assert_stl_and_step_roundtrip(
        &model,
        ExportMeshOptions::default(),
        1,
        Some([[0.0, 0.0, 0.0], [100.0, 60.0, 20.0]]),
        None,
    );
    assert!(stl.volume_cm3 > 0.0);
    assert!(!step.is_empty(), "STEP export must be non-empty");
}

#[test]
fn flat_floor_recessed_filleted_battery_pocket_roundtrips_stl_and_step() {
    let fine = ExportMeshOptions {
        deflection_mm: 0.0002,
        angular_rad: 0.04,
    };
    let base_ops = vec![
        extrude("outer", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        subtract_prism("cavity", exact_rect(6.0, 6.0, 94.0, 54.0), 3.0, 20.0),
    ];
    let base = ops_model(base_ops.clone());
    let (_, base_stl) = crate::export::export_stl_with_report(&base, fine).unwrap();
    let (_, base_faces) = base.shells().next().expect("baseline flat tray shell");
    let base_face_count = base_faces.len();
    let base_exact_vol = exact_volume(&base);
    assert!(
        !base_faces.iter().any(|face| {
            matches!(
                face.support,
                crate::layered::brep::Support::Plane { origin, u, v }
                    if (origin.z - 1.2).abs() < 1e-6 && u.z.abs() < 1e-9 && v.z.abs() < 1e-9
            )
        }),
        "baseline tray must have no planar face at pocket floor z=1.2"
    );

    let mut pocket_ops = base_ops;
    pocket_ops.push(boardstudio_contracts::BodyOp::SubtractPrism {
        id: "battery-pocket".into(),
        ring: exact_rounded_rect(35.0, 20.0, 65.0, 40.0, 1.5),
        z_min: 1.2,
        z_max: 3.0,
        semantic: Some(FeatureSemantic::BatteryPocket),
    });
    let with_pocket = ops_model(pocket_ops);
    let (_, pocket_faces) = with_pocket
        .shells()
        .next()
        .expect("flat battery pocket shell");
    let pocket_exact_vol = exact_volume(&with_pocket);

    let r = 1.5_f64;
    let pocket_area = 30.0 * 20.0 - (4.0 - std::f64::consts::PI) * r * r;
    let expected_removed = pocket_area * (3.0 - 1.2);
    assert!(
        ((base_exact_vol - pocket_exact_vol) - expected_removed).abs() < 1e-4,
        "exact B-rep volume removed {} != {expected_removed}",
        base_exact_vol - pocket_exact_vol
    );
    // 1 pocket floor + 4 planar side walls + 4 cylindrical corner fillets.
    assert_eq!(pocket_faces.len(), base_face_count + 9);
    let pocket_floor_faces = pocket_faces
        .iter()
        .filter(|face| {
            matches!(
                face.support,
                crate::layered::brep::Support::Plane { origin, u, v }
                    if (origin.z - 1.2).abs() < 1e-6 && u.z.abs() < 1e-9 && v.z.abs() < 1e-9
            )
        })
        .count();
    assert_eq!(
        pocket_floor_faces, 1,
        "expected exactly one planar pocket floor face at z=1.2"
    );
    let fillet_walls = pocket_faces
        .iter()
        .filter(|face| {
            matches!(
                face.support,
                crate::layered::brep::Support::Round {
                    origin,
                    axis,
                    lower: [t0, r0],
                    upper: [t1, r1],
                    ..
                } if axis.z.abs() > 0.99
                    && (origin.z + t0 - 1.2).abs() < 1e-6
                    && (origin.z + t1 - 3.0).abs() < 1e-6
                    && (r0 - 1.5).abs() < 1e-6
                    && (r1 - 1.5).abs() < 1e-6
            )
        })
        .count();
    assert_eq!(
        fillet_walls, 4,
        "expected 4 vertical r=1.5 mm cylindrical corner walls over z=1.2..3.0"
    );

    let (stl, step, imported) = assert_stl_and_step_roundtrip(
        &with_pocket,
        fine,
        1,
        Some([[0.0, 0.0, 0.0], [100.0, 60.0, 20.0]]),
        Some(base_face_count + 9),
    );
    let actual_removed_stl = (base_stl.volume_cm3 - stl.volume_cm3) * 1000.0;
    assert!(
        (actual_removed_stl - expected_removed).abs() < 0.05,
        "STL removed volume {actual_removed_stl} != {expected_removed}"
    );
    assert!(
        imported.accuracy().mesh_closed_oriented,
        "re-imported STEP mesh must be closed and oriented"
    );
    assert_eq!(
        imported
            .source_faces()
            .iter()
            .filter(|face| face.support_kind == "CYLINDRICAL_SURFACE")
            .count(),
        4,
        "re-imported STEP must preserve the 4 cylindrical corner fillet walls"
    );
    assert!(step.contains("CYLINDRICAL_SURFACE("));
    assert!(step.contains("CIRCLE("));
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
    let (_, base_stl) = crate::export::export_stl_with_report(&base, fine).unwrap();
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
    let model = crate::layered::build_layered_case(&ir).expect("multi-shell 3D ops build");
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
        crate::layered::build_layered_case(&ir),
        "non-orthogonal planar face",
        "expected non-orthogonal rim hit to fail",
    );
}

#[test]
fn lowered_lid_matches_analytic_lid_volume_and_accepts_top_chamfers() {
    // Lid: walls z=2..10 around a 72x32 cavity, roof slab z=10..13 with a 60x20 window.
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
    // Roof (3200 - 1200) * 3 + walls (3200 - 2304) * 8.
    let analytic_vol = 2000. * 3. + 896. * 8.;
    assert!(
        (analytic_vol - lowered_vol).abs() < 1e-9,
        "lowered lid volume {lowered_vol} != analytic lid volume {analytic_vol}"
    );
    let lowered_bounds = crate::step::import_step(step_text(&lowered).into_bytes())
        .unwrap()
        .bounds();
    for (actual, expected) in lowered_bounds
        .into_iter()
        .flatten()
        .zip([0., 0., 2., 80., 40., 13.])
    {
        assert!((actual - expected).abs() < 1e-6, "{lowered_bounds:?}");
    }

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

#[test]
fn perimeter_chamfer_bevels_rounded_concave_split_shells_and_conical_arcs_in_step() {
    use boardstudio_contracts::{ExactRing, Vec2};

    // 1. Multi-shell (split) housing with an L-shaped concave corner + rounded polygon corner
    // + typing wedge + top/bottom PerimeterChamfer + CherryLip.
    let l_concave = |dx: f64| {
        ExactRing::from_polygon(&[
            Vec2 { x: dx, y: 0.0 },
            Vec2 {
                x: dx + 50.0,
                y: 0.0,
            },
            Vec2 {
                x: dx + 50.0,
                y: 20.0,
            },
            Vec2 {
                x: dx + 30.0,
                y: 20.0,
            },
            Vec2 {
                x: dx + 30.0,
                y: 40.0,
            },
            Vec2 { x: dx, y: 40.0 },
        ])
    };
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mut split_ir = ops_case(
        vec![
            extrude_holed(
                "left-half",
                l_concave(0.0),
                vec![exact_rect(4.0, 4.0, 26.0, 36.0)],
                -5.0,
                14.0,
            ),
            extrude_holed(
                "right-half",
                l_concave(60.0),
                vec![exact_rect(64.0, 4.0, 86.0, 36.0)],
                -5.0,
                14.0,
            ),
            clip_plane(
                "typing-wedge",
                [45.0, 0.0, 0.0],
                [
                    0.0,
                    -(5.0_f64.to_radians().sin()),
                    -(5.0_f64.to_radians().cos()),
                ],
            ),
            perimeter_chamfer("chamfer:top", 1.2, true),
            perimeter_chamfer_with_normal(
                "chamfer:bottom",
                1.0,
                false,
                [
                    0.0,
                    -(5.0_f64.to_radians().sin()),
                    -(5.0_f64.to_radians().cos()),
                ],
            ),
            clip_plane("cherry-lip", [45.0, 1.8, 14.0], [0.0, -h, h]),
        ],
        true,
    );
    split_ir.body.id = "split-perimeter-chamfer".into();
    let split_model = crate::layered::build_layered_case(&split_ir).expect("split perimeter build");
    assert_eq!(split_model.shells().count(), 2);
    assert_stl_and_step_roundtrip(&split_model, ExportMeshOptions::default(), 2, None, None);

    // 2. Analytic rounded rectangle with circular corner arcs + top & bottom PerimeterChamfer:
    // corners export exact analytic CONICAL_SURFACE entities in STEP AP214.
    let arc_case = ops_model(vec![
        extrude_holed(
            "rounded-frame",
            exact_rounded_rect(0.0, 0.0, 100.0, 60.0, 6.0),
            vec![exact_rounded_rect(8.0, 8.0, 92.0, 52.0, 2.0)],
            0.0,
            12.0,
        ),
        perimeter_chamfer("chamfer:top", 1.5, true),
        perimeter_chamfer("chamfer:bottom", 1.5, false),
    ]);
    let (_, step, _) =
        assert_stl_and_step_roundtrip(&arc_case, ExportMeshOptions::default(), 1, None, None);
    assert!(
        step.contains("CONICAL_SURFACE("),
        "rounded outer corner chamfers must export analytic CONICAL_SURFACE in STEP"
    );
}

fn sloped_pocket(
    id: &str,
    ring: boardstudio_contracts::ExactRing,
    z_max: f64,
    floor_origin: [f64; 3],
    floor_normal: [f64; 3],
) -> boardstudio_contracts::BodyOp {
    boardstudio_contracts::BodyOp::SubtractSlopedPocket {
        id: id.into(),
        ring,
        z_max,
        floor_origin: Vec3 {
            x: floor_origin[0],
            y: floor_origin[1],
            z: floor_origin[2],
        },
        floor_normal: Vec3 {
            x: floor_normal[0],
            y: floor_normal[1],
            z: floor_normal[2],
        },
        semantic: Some(FeatureSemantic::BatteryPocket),
    }
}

fn exact_volume(model: &crate::profile::ExactModel) -> f64 {
    let (topology, faces) = model.shells().next().expect("one exact shell");
    crate::layered::brep::shell_signed_volume(topology, faces).expect("exact shell volume")
}

#[test]
fn sloped_pocket_typing_wedge_and_compound_tenting_exact_volume_round_trip() {
    let typing = 6.0_f64.to_radians();
    let tenting = 2.5_f64.to_radians();

    // A linear floor removes exactly area * (z_max - floor_z(centroid)) of material.
    let cases = [
        (
            "typing",
            vec![clip_plane(
                "typing-wedge",
                [0.0, 0.0, 0.0],
                [0.0, typing.sin(), -typing.cos()],
            )],
            exact_rect(20.0, 10.0, 40.0, 30.0),
            [30.0, 20.0, 10.0],
            [0.0, -0.2, -1.0],
            400.0,
            10.0,
        ),
        (
            "compound",
            vec![
                clip_plane(
                    "typing-wedge",
                    [0.0, 0.0, 0.0],
                    [0.0, typing.sin(), -typing.cos()],
                ),
                clip_plane(
                    "tenting-tilt",
                    [0.0, 0.0, 0.0],
                    [tenting.sin(), 0.0, -tenting.cos()],
                ),
            ],
            exact_rect(20.0, 20.0, 40.0, 40.0),
            [30.0, 30.0, 10.0],
            [0.1, -0.2, -1.0],
            400.0,
            10.0,
        ),
    ];
    for (label, clips, ring, floor_origin, floor_normal, area, depth) in cases {
        let base_ops = std::iter::once(extrude(
            "stock",
            exact_rect(0.0, 0.0, 100.0, 60.0),
            0.0,
            20.0,
        ))
        .chain(clips)
        .collect::<Vec<_>>();
        let base = ops_model(base_ops.clone());
        let base_volume = exact_volume(&base);

        let mut ops = base_ops;
        ops.push(sloped_pocket(
            "sloped-pocket",
            ring,
            20.0,
            floor_origin,
            floor_normal,
        ));
        let input = {
            let mut ir = ops_case(ops, false);
            ir.body.id = format!("sloped-{label}");
            ir.body.name = "Sloped Pocket".into();
            ir.body.role = boardstudio_contracts::BodyRole::BottomCase;
            ir.body.thickness = 20.0;
            ir
        };
        let model = crate::layered::build_layered_case(&input).expect("build sloped pocket");
        let volume = exact_volume(&model);
        assert!(
            (base_volume - volume - area * depth).abs() < 1e-4,
            "{label}: removed volume {} != {}",
            base_volume - volume,
            area * depth
        );
        assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
    }
}

#[test]
fn sloped_pocket_cuts_into_a_lower_cavity_floor_above_a_typing_wedge() {
    let typing = 6.0_f64.to_radians();
    let base_ops = vec![
        extrude("stock", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        subtract_prism("cavity", exact_rect(10.0, 10.0, 90.0, 50.0), 8.0, 20.0),
        clip_plane(
            "typing-wedge",
            [0.0, 0.0, 0.0],
            [0.0, typing.sin(), -typing.cos()],
        ),
    ];
    let base = ops_model(base_ops.clone());
    let base_volume = exact_volume(&base);
    let mut ops = base_ops;
    ops.push(sloped_pocket(
        "battery-bay",
        exact_rect(30.0, 20.0, 50.0, 40.0),
        8.0,
        [40.0, 30.0, 6.0],
        [0.0, -0.05, -1.0],
    ));
    let model = ops_model(ops);
    let removed = base_volume - exact_volume(&model);
    assert!(
        (removed - 800.0).abs() < 1e-4,
        "cavity floor pocket removed {removed} != 800"
    );
    assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
}

#[test]
fn sloped_pocket_full_circle_ring_keeps_semicircle_and_ellipse_topology() {
    let typing = 6.0_f64.to_radians();
    let circle = boardstudio_contracts::ExactRing {
        start: Vec2 { x: 25.0, y: 20.0 },
        segments: vec![boardstudio_contracts::RingSegment::Arc {
            end: Vec2 { x: 25.0, y: 20.0 },
            center: Vec2 { x: 20.0, y: 20.0 },
            ccw: true,
        }],
    };
    let base_ops = vec![
        extrude("stock", exact_rect(0.0, 0.0, 40.0, 40.0), 0.0, 10.0),
        clip_plane(
            "typing-wedge",
            [0.0, 0.0, 0.0],
            [0.0, typing.sin(), -typing.cos()],
        ),
    ];
    let base_volume = exact_volume(&ops_model(base_ops.clone()));
    let mut ops = base_ops;
    ops.push(sloped_pocket(
        "round-bay",
        circle,
        10.0,
        [20.0, 20.0, 5.0],
        [0.0, -0.2, -1.0],
    ));
    let model = ops_model(ops);
    let expected = std::f64::consts::PI * 25.0 * 5.0;
    let removed = base_volume - exact_volume(&model);
    assert!(
        (removed - expected).abs() < 1e-4,
        "circular pocket removed {removed} != {expected}"
    );
    let ellipse_edges = model
        .shells()
        .flat_map(|(topology, _)| topology.edges.iter())
        .filter(|edge| matches!(edge.curve, crate::layered::brep::EdgeCurve::Ellipse { .. }))
        .count();
    assert_eq!(ellipse_edges, 2, "full circle must split into two ellipses");
    assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
}

#[test]
fn sloped_pocket_rounded_ring_emits_exact_ellipse_and_cylinder_trims() {
    let typing = 6.0_f64.to_radians();
    let ring = exact_rounded_rect(20.0, 10.0, 40.0, 30.0, 4.0);
    let area = 20.0 * 20.0 - (4.0 - std::f64::consts::PI) * 4.0 * 4.0;
    let depth = 10.0;
    let model = ops_model(vec![
        extrude("stock", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        clip_plane(
            "typing-wedge",
            [0.0, 0.0, 0.0],
            [0.0, typing.sin(), -typing.cos()],
        ),
        sloped_pocket(
            "rounded-pocket",
            ring,
            20.0,
            [30.0, 20.0, 10.0],
            [0.0, -0.2, -1.0],
        ),
    ]);
    let base = ops_model(vec![
        extrude("stock", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
        clip_plane(
            "typing-wedge",
            [0.0, 0.0, 0.0],
            [0.0, typing.sin(), -typing.cos()],
        ),
    ]);
    let base_volume = exact_volume(&base);
    let pocket_volume = exact_volume(&model);
    let expected_removed = area * depth;
    assert!(
        (base_volume - pocket_volume - expected_removed).abs() < 1e-4,
        "rounded pocket removed {} != {expected_removed}",
        base_volume - pocket_volume
    );
    let ellipse_edges = model
        .shells()
        .flat_map(|(topology, _)| topology.edges.iter())
        .filter(|edge| matches!(edge.curve, crate::layered::brep::EdgeCurve::Ellipse { .. }))
        .count();
    assert!(
        ellipse_edges > 0,
        "sloped pocket floor arcs must use exact ellipse trims"
    );
    let (_, step, _) =
        assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
    assert!(
        step.contains("ELLIPSE("),
        "rounded sloped pocket must export analytic ELLIPSE in STEP"
    );
    assert!(
        step.contains("CYLINDRICAL_SURFACE("),
        "sloped pocket side walls must export analytic CYLINDRICAL_SURFACE in STEP"
    );
}

#[test]
fn sloped_pocket_rejects_piercing_outside_and_colliding_geometry() {
    let typing = 6.0_f64.to_radians();
    let wedge = clip_plane(
        "typing-wedge",
        [0.0, 0.0, 0.0],
        [0.0, typing.sin(), -typing.cos()],
    );
    let reject = |ops: Vec<boardstudio_contracts::BodyOp>, fragment: &str, context: &str| {
        let input = ops_case(ops, false);
        crate::test_support::assert_rejected(
            crate::layered::build_layered_case(&input),
            fragment,
            context,
        );
    };

    reject(
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
            wedge.clone(),
            sloped_pocket(
                "piercing",
                exact_rect(20.0, 10.0, 40.0, 30.0),
                20.0,
                [30.0, 20.0, 2.0],
                [0.0, -0.5, -1.0],
            ),
        ],
        "pierces",
        "pocket floor below the typing-wedge underside must be rejected",
    );
    reject(
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
            wedge.clone(),
            sloped_pocket(
                "outside",
                exact_rect(90.0, 10.0, 110.0, 30.0),
                20.0,
                [95.0, 20.0, 10.0],
                [0.0, 0.0, -1.0],
            ),
        ],
        "entry face",
        "pocket ring outside the top entry face must be rejected",
    );
    reject(
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 40.0, 40.0), 0.0, 10.0),
            subtract_cylinder("through-hole", 20.0, 20.0, 4.0, 0.0, 10.0),
            sloped_pocket(
                "swallows-hole",
                exact_rect(10.0, 10.0, 30.0, 30.0),
                10.0,
                [20.0, 20.0, 4.0],
                [0.0, 0.0, -1.0],
            ),
        ],
        "collides",
        "pocket overlapping an existing bore must be rejected",
    );
    reject(
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 40.0, 40.0), 0.0, 10.0),
            sloped_pocket(
                "at-top",
                exact_rect(10.0, 10.0, 20.0, 20.0),
                10.0,
                [15.0, 15.0, 10.0],
                [0.0, 0.0, -1.0],
            ),
        ],
        "strictly below z_max",
        "pocket floor at the top face must be rejected",
    );
    reject(
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 40.0, 40.0), 0.0, 10.0),
            sloped_pocket(
                "upward",
                exact_rect(10.0, 10.0, 20.0, 20.0),
                10.0,
                [15.0, 15.0, 5.0],
                [0.0, 0.0, 1.0],
            ),
        ],
        "face downward",
        "upward floor normal must be rejected",
    );
}

#[test]
fn pure_tenting_bottom_perimeter_chamfer_builds_exact() {
    let tenting = 10.0_f64.to_radians();
    let mut input = ops_case(
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 40.0, 30.0), 0.0, 12.0),
            clip_plane(
                "tenting-tilt",
                [0.0, 0.0, 2.0],
                [tenting.sin(), 0.0, -tenting.cos()],
            ),
            perimeter_chamfer_with_normal(
                "chamfer:bottom",
                0.5,
                false,
                [tenting.sin(), 0.0, -tenting.cos()],
            ),
        ],
        false,
    );
    input.body.id = "pure-tenting".into();
    input.body.name = "Pure Tenting".into();
    input.body.thickness = 12.0;
    let model = crate::layered::build_layered_case(&input)
        .expect("pure tenting bottom chamfer exact build");
    assert_stl_and_step_roundtrip(&model, ExportMeshOptions::default(), 1, None, None);
    let mesh = crate::profile::mesh_profile(&model).expect("pure tenting exact mesh");
    assert!(
        !mesh.positions.is_empty(),
        "pure tenting exact mesh must contain triangles"
    );
}

#[test]
fn sloped_pocket_checks_blind_bores_against_local_floor_elevation() {
    // Pocket covers x=[30,50], y=[20,40], z_max=20, with linear floor_z(y) = 14 - 0.25*(y - 20),
    // ranging from 14.0 at y=20 down to 9.0 (global z_min) at y=40.
    let make_ops = |bore_y: f64| {
        vec![
            extrude("stock", exact_rect(0.0, 0.0, 100.0, 60.0), 0.0, 20.0),
            subtract_cylinder("blind-bore", 40.0, bore_y, 2.0, 0.0, 11.5),
            sloped_pocket(
                "battery-bay",
                exact_rect(30.0, 20.0, 50.0, 40.0),
                20.0,
                [40.0, 20.0, 14.0],
                [0.0, -0.25, -1.0],
            ),
        ]
    };

    // Under y=24, local floor is 13.0 > bore top 11.5 (above global z_min 9.0): valid.
    let valid_model = ops_model(make_ops(24.0));
    let stock_volume = 100.0 * 60.0 * 20.0;
    let bore_volume = std::f64::consts::PI * 4.0 * 11.5;
    let pocket_volume = 20.0 * 20.0 * (20.0 - 11.5);
    let expected = stock_volume - bore_volume - pocket_volume;
    assert!(
        (exact_volume(&valid_model) - expected).abs() < 1e-4,
        "got {}, expected {expected}",
        exact_volume(&valid_model)
    );
    assert_stl_and_step_roundtrip(&valid_model, ExportMeshOptions::default(), 1, None, None);

    // Under y=36, local floor drops to 10.0 < bore top 11.5: collides.
    let colliding = ops_case(make_ops(36.0), false);
    crate::test_support::assert_rejected(
        crate::layered::build_layered_case(&colliding),
        "collides",
        "blind bore rising above the local sloped floor must be rejected",
    );
}
