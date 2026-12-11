use super::*;
use crate::test_support::*;

fn local_instance(id: &str) -> PhysicalBoardInstance {
    instance(
        id,
        "board",
        MechanicalConstructionOwnership::Local,
        Some(configuration("board")),
    )
}

fn doc(instances: Vec<PhysicalBoardInstance>, pairs: Vec<MechanicalMirrorPair>) -> ProjectDoc {
    let mut result = hardware(instances, None, HardwareTransport::None);
    result.pairs = pairs;
    document_with(board("board", vec![], 1.6), result)
}

fn feature(
    id: &str,
    kind: MechanicalFeatureKind,
    author: &str,
    value: MechanicalFeatureValue,
    members: &[(&str, &str, MechanicalFeatureState)],
) -> MechanicalFeature {
    MechanicalFeature {
        id: id.into(),
        kind,
        author: author.into(),
        value,
        members: members
            .iter()
            .map(|(instance_id, feature_id, state)| MechanicalFeatureMember {
                instance_id: (*instance_id).into(),
                feature_id: (*feature_id).into(),
                state: *state,
            })
            .collect(),
    }
}

fn linked_mount_feature(id: &str, author: &str, mount_id: &str, at: Vec2) -> MechanicalFeature {
    feature(
        id,
        MechanicalFeatureKind::Mount,
        author,
        MechanicalFeatureValue::Mount {
            mount: mount(mount_id, at.x, at.y),
        },
        &[
            ("left", mount_id, MechanicalFeatureState::Linked),
            ("right", mount_id, MechanicalFeatureState::Linked),
        ],
    )
}

fn consistent_pair(features: Vec<MechanicalFeature>) -> MechanicalMirrorPair {
    mirror_pair(
        "pair-left-right",
        ["left", "right"],
        pose(0.0, 0.0, 0.0),
        shared_construction(&configuration("board")),
        features,
    )
}

fn assert_same_direction(actual: f64, expected: f64) {
    let difference = (actual - expected).rem_euclid(180.0);
    assert!(
        difference < 1e-9 || (180.0 - difference) < 1e-9,
        "expected direction {expected}, got {actual}"
    );
}

fn assert_same_opening(actual: &MechanicalOpening, expected: &MechanicalOpening) {
    assert_eq!(actual.id, expected.id);
    assert_eq!(actual.z, expected.z);
    assert_eq!(actual.height, expected.height);
    assert_eq!(actual.vertices.len(), expected.vertices.len());
    for (actual, expected) in actual.vertices.iter().zip(expected.vertices.iter()) {
        assert_eq!(actual.id, expected.id);
        assert_point(actual.point, expected.point);
    }
}

#[test]
fn validate_accepts_a_consistent_pair() {
    let document = doc(
        vec![local_instance("left"), local_instance("right")],
        vec![consistent_pair(vec![linked_mount_feature(
            "feature-1",
            "left",
            "mount-1",
            Vec2 { x: 2.0, y: 3.0 },
        )])],
    );
    validate(&document).unwrap();
}

fn pair_doc(pair: MechanicalMirrorPair) -> ProjectDoc {
    doc(
        vec![local_instance("left"), local_instance("right")],
        vec![pair],
    )
}

/// A consistent pair whose one linked mount feature is edited by `edit`.
fn mount_pair_doc(edit: impl FnOnce(&mut MechanicalFeature)) -> ProjectDoc {
    let mut feature = linked_mount_feature("feature-1", "left", "mount-1", Vec2::default());
    edit(&mut feature);
    pair_doc(consistent_pair(vec![feature]))
}

#[test]
fn validate_rejects_each_inconsistent_pair_shape() {
    let mut duplicate_members = consistent_pair(vec![]);
    duplicate_members.members = ["left".into(), "left".into()];
    let mut unknown_member = consistent_pair(vec![]);
    unknown_member.members = ["left".into(), "ghost".into()];
    let second = mirror_pair(
        "pair-right-third",
        ["right", "third"],
        pose(0.0, 0.0, 0.0),
        shared_construction(&configuration("board")),
        vec![],
    );
    let two_pairs = doc(
        vec![
            local_instance("left"),
            local_instance("right"),
            local_instance("third"),
        ],
        vec![consistent_pair(vec![]), second],
    );
    let mut cases = vec![
        (
            "same physical instance twice",
            doc(vec![local_instance("left")], vec![duplicate_members]),
        ),
        (
            "not in the document",
            doc(vec![local_instance("left")], vec![unknown_member]),
        ),
        ("belongs to mechanical pairs", two_pairs),
        (
            "non-finite mount point",
            mount_pair_doc(|feature| {
                if let MechanicalFeatureValue::Mount { mount } = &mut feature.value {
                    mount.at.x = f64::NAN;
                }
            }),
        ),
        (
            "mismatched value",
            mount_pair_doc(|feature| feature.kind = MechanicalFeatureKind::Opening),
        ),
        (
            "not a pair member",
            mount_pair_doc(|feature| feature.author = "ghost".into()),
        ),
        (
            "one record per pair member",
            mount_pair_doc(|feature| {
                feature.members.pop();
            }),
        ),
        (
            "not a pair member",
            mount_pair_doc(|feature| feature.members[1].instance_id = "third".into()),
        ),
        (
            "the stored value is the linked value",
            mount_pair_doc(|feature| feature.members[0].state = MechanicalFeatureState::Omitted),
        ),
    ];
    for mapping in [
        pose(f64::NAN, 0.0, 0.0),
        pose(0.0, f64::INFINITY, 0.0),
        pose(0.0, 0.0, f64::NEG_INFINITY),
    ] {
        let pair = mirror_pair(
            "pair-left-right",
            ["left", "right"],
            mapping,
            shared_construction(&configuration("board")),
            vec![],
        );
        cases.push(("non-finite mapping", pair_doc(pair)));
    }
    let first = linked_mount_feature("feature-1", "left", "mount-1", Vec2::default());
    let mut same_id = linked_mount_feature("feature-1", "right", "mount-2", Vec2::default());
    same_id.members[0].feature_id = "other".into();
    same_id.members[1].feature_id = "other".into();
    cases.push((
        "more than one feature",
        pair_doc(consistent_pair(vec![first.clone(), same_id])),
    ));
    let same_member_id = linked_mount_feature("feature-2", "left", "mount-1", Vec2::default());
    cases.push((
        "not unique for physical instance",
        pair_doc(consistent_pair(vec![first, same_member_id])),
    ));

    for (fragment, document) in cases {
        let error = validate(&document).unwrap_err();
        assert!(error.contains(fragment), "expected {fragment:?}: {error}");
    }
}

#[test]
fn validate_enforces_construction_consistency_for_locally_owned_members() {
    // A locally owned member must already store the pair's shared subset.
    let mut member = configuration("board");
    member.plate_thickness = 9.0;
    let document = doc(
        vec![
            instance(
                "left",
                "board",
                MechanicalConstructionOwnership::Local,
                Some(member),
            ),
            local_instance("right"),
        ],
        vec![consistent_pair(vec![])],
    );
    let error = validate(&document).unwrap_err();
    assert!(error.contains("shared subset differs"), "{error}");

    // A pair-owned member takes the pair construction as authority, so its
    // stored shared subset is only an overlay base.
    let mut member = configuration("board");
    member.plate_thickness = 9.0;
    let document = doc(
        vec![
            instance(
                "left",
                "board",
                MechanicalConstructionOwnership::Pair,
                Some(member),
            ),
            local_instance("right"),
        ],
        vec![consistent_pair(vec![])],
    );
    validate(&document).unwrap();

    // A pair-owned member still needs a stored configuration for its local fields.
    let document = doc(
        vec![
            instance("left", "board", MechanicalConstructionOwnership::Pair, None),
            local_instance("right"),
        ],
        vec![consistent_pair(vec![])],
    );
    let error = validate(&document).unwrap_err();
    assert!(error.contains("pair-owned but has no stored"), "{error}");
}

#[test]
fn linked_mount_derives_the_reflected_counterpart_at_the_mapped_point() {
    let mapping = pose(10.0, 5.0, 90.0);
    let feature = linked_mount_feature("feature-1", "left", "mount-1", Vec2 { x: 2.0, y: 3.0 });
    let pair = mirror_pair(
        "pair-left-right",
        ["left", "right"],
        mapping,
        shared_construction(&configuration("board")),
        vec![feature.clone()],
    );

    let derived = counterpart(&pair, &feature, "left").unwrap().unwrap();
    assert_eq!(derived.instance_id, "right");
    assert_eq!(derived.feature_id, "mount-1");
    let MechanicalFeatureValue::Mount { mount: derived } = &derived.value else {
        panic!("a linked mount must derive a mount");
    };
    // `q = R(90) * (-2, 3) + (10, 5) = (-3, -2) + (10, 5)`.
    assert_point(derived.at, Vec2 { x: 7.0, y: 3.0 });
    assert_eq!(derived.id, "mount-1");
    assert_eq!(derived.kind, MountKind::Hole);
    assert_close(derived.hole_diameter, 2.2);

    // The orientation rule is `rotation - angle`: the direction the mount
    // carries about the map origin transforms that way (directions are modulo
    // 180 degrees under a reflection).
    let authored_direction = 3.0_f64.atan2(2.0).to_degrees();
    let derived_direction = (derived.at.y - mapping.at.y).atan2(derived.at.x - mapping.at.x);
    assert_same_direction(
        derived_direction.to_degrees(),
        super::super::pair::forward_angle(mapping, authored_direction),
    );
}

#[test]
fn asymmetric_opening_keeps_vertex_ids_reverses_winding_and_preserves_z_and_height() {
    let mapping = pose(0.0, 0.0, 0.0);
    let source = opening("opening-1");
    let feature = feature(
        "feature-1",
        MechanicalFeatureKind::Opening,
        "left",
        MechanicalFeatureValue::Opening {
            opening: source.clone(),
        },
        &[
            ("left", "opening-1", MechanicalFeatureState::Linked),
            ("right", "opening-1", MechanicalFeatureState::Linked),
        ],
    );
    let pair = mirror_pair(
        "pair-left-right",
        ["left", "right"],
        mapping,
        shared_construction(&configuration("board")),
        vec![feature.clone()],
    );

    let derived = counterpart(&pair, &feature, "left").unwrap().unwrap();
    let MechanicalFeatureValue::Opening { opening: derived } = &derived.value else {
        panic!("a linked opening must derive an opening");
    };
    let ids: Vec<&str> = derived
        .vertices
        .iter()
        .map(|vertex| vertex.id.as_str())
        .collect();
    assert_eq!(ids, ["v3", "v2", "v1", "v0"]);
    assert_eq!(derived.z, source.z);
    assert_eq!(derived.height, source.height);
    assert_point(derived.vertices[0].point, Vec2 { x: -1.0, y: 2.5 });
    assert_ne!(derived.points(), source.points());
    assert_same_opening(
        derived,
        &super::super::pair::reflect_opening(mapping, &source),
    );
}

#[test]
fn inverse_pose_matches_the_exact_inverse_map() {
    for mapping in [
        pose(12.5, -4.25, 0.0),
        pose(-3.25, 7.5, 37.5),
        pose(10.0, 5.0, 90.0),
    ] {
        let reverse = inverse_pose(mapping);
        for point in [
            Vec2 { x: 0.5, y: -1.25 },
            Vec2 { x: 3.0, y: 2.75 },
            Vec2 { x: -2.25, y: 4.5 },
        ] {
            assert_point(
                super::super::pair::forward(reverse, point),
                super::super::pair::inverse(mapping, point),
            );
            assert_point(
                super::super::pair::forward(mapping, super::super::pair::forward(reverse, point)),
                point,
            );
        }
    }
}

#[test]
fn forward_and_inverse_maps_round_trip_an_asymmetric_feature() {
    // Authoring on the second member derives through the exact inverse map.
    let mapping = pose(-4.5, 2.25, 37.5);
    let source = opening("opening-1");
    let feature = feature(
        "feature-1",
        MechanicalFeatureKind::Opening,
        "right",
        MechanicalFeatureValue::Opening {
            opening: source.clone(),
        },
        &[
            ("left", "opening-1", MechanicalFeatureState::Linked),
            ("right", "opening-1", MechanicalFeatureState::Linked),
        ],
    );
    let pair = mirror_pair(
        "pair-left-right",
        ["left", "right"],
        mapping,
        shared_construction(&configuration("board")),
        vec![feature.clone()],
    );

    let derived = counterpart(&pair, &feature, "right").unwrap().unwrap();
    assert_eq!(derived.instance_id, "left");
    let MechanicalFeatureValue::Opening { opening: derived } = &derived.value else {
        panic!("a linked opening must derive an opening");
    };
    assert_same_opening(
        derived,
        &super::super::pair::reflect_opening(inverse_pose(mapping), &source),
    );
    // An authoring half on the second member must use the inverse map; an
    // asymmetric fixture keeps the forward map from hiding here.
    assert_ne!(
        derived.points(),
        super::super::pair::reflect_opening(mapping, &source).points()
    );
    // Mapping the derived geometry back returns the authored opening, order
    // included, so a second reflection cannot hide in asymmetric geometry.
    assert_same_opening(
        &super::super::pair::reflect_opening(mapping, derived),
        &source,
    );

    // The authoring half's own derived is the stored value, unmapped.
    let back = counterpart(&pair, &feature, "left").unwrap().unwrap();
    assert_eq!(back.instance_id, "right");
    assert_same_opening(&source, &opening_value(&back.value));

    // The same round trip holds for an asymmetric mount.
    let mount_feature =
        linked_mount_feature("feature-2", "right", "mount-2", Vec2 { x: 1.5, y: -2.25 });
    let pair = mirror_pair(
        "pair-left-right",
        ["left", "right"],
        mapping,
        shared_construction(&configuration("board")),
        vec![mount_feature.clone()],
    );
    let derived = counterpart(&pair, &mount_feature, "right")
        .unwrap()
        .unwrap();
    let MechanicalFeatureValue::Mount { mount: derived } = &derived.value else {
        panic!("a linked mount must derive a mount");
    };
    assert_point(
        super::super::pair::forward(mapping, derived.at),
        Vec2 { x: 1.5, y: -2.25 },
    );
    assert_ne!(
        derived.at,
        super::super::pair::forward(mapping, Vec2 { x: 1.5, y: -2.25 })
    );
}

fn opening_value(value: &MechanicalFeatureValue) -> MechanicalOpening {
    match value {
        MechanicalFeatureValue::Opening { opening } => opening.clone(),
        other => panic!("expected an opening value, got {other:?}"),
    }
}

#[test]
fn same_pcb_opposite_flip_and_distinct_pcb_mappings_reflect_the_counterpart() {
    // One reused PCB with opposite physical flips: the mapping is the physical
    // reflection about the halves' shared vertical axis.
    let reused = mirror_pair(
        "pair-reused",
        ["left", "right"],
        pose(80.0, 0.0, 0.0),
        shared_construction(&configuration("board")),
        vec![],
    );
    let feature = linked_mount_feature("feature-1", "left", "mount-1", Vec2 { x: 10.0, y: 5.0 });
    let derived = counterpart(&reused, &feature, "left").unwrap().unwrap();
    let MechanicalFeatureValue::Mount { mount: derived } = &derived.value else {
        panic!("a linked mount must derive a mount");
    };
    assert_point(derived.at, Vec2 { x: 70.0, y: 5.0 });

    // Distinct PCBs carry a declared translation and rotation.
    let distinct = mirror_pair(
        "pair-distinct",
        ["left", "right"],
        pose(120.0, -5.0, 90.0),
        shared_construction(&configuration("board")),
        vec![],
    );
    let derived = counterpart(&distinct, &feature, "left").unwrap().unwrap();
    let MechanicalFeatureValue::Mount { mount: derived } = &derived.value else {
        panic!("a linked mount must derive a mount");
    };
    // `q = R(90) * (-10, 5) + (120, -5) = (-5, -10) + (120, -5)`.
    assert_point(derived.at, Vec2 { x: 115.0, y: -15.0 });
    assert_ne!(derived.at, Vec2 { x: 10.0, y: 5.0 });
}

#[test]
fn only_linked_members_derive_a_counterpart_and_local_and_omitted_records_stay() {
    let linked = linked_mount_feature("feature-1", "right", "mount-1", Vec2 { x: 2.0, y: 3.0 });
    let local = feature(
        "feature-2",
        MechanicalFeatureKind::Mount,
        "right",
        MechanicalFeatureValue::Mount {
            mount: mount("mount-2", 4.0, 5.0),
        },
        &[
            ("left", "mount-2", MechanicalFeatureState::Local),
            ("right", "mount-2", MechanicalFeatureState::Linked),
        ],
    );
    let omitted = feature(
        "feature-3",
        MechanicalFeatureKind::Mount,
        "right",
        MechanicalFeatureValue::Mount {
            mount: mount("mount-3", 2.0, 3.0),
        },
        &[
            ("left", "mount-3", MechanicalFeatureState::Omitted),
            ("right", "mount-3", MechanicalFeatureState::Linked),
        ],
    );
    let pair = consistent_pair(vec![linked.clone(), local.clone(), omitted.clone()]);

    for hidden in [&local, &omitted] {
        assert!(counterpart(&pair, hidden, "left").unwrap().is_none());
        assert!(counterpart(&pair, hidden, "right").unwrap().is_none());
    }
    let derived = counterpart(&pair, &linked, "right").unwrap().unwrap();
    assert_eq!(derived.instance_id, "left");
    assert_eq!(derived.feature_id, "mount-1");
    // An omitted member keeps its record even though it derives nothing.
    assert_eq!(
        member_state(&pair, "left", "mount-3"),
        Some(MechanicalFeatureState::Omitted)
    );
    assert_eq!(
        member_state(&pair, "right", "mount-3"),
        Some(MechanicalFeatureState::Linked)
    );
    assert!(counterpart(&pair, &linked, "ghost").is_err());
}

#[test]
fn mirror_support_mirrors_resolved_geometry_tangent_and_normal() {
    let mapping = pose(10.0, 5.0, 90.0);
    let support = MechanicalGasketSupport {
        fit_error: None,
        placement: Some(GasketPlacement::User),
        id: "support-1".into(),
        region_id: "region".into(),
        outline_key: "outline".into(),
        anchor: 0.25,
        at: Vec2 { x: 2.0, y: 3.0 },
        tangent: Vec2 { x: 1.0, y: 0.0 },
        normal: Vec2 { x: 0.0, y: 1.0 },
        length: 12.0,
        width: 3.0,
        z: 1.0,
        thickness: 0.5,
        pair_id: Some("pair-left-right".into()),
        mirror_axis: None,
        unlinked: false,
    };
    let mirrored = mirror_support(mapping, &support);
    assert_point(mirrored.at, Vec2 { x: 7.0, y: 3.0 });
    assert_point(mirrored.tangent, Vec2 { x: 0.0, y: -1.0 });
    assert_point(mirrored.normal, Vec2 { x: -1.0, y: 0.0 });
    assert_close(mirrored.length, support.length);
    assert_close(mirrored.width, support.width);
    assert_close(mirrored.z, support.z);
    assert_close(mirrored.thickness, support.thickness);
    assert_eq!(mirrored.id, support.id);
    assert_eq!(mirrored.region_id, support.region_id);
    assert_eq!(mirrored.anchor, support.anchor);
    assert_eq!(mirrored.placement, support.placement);

    // The mirrored frame stays perpendicular and the reverse pose restores it.
    let dot = mirrored.tangent.x * mirrored.normal.x + mirrored.tangent.y * mirrored.normal.y;
    assert_close(dot, 0.0);
    let restored = mirror_support(inverse_pose(mapping), &mirrored);
    assert_point(restored.at, support.at);
    assert_point(restored.tangent, support.tangent);
    assert_point(restored.normal, support.normal);
}

#[test]
fn mirror_rail_mirrors_resolved_geometry_tangent_normal_and_disc_centers() {
    let mapping = pose(10.0, 5.0, 90.0);
    let rail = ResolvedMagneticRail {
        id: "rail-1".into(),
        region_id: "region".into(),
        outline_key: "outline".into(),
        anchor: 0.25,
        at: Vec2 { x: 2.0, y: 3.0 },
        channel_center: Vec2 { x: 2.0, y: 5.5 },
        tangent: Vec2 { x: 1.0, y: 0.0 },
        normal: Vec2 { x: 0.0, y: 1.0 },
        length: 20.0,
        channel_width: 3.2,
        pocket_depth: 2.1,
        land_width: 8.6,
        lower_z_band: (-2.1, 0.0),
        upper_z_band: (0.0, 2.1),
        profile: MagneticRailProfile::DiscArray { spacing_mm: 5.0 },
        disc_centers: vec![Vec2 { x: -2.0, y: 5.5 }, Vec2 { x: 6.0, y: 5.5 }],
        placement: Some(GasketPlacement::User),
        pair_id: Some("pair-left-right".into()),
        mirror_axis: None,
        unlinked: false,
        fit_error: None,
    };
    let mirrored = mirror_rail(mapping, &rail);
    assert_point(mirrored.at, Vec2 { x: 7.0, y: 3.0 });
    assert_point(mirrored.channel_center, Vec2 { x: 4.5, y: 3.0 });
    assert_point(mirrored.tangent, Vec2 { x: 0.0, y: -1.0 });
    assert_point(mirrored.normal, Vec2 { x: -1.0, y: 0.0 });
    assert_eq!(mirrored.disc_centers.len(), 2);
    assert_point(mirrored.disc_centers[0], Vec2 { x: 4.5, y: 7.0 });
    assert_point(mirrored.disc_centers[1], Vec2 { x: 4.5, y: -1.0 });
    assert_close(mirrored.length, rail.length);
    assert_eq!(mirrored.profile, rail.profile);
    let restored = mirror_rail(inverse_pose(mapping), &mirrored);
    assert_point(restored.at, rail.at);
    assert_point(restored.channel_center, rail.channel_center);
    assert_point(restored.tangent, rail.tangent);
    assert_point(restored.normal, rail.normal);
    assert_point(restored.disc_centers[0], rail.disc_centers[0]);
    assert_point(restored.disc_centers[1], rail.disc_centers[1]);
}

#[test]
fn shared_construction_round_trips_the_shared_subset_and_leaves_local_fields_untouched() {
    let mut configuration = configuration("board");
    configuration.method = PlateMethod::Cnc;
    configuration.mount = MechanicalMount::Rigid;
    configuration.integrated_plate_frame = true;
    configuration.bottom_style = Some(MechanicalBottomStyle::Sheet);
    configuration.middle_frame = Some(true);
    configuration.plate_thickness = 7.0;
    configuration.plate_foam_thickness = 0.5;
    configuration.bottom_foam_thickness = 0.25;
    configuration.bottom_thickness = 3.0;
    configuration.plate_to_pcb = 4.0;
    configuration.wall_thickness = 2.5;
    configuration.clearance = 0.3;
    configuration.gasket = Some(Gasket {
        inset: 1.0,
        width: 2.0,
        depth: 3.0,
    });
    configuration.gasket_travel = Some(0.6);
    configuration.opening_allowance = Some(0.4);
    configuration.part_processes = Some(vec![part_process("plate")]);
    let mut internal_gasket = crate::mechanical::default_internal_gasket();
    internal_gasket.support_count = 7;
    configuration.internal_gasket = Some(internal_gasket);
    configuration.gasket_layout = Some(gasket_layout(vec![anchor("support-1")]));
    configuration.architecture = Some(EnclosureArchitecture::TwoPiece {
        spec: TwoPieceSpec {
            bezel_top_height: 8.5,
            bezel_margin: 3.0,
            bezel_overhang: 0.0,
            parting_seam_z: Some(0.0),
            lip: Some(AlignmentLipSpec {
                width: 1.2,
                height: 1.5,
                radial_clearance: 0.15,
                vertical_clearance: 0.2,
            }),
            blocker: None,
        },
    });
    configuration.attachments.weights.push(WeightBaySpec {
        id: "weight-1".into(),
        name: "Brass weight".into(),
        exposed: true,
        width: 80.0,
        depth: 30.0,
        thickness: 4.0,
        offset: Vec2 { x: 0.0, y: 0.0 },
    });
    configuration.exterior_profile = ExteriorProfileSpec {
        typing_angle_deg: 6.5,
        tenting_angle_deg: 0.0,
        front_chin_height_mm: Some(18.0),
        top_chamfer_mm: 1.0,
        bottom_chamfer_mm: 1.5,
        cherry_lip: None,
    };
    // Local fields.
    configuration.battery = Some(battery());
    configuration.battery_height = 6.0;
    configuration.mounts = vec![mount("mount-1", 1.0, 2.0)];
    configuration.closure_mounts = Some(vec![mount("closure-1", 3.0, 4.0)]);
    configuration.openings = Some(vec![opening("opening-1")]);
    configuration.stabilizers = Some(vec![stabilizer()]);
    configuration.profiles = vec![profile("plate")];
    configuration.hardware = Some(vec![hardware_specification("hardware-1")]);
    configuration.critical_fits = Some(vec![critical_fit("fit-1")]);

    let construction = shared_construction(&configuration);
    assert_eq!(construction.method, PlateMethod::Cnc);
    assert_eq!(construction.mount, MechanicalMount::Rigid);
    assert_eq!(construction.plate_thickness, 7.0);
    assert_eq!(construction.clearance, 0.3);
    assert_eq!(construction.gasket_travel, Some(0.6));
    assert_eq!(construction.opening_allowance, Some(0.4));
    assert_eq!(construction.part_processes.as_ref().unwrap().len(), 1);
    assert_eq!(
        construction.internal_gasket.as_ref().unwrap().support_count,
        7
    );
    // Gasket support anchors belong to one half, so they are not captured.
    assert!(
        construction
            .gasket_layout
            .as_ref()
            .unwrap()
            .supports
            .is_empty()
    );

    // Round-trip onto a configuration whose shared subset was cleared.
    let mut applied = configuration.clone();
    applied.method = PlateMethod::Printed;
    applied.mount = MechanicalMount::Tray;
    applied.integrated_plate_frame = false;
    applied.bottom_style = None;
    applied.middle_frame = None;
    applied.plate_thickness = 1.0;
    applied.plate_foam_thickness = 1.0;
    applied.bottom_foam_thickness = 1.0;
    applied.bottom_thickness = 1.0;
    applied.plate_to_pcb = 1.0;
    applied.wall_thickness = 1.0;
    applied.clearance = 1.0;
    applied.gasket = None;
    applied.gasket_travel = None;
    applied.opening_allowance = None;
    applied.part_processes = None;
    applied.internal_gasket = None;
    applied.architecture = None;
    applied.attachments = ModularAttachments::default();
    applied.exterior_profile = ExteriorProfileSpec::default();
    // The member keeps its own gasket layout, including its own supports.
    apply_construction(&mut applied, &construction);

    assert_eq!(shared_construction(&applied), construction);
    // Local fields, including the member's own supports, are untouched.
    assert_eq!(applied.board_id, configuration.board_id);
    assert_eq!(applied.pcb_thickness, configuration.pcb_thickness);
    assert_eq!(applied.battery, configuration.battery);
    assert_eq!(applied.battery_height, configuration.battery_height);
    assert_eq!(applied.mounts, configuration.mounts);
    assert_eq!(applied.closure_mounts, configuration.closure_mounts);
    assert_eq!(applied.openings, configuration.openings);
    assert_eq!(applied.stabilizers, configuration.stabilizers);
    assert_eq!(applied.profiles, configuration.profiles);
    assert_eq!(applied.hardware, configuration.hardware);
    assert_eq!(applied.critical_fits, configuration.critical_fits);
    assert_eq!(
        applied.gasket_layout.as_ref().unwrap().supports,
        vec![anchor("support-1")]
    );

    // A local member's own supports survive even when it had none before.
    let mut without_layout = configuration.clone();
    without_layout.gasket_layout = None;
    apply_construction(&mut without_layout, &construction);
    assert!(
        without_layout
            .gasket_layout
            .as_ref()
            .unwrap()
            .supports
            .is_empty()
    );
    assert_eq!(without_layout.battery, configuration.battery);
}

#[test]
fn lifecycle_helpers_record_links_exceptions_and_linked_deletes() {
    let mut pair = consistent_pair(vec![]);
    let feature = linked_mount_feature("feature-1", "right", "mount-1", Vec2 { x: 2.0, y: 3.0 });
    add_linked_feature(&mut pair, feature).unwrap();

    // Both members are linked with the authored value's id.
    assert_eq!(
        member_state(&pair, "left", "mount-1"),
        Some(MechanicalFeatureState::Linked)
    );
    assert_eq!(
        member_state(&pair, "right", "mount-1"),
        Some(MechanicalFeatureState::Linked)
    );

    make_local(&mut pair, "left", "mount-1").unwrap();
    assert_eq!(
        member_state(&pair, "left", "mount-1"),
        Some(MechanicalFeatureState::Local)
    );
    rejoin_member(&mut pair, "left", "mount-1").unwrap();
    assert_eq!(
        member_state(&pair, "left", "mount-1"),
        Some(MechanicalFeatureState::Linked)
    );
    omit_member(&mut pair, "left", "mount-1").unwrap();
    assert_eq!(
        member_state(&pair, "left", "mount-1"),
        Some(MechanicalFeatureState::Omitted)
    );
    // An omitted member keeps its record, so the other half still derives.
    assert_eq!(pair.features[0].members.len(), 2);

    // Errors name the missing member feature and feature.
    assert!(
        set_member_state(
            &mut pair,
            "ghost",
            "mount-1",
            MechanicalFeatureState::Linked
        )
        .is_err()
    );
    assert!(make_local(&mut pair, "left", "ghost").is_err());
    assert!(remove_linked_feature(&mut pair, "ghost").is_err());

    remove_linked_feature(&mut pair, "feature-1").unwrap();
    assert!(pair.features.is_empty());
    assert_eq!(member_state(&pair, "left", "mount-1"), None);
}

#[test]
fn add_linked_feature_rejects_unknown_authors_and_duplicate_ids() {
    let mut pair = consistent_pair(vec![]);
    let mut feature = linked_mount_feature("feature-1", "ghost", "mount-1", Vec2::default());
    assert!(add_linked_feature(&mut pair, feature.clone()).is_err());
    feature.author = "left".into();
    add_linked_feature(&mut pair, feature.clone()).unwrap();
    assert!(add_linked_feature(&mut pair, feature).is_err());

    let mut unnamed = linked_mount_feature("feature-2", "left", "", Vec2::default());
    if let MechanicalFeatureValue::Mount { mount } = &mut unnamed.value {
        mount.id = String::new();
    }
    assert!(add_linked_feature(&mut pair, unnamed).is_err());
}

#[test]
fn add_linked_feature_rejects_member_feature_id_reserved_by_local_or_omitted_record() {
    for state in [
        MechanicalFeatureState::Linked,
        MechanicalFeatureState::Local,
        MechanicalFeatureState::Omitted,
    ] {
        let mut pair = consistent_pair(vec![]);
        pair.features.push(MechanicalFeature {
            id: "existing-feature".into(),
            kind: MechanicalFeatureKind::ClosureMount,
            author: "left".into(),
            value: MechanicalFeatureValue::Mount {
                mount: Mount {
                    id: "magnet:outline-0:0".into(),
                    at: Vec2::default(),
                    kind: MountKind::Hole,
                    hole_diameter: 3.1,
                    boss_diameter: Some(5.5),
                    height: None,
                },
            },
            members: vec![
                MechanicalFeatureMember {
                    instance_id: "left".into(),
                    feature_id: "magnet:outline-0:0".into(),
                    state: MechanicalFeatureState::Linked,
                },
                MechanicalFeatureMember {
                    instance_id: "right".into(),
                    feature_id: "closure-legacy".into(),
                    state,
                },
            ],
        });
        let err = add_linked_feature(
            &mut pair,
            linked_mount_feature(
                "distinct-feature",
                "left",
                "closure-legacy",
                Vec2::default(),
            ),
        )
        .unwrap_err();
        assert!(err.contains("closure-legacy"), "{err}");
        assert!(err.contains("right"), "{err}");
    }
}
