use crate::{ProfileInput, ProfileKind, ProfileRegion, build_profile, export_step};
use boardstudio_contracts::Vec2;
use std::collections::BTreeMap;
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
        outer: [
            (x, y),
            (x + width, y),
            (x + width, y + height),
            (x, y + height),
        ]
        .map(|(x, y)| Vec2 { x, y })
        .into(),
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
        [("first", "Plate's first body"), ("second", "two islands")]
            .map(|(id, name)| (Parameter::String(id.into()), Parameter::String(name.into())))
            .iter()
            .map(|(id, name)| (id, name))
            .collect::<Vec<_>>()
    );
    assert_eq!(records.named("MANIFOLD_SOLID_BREP").count(), 3);
    assert_eq!(
        crate::step_accuracy::product_solid_counts(text).unwrap(),
        vec![
            ("first".into(), "Plate's first body".into(), 1),
            ("second".into(), "two islands".into(), 2),
        ]
    );
    let solids = crate::step_accuracy::inspect(text).unwrap();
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
    let solids = crate::step_accuracy::inspect(std::str::from_utf8(&bytes).unwrap()).unwrap();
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
