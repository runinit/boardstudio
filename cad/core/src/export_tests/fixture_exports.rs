//! Reference faces constructed from authored geometry, never from the emitted STEP or a mesh.
use crate::export::{StepBody, export_step, export_step_bodies};
use crate::layered::build_layered_case as build_case;
use crate::step_accuracy::{
    FixtureEdge as Edge, FixtureFace as Face, FixtureSurface as Surface, compare_fixture,
    direct_product_solid_counts,
};
use boardstudio_contracts::{PreparedCaseAssemblyIR, PreparedCaseIR};
use std::f64::consts::PI;

type P = [f64; 3];
fn line(from: P, to: P) -> Edge {
    Edge::Line { from, to }
}
fn ends(edge: &Edge) -> [P; 2] {
    match *edge {
        Edge::Line { from, to } | Edge::Arc { from, to, .. } => [from, to],
    }
}
fn reverse(edge: &Edge) -> Edge {
    match *edge {
        Edge::Line { from, to } => line(to, from),
        Edge::Arc {
            from,
            to,
            center,
            radius,
            turn,
        } => Edge::Arc {
            from: to,
            to: from,
            center,
            radius,
            turn: -turn,
        },
    }
}
fn reversed(loop_: &[Edge]) -> Vec<Edge> {
    loop_.iter().rev().map(reverse).collect()
}
fn at_z(edge: &Edge, z: f64) -> Edge {
    let [mut from, mut to] = ends(edge);
    from[2] = z;
    to[2] = z;
    match *edge {
        Edge::Line { .. } => line(from, to),
        Edge::Arc {
            center,
            radius,
            turn,
            ..
        } => Edge::Arc {
            from,
            to,
            center,
            radius,
            turn,
        },
    }
}
fn rectangle(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Edge> {
    let p = [[x0, y0, 0.], [x1, y0, 0.], [x1, y1, 0.], [x0, y1, 0.]];
    (0..4).map(|i| line(p[i], p[(i + 1) % 4])).collect()
}
fn arc(center: [f64; 2], radius: f64, angle: f64, turn: f64) -> Edge {
    let at = |a: f64| {
        [
            center[0] + radius * a.cos(),
            center[1] + radius * a.sin(),
            0.,
        ]
    };
    Edge::Arc {
        from: at(angle),
        to: at(angle + turn),
        center,
        radius,
        turn,
    }
}
fn circle(center: [f64; 2], radius: f64) -> Vec<Edge> {
    // A reference circle uses two directed semicircles; its two vertices are analytic ±X.
    vec![arc(center, radius, 0., PI), arc(center, radius, PI, PI)]
}
fn cap(z: f64, outward: f64, loops: &[Vec<Edge>]) -> Face {
    Face {
        surface: Surface::Plane {
            origin: [0., 0., z],
            outward: [0., 0., outward],
        },
        loops: loops
            .iter()
            .map(|l| {
                let l: Vec<_> = l.iter().map(|e| at_z(e, z)).collect();
                if outward > 0. { l } else { reversed(&l) }
            })
            .collect(),
    }
}
fn walls(loop_: &[Edge], z: [f64; 2]) -> Vec<Face> {
    // The references below have either a whole two-semicircle cylinder or individual walls.
    if let [
        Edge::Arc {
            center,
            radius,
            turn,
            ..
        },
        Edge::Arc { center: c, .. },
    ] = loop_
        && center == c
        && (turn.abs() - PI).abs() < 1e-12
    {
        return vec![Face {
            surface: Surface::Cylinder {
                center: *center,
                radius: *radius,
                outward: *turn > 0.,
                tolerance: 2e-14,
            },
            loops: vec![
                loop_.iter().map(|e| at_z(e, z[0])).collect(),
                reversed(&loop_.iter().map(|e| at_z(e, z[1])).collect::<Vec<_>>()),
            ],
        }];
    }
    loop_
        .iter()
        .map(|e| {
            let [from, to] = ends(e);
            let surface = match *e {
                Edge::Line { .. } => {
                    let d = [to[0] - from[0], to[1] - from[1]];
                    let n = d[0].hypot(d[1]);
                    Surface::Plane {
                        origin: from,
                        outward: [d[1] / n, -d[0] / n, 0.],
                    }
                }
                Edge::Arc {
                    center,
                    radius,
                    turn,
                    ..
                } => Surface::Cylinder {
                    center,
                    radius,
                    outward: turn > 0.,
                    tolerance: 2e-14,
                },
            };
            let low = at_z(e, z[0]);
            let high = at_z(e, z[1]);
            Face {
                surface,
                loops: vec![vec![
                    low.clone(),
                    line(ends(&low)[1], ends(&high)[1]),
                    reverse(&high),
                    line(ends(&high)[0], ends(&low)[0]),
                ]],
            }
        })
        .collect()
}
fn extrusion(loops: Vec<Vec<Edge>>, z: [f64; 2]) -> Vec<Face> {
    let mut faces = vec![cap(z[0], -1., &loops), cap(z[1], 1., &loops)];
    for loop_ in &loops {
        faces.extend(walls(loop_, z));
    }
    faces
}
fn decimal(v: &serde_json::Value) -> f64 {
    v.as_str().unwrap().parse().unwrap()
}
fn prepared(text: &str) -> PreparedCaseIR {
    serde_json::from_str(text).unwrap()
}
fn vik() -> PreparedCaseIR {
    prepared(include_str!(
        "../../tests/fixtures/pcb-source/vik-splitter-prepared.json"
    ))
}
fn slot() -> PreparedCaseIR {
    prepared(include_str!(
        "../../tests/fixtures/pcb-source/back-offset-slot-prepared.json"
    ))
}
fn vik_reference() -> Vec<Face> {
    let oracle: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/pcb-source/vik-splitter-expectations.json"
    ))
    .unwrap();
    // The unchanged Decimal oracle was computed from authored KiCad three-point arcs. Reflect
    // KiCad Y about the original board origin; bridge the four authored arcs with straight lines.
    let arcs: Vec<_> = oracle["arc_supports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            arc(
                [
                    decimal(&a["center_kicad"][0]) - 81.584194,
                    110.727271 - decimal(&a["center_kicad"][1]),
                ],
                decimal(&a["radius_mm"]),
                -decimal(&a["start_radians_kicad"]),
                -decimal(&a["sweep_radians_kicad"]),
            )
        })
        .collect();
    let mut outline = vec![];
    for i in 0..4 {
        outline.push(arcs[i].clone());
        outline.push(line(ends(&arcs[i])[1], ends(&arcs[(i + 1) % 4])[0]));
    }
    let mut loops = vec![reversed(&outline)];
    for d in oracle["round_drills"].as_array().unwrap() {
        loops.push(reversed(&circle(
            [
                decimal(&d["center_kicad_mm"][0]) - 81.584194,
                110.727271 - decimal(&d["center_kicad_mm"][1]),
            ],
            decimal(&d["radius_mm"]),
        )));
    }
    let mut faces = extrusion(loops, [0., decimal(&oracle["thickness_mm"])]);
    for face in &mut faces {
        if let Surface::Cylinder { tolerance, .. } = &mut face.surface {
            // Preserve the retained VIK Decimal-source parameter comparison band.
            *tolerance = 5e-12;
        }
    }
    faces
}
fn slot_reference() -> Vec<Face> {
    // Authored drill: at + R(14°)*(-.3,.2), major/minor diameters 1.2/.8.
    let theta = 14_f64.to_radians();
    let (sin, cos) = theta.sin_cos();
    let center = [
        2.5601853694216103 - 0.3 * cos - 0.2 * sin,
        -6.083269619744623 - 0.3 * sin + 0.2 * cos,
    ];
    let a = [center[0] + 0.2 * cos, center[1] + 0.2 * sin];
    let b = [center[0] - 0.2 * cos, center[1] - 0.2 * sin];
    let right = arc(a, 0.4, theta + PI / 2., -PI);
    let left = arc(b, 0.4, theta - PI / 2., -PI);
    let hole = vec![
        right.clone(),
        line(ends(&right)[1], ends(&left)[0]),
        left.clone(),
        line(ends(&left)[1], ends(&right)[0]),
    ];
    extrusion(vec![rectangle(-10., -10., 10., 10.), hole], [0., 1.6])
}
fn output(name: &str, text: &str) {
    if let Some(path) = std::env::var_os("STEP_FIXTURE_OUTPUT") {
        let path = std::path::PathBuf::from(path);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join(format!("{name}.step")), text).unwrap();
    }
}
fn step(input: &PreparedCaseIR) -> String {
    let text = String::from_utf8(export_step(&build_case(input).unwrap()).unwrap()).unwrap();
    output(&input.body.id, &text);
    text
}
#[test]
fn vik_splitter_emitted_faces_match_authored_decimal_trims() {
    compare_fixture(&step(&vik()), &[("body", vik_reference())]).unwrap();
}
#[test]
fn reflected_slot_emitted_faces_match_authored_stadium() {
    compare_fixture(&step(&slot()), &[("body", slot_reference())]).unwrap();
}
#[test]
fn circle_and_half_disc_emitted_faces_match_analytic_trims() {
    let circle_input = prepared(include_str!(
        "../../tests/fixtures/pcb-source/circle-tracer.json"
    ));
    compare_fixture(
        &step(&circle_input),
        &[("body", extrusion(vec![circle([10., 8.], 2.)], [0., 2.]))],
    )
    .unwrap();
    let half = prepared(include_str!(
        "../../tests/fixtures/pcb-source/line-arc-tracer.json"
    ));
    let semicircle = arc([0., 0.], 2., -PI / 2., PI);
    let reference = [(
        "body",
        extrusion(
            vec![vec![
                semicircle.clone(),
                line(ends(&semicircle)[1], ends(&semicircle)[0]),
            ]],
            [0., 2.],
        ),
    )];
    let text = step(&half);
    compare_fixture(&text, &reference).unwrap();
    let records = super::helpers::StepRecords::parse(&text);
    assert_eq!(records.named("CIRCLE").count(), 2);
    let (_, circle) = records.named("CIRCLE").next().unwrap();
    let placement = records.args(super::helpers::id(&circle[1]), "AXIS2_PLACEMENT_3D");
    let axis = super::helpers::id(&placement[2]);
    let z = records.xyz(axis, "DIRECTION")[2];
    let opposite =
        super::helpers::replace_record(&text, axis, &format!("DIRECTION('', (0., 0., {:?}));", -z));
    assert!(
        compare_fixture(&opposite, &reference).is_err(),
        "opposite half of the circle"
    );
    let imported = super::helpers::assert_step_round_trip(&text, [[0., -2., 0.], [2., 2., 2.]], 4);
    assert!(imported.accuracy().mesh_closed_oriented);
}
#[test]
fn curved_products_keep_identity_without_widening_planar_reader() {
    let a = build_case(&vik()).unwrap();
    let b = build_case(&slot()).unwrap();
    let text = String::from_utf8(
        export_step_bodies(&[
            StepBody {
                id: "vik",
                name: "Vik splitter",
                model: &a,
            },
            StepBody {
                id: "slot",
                name: "Slot",
                model: &b,
            },
        ])
        .unwrap(),
    )
    .unwrap();
    let children = super::helpers::assembly_child_geometry(&text);
    compare_fixture(
        &children,
        &[("vik", vik_reference()), ("slot", slot_reference())],
    )
    .unwrap();
    assert_eq!(
        direct_product_solid_counts(&children).unwrap(),
        [
            ("slot".into(), "Slot".into(), 1),
            ("vik".into(), "Vik splitter".into(), 1)
        ]
    );
    assert!(matches!(
        crate::step_accuracy::product_solid_counts(&children),
        Err(crate::step_accuracy::Error::Unsupported)
    ));
    // Reverse all numeric IDs, including the relative order of the two B-reps. Matching
    // follows product ownership and directed geometry, rather than serialization numbers.
    let mut renumbered = String::new();
    let mut chars = children.chars().peekable();
    while let Some(c) = chars.next() {
        renumbered.push(c);
        if c == '#' {
            let mut digits = String::new();
            while chars.peek().is_some_and(char::is_ascii_digit) {
                digits.push(chars.next().unwrap());
            }
            if !digits.is_empty() {
                renumbered.push_str(&(1_000_000 - digits.parse::<u64>().unwrap()).to_string());
            }
        }
    }
    compare_fixture(
        &renumbered,
        &[("vik", vik_reference()), ("slot", slot_reference())],
    )
    .unwrap();
    assert_eq!(
        direct_product_solid_counts(&renumbered).unwrap(),
        direct_product_solid_counts(&children).unwrap()
    );
    let wrong_owners = children
        .replace("PRODUCT('vik',", "PRODUCT('temporary',")
        .replace("PRODUCT('slot',", "PRODUCT('vik',")
        .replace("PRODUCT('temporary',", "PRODUCT('slot',");
    assert_ne!(wrong_owners, children);
    assert!(
        compare_fixture(
            &wrong_owners,
            &[("vik", vik_reference()), ("slot", slot_reference())]
        )
        .is_err()
    );
    output("combined-pcb", &text);
}

fn gasket_reference() -> Vec<Face> {
    // gasketed-pair.prepared.json: 60×40 exterior, 52×32 cavity, groove between
    // inset rectangles 1 and 2, depth .5 at the tray's z=8 rim. No output-derived data.
    let outer = rectangle(0., 0., 60., 40.);
    let cavity = rectangle(4., 4., 56., 36.);
    let groove_outer = rectangle(1., 1., 59., 39.);
    let groove_inner = rectangle(2., 2., 58., 38.);
    let mut faces = vec![
        cap(0., -1., std::slice::from_ref(&outer)),
        cap(2., 1., std::slice::from_ref(&cavity)),
        cap(7.5, 1., &[groove_outer.clone(), reversed(&groove_inner)]),
        cap(8., 1., &[outer.clone(), reversed(&groove_outer)]),
        cap(8., 1., &[groove_inner.clone(), reversed(&cavity)]),
    ];
    for (loop_, z) in [
        (outer, [0., 8.]),
        (reversed(&cavity), [2., 8.]),
        (reversed(&groove_outer), [7.5, 8.]),
        (groove_inner, [7.5, 8.]),
    ] {
        faces.extend(walls(&loop_, z));
    }
    faces
}

fn gasket_lid_reference() -> Vec<Face> {
    // The authored lid is the tray reflected across z=10: its rim is z=12 and roof z=20.
    gasket_reference()
        .into_iter()
        .map(|mut face| {
            let Surface::Plane { origin, outward } = &mut face.surface else {
                unreachable!()
            };
            origin[2] = 20. - origin[2];
            outward[2] = -outward[2];
            for loop_ in &mut face.loops {
                for e in loop_.iter_mut() {
                    let Edge::Line { from, to } = e else {
                        unreachable!()
                    };
                    from[2] = 20. - from[2];
                    to[2] = 20. - to[2];
                }
                *loop_ = reversed(loop_);
            }
            face
        })
        .collect()
}

#[test]
fn current_assembled_gasket_pair_keeps_placed_faces_and_material() {
    let assembly: PreparedCaseAssemblyIR = serde_json::from_str(include_str!(
        "../../tests/fixtures/layered/gasketed-pair.prepared.json"
    ))
    .unwrap();
    let models: Vec<_> = assembly
        .bodies
        .iter()
        .map(|input| build_case(input).unwrap())
        .collect();
    let bodies: Vec<_> = assembly
        .bodies
        .iter()
        .zip(&models)
        .map(|(input, model)| StepBody {
            id: &input.body.id,
            name: &input.body.name,
            model,
        })
        .collect();
    let text = String::from_utf8(export_step_bodies(&bodies).unwrap()).unwrap();
    let reference = [
        ("gasket-tray", gasket_reference()),
        ("gasket-lid", gasket_lid_reference()),
    ];
    let imported = crate::step::import_step(text.as_bytes().to_vec()).unwrap();
    assert_eq!(imported.bounds(), [[0., 0., 0.], [60., 40., 20.]]);
    assert_eq!(imported.occurrence_count(), 2);
    assert_eq!(
        imported.face_occurrences().len(),
        reference
            .iter()
            .map(|(_, faces)| faces.len())
            .sum::<usize>(),
    );
    let children = super::helpers::assembly_child_geometry(&text);
    compare_fixture(&children, &reference).unwrap();
    assert_eq!(
        direct_product_solid_counts(&children).unwrap(),
        [
            ("gasket-lid".into(), "gasket-lid".into(), 1),
            ("gasket-tray".into(), "gasket-tray".into(), 1),
        ]
    );
    // Independent planar reader measures these actual bytes, rather than a kernel mesh.
    let solids = crate::step_accuracy::inspect(&children).unwrap();
    assert_eq!(solids.len(), 2);
    for (solid, z) in solids.iter().zip([0., 12.]) {
        // 60*40*8 - 52*32*6 - (58*38 - 56*36)*.5 = 9122 mm³.
        assert!((solid.volume - 9122.).abs() < 1e-8);
        assert_eq!(solid.bounds, [[0., 0., z], [60., 40., z + 8.]]);
        let groove_z = if z == 0. { 7.75 } else { 12.25 };
        for (point, material) in [
            ([1.5, 20., groove_z], false),
            ([0.5, 20., groove_z], true),
            ([3., 20., groove_z], true),
            ([30., 20., z + 3.], false),
        ] {
            assert_eq!(solid.contains(point), material);
        }
    }
    let shifted = super::helpers::map_points(&children, |mut p| {
        p[2] += 1.;
        p
    });
    assert!(compare_fixture(&shifted, &reference).is_err());
    let wrong_depth = super::helpers::map_points(&children, |mut p| {
        if p[2] == 7.5 {
            p[2] = 7.25;
        }
        p
    });
    assert!(compare_fixture(&wrong_depth, &reference).is_err());
    output("gasket-pair", &text);
}
