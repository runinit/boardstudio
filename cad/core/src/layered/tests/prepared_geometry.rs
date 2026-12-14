use super::*;

#[test]
fn pcb_polygon_outline_and_authored_round_drill_are_exact() {
    let input: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/pcb-simple.json"
    ))
    .unwrap();
    let (model, step) = verify(
        &input,
        512. - 1.6 * std::f64::consts::PI,
        [[0., 0., 0.], [20., 16., 1.6]],
        &[
            ([10., 8., 0.8], false),
            ([11.2, 8., 0.8], true),
            ([1., 1., 0.8], true),
            ([10., 8., 1.7], false),
        ],
        1,
        0,
    );
    assert_eq!(
        model.test_solids()[0]
            .boundaries()
            .iter()
            .flatten()
            .filter(|f| matches!(f.surface(), Surface::RevolutionSurface(_)))
            .count(),
        1
    );
    assert_eq!(cylinder_senses(&step), vec![(1., false)]);
}
#[test]
fn pcb_nonconvex_polygon_with_diagonal_and_multiple_drills_is_exact() {
    let input: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/pcb-nonconvex.json"
    ))
    .unwrap();
    // Rectangle30x10 plus trapezoid(15+10)x10/2 gives425mm2; drills remove1.8125*pi.
    let (model, step) = verify(
        &input,
        680. - 2.9 * std::f64::consts::PI,
        [[0., 0., 0.], [30., 20., 1.6]],
        &[
            ([5., 5., 0.8], false),
            ([25., 5., 0.8], false),
            ([5., 15., 0.8], false),
            ([6.2, 5., 0.8], true),
            ([11., 11., 0.8], true),
            ([25., 15., 0.8], false),
        ],
        3,
        0,
    );
    let solids = model.test_solids();
    let shell = &solids[0].boundaries()[0];
    assert_eq!(
        shell
            .iter()
            .filter(|f| matches!(f.surface(), Surface::Plane(_)))
            .count(),
        8
    );
    assert_eq!(
        shell
            .iter()
            .filter(|f| matches!(f.surface(), Surface::RevolutionSurface(_)))
            .count(),
        3
    );
    assert_eq!(
        cylinder_senses(&step),
        vec![(0.5, false), (0.75, false), (1., false)]
    );
}
#[test]
fn out_of_range_body_interval_is_rejected_before_layer_assembly() {
    let mut input = without_hole(plate());
    input.body.id = "collapsed-pcb-elevation".into();
    input.body.z = Some(1e17);
    input.body.thickness = 1.;
    let error = build_layered_case(&input)
        .err()
        .expect("body height cannot collapse at its elevation");
    assert!(
        error.contains("collapsed-pcb-elevation") && error.contains("beyond"),
        "{error}"
    );
}

#[test]
fn prepared_wall_support_and_round_seat_preserve_clipped_circular_wall() {
    let input: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/wall-support-seat.prepared.json"
    ))
    .unwrap();
    let strip_area = 2. * ((1.6_f64 * 1.6 - 1.).sqrt() + 1.6 * 1.6 * (1. / 1.6_f64).asin());
    let (_, step) = verify(
        &input,
        2832. - 3. * strip_area,
        [[0., 0., 0.], [30., 20., 10.]],
        &[
            ([4., 10., 4.], true),
            ([7., 10., 4.], false),
            ([10., 1., 5.], false),
            ([10., 1., 3.], true),
            ([12., 1., 5.], true),
        ],
        2,
        0,
    ); // Two disconnected cylinder patches on opposite sides of the clipped circle.
    assert_eq!(
        cylinder_senses(&step),
        vec![(1.6, false), (1.6, false)],
        "authored radius must set the exact native cylinder, not a reconstructed endpoint radius"
    );
}

#[test]
fn prepared_concave_gasket_pair_keeps_nested_material_and_notch() {
    let assembly: PreparedCaseAssemblyIR = serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/concave-gasket.prepared.json"
    ))
    .unwrap();
    // L-shaped area3900; cavity72*52-30*30=2844; groove3624-3356=268.
    for input in assembly.bodies {
        let z = input.body.z.unwrap();
        let groove_z = if input.body.id == "gasket-tray" {
            7.75
        } else {
            12.25
        };
        verify(
            &input,
            14002.,
            [[0., 0., z], [80., 60., z + 8.]],
            &[
                ([1.5, 20., groove_z], false),
                ([0.5, 20., groove_z], true),
                ([3., 20., groove_z], true),
                ([20., 20., z + 3.], false),
                ([60., 40., z + 1.], false),
            ],
            0,
            0,
        );
    }
}

#[test]
fn prepared_internal_gasket_inventory() {
    let expectations: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/internal-independent-expectations.json"
    ))
    .unwrap();
    let mut work_items = vec![];
    for name in [
        "rectangle",
        "countersunk",
        "downward-boss",
        "rotated-concave",
        "split",
    ] {
        let path = format!(
            "{}/tests/fixtures/layered/internal-gasket-v1/{name}.prepared.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let assembly: PreparedCaseAssemblyIR =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        for input in assembly.bodies {
            work_items.push((name, input));
        }
    }
    let failures: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = work_items
            .into_iter()
            .map(|(name, input)| {
                let expectations = &expectations;
                scope.spawn(move || -> Option<String> {
                    match build_layered_case(&input) {
                        Ok(model) => {
                            let expected = &expectations["fixtures"][name][&input.body.id];
                            let stocks = input
                                .body
                                .ops
                                .iter()
                                .filter(|op| matches!(op, BodyOp::Extrude { .. }))
                                .count();
                            assert_eq!(model.test_solids().len(), stocks);
                            let mut meshes = vec![];
                            for solid in model.test_solids() {
                                check_solid(solid);
                                for shell in solid.boundaries() {
                                    meshes.push(
                                        shell_to_polygon_strict(shell, 1e-3)
                                            .expect("every internal face tessellates"),
                                    );
                                }
                            }
                            let volume: f64 = meshes.iter().map(|mesh| mesh.volume()).sum();
                            let target = expected["volume"].as_f64().unwrap();
                            assert!(
                                (volume - target).abs() < 0.2,
                                "{name}/{} volume {volume} != independent {target}",
                                input.body.id
                            );
                            let solids = model.test_solids();
                            let points = solids
                                .iter()
                                .flat_map(Solid::boundaries)
                                .flat_map(|shell| shell.vertex_iter())
                                .map(|vertex| vertex.point());
                            for (side, row) in point_bounds(points).into_iter().enumerate() {
                                for (axis, value) in row.into_iter().enumerate() {
                                    let target = expected["bounds"][side][axis].as_f64().unwrap();
                                    assert!((value - target).abs() < 1e-10);
                                }
                            }
                            for probe in expected["probes"].as_array().unwrap() {
                                let point = Point3::new(
                                    probe[0][0].as_f64().unwrap(),
                                    probe[0][1].as_f64().unwrap(),
                                    probe[0][2].as_f64().unwrap(),
                                );
                                let target = if probe[1].as_bool().unwrap() { 1. } else { 0. };
                                assert!(
                                    (mesh_winding(&meshes, point) - target).abs() < 1e-8,
                                    "{name}/{} probe {point:?}",
                                    input.body.id
                                );
                            }
                            crate::profile::mesh_profile(&model).expect("existing mesh path");
                            let step = crate::export::export_step(&model)
                                .expect("existing exact STEP path");
                            retain_evidence(
                                &format!(
                                    "internal-step/{name}-{}.step",
                                    input.body.id.replace(':', "_")
                                ),
                                &step,
                            );
                            None
                        }
                        Err(error) => Some(format!("{name}/{}: {error}", input.body.id)),
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().unwrap())
            .collect()
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn near_concentric_distinct_sources_are_not_declared_coincident() {
    let mut input = without_hole(plate());
    input.body.ops.extend([
        subtract_cylinder("first-circle", 10., 8., 1., 0., 4.),
        subtract_cylinder("distinct-circle", 10., 8., 1. + 0.5e-11, 0., 4.),
    ]);
    let error = build_layered_case(&input)
        .err()
        .expect("distinct authored circles must not be silently coincident");
    assert!(error.contains("unproved coincidence"), "{error}");
    if let Some(BodyOp::SubtractCylinder { at, radius, .. }) = input.body.ops.last_mut() {
        at.x += 1e-11;
        *radius = 1.;
    }
    let error = build_layered_case(&input)
        .err()
        .expect("nearby authored axes must not be declared coincident");
    assert!(error.contains("unproved coincidence"), "{error}");
}

#[test]
fn exactly_coincident_authored_seats_keep_one_native_cylinder() {
    let mut input = without_hole(plate());
    input.body.ops.extend([
        subtract_cylinder("first", 10., 8., 1., 0., 4.),
        subtract_cylinder("second", 10., 8., 1., 0., 4.),
    ]);
    verify(
        &input,
        1280. - 4. * std::f64::consts::PI,
        [[0., 0., 0.], [20., 16., 4.]],
        &[([10., 8., 2.], false), ([12., 8., 2.], true)],
        1,
        0,
    );
}

#[test]
fn rotated_notched_wall_is_one_authored_plane() {
    let angle = 0.3_f64;
    let (sine, cosine) = angle.sin_cos();
    let rotate = |point: &mut Vec2| {
        let (x, y) = (point.x, point.y);
        point.x = x * cosine - y * sine;
        point.y = x * sine + y * cosine;
    };
    let mut input = without_hole(plate());
    let mut outer = rectangle(0., 0., 20., 16.);
    for point in &mut outer {
        rotate(point);
    }
    let mut at = Vec2 { x: 10., y: 0. };
    rotate(&mut at);
    input.body.ops = vec![
        extrude("stock", ExactRing::from_polygon(&outer), 0., 4.),
        subtract_cylinder("rotated-wall-notch", at.x, at.y, 1., 1., 3.),
    ];
    let retained: PreparedCaseIR = serde_json::from_str(include_str!(
        "../../../tests/fixtures/layered/rotated-wall-notch.json"
    ))
    .unwrap();
    // Cover the exact typed RED and the normal JSON seam without changing decoder features.
    assert_eq!(input, retained);
    let model = build_layered_case(&input).expect("rotated wall with finite-height notch");
    let outward = Vector3::new(sine, -cosine, 0.);
    let count=model.test_solids()[0].boundaries()[0].iter().filter(|face| matches!(face.oriented_surface(),Surface::Plane(plane) if plane.normal().normalize().dot(outward)>1.-1e-12)).count();
    assert_eq!(
        count, 1,
        "one connected authored wall plane, including the boundary around its notch"
    );
    let sample = |x: f64, y: f64, z: f64| [x * cosine - y * sine, x * sine + y * cosine, z];
    verify(
        &input,
        1280. - std::f64::consts::PI,
        [
            [-16. * sine, 0., 0.],
            [20. * cosine, 20. * sine + 16. * cosine, 4.],
        ],
        &[
            (sample(10., 0.5, 2.), false),
            (sample(10., 1.5, 2.), true),
            (sample(10., 0.5, 0.5), true),
            (sample(10., -0.5, 2.), false),
        ],
        1,
        0,
    );
    let exact = crate::export::export_step(&model).unwrap();
    retain_evidence("rotated-step.step", &exact);
}

// Wave 4 section parity: real generated overlap/USB/wedge/seam/Sandwich bodies
// (dumped from mechanical resolve + kernel prepare via body-preview's
// `dump_wave4_cad_fixtures`) must build exact closed solids with matching USB
// air corridors, seam grooves, wedge clips, and Sandwich notch vs roof
// sections, exporting clean STEP (no B-splines) and watertight STL.

fn wave4_assembly(name: &str) -> PreparedCaseAssemblyIR {
    let path = format!(
        "{}/tests/fixtures/layered/wave4/{name}.prepared.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}")),
    )
    .unwrap_or_else(|e| panic!("parse {path}: {e}"))
}

fn ring_center(ring: &ExactRing) -> Vec2 {
    let mut pts = vec![ring.start];
    for seg in &ring.segments {
        match seg {
            RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
        }
    }
    Vec2 {
        x: pts.iter().map(|p| p.x).sum::<f64>() / pts.len() as f64,
        y: pts.iter().map(|p| p.y).sum::<f64>() / pts.len() as f64,
    }
}

// Wall-band USB probe: center X, 1 mm inside the outer face (the ring center
// falls inside the interior opening air, which stays air with or without the
// cut; the wall band proves the cut removed stock).
fn wall_usb_probe(ring: &ExactRing, z0: f64, z1: f64) -> [f64; 3] {
    let mut pts = vec![ring.start];
    for seg in &ring.segments {
        match seg {
            RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
        }
    }
    let cx = pts.iter().map(|p| p.x).sum::<f64>() / pts.len() as f64;
    let wall_y = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) - 1.0;
    [cx, wall_y, (z0 + z1) / 2.0]
}

// Wall-band seam probe: quadrant mid-X, 0.5 mm inside the outer wall face
// (bottom quadrants probe the bottom wall, top quadrants the top wall).
fn wall_seam_probe(ring: &ExactRing, z0: f64, z1: f64) -> [f64; 3] {
    let mut pts = vec![ring.start];
    for seg in &ring.segments {
        match seg {
            RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
        }
    }
    let (mut x0, mut y0, mut x1, mut y1) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for p in &pts {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let cx = (x0 + x1) / 2.0;
    // Top quadrants (max_y near outer top 54.5) probe 0.5 below the outer face;
    // bottom quadrants probe 0.5 above it.
    let wall_y = if y1 > 50.0 { y1 - 0.5 } else { y0 + 0.5 };
    [cx, wall_y, (z0 + z1) / 2.0]
}

fn port_cuts(input: &PreparedCaseIR) -> Vec<(&ExactRing, f64, f64)> {
    input
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            } => Some((ring, *z_min, *z_max)),
            _ => None,
        })
        .collect()
}

fn seam_cuts(input: &PreparedCaseIR) -> Vec<(&ExactRing, f64, f64)> {
    input
        .body
        .ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractPrism {
                ring,
                z_min,
                z_max,
                semantic: Some(FeatureSemantic::GasketSeat),
                ..
            } => Some((ring, *z_min, *z_max)),
            _ => None,
        })
        .collect()
}

fn check_exact_body(input: &PreparedCaseIR) -> crate::profile::ExactModel {
    let model = build_layered_case(input).expect("wave4 exact build");
    assert_eq!(model.test_solids().len(), 1, "one material solid");
    let solid = &model.test_solids()[0];
    check_solid(solid);
    crate::profile::mesh_profile(&model).expect("production mesh path");
    let step = step_text(&model);
    assert!(
        !step.contains("B_SPLINE_SURFACE"),
        "rectangular USB/seam sections stay analytic"
    );
    let stl = crate::export::export_stl_with_report(&model, Default::default())
        .expect("watertight STL")
        .1;
    assert!(stl.watertight_f32 && stl.manifold_f32 && stl.triangles > 0);
    assert!(stl.volume_cm3 > 0.0);
    model
}

fn tessellated(input_mesh: &crate::profile::ExactModel) -> Vec<PolygonMesh> {
    input_mesh
        .test_solids()
        .iter()
        .flat_map(|solid| solid.boundaries().iter())
        .map(|shell| shell_to_polygon_strict(shell, 1e-3).expect("tessellate"))
        .collect()
}

#[test]
fn wave4_overlap_usb_wedge_and_seam_sections_are_exact() {
    for name in [
        "rigid-overlap-usb",
        "gasket-overlap-usb",
        "wedge-overlap-usb",
        "seam-overlap-usb",
    ] {
        let assembly = wave4_assembly(name);
        assert!(!assembly.bodies.is_empty(), "{name}: no bodies");
        for input in &assembly.bodies {
            let model = check_exact_body(input);
            let meshes = tessellated(&model);
            // Every USB wall band is air in the exact solid.
            for (ring, z0, z1) in port_cuts(input) {
                let probe = wall_usb_probe(ring, z0, z1);
                let winding = mesh_winding(&meshes, Point3::from(probe));
                assert!(
                    winding.abs() < 1e-8,
                    "{name}/{} usb air winding {winding}",
                    input.body.id
                );
            }
            // Every seam groove wall band is air (centroids fall in cavity air).
            for (ring, z0, z1) in seam_cuts(input) {
                let probe = wall_seam_probe(ring, z0, z1);
                let winding = mesh_winding(&meshes, Point3::from(probe));
                assert!(
                    winding.abs() < 1e-8,
                    "{name}/{} seam air winding {winding}",
                    input.body.id
                );
            }
        }
        // Structural assertions per fixture.
        let top = assembly
            .bodies
            .iter()
            .find(|b| b.body.id == "top-case")
            .unwrap_or_else(|| panic!("{name}: no top-case"));
        assert!(
            top.body.ops.iter().any(|op| matches!(op,
                BodyOp::Extrude { id, holes, .. } if id == "overlap-skirt:0" && holes.len() == 1)),
            "{name}: missing skirt ring"
        );
        assert!(
            !port_cuts(top).is_empty(),
            "{name}: skirt carries no USB cut"
        );
        if name == "wedge-overlap-usb" {
            assert!(
                top.body.ops.iter().any(|op| matches!(op,
                    BodyOp::ClipPlane { id, .. } if id.contains("overlap-skirt-clip"))),
                "wedged skirt carries no ClipPlane trim"
            );
        }
        if name == "seam-overlap-usb" {
            let bottom = assembly
                .bodies
                .iter()
                .find(|b| b.body.id == "bottom")
                .expect("seamed bottom");
            assert!(!seam_cuts(bottom).is_empty(), "bottom carries no seam seat");
        }
    }
}

#[test]
fn wave4_sandwich_low_notch_vs_raised_roof_sections() {
    let low = wave4_assembly("sandwich-low-notch");
    let raised = wave4_assembly("sandwich-raised-roof");
    for (label, assembly) in [("low", &low), ("raised", &raised)] {
        for input in &assembly.bodies {
            check_exact_body(input);
        }
        let _ = label;
    }
    let low_bezel = low
        .bodies
        .iter()
        .find(|b| b.body.id == "layer:bezel")
        .expect("low bezel");
    let raised_bezel = raised
        .bodies
        .iter()
        .find(|b| b.body.id == "layer:bezel")
        .expect("raised bezel");
    // Wall-band probes: 1 mm inside the outer face so the sample sits in the
    // 2 mm top wall (the ring center falls inside the frame opening air).
    let wall_probe = |ring: &ExactRing| {
        let mut pts = vec![ring.start];
        for seg in &ring.segments {
            match seg {
                RingSegment::Line { end } | RingSegment::Arc { end, .. } => pts.push(*end),
            }
        }
        let cx = pts.iter().map(|p| p.x).sum::<f64>() / pts.len() as f64;
        let wall_y = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max) - 1.0;
        (cx, wall_y)
    };
    // Low profile opens the USB to the top edge (no roof film).
    if let Some((ring, _, cz1)) = port_cuts(low_bezel).first() {
        let top = low_bezel.body.z.unwrap() + low_bezel.body.thickness;
        assert!(
            (cz1 - top).abs() < 0.05 || *cz1 >= top - 0.05,
            "low cut {cz1} vs top {top}: must open to the top edge"
        );
        let model = build_layered_case(low_bezel).unwrap();
        let meshes = tessellated(&model);
        let (cx, wall_y) = wall_probe(ring);
        material(&meshes[0], [cx, wall_y, top - 0.1], false);
    }
    // Raised profile keeps a printable roof above the corridor.
    if let Some((ring, _, cz1)) = port_cuts(raised_bezel).first() {
        let top = raised_bezel.body.z.unwrap() + raised_bezel.body.thickness;
        if *cz1 < top - 0.05 {
            let model = build_layered_case(raised_bezel).unwrap();
            let meshes = tessellated(&model);
            let (cx, wall_y) = wall_probe(ring);
            material(&meshes[0], [cx, wall_y, (cz1 + top) / 2.0], true);
        }
    }
}

#[test]
fn wave4_mcu_socket_usb_datums_differ_by_5mm_in_exact_solids() {
    let direct = wave4_assembly("mcu-direct");
    let header = wave4_assembly("mcu-header");
    let usb_center_z = |assembly: &PreparedCaseAssemblyIR| {
        assembly
            .bodies
            .iter()
            .flat_map(|b| port_cuts(b).into_iter().map(|(_, z0, z1)| (z0 + z1) / 2.0))
            .next()
            .expect("mcu usb cut")
    };
    let (z_direct, z_header) = (usb_center_z(&direct), usb_center_z(&header));
    assert!(
        (z_header - z_direct - 5.0).abs() < 0.35,
        "socket USB datum {z_direct} vs {z_header} must differ by 5 mm"
    );
    for assembly in [&direct, &header] {
        for input in &assembly.bodies {
            let model = check_exact_body(input);
            let meshes = tessellated(&model);
            for (ring, z0, z1) in port_cuts(input) {
                let probe = wall_usb_probe(ring, z0, z1);
                let winding = mesh_winding(&meshes, Point3::from(probe));
                assert!(winding.abs() < 1e-8, "mcu usb air {winding}");
            }
        }
    }
}

#[test]
fn wave4_omitting_usb_or_seam_cuts_fails_section_probes() {
    // Mutation control: stripping PortCutout/GasketSeat ops must turn the
    // corridor/groove from air to material, so a CAD that ignored cuts fails.
    let assembly = wave4_assembly("seam-overlap-usb");
    let top = assembly
        .bodies
        .iter()
        .find(|b| b.body.id == "top-case")
        .expect("top-case");
    let (ring, z0, z1) = port_cuts(top)[0];
    let probe = wall_usb_probe(ring, z0, z1);
    let intact = tessellated(&build_layered_case(top).unwrap());
    assert!(mesh_winding(&intact, Point3::from(probe)).abs() < 1e-8);
    let mut stripped = top.clone();
    stripped.body.ops.retain(|op| {
        !matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::PortCutout),
                ..
            }
        )
    });
    stripped.body.id = "stripped-usb".into();
    let filled = tessellated(&build_layered_case(&stripped).unwrap());
    assert!((mesh_winding(&filled, Point3::from(probe)) - 1.0).abs() < 1e-8);
    let bottom = assembly
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .expect("bottom");
    // Pick the groove piece farthest from the USB corridor (the top-wall piece
    // overlaps the USB cut, which keeps it air even with the seat stripped).
    let usb_xy = {
        let (uring, _, _) = port_cuts(top)[0];
        let c = ring_center(uring);
        (c.x, c.y)
    };
    let (seam_ring, sz0, sz1) = seam_cuts(bottom)
        .into_iter()
        .max_by(|(a, _, _), (b, _, _)| {
            let da = {
                let c = ring_center(a);
                (c.x - usb_xy.0).powi(2) + (c.y - usb_xy.1).powi(2)
            };
            let db = {
                let c = ring_center(b);
                (c.x - usb_xy.0).powi(2) + (c.y - usb_xy.1).powi(2)
            };
            da.total_cmp(&db)
        })
        .expect("seam seat");
    let seam_probe = wall_seam_probe(seam_ring, sz0, sz1);
    let intact_bottom = tessellated(&build_layered_case(bottom).unwrap());
    assert!(mesh_winding(&intact_bottom, Point3::from(seam_probe)).abs() < 1e-8);
    let mut stripped_bottom = bottom.clone();
    stripped_bottom.body.ops.retain(|op| {
        !matches!(
            op,
            BodyOp::SubtractPrism {
                semantic: Some(FeatureSemantic::GasketSeat),
                ..
            }
        )
    });
    stripped_bottom.body.id = "stripped-seam".into();
    let filled_bottom = tessellated(&build_layered_case(&stripped_bottom).unwrap());
    assert!((mesh_winding(&filled_bottom, Point3::from(seam_probe)) - 1.0).abs() < 1e-8);
}
