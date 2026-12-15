use super::geometry::signed_gap;
use super::lowering::support_points;
use super::*;
use crate::geometry2d::{overlaps, points_bounds, regular_polygon};
use crate::mechanical::keepouts::KeepoutKind;
use crate::test_support::{
    assert_close, assert_point, body, configuration, generator_definition, opening, part_at,
    rect_points as rect, rectangle, rigid_configuration, switch_document, two_row_controller,
};
use serde_json::json;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

fn drag_mount(id: &str, at: Vec2, boss_diameter: f64, collection: MountCollection) -> DragTarget {
    DragTarget::Mount {
        mount: boss(id, at, boss_diameter),
        collection,
    }
}

fn drag_rect(id: &str, x0: f64, y0: f64, x1: f64, y1: f64, z: (f64, f64)) -> DragTarget {
    component(id, rect(x0, y0, x1, y1), z)
}

fn keepout(owner: &str, kind: KeepoutKind, points: Vec<Vec2>, z: (f64, f64)) -> SnapshotKeepout {
    SnapshotKeepout {
        bounds: points_bounds(&points),
        owner: owner.into(),
        kind,
        purpose: kind.default_purpose(),
        points,
        circle: None,
        z_range: z,
        courtyard_only: false,
    }
}

fn base_snapshot() -> LiveClearanceSnapshot {
    LiveClearanceSnapshot {
        base_rings: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
        outer: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
        clearance: 0.5,
        minimum_wall: 2.05,
        settings_tolerance: 0.05,
        pcb_bottom: -1.6,
        plate_bottom: 3.5,
        suspension_top: 3.5,
        stack_range: (-6.0, 6.5),
        ..LiveClearanceSnapshot::default()
    }
}

fn support(id: &str, at: Vec2) -> MechanicalGasketSupport {
    MechanicalGasketSupport {
        fit_error: None,
        placement: None,
        id: id.into(),
        region_id: "r".into(),
        outline_key: "k".into(),
        anchor: 0.0,
        at,
        tangent: v(1.0, 0.0),
        normal: v(0.0, 1.0),
        length: 10.0,
        width: 3.0,
        z: 1.8,
        thickness: 1.7,
        pair_id: None,
        mirror_axis: None,
        unlinked: false,
    }
}

fn boss(id: &str, at: Vec2, boss_diameter: f64) -> Mount {
    Mount {
        id: id.into(),
        at,
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(boss_diameter),
        height: None,
    }
}

fn component(part_id: &str, footprint: Vec<Vec2>, z: (f64, f64)) -> DragTarget {
    DragTarget::Component {
        part_id: part_id.into(),
        footprint,
        z,
    }
}

#[test]
fn keepout_kinds_map_to_named_blockers_and_clear_poses_are_empty() {
    for (kind, expected) in [
        (KeepoutKind::SwitchCutout, LiveBlockerKind::Switch),
        (KeepoutKind::SwitchHousing, LiveBlockerKind::Switch),
        (KeepoutKind::HotswapSocket, LiveBlockerKind::HotswapSocket),
        (KeepoutKind::ComponentBody, LiveBlockerKind::Component),
        (KeepoutKind::ModuleVolume, LiveBlockerKind::Component),
        (KeepoutKind::Stabilizer, LiveBlockerKind::Stabilizer),
        (KeepoutKind::BatteryAndCable, LiveBlockerKind::Battery),
        (KeepoutKind::PortAccessCorridor, LiveBlockerKind::Port),
        (KeepoutKind::KeycapEnvelope, LiveBlockerKind::KeycapEnvelope),
        (KeepoutKind::ExistingHardware, LiveBlockerKind::Component),
    ] {
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "blocker-1",
            kind,
            rect(48.0, 27.0, 60.0, 40.0),
            (0.0, 2.0),
        )];
        let hits = evaluate_drag(
            &snapshot,
            &drag_rect("dragged", 45.0, 25.0, 55.0, 35.0, (0.5, 1.5)),
        );
        assert_eq!(hits.len(), 1, "{kind:?}");
        assert_eq!(hits[0].kind, expected, "{kind:?}");
        assert_eq!(hits[0].blocker_id, "blocker-1");
        assert_eq!(hits[0].target_id, "dragged");
        assert!(hits[0].deficit_mm > 0.0 && !hits[0].near, "{kind:?}");
    }
    let mut snapshot = base_snapshot();
    snapshot.keepouts = vec![keepout(
        "far",
        KeepoutKind::SwitchHousing,
        rect(80.0, 40.0, 90.0, 50.0),
        (0.0, 2.0),
    )];
    assert!(
        evaluate_drag(
            &snapshot,
            &drag_rect("dragged", 45.0, 25.0, 55.0, 35.0, (0.5, 1.5))
        )
        .is_empty()
    );
    // Mount-owned hardware is reported by the sibling group, not twice.
    let mut snapshot = base_snapshot();
    snapshot.mounts = vec![(boss("m9", v(90.0, 50.0), 5.0), MountCollection::Suspension)];
    snapshot.keepouts = vec![keepout(
        "m9",
        KeepoutKind::ExistingHardware,
        rect(48.0, 27.0, 60.0, 40.0),
        (0.0, 2.0),
    )];
    assert!(
        evaluate_drag(
            &snapshot,
            &drag_rect("dragged", 45.0, 25.0, 55.0, 35.0, (0.5, 1.5))
        )
        .iter()
        .all(|hit| hit.blocker_id != "m9")
    );
}

#[test]
fn z_disjoint_and_self_or_pair_poses_produce_no_hits() {
    for z in [(4.0, 5.0), (1.5, 3.0), (-3.0, 0.5)] {
        let mut snapshot = base_snapshot();
        snapshot.keepouts = vec![keepout(
            "sw1",
            KeepoutKind::SwitchHousing,
            rect(48.0, 27.0, 60.0, 40.0),
            z,
        )];
        assert!(
            evaluate_drag(
                &snapshot,
                &drag_rect("dragged", 45.0, 25.0, 55.0, 35.0, (0.5, 1.5))
            )
            .is_empty(),
            "{z:?}"
        );
    }
    let mut snapshot = base_snapshot();
    snapshot.keepouts = vec![keepout(
        "p1",
        KeepoutKind::ComponentBody,
        rect(48.0, 27.0, 60.0, 40.0),
        (0.0, 2.0),
    )];
    assert!(
        evaluate_drag(
            &snapshot,
            &drag_rect("p1", 45.0, 25.0, 55.0, 35.0, (0.5, 1.5))
        )
        .is_empty()
    );

    let mut snapshot = base_snapshot();
    let own = boss("m1", v(50.0, 30.0), 5.0);
    snapshot.mounts = vec![(own.clone(), MountCollection::Suspension)];
    assert!(
        evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: own,
                collection: MountCollection::Suspension,
            }
        )
        .is_empty()
    );

    let mut snapshot = base_snapshot();
    let mut dragged = support("s1", v(50.0, 30.0));
    dragged.pair_id = Some("s2".into());
    let mut pair = support("s2", v(50.0, 30.0));
    pair.pair_id = Some("s1".into());
    snapshot.supports = vec![dragged.clone(), pair];
    assert!(evaluate_drag(&snapshot, &DragTarget::GasketSupport { support: dragged }).is_empty());
}

#[test]
fn circle_deficits_are_exact_and_courtyard_shortfalls_stay_amber() {
    let mut snapshot = base_snapshot();
    let mut housing = keepout(
        "sw1",
        KeepoutKind::SwitchHousing,
        regular_polygon(v(50.0, 30.0), 3.0, 3.0, 32, true),
        (-6.0, 6.5),
    );
    housing.circle = Some((v(50.0, 30.0), 3.0));
    snapshot.keepouts = vec![housing];
    let hits = evaluate_drag(
        &snapshot,
        &drag_mount("m1", v(54.0, 30.0), 4.0, MountCollection::Suspension),
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::Switch);
    assert_close(hits[0].deficit_mm, 1.5);
    assert_point(hits[0].marker_pose.at, v(52.5, 30.0));
    let hits = evaluate_drag(
        &snapshot,
        &drag_mount("m1", v(55.25, 30.0), 4.0, MountCollection::Suspension),
    );
    assert_eq!(hits.len(), 1);
    assert_close(hits[0].deficit_mm, 0.25);
    assert!(!hits[0].near);
    assert!(
        evaluate_drag(
            &snapshot,
            &drag_mount("m1", v(56.0, 30.0), 4.0, MountCollection::Suspension),
        )
        .is_empty()
    );

    for (courtyard_only, footprint, expected_deficit, expected_near) in [
        (true, rect(44.75, 27.0, 49.75, 33.0), -0.25, true),
        (true, rect(46.0, 27.0, 51.0, 33.0), 1.5, false),
        (false, rect(44.75, 27.0, 49.75, 33.0), 0.25, false),
    ] {
        let mut snapshot = base_snapshot();
        let mut entry = keepout(
            "mcu",
            KeepoutKind::ComponentBody,
            rect(50.0, 25.0, 60.0, 35.0),
            (0.0, 2.0),
        );
        entry.courtyard_only = courtyard_only;
        snapshot.keepouts = vec![entry];
        let hits = evaluate_drag(&snapshot, &component("dragged", footprint, (0.5, 1.5)));
        assert_eq!(hits.len(), 1, "courtyard_only={courtyard_only}");
        assert_eq!(hits[0].kind, LiveBlockerKind::Component);
        assert_close(hits[0].deficit_mm, expected_deficit);
        assert_eq!(hits[0].near, expected_near);
    }
}

#[test]
fn walls_corners_and_holes_report_case_wall_hits() {
    let snapshot = base_snapshot();
    for (footprint, expected_deficit, expected_near) in [
        (rect(96.0, 26.0, 101.0, 34.0), Some(1.5), false),
        (rect(97.0, 57.0, 102.0, 62.0), None, false),
        (rect(94.5, 27.0, 99.7, 33.0), Some(-0.3), true),
    ] {
        let hits = evaluate_drag(&snapshot, &component("dragged", footprint, (0.5, 1.5)));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, LiveBlockerKind::CaseWall);
        assert_eq!(hits[0].blocker_id, "case-wall");
        assert_eq!(hits[0].near, expected_near);
        if let Some(deficit) = expected_deficit {
            assert_close(hits[0].deficit_mm, deficit);
        } else {
            assert!(hits[0].deficit_mm > 0.0);
        }
    }
    let mut snapshot = base_snapshot();
    snapshot.holes = vec![rect(40.0, 20.0, 50.0, 30.0)];
    let hits = evaluate_drag(
        &snapshot,
        &drag_rect("dragged", 45.0, 23.0, 55.0, 28.0, (0.5, 1.5)),
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::CaseWall);
    assert_eq!(hits[0].blocker_id, "case-hole");
    assert!(hits[0].deficit_mm > 0.0);

    let snapshot = base_snapshot();
    // Boss edge 1.5 mm inside the outer wall clears the placement setback
    // (0.5): the boss radius already carries the radial wall, so no
    // further wall margin is owed (previously double-counted as amber).
    for (x, expected) in [
        (96.0, None),
        (97.2, Some((-0.3, true))),
        (99.0, Some((1.5, false))),
    ] {
        let hits = evaluate_drag(
            &snapshot,
            &drag_mount("m1", v(x, 30.0), 5.0, MountCollection::Suspension),
        );
        match expected {
            None => assert!(hits.is_empty(), "x={x}: {hits:?}"),
            Some((deficit, near)) => {
                assert_eq!(hits.len(), 1, "x={x}");
                assert_eq!(hits[0].kind, LiveBlockerKind::CaseWall);
                assert_eq!(hits[0].near, near);
                if near {
                    assert_close(hits[0].deficit_mm, deficit);
                } else {
                    assert!(hits[0].deficit_mm > 0.0);
                }
            }
        }
    }
}

#[test]
fn siblings_cover_mounts_supports_tracks_and_tabs() {
    let mut snapshot = base_snapshot();
    snapshot.mounts = vec![(boss("m2", v(50.0, 30.0), 5.0), MountCollection::Suspension)];
    for (at, expected_deficit, expected_near) in
        [(v(54.0, 30.0), 1.5, false), (v(55.25, 30.0), -0.25, true)]
    {
        let hits = evaluate_drag(
            &snapshot,
            &drag_mount("m1", at, 5.0, MountCollection::Closure),
        );
        assert_eq!(hits.len(), 1, "{at:?}");
        assert_eq!(hits[0].kind, LiveBlockerKind::SiblingMount);
        assert_eq!(hits[0].blocker_id, "m2");
        assert_close(hits[0].deficit_mm, expected_deficit);
        assert_eq!(hits[0].near, expected_near);
    }
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::GasketTab {
            tab_id: "tab1".into(),
            outline: rect(48.0, 28.0, 58.0, 32.0),
            z: (0.0, 2.0),
        },
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::SiblingMount);
    assert!(hits[0].deficit_mm > 0.0);

    let mut snapshot = base_snapshot();
    snapshot.supports = vec![support("s2", v(50.0, 30.0))];
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::GasketSupport {
            support: support("s1", v(51.0, 32.0)),
        },
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::SiblingGasket);
    assert_eq!(hits[0].blocker_id, "s2");
    assert_close(hits[0].deficit_mm, 1.5);

    // On a shared track the along-track end gap governs, not the
    // diagonal rect distance.
    let mut snapshot = base_snapshot();
    snapshot.tracks = vec![MechanicalGasketTrack {
        region_id: "r".into(),
        start: v(0.0, 30.0),
        end: v(100.0, 30.0),
        start_anchor: 0.0,
        end_anchor: 1.0,
    }];
    let mut sibling = support("s2", v(60.0, 30.0));
    sibling.anchor = 0.6;
    snapshot.supports = vec![sibling];
    let mut dragged = support("s1", v(49.75, 33.4));
    dragged.anchor = 0.4975;
    let hits = evaluate_drag(&snapshot, &DragTarget::GasketSupport { support: dragged });
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::SiblingGasket);
    assert_close(hits[0].deficit_mm, -0.25);
    assert!(hits[0].near);

    // Supports also block mounts (circle vs rect).
    let mut snapshot = base_snapshot();
    snapshot.supports = vec![support("s2", v(50.0, 30.0))];
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::Mount {
            mount: boss("m1", v(57.0, 30.0), 5.0),
            collection: MountCollection::Suspension,
        },
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::SiblingGasket);
    assert_close(hits[0].deficit_mm, 1.0);
}

#[test]
fn travel_widening_tray_driver_and_battery_port_targets() {
    for z in [(3.4, 4.5), (0.9, 1.5)] {
        let mut snapshot = base_snapshot();
        snapshot.travel_down = 0.5;
        snapshot.travel_up = 0.4;
        snapshot.travel_tolerance = 0.1;
        snapshot.keepouts = vec![keepout(
            "mcu",
            KeepoutKind::ComponentBody,
            rect(48.0, 28.0, 52.0, 32.0),
            z,
        )];
        let mut dragged = support("s1", v(50.0, 30.0));
        dragged.z = 2.0;
        dragged.thickness = 1.0;
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::GasketSupport {
                support: dragged.clone(),
            },
        );
        assert_eq!(hits.len(), 1, "{z:?}");
        assert_eq!(hits[0].kind, LiveBlockerKind::Component);
        snapshot.travel_down = 0.0;
        snapshot.travel_up = 0.0;
        snapshot.travel_tolerance = 0.0;
        assert!(
            evaluate_drag(&snapshot, &DragTarget::GasketSupport { support: dragged }).is_empty(),
            "{z:?}"
        );
    }

    let mut snapshot = base_snapshot();
    snapshot.tray_driver_radius = Some(2.0);
    snapshot.suspension_top = snapshot.pcb_bottom;
    let mut housing = keepout(
        "sw1",
        KeepoutKind::SwitchHousing,
        regular_polygon(v(50.0, 30.0), 3.0, 3.0, 32, true),
        (0.0, 5.0),
    );
    housing.circle = Some((v(50.0, 30.0), 3.0));
    snapshot.keepouts = vec![housing];
    let mut standoff = boss("m1", v(54.0, 30.0), 5.0);
    standoff.height = Some(4.0);
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::Mount {
            mount: standoff.clone(),
            collection: MountCollection::Suspension,
        },
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, LiveBlockerKind::Switch);
    assert_close(hits[0].deficit_mm, 1.0);
    snapshot.keepouts[0].kind = KeepoutKind::KeycapEnvelope;
    assert!(
        evaluate_drag(
            &snapshot,
            &DragTarget::Mount {
                mount: standoff,
                collection: MountCollection::Suspension,
            }
        )
        .is_empty()
    );

    let mut snapshot = base_snapshot();
    snapshot.keepouts = vec![
        keepout(
            "battery",
            KeepoutKind::BatteryAndCable,
            rect(40.0, 25.0, 62.0, 35.0),
            (-6.6, -1.6),
        ),
        keepout(
            "sw1",
            KeepoutKind::SwitchHousing,
            rect(45.0, 27.0, 55.0, 33.0),
            (-4.0, -2.0),
        ),
    ];
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::Battery {
            battery: MechanicalBattery {
                cable_width: Some(2.0),
                size: Vec3 {
                    x: 20.0,
                    y: 10.0,
                    z: 5.0,
                },
                at: v(50.0, 30.0),
                cable_exit: v(62.0, 30.0),
                angle_deg: 0.0,
                recess_in_wedge: true,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            },
        },
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].target_id, "battery");
    assert_eq!(hits[0].kind, LiveBlockerKind::Switch);

    let mut snapshot = base_snapshot();
    snapshot.keepouts = vec![keepout(
        "mcu",
        KeepoutKind::ComponentBody,
        rect(48.0, 27.0, 60.0, 40.0),
        (0.0, 2.0),
    )];
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::Port {
            opening_id: "usb".into(),
            points: rect(45.0, 25.0, 55.0, 35.0),
            z: (0.5, 1.5),
        },
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].target_id, "usb");
    assert_eq!(hits[0].kind, LiveBlockerKind::Component);
}

#[test]
fn degenerate_targets_return_empty_and_hits_sort_worst_first_capped() {
    let mut snapshot = base_snapshot();
    snapshot.keepouts = vec![keepout(
        "everywhere",
        KeepoutKind::SwitchHousing,
        rect(0.0, 0.0, 100.0, 60.0),
        (-6.0, 6.5),
    )];
    let mut zero_tangent = support("s1", v(50.0, 30.0));
    zero_tangent.tangent = v(0.0, 0.0);
    let mut zero_thickness = support("s1", v(50.0, 30.0));
    zero_thickness.thickness = 0.0;
    for target in [
        component("p1", vec![], (0.0, 1.0)),
        component("p1", vec![v(0.0, 0.0), v(1.0, 1.0)], (0.0, 1.0)),
        component("p1", rect(f64::NAN, 0.0, 10.0, 10.0), (0.0, 1.0)),
        component("p1", rect(40.0, 20.0, 50.0, 30.0), (1.0, 1.0)),
        component("p1", rect(40.0, 20.0, 50.0, 30.0), (2.0, 1.0)),
        component("p1", rect(40.0, 20.0, 50.0, 30.0), (f64::NAN, 1.0)),
        DragTarget::Mount {
            mount: boss("m1", v(f64::INFINITY, 30.0), 5.0),
            collection: MountCollection::Suspension,
        },
        DragTarget::Mount {
            mount: boss("m1", v(50.0, 30.0), f64::NAN),
            collection: MountCollection::Suspension,
        },
        DragTarget::GasketSupport {
            support: zero_tangent,
        },
        DragTarget::GasketSupport {
            support: zero_thickness,
        },
        DragTarget::GasketSupport {
            support: support("s1", v(f64::NAN, 30.0)),
        },
        DragTarget::GasketTab {
            tab_id: "t1".into(),
            outline: vec![],
            z: (0.0, 1.0),
        },
        DragTarget::Port {
            opening_id: "usb".into(),
            points: rect(40.0, 20.0, 50.0, 30.0),
            z: (f64::INFINITY, 5.0),
        },
        DragTarget::Battery {
            battery: MechanicalBattery {
                cable_width: None,
                size: Vec3 {
                    x: 20.0,
                    y: 10.0,
                    z: 0.0,
                },
                at: v(50.0, 30.0),
                cable_exit: v(62.0, 30.0),
                angle_deg: 0.0,
                recess_in_wedge: true,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            },
        },
        DragTarget::Battery {
            battery: MechanicalBattery {
                cable_width: None,
                size: Vec3 {
                    x: 20.0,
                    y: 10.0,
                    z: 5.0,
                },
                at: v(50.0, 30.0),
                cable_exit: v(62.0, 30.0),
                angle_deg: f64::NAN,
                recess_in_wedge: true,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            },
        },
    ] {
        assert!(evaluate_drag(&snapshot, &target).is_empty(), "{target:?}");
    }
    assert!(
        evaluate_drag(
            &LiveClearanceSnapshot::default(),
            &component("p1", rect(40.0, 20.0, 50.0, 30.0), (0.0, 1.0))
        )
        .is_empty()
    );

    // Zero-length tracks fall back to rect distance without panicking.
    let mut snapshot = base_snapshot();
    snapshot.tracks = vec![MechanicalGasketTrack {
        region_id: "r".into(),
        start: v(50.0, 30.0),
        end: v(50.0, 30.0),
        start_anchor: 0.0,
        end_anchor: 1.0,
    }];
    snapshot.supports = vec![support("s2", v(50.0, 30.0))];
    assert!(
        !evaluate_drag(
            &snapshot,
            &DragTarget::GasketSupport {
                support: support("s1", v(51.0, 32.0)),
            }
        )
        .is_empty()
    );

    let mut snapshot = base_snapshot();
    snapshot.keepouts = (0..10)
        .map(|index| {
            keepout(
                &format!("k{index}"),
                KeepoutKind::ComponentBody,
                rect(55.0, 27.0, 65.0, 33.0),
                (0.0, 2.0),
            )
        })
        .collect();
    let hits = evaluate_drag(
        &snapshot,
        &component("dragged", rect(50.0, 25.0, 60.0, 35.0), (0.5, 1.5)),
    );
    assert_eq!(hits.len(), MAX_LIVE_HITS);
    assert!(
        hits.windows(2)
            .all(|pair| pair[0].deficit_mm >= pair[1].deficit_mm)
    );
    assert_eq!(hits[0].blocker_id, "k0");
}

fn inputs_for(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> MechanicalInputs {
    MechanicalInputs {
        board_id: "board".into(),
        configuration: config.clone(),
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours.to_vec(),
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    }
}

fn snapshot_for(
    document: &ProjectDoc,
    contours: &[Contour],
    assembly: &MechanicalAssembly,
) -> LiveClearanceSnapshot {
    let config = document.mechanical.as_ref().expect("config");
    build_live_snapshot(document, &inputs_for(document, config, contours), assembly)
}

#[test]
fn built_snapshot_reuses_compiler_keepouts_for_switch_socket_battery_and_port() {
    let contours = vec![rectangle(0.0, 0.0, 100.0, 60.0)];
    let mut config = configuration("board");
    config.battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 20.0,
            y: 12.0,
            z: 5.0,
        },
        at: v(70.0, 45.0),
        cable_exit: v(84.0, 45.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    config.openings = Some(vec![opening("port1")]);
    let mut document = switch_document(
        vec![part_at("sw1", "sw-def", 20.0, 20.0)],
        vec![generator_definition(
            "sw-def",
            "ceoloide/switch_mx",
            json!({}),
        )],
    );
    document.mechanical = Some(config);
    let assembly = crate::mechanical::resolve(&document, &contours);
    let snapshot = snapshot_for(&document, &contours, &assembly);
    for kind in [
        KeepoutKind::SwitchHousing,
        KeepoutKind::HotswapSocket,
        KeepoutKind::BatteryAndCable,
        KeepoutKind::PortAccessCorridor,
    ] {
        assert!(
            snapshot.keepouts.iter().any(|entry| entry.kind == kind),
            "missing {kind:?}"
        );
    }
    let hits = evaluate_drag(
        &snapshot,
        &drag_mount("mx", v(20.0, 23.0), 5.0, MountCollection::Suspension),
    );
    assert!(
        hits.iter()
            .any(|hit| hit.kind == LiveBlockerKind::HotswapSocket && hit.blocker_id == "sw1"),
        "{hits:?}"
    );
    let hits = evaluate_drag(
        &snapshot,
        &drag_rect("dragged", 65.0, 40.0, 75.0, 50.0, (-4.0, -2.0)),
    );
    assert!(
        hits.iter().any(|hit| hit.kind == LiveBlockerKind::Battery),
        "{hits:?}"
    );
    let hits = evaluate_drag(
        &snapshot,
        &drag_rect("dragged", 0.5, 0.5, 2.5, 2.0, (2.0, 3.0)),
    );
    assert!(
        hits.iter()
            .any(|hit| hit.kind == LiveBlockerKind::Port && hit.blocker_id == "port1"),
        "{hits:?}"
    );
    assert!(
        evaluate_drag(
            &snapshot,
            &drag_mount("mx", v(90.0, 10.0), 5.0, MountCollection::Suspension),
        )
        .is_empty()
    );
}

#[test]
fn flipped_half_snapshot_evaluates_in_the_mirrored_frame() {
    let contours = vec![rectangle(0.0, 0.0, 100.0, 60.0)];
    let config = configuration("board");
    let mut document = switch_document(
        vec![part_at("sw1", "sw-def", 20.0, 20.0)],
        vec![generator_definition(
            "sw-def",
            "ceoloide/switch_mx",
            json!({}),
        )],
    );
    document.mechanical = Some(config);
    let mut flipped = document.clone();
    crate::mechanical::inputs::mirror_parts(&mut flipped.parts, &document, "board");
    let flipped_contours = crate::mechanical::inputs::mirror_contours(contours);
    let assembly = crate::mechanical::resolve(&flipped, &flipped_contours);
    let snapshot = snapshot_for(&flipped, &flipped_contours, &assembly);
    let hits = evaluate_drag(
        &snapshot,
        &drag_rect("dragged", -24.0, 16.0, -16.0, 24.0, (-4.0, -1.0)),
    );
    assert!(
        hits.iter()
            .any(|hit| hit.kind == LiveBlockerKind::Switch && hit.blocker_id == "sw1"),
        "{hits:?}"
    );
    let hits = evaluate_drag(
        &snapshot,
        &drag_rect("dragged", 16.0, 16.0, 24.0, 24.0, (-4.0, -1.0)),
    );
    assert!(
        hits.iter().all(|hit| hit.kind != LiveBlockerKind::Switch),
        "{hits:?}"
    );
}

fn case_error(assembly: &MechanicalAssembly) -> bool {
    assembly
        .diagnostics
        .iter()
        .any(|finding| finding.scope == Scope::Case && finding.severity == Severity::Error)
}

/// Parity (§5.1): sweeping a pinned gasket support in 1 mm steps, every
/// red live hit must be flagged by the full compiler for the same pose.
#[test]
fn parity_gasket_red_hits_are_compiler_flagged() {
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    let gasket_config = |supports: Vec<MechanicalGasketAnchor>| {
        let mut config = configuration("board");
        config.method = PlateMethod::Printed;
        config.architecture = EnclosureArchitecture::plate_tab_gasket_default();
        config.gasket_supports = supports;
        config
    };
    let mut auto_document = switch_document(Vec::new(), Vec::new());
    auto_document.mechanical = Some(gasket_config(Vec::new()));
    let auto_assembly = crate::mechanical::resolve(&auto_document, &contours);
    assert!(
        !auto_assembly.generation_blocked,
        "{:?}",
        auto_assembly.diagnostics
    );
    let baseline = auto_assembly
        .gasket_supports
        .iter()
        .find(|support| support.normal.y > 0.9)
        .expect("top-edge support")
        .clone();
    assert!(baseline.fit_error.is_none(), "{baseline:?}");
    // Pin a short support so the sweep reaches clear poses; the
    // auto-sized baseline strip spans most of the top edge. The ±38 mm
    // extremes drive the pad into the compiled corner closures, which
    // the compiler flags through the support pocket.
    let pin = |anchor: f64| MechanicalGasketAnchor {
        length: Some(12.0),
        width: Some(baseline.width),
        placement: Some(GasketPlacement::User),
        id: baseline.id.clone(),
        region_id: baseline.region_id.clone(),
        outline_key: baseline.outline_key.clone(),
        anchor,
        unlinked: false,
    };
    let pinned_document = |anchor: f64| {
        let mut document = switch_document(
            vec![part_at("sw1", "sw-def", baseline.at.x, 32.0)],
            vec![generator_definition(
                "sw-def",
                "ceoloide/switch_mx",
                json!({}),
            )],
        );
        document.mechanical = Some(gasket_config(vec![pin(anchor)]));
        document
    };
    // Snapshot from a fitting accepted pose (clear of the switch): a
    // generation-blocked base never compiles its gasket shells, so its
    // bottom contours would still be the pre-envelope frame.
    let base_document = pinned_document(baseline.anchor - 20.0 / 240.0);
    let base_assembly = crate::mechanical::resolve(&base_document, &contours);
    assert!(
        !base_assembly.generation_blocked,
        "snapshot base must compile: {:?}",
        base_assembly.diagnostics
    );
    let snapshot = snapshot_for(&base_document, &contours, &base_assembly);
    let step = 1.0 / 240.0;
    let mut red_count = 0;
    let mut clear_unflagged = false;
    let mut summary = Vec::new();
    for offset in -38..=38 {
        let document = pinned_document(baseline.anchor + f64::from(offset) * step);
        let assembly = crate::mechanical::resolve(&document, &contours);
        let resolved = assembly
            .gasket_supports
            .iter()
            .find(|support| support.id == baseline.id);
        let flagged = assembly.generation_blocked
            || case_error(&assembly)
            || resolved.is_some_and(|support| support.fit_error.is_some());
        let Some(resolved) = resolved else {
            assert!(flagged, "offset {offset}: support vanished unflagged");
            continue;
        };
        let hits = evaluate_drag(
            &snapshot,
            &DragTarget::GasketSupport {
                support: resolved.clone(),
            },
        );
        let red = hits.iter().any(|hit| hit.deficit_mm > 0.0);
        if red {
            red_count += 1;
            assert!(
                flagged,
                "offset {offset}: red {hits:?} but compiler clean (fit={:?}, diagnostics={:?})",
                resolved.fit_error, assembly.diagnostics
            );
        }
        if !red && resolved.fit_error.is_none() {
            clear_unflagged = true;
        }
        if offset == 38 || offset == -38 {
            assert!(red, "pad over the corner closure must be red: {hits:?}");
        }
        summary.push(format!(
            "k={offset} at=({:.1},{:.1}) len={:.1} red={red} fit={:?} hits={hits:?}",
            resolved.at.x, resolved.at.y, resolved.length, resolved.fit_error
        ));
    }
    assert!(red_count >= 1, "{}", summary.join("\n"));
    assert!(
        clear_unflagged,
        "sweep must reach a clear, fitting pose\n{}",
        summary.join("\n")
    );
}

fn assert_mount_sweep_parity(
    contours: &[Contour],
    make_document: impl Fn(Vec2) -> ProjectDoc,
    baseline_at: Vec2,
    poses: impl IntoIterator<Item = Vec2>,
    min_red: usize,
    min_clear: usize,
) {
    let flagged =
        |assembly: &MechanicalAssembly| assembly.generation_blocked || case_error(assembly);
    let base_document = make_document(baseline_at);
    let base_assembly = crate::mechanical::resolve(&base_document, contours);
    assert!(
        !flagged(&base_assembly),
        "baseline must be clean: {:?}",
        base_assembly.diagnostics
    );
    let snapshot = snapshot_for(&base_document, contours, &base_assembly);
    let (mut red_count, mut clear_count) = (0, 0);
    for at in poses {
        let assembly = crate::mechanical::resolve(&make_document(at), contours);
        let hits = evaluate_drag(
            &snapshot,
            &drag_mount("m1", at, 5.0, MountCollection::Suspension),
        );
        if hits.iter().any(|hit| hit.deficit_mm > 0.0) {
            red_count += 1;
            assert!(
                flagged(&assembly),
                "at={at:?}: red {hits:?} but compiler clean (diagnostics={:?})",
                assembly.diagnostics
            );
        } else {
            clear_count += 1;
        }
    }
    assert!(red_count >= min_red, "red_count={red_count}");
    assert!(clear_count >= min_clear, "clear_count={clear_count}");
}

/// Parity (§5.1): sweeping a suspension mount in 1 mm steps across a
/// sibling mount and the battery envelope, every red live hit must be
/// flagged by the full compiler for the same pose.
#[test]
fn parity_mount_red_hits_are_compiler_flagged() {
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    assert_mount_sweep_parity(
        &contours,
        |at| {
            let mut config = rigid_configuration("board");
            config.mounts = vec![boss("m1", at, 5.0), boss("m2", v(40.0, 20.0), 5.0)];
            config.battery = Some(MechanicalBattery {
                cable_width: Some(2.0),
                size: Vec3 {
                    x: 24.0,
                    y: 16.0,
                    z: 5.0,
                },
                at: v(60.0, 20.0),
                cable_exit: v(74.0, 20.0),
                angle_deg: 0.0,
                recess_in_wedge: true,
                follow_underside: false,
                recess_in_floor: false,
                preset: None,
                placement: BatteryPlacement::Manual,
            });
            let mut document = switch_document(Vec::new(), Vec::new());
            document.mechanical = Some(config);
            document
        },
        v(10.0, 20.0),
        (3..=77).map(|x| v(f64::from(x), 20.0)),
        5,
        5,
    );
}

#[test]
fn gasket_pad_polygon_matches_compiled_pad_and_upper_band() {
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    let mut config = configuration("board");
    config.method = PlateMethod::Printed;
    config.architecture = crate::test_support::snug_plate_tab_gasket();
    let mut document = switch_document(Vec::new(), Vec::new());
    document.mechanical = Some(config);
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let snapshot = snapshot_for(&document, &contours, &assembly);
    // `env.pad_inner` recovered from the compiled pads (top-edge anchor
    // at y=40 seats its pad at y=40.75).
    assert_close(snapshot.gasket_pad_inner_offset(), 0.75);
    let support = assembly
        .gasket_supports
        .iter()
        .find(|s| s.normal.y > 0.9)
        .expect("top-edge support");
    let live = support_points(&snapshot, support).expect("pad footprint");
    let compiled = body(&assembly, &format!("gasket:{}:lower", support.id)).contours[0]
        .points
        .clone();
    assert_eq!(live, compiled);
    assert!(live.iter().all(|p| p.y > support.at.y));
    let (z_min, z_max) = snapshot
        .gasket_pad_upper_z(support)
        .expect("upper pad band");
    assert_close(z_min, 5.0);
    assert_close(z_max, 6.7);
    // Walls are the compiled gasket envelope (bottom body contours), far
    // outside the naive wall+clearance frame.
    let bottom = body(&assembly, "bottom");
    assert_eq!(snapshot.outer, bottom.contours);
    let (min, _) = points_bounds(&snapshot.outer[0].points);
    assert!(min.x < -5.0, "envelope outer offset, got {min:?}");
    for closure in &assembly.suggested_mounts {
        assert!(
            snapshot
                .mounts
                .iter()
                .any(|(m, c)| { m.id == closure.mount.id && *c == MountCollection::Closure }),
            "missing gasket closure {}",
            closure.mount.id
        );
    }
}

/// Parity: sweeping a mount into the case wall and around the corner,
/// every red live hit must be flagged by the full compiler for the
/// same pose (amber exempt).
#[test]
fn parity_wall_and_corner_red_hits_are_compiler_flagged() {
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    let mut poses: Vec<Vec2> = (70..=86).map(|x| v(f64::from(x), 20.0)).collect();
    poses.extend((0..=12).map(|t| v(72.0 + f64::from(t), 32.0 + f64::from(t))));
    assert_mount_sweep_parity(
        &contours,
        |at| {
            let mut config = rigid_configuration("board");
            config.mounts = vec![boss("m1", at, 5.0)];
            let mut document = switch_document(Vec::new(), Vec::new());
            document.mechanical = Some(config);
            document
        },
        v(10.0, 20.0),
        poses,
        3,
        3,
    );
}
#[test]
fn built_snapshot_adopts_auto_closure_mounts_as_siblings() {
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    let make_document = |closure_mounts: Option<Vec<ClosureMount>>| {
        let mut config = rigid_configuration("board");
        config.closure_mounts = closure_mounts;
        config.mounts = vec![];
        let parts = (0..6)
            .map(|i| part_at(&format!("sw{i}"), "sw-def", 15.0 + 10.0 * i as f64, 20.0))
            .collect();
        let mut document = switch_document(
            parts,
            vec![generator_definition(
                "sw-def",
                "ceoloide/switch_mx",
                json!({}),
            )],
        );
        document.mechanical = Some(config);
        document
    };
    let base_document = make_document(None);
    assert!(
        base_document
            .mechanical
            .as_ref()
            .unwrap()
            .closure_mounts
            .is_none()
    );
    let assembly = crate::mechanical::resolve(&base_document, &contours);
    assert!(
        assembly.suggested_mounts.len() >= 2,
        "{:?}",
        assembly.suggested_mounts
    );
    let snapshot = snapshot_for(&base_document, &contours, &assembly);
    for closure in &assembly.suggested_mounts {
        assert!(
            snapshot
                .mounts
                .iter()
                .any(|(m, c)| { m.id == closure.mount.id && *c == MountCollection::Closure }),
            "missing auto closure {}",
            closure.mount.id
        );
    }
    let first = assembly.suggested_mounts[0].mount.clone();
    let second = assembly.suggested_mounts[1].mount.clone();
    let mut dragged = first.clone();
    dragged.at = second.at;
    let hits = evaluate_drag(
        &snapshot,
        &DragTarget::Mount {
            mount: dragged,
            collection: MountCollection::Closure,
        },
    );
    assert!(
        hits.iter().any(|hit| {
            hit.kind == LiveBlockerKind::SiblingMount
                && hit.blocker_id == second.id
                && hit.deficit_mm > 0.0
        }),
        "{hits:?}"
    );
    // The same pose committed as explicit closures is compiler-flagged.
    let mut committed = assembly.suggested_mounts.clone();
    committed[0].mount.at = second.at;
    let committed_assembly = crate::mechanical::resolve(&make_document(Some(committed)), &contours);
    assert!(
        committed_assembly.generation_blocked || case_error(&committed_assembly),
        "compiler clean for overlapping closures: {:?}",
        committed_assembly
            .diagnostics
            .iter()
            .map(|d| d.id.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn signed_gap_never_clears_overlapping_aligned_rectangles() {
    let square = rect(0.0, 0.0, 10.0, 10.0);
    for (other, expected) in [
        (rect(2.0, 2.0, 4.0, 4.0), Some(-2.0)),
        (rect(0.0, 0.0, 10.0, 5.0), Some(-2.5)),
        (rect(5.0, 5.0, 15.0, 15.0), Some(-5.0)),
        (rect(0.0, 0.0, 10.0, 10.0), Some(-5.0)),
        (rect(10.0, 0.0, 20.0, 10.0), Some(0.0)),
        (rect(10.0, 10.0, 20.0, 20.0), Some(0.0)),
        (rect(12.0, 0.0, 20.0, 10.0), Some(2.0)),
        (rect(5.0, 0.0, 15.0, 10.0), None),
    ] {
        let (gap, marker) = signed_gap(&square, None, &other, None);
        assert!(marker.is_finite(), "{other:?}");
        match expected {
            Some(expected) => assert_close(gap, expected),
            None => assert!(gap < 0.0 && gap > -0.01, "gap={gap}"),
        }
        if overlaps(&square, &other) {
            assert!(gap < 0.0, "overlapping {other:?} read gap={gap}");
        }
    }
    // Through `evaluate_drag` against a zero-required clearance keepout
    // (the battery envelope already carries its margin): a shared-edge
    // overlap must be red, never clear; merely touching stays clear.
    let mut snapshot = base_snapshot();
    snapshot.keepouts = vec![keepout(
        "battery",
        KeepoutKind::BatteryAndCable,
        rect(50.0, 25.0, 60.0, 35.0),
        (-6.0, 6.5),
    )];
    let hits = evaluate_drag(
        &snapshot,
        &component("dragged", rect(45.0, 25.0, 55.0, 35.0), (0.5, 1.5)),
    );
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].kind, LiveBlockerKind::Battery);
    assert!(hits[0].deficit_mm > 0.0 && !hits[0].near);
    assert!(
        evaluate_drag(
            &snapshot,
            &component("dragged", rect(40.0, 25.0, 50.0, 35.0), (0.5, 1.5))
        )
        .is_empty()
    );
}

#[test]
fn evaluate_drag_ignoring_skips_co_dragged_siblings() {
    let mut component_snapshot = base_snapshot();
    component_snapshot.keepouts = vec![keepout(
        "p2",
        KeepoutKind::ComponentBody,
        rect(48.0, 27.0, 60.0, 40.0),
        (0.0, 2.0),
    )];
    let mut mount_snapshot = base_snapshot();
    mount_snapshot.mounts = vec![(boss("m2", v(50.0, 30.0), 5.0), MountCollection::Suspension)];
    let mut support_snapshot = base_snapshot();
    support_snapshot.supports = vec![support("s2", v(50.0, 30.0))];

    for (snapshot, target, id) in [
        (
            component_snapshot,
            drag_rect("p1", 45.0, 25.0, 55.0, 35.0, (0.5, 1.5)),
            "p2",
        ),
        (
            mount_snapshot,
            drag_mount("m1", v(54.0, 30.0), 5.0, MountCollection::Suspension),
            "m2",
        ),
        (
            support_snapshot,
            DragTarget::GasketSupport {
                support: support("s1", v(51.0, 32.0)),
            },
            "s2",
        ),
    ] {
        assert!(
            evaluate_drag(&snapshot, &target)
                .iter()
                .any(|hit| hit.blocker_id == id),
            "{id}"
        );
        assert!(
            snapshot
                .evaluate_drag_ignoring(&target, &[id.into()])
                .is_empty(),
            "{id}"
        );
        if id == "s2" {
            assert!(
                !snapshot
                    .evaluate_drag_ignoring(&target, &["nope".into()])
                    .is_empty()
            );
        }
    }
}

#[test]
fn rotated_battery_detects_oriented_interference() {
    let mut snapshot = base_snapshot();
    // A 30x10 cell centered at (50, 30) clears a keepout at y=40..44 when horizontal,
    // but collides with it when rotated 90° so the 30 mm long axis spans y=15..45.
    snapshot.keepouts = vec![keepout(
        "sw-top",
        KeepoutKind::SwitchHousing,
        rect(48.0, 40.0, 52.0, 44.0),
        (-4.0, -2.0),
    )];
    let battery_at = |angle_deg: f64, cable_exit| DragTarget::Battery {
        battery: MechanicalBattery {
            cable_width: Some(2.0),
            size: Vec3 {
                x: 30.0,
                y: 10.0,
                z: 5.0,
            },
            at: v(50.0, 30.0),
            cable_exit,
            angle_deg,
            recess_in_wedge: true,
            follow_underside: false,
            recess_in_floor: false,
            preset: None,
            placement: BatteryPlacement::Manual,
        },
    };
    assert!(evaluate_drag(&snapshot, &battery_at(0.0, v(67.0, 30.0))).is_empty());
    let rotated_hits = evaluate_drag(&snapshot, &battery_at(90.0, v(50.0, 47.0)));
    assert_eq!(rotated_hits.len(), 1);
    assert_eq!(rotated_hits[0].kind, LiveBlockerKind::Switch);
    assert_eq!(rotated_hits[0].blocker_id, "sw-top");

    // Conversely, an obstacle overlapping the 0° horizontal footprint clears
    // once rotated 90° into the narrower horizontal span.
    snapshot.keepouts = vec![keepout(
        "sw-side",
        KeepoutKind::SwitchHousing,
        rect(60.0, 29.0, 64.0, 31.0),
        (-4.0, -2.0),
    )];
    assert_eq!(
        evaluate_drag(&snapshot, &battery_at(0.0, v(33.0, 30.0))).len(),
        1
    );
    assert!(evaluate_drag(&snapshot, &battery_at(90.0, v(50.0, 13.0))).is_empty());
}

#[test]
fn sloped_battery_keepout_and_live_drag_respect_uphill_overhang() {
    // 20-deg positive tenting tilts the top face of a 10 mm thick battery
    // toward +X by ~10 * sin(20°) ≈ 3.42 mm (half-height * sin(20°) ≈ 1.71 mm
    // shift of center + half-height projection of top edge).
    let mut config = configuration("board");
    config.clearance = 0.0;
    config.exterior_profile.tenting_angle_deg = 20.0;
    let battery = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 20.0,
            y: 10.0,
            z: 10.0,
        },
        at: v(50.0, 30.0),
        cable_exit: v(50.0, 24.0),
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: true,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    };
    config.battery = Some(battery.clone());

    let map = crate::mechanical::keepouts::KeepoutMap::from_configuration(&config);
    let flat_max_x = crate::mechanical::battery_keepout(&battery, 0.0)
        .iter()
        .map(|p| p.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let sloped_entry = map
        .entries()
        .iter()
        .find(|entry| entry.kind == KeepoutKind::BatteryAndCable)
        .expect("battery keepout registered");
    let sloped_max_x = sloped_entry
        .points
        .iter()
        .map(|p| p.x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        sloped_max_x > flat_max_x + 1.0,
        "KeepoutMap must include uphill sloped overhang: sloped={sloped_max_x} flat={flat_max_x}"
    );

    // Place a switch obstacle inside the uphill sloped overhang band, strictly
    // outside the flat footprint.
    let probe_x = flat_max_x + 0.8;
    let mut snapshot = base_snapshot();
    snapshot.clearance = 0.0;
    snapshot.battery_sloped_plane = crate::mechanical::SlopedUnderside::from_tilt_angles(
        0.0,
        20.0,
        v(0.0, 0.0),
        v(100.0, 60.0),
        0.0,
    );
    snapshot.keepouts = vec![keepout(
        "sw-overhang",
        KeepoutKind::SwitchHousing,
        rect(probe_x, 29.0, probe_x + 0.6, 31.0),
        (-10.0, -2.0),
    )];
    let flat_drag = DragTarget::Battery {
        battery: MechanicalBattery {
            follow_underside: false,
            ..battery.clone()
        },
    };
    assert!(
        evaluate_drag(&snapshot, &flat_drag).is_empty(),
        "flat drag should clear the overhang probe"
    );
    let sloped_hits = evaluate_drag(&snapshot, &DragTarget::Battery { battery });
    assert_eq!(
        sloped_hits.len(),
        1,
        "sloped battery drag must detect obstacle inside the uphill 8-corner overhang"
    );
    assert_eq!(sloped_hits[0].blocker_id, "sw-overhang");
}

#[test]
fn snapshot_battery_plane_offsets_origin_by_floor_offset_over_cos() {
    let theta = 20f64.to_radians();
    let (sin, cos) = theta.sin_cos();
    let origin = Vec3 {
        x: 10.0,
        y: 5.0,
        z: 1.0,
    };
    let normal = Vec3 {
        x: -sin,
        y: -0.0,
        z: -cos,
    };
    let floor_offset = 2.5;
    let contours = vec![rectangle(0.0, 0.0, 100.0, 60.0)];
    let mut document = switch_document(vec![], vec![]);
    document.mechanical = Some(configuration("board"));
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    assembly.live_placement = Some(LivePlacementContext {
        battery_fit: None,
        effective_board_contours: contours.clone(),
        outer_shell_contours: contours.clone(),
        structural_shell_contours: contours.clone(),
        keepouts: vec![],
        datums: LiveStackDatums {
            pcb_bottom: -1.6,
            plate_bottom: 3.5,
            suspension_top: 3.5,
            stack_range: (-6.0, 6.5),
            battery_z_band: None,
            tray_driver_radius: None,
            clearance: 0.5,
            minimum_wall: 2.05,
            settings_tolerance: 0.05,
            travel_down: 0.0,
            travel_up: 0.0,
            travel_tolerance: 0.0,
        },
        closure_spec: None,
        gasket: None,
        magnetic_shell: None,
        battery_underside_plane: Some(SlopedPlaneSpec {
            origin,
            normal,
            floor_offset_mm: floor_offset,
        }),
    });
    let snapshot = snapshot_for(&document, &contours, &assembly);
    let plane = snapshot.battery_sloped_plane.expect("sloped plane");
    assert_close(plane.origin.x, origin.x);
    assert_close(plane.origin.y, origin.y);
    assert_close(plane.origin.z, origin.z + floor_offset / cos);
    for point in [v(0.0, 0.0), v(50.0, 30.0), v(100.0, 60.0)] {
        let base = crate::mechanical::SlopedUnderside::from_plane(origin, normal).expect("plane");
        assert_close(
            plane.height_at(point),
            base.height_at(point) + floor_offset / cos,
        );
    }
}

#[test]
fn hand_built_live_placement_snapshot_without_compiler() {
    let contours = vec![rectangle(0.0, 0.0, 80.0, 40.0)];
    let outer = vec![rectangle(-5.0, -5.0, 85.0, 45.0)];
    let mut document = switch_document(vec![], vec![]);
    document.mechanical = Some(configuration("board"));
    let mut assembly = crate::mechanical::resolve(&document, &contours);
    let keepout_points = rect(10.0, 10.0, 20.0, 20.0);
    assembly.live_placement = Some(LivePlacementContext {
        battery_fit: None,
        effective_board_contours: contours.clone(),
        outer_shell_contours: outer.clone(),
        structural_shell_contours: contours.clone(),
        keepouts: vec![LiveKeepout {
            owner: "hand-sw".into(),
            kind: LiveKeepoutKind::SwitchHousing,
            purpose: ObstaclePurpose::Protected,
            points: keepout_points.clone(),
            bounds: points_bounds(&keepout_points),
            circle: None,
            z_range: (0.0, 2.0),
            courtyard_only: false,
        }],
        datums: LiveStackDatums {
            pcb_bottom: -1.6,
            plate_bottom: 3.5,
            suspension_top: 3.5,
            stack_range: (-6.0, 6.5),
            battery_z_band: None,
            tray_driver_radius: Some(2.0),
            clearance: 0.4,
            minimum_wall: 2.05,
            settings_tolerance: 0.05,
            travel_down: 0.2,
            travel_up: 0.3,
            travel_tolerance: 0.1,
        },
        closure_spec: None,
        gasket: Some(LiveGasketContext {
            style: GasketStyle::PoronStrip,
            pad_inner: 1.25,
            upper_z_band: Some((4.0, 5.5)),
            tadpole_stem: None,
            tower: Some(LiveGasketTower {
                inner: 0.5,
                width: 2.0,
                extra_length: 1.0,
                z_band: (1.0, 3.0),
            }),
        }),
        magnetic_shell: Some(LiveMagneticShell {
            floor: -4.0,
            seam: 1.0,
            roof: 6.0,
            step_interior: vec![],
            top_cutouts: vec![],
            gasket_grooves: vec![],
            magnet_pocket_radius: Some(1.55),
            lower_pocket: Some((-1.0, 1.0)),
            upper_pocket: Some((1.0, 3.0)),
            lower_bar_rounded: false,
            upper_bar_rounded: true,
        }),
        battery_underside_plane: None,
    });
    let snapshot = snapshot_for(&document, &contours, &assembly);
    assert_eq!(snapshot.base_rings, contours);
    assert_eq!(snapshot.outer, outer);
    assert_eq!(snapshot.keepouts.len(), 1);
    assert_eq!(snapshot.keepouts[0].kind, KeepoutKind::SwitchHousing);
    assert_eq!(snapshot.keepouts[0].points, keepout_points);
    assert_close(snapshot.minimum_wall, 2.05);
    assert_close(snapshot.settings_tolerance, 0.05);
    assert_close(snapshot.clearance, 0.4);
    assert_close(snapshot.gasket_pad_inner, 1.25);
    assert_eq!(snapshot.gasket_upper_z, Some((4.0, 5.5)));
    assert_eq!(snapshot.gasket_style, Some(GasketStyle::PoronStrip));
    assert_eq!(snapshot.tray_driver_radius, Some(2.0));
    assert_close(snapshot.travel_down, 0.2);
    assert_close(snapshot.travel_up, 0.3);
    assert_close(snapshot.travel_tolerance, 0.1);
    let shell = snapshot.magnetic_shell.as_ref().expect("shell");
    assert_close(shell.floor, -4.0);
    let tower = shell.gasket_tower.as_ref().expect("tower");
    assert_close(tower.inner, 0.5);
    assert_close(tower.width, 2.0);
    assert_close(tower.extra_length, 1.0);
    assert_eq!(tower.z_band, (1.0, 3.0));
}

#[test]
fn battery_drag_under_switch_clears_pin_and_socket_while_catching_gasket_swept_component() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut config = rigid_configuration("board");
    let cell = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: v(30.0, 35.0),
        cable_exit: v(44.0, 35.0),
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    };
    config.battery = Some(cell.clone());
    let mut sw9 =
        crate::test_support::switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
    sw9.pose.at = v(80.0, 35.0);
    let mut sw10 =
        crate::test_support::switch_part("sw10", "sw-def", Some(json!({ "hotswap": false })));
    sw10.pose.at = v(110.0, 35.0);
    let mut document = switch_document(
        vec![sw9, sw10],
        vec![generator_definition(
            "sw-def",
            "ceoloide/switch_mx",
            json!({}),
        )],
    );
    document.mechanical = Some(config);
    let assembly = crate::mechanical::resolve(&document, &contours);
    let mut snapshot = snapshot_for(&document, &contours, &assembly);

    let under = |x: f64| DragTarget::Battery {
        battery: MechanicalBattery {
            at: v(x, 35.0),
            cable_exit: v(x + 14.0, 35.0),
            ..cell.clone()
        },
    };
    assert!(evaluate_drag(&snapshot, &under(80.0)).is_empty());
    assert!(evaluate_drag(&snapshot, &under(110.0)).is_empty());
    snapshot.keepouts.push(keepout(
        "ic-below",
        KeepoutKind::ComponentBody,
        rect(78.0, 33.0, 82.0, 37.0),
        (-9.0, -7.8),
    ));
    let hits = evaluate_drag(&snapshot, &under(80.0));
    assert!(
        hits.iter()
            .any(|h| !h.near && h.blocker_id == "ic-below" && h.kind == LiveBlockerKind::Component),
        "must catch non-switch component in lowered Z band: {hits:?}"
    );
}

#[test]
fn dragging_component_named_battery_still_hits_stationary_battery() {
    let target = drag_rect("battery", 45.0, 25.0, 55.0, 35.0, (-5.0, -2.0));

    // Case A: Snapshot keepout path (BatteryAndCable literally owned by "battery").
    let mut keepout_snapshot = base_snapshot();
    keepout_snapshot.keepouts = vec![keepout(
        "battery",
        KeepoutKind::BatteryAndCable,
        rect(40.0, 20.0, 60.0, 40.0),
        (-6.0, -1.6),
    )];
    for hits in [
        evaluate_drag(&keepout_snapshot, &target),
        keepout_snapshot.evaluate_drag_ignoring(&target, &["battery".into()]),
    ] {
        assert!(
            hits.iter()
                .any(|h| !h.near && h.kind == LiveBlockerKind::Battery),
            "component literally named battery must still collide with BatteryAndCable keepout: {hits:?}"
        );
    }

    // Case B: Sibling fallback path when no BatteryAndCable keepout exists in snapshot.
    let mut fallback_snapshot = base_snapshot();
    fallback_snapshot.battery = Some(MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 20.0,
            y: 20.0,
            z: 4.0,
        },
        at: v(50.0, 30.0),
        cable_exit: v(60.0, 30.0),
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    });
    for hits in [
        evaluate_drag(&fallback_snapshot, &target),
        fallback_snapshot.evaluate_drag_ignoring(&target, &["battery".into()]),
    ] {
        assert!(
            hits.iter()
                .any(|h| !h.near && h.kind == LiveBlockerKind::Battery),
            "component literally named battery must still collide with sibling fallback battery: {hits:?}"
        );
    }
}

// Wave 3G: the draft battery fit solves under-controller cells against the
// same pre-resolved evaluated mount (owner-filtered, corridor findings) as
// committed `solve_placed_battery_fit`, so move feedback matches resolve.
#[test]
fn under_controller_draft_fit_matches_committed_owner_filtering_and_corridor() {
    use boardstudio_core_mechanical_base::mechanical::battery_fit::BatteryBlockReason;
    use boardstudio_core_mechanical_base::mechanical::battery_under_controller as under_controller;
    let contours = vec![rectangle(0.0, 0.0, 160.0, 100.0)];
    let mut document = switch_document(Vec::new(), Vec::new());
    let (def, part) = two_row_controller(
        80.0,
        50.0,
        PcbSocketPreset::MillMax315,
        McuPinPreset::MachinedRoundPin,
    );
    document.boards[0].part_ids.push(part.id.clone());
    document.parts.push(part);
    document.definitions.push(def);
    let mut config = configuration("board");
    let template = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 12.0,
            y: 20.0,
            z: 1.0,
        },
        at: v(80.0, 50.0),
        cable_exit: v(80.0, 62.0),
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::UnderController {
            part_id: "mcu".into(),
        },
    };
    let resolved = under_controller::resolve_under_controller_mount(
        &document,
        "board",
        &document.parts[0],
        &document.definitions[0],
        config.pcb_thickness,
    );
    let seated = under_controller::auto_seat_under_controller(
        &template,
        resolved.mount.as_ref().expect("mount"),
        resolved.corridor.as_ref().expect("corridor"),
        &config,
        &contours,
        &[],
        &[],
    )
    .expect("seat");
    config.battery = Some(seated.clone());
    document.mechanical = Some(config);
    let assembly = crate::mechanical::resolve::resolve(&document, &contours);
    assert!(
        !assembly
            .diagnostics
            .iter()
            .any(|d| d.id.starts_with("mechanical:battery-under-controller-")),
        "committed seat must be clean: {:?}",
        assembly.diagnostics
    );
    let snapshot = snapshot_for(&document, &contours, &assembly);
    // The snapshot pre-resolved the same evaluated mount + corridor.
    let stored = snapshot.under_controller_mounts.get("mcu").expect("mount");
    assert!(stored.mount.is_some() && stored.corridor.is_some());
    // The feasible draft solves clean: the socket's own hardware is filtered.
    let draft = snapshot.solve_battery_fit(&seated).expect("draft fit");
    assert!(draft.findings.is_empty(), "{:?}", draft.findings);
    // Moving the cell outside the corridor (but inside the board) reports the
    // corridor blocker attributed to the controller in both paths.
    let mut moved = seated.clone();
    moved.at = v(30.0, 25.0);
    moved.cable_exit = v(38.0, 25.0);
    let draft_moved = snapshot.solve_battery_fit(&moved).expect("draft fit");
    assert!(
        draft_moved.findings.iter().any(|f| matches!(
            &f.reason,
            BatteryBlockReason::ObstacleIntersection(hit) if hit.owner_id == "mcu:corridor"
        )),
        "{:?}",
        draft_moved.findings
    );
    let mut moved_doc = document.clone();
    moved_doc.mechanical.as_mut().unwrap().battery = Some(moved);
    let moved_assembly = crate::mechanical::resolve::resolve(&moved_doc, &contours);
    assert!(
        moved_assembly.diagnostics.iter().any(|d| {
            d.id == "mechanical:battery-under-controller-corridor" && d.severity == Severity::Error
        }),
        "{:?}",
        moved_assembly.diagnostics
    );
}

#[test]
fn wrong_board_under_controller_target_blocks_live_fit_like_committed() {
    use boardstudio_core_mechanical_base::mechanical::battery_fit::BatteryBlockReason;
    use boardstudio_core_mechanical_base::mechanical::battery_under_controller as under_controller;

    let contours = vec![rectangle(0.0, 0.0, 160.0, 100.0)];
    let mut document = switch_document(Vec::new(), Vec::new());
    let (def, part) = two_row_controller(
        80.0,
        50.0,
        PcbSocketPreset::MillMax315,
        McuPinPreset::MachinedRoundPin,
    );
    let mut board_b = document.boards[0].clone();
    board_b.id = "board-b".into();
    board_b.part_ids = vec![part.id.clone()];
    document.boards.push(board_b);
    document.parts.push(part);
    document.definitions.push(def);

    let mut config = configuration("board");
    let resolved = under_controller::resolve_under_controller_mount(
        &document,
        "board-b",
        &document.parts[0],
        &document.definitions[0],
        config.pcb_thickness,
    );
    let template = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 12.0,
            y: 20.0,
            z: 1.0,
        },
        at: v(80.0, 50.0),
        cable_exit: v(80.0, 62.0),
        angle_deg: 0.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::UnderController {
            part_id: "mcu".into(),
        },
    };
    let seated_under_b = under_controller::auto_seat_under_controller(
        &template,
        resolved.mount.as_ref().expect("mount"),
        resolved.corridor.as_ref().expect("corridor"),
        &config,
        &contours,
        &[],
        &[],
    )
    .expect("seat under board-b controller");

    config.battery = Some(seated_under_b.clone());
    document.mechanical = Some(config);

    let assembly = crate::mechanical::resolve::resolve(&document, &contours);
    assert!(
        assembly.diagnostics.iter().any(|d| {
            d.id == "mechanical:battery-under-controller-wrong-board"
                && d.severity == Severity::Error
        }),
        "committed resolve must reject cross-board controller: {:?}",
        assembly.diagnostics
    );

    let snapshot = snapshot_for(&document, &contours, &assembly);
    let draft = snapshot
        .solve_battery_fit(&seated_under_b)
        .expect("draft fit");
    assert!(
        draft.findings.iter().any(|f| matches!(
            &f.reason,
            BatteryBlockReason::UnknownObstacle { owner_id, .. } if owner_id == "mcu"
        )),
        "live draft fit must block cross-board controller with unknown obstacle: {:?}",
        draft.findings
    );
    assert!(
        !snapshot.under_controller_mounts.contains_key("mcu"),
        "wrong-board controller must not enter live snapshot mount map"
    );
}
