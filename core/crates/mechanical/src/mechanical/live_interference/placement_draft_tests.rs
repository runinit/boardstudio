use super::super::types::{BLOCKER_CLOSURE_SITE, SnapshotKeepout};
use super::*;
use crate::geometry2d::{add, points_bounds, scale};
use crate::mechanical::build_live_snapshot;
use crate::test_support::{
    assert_close, assert_point, edit_configuration, hardware, mirror_pair, mounting_hole_template,
    pair_construction_fixture, part_at, pose, rect_points as rect, rectangle, switch_document,
};
use boardstudio_model::mechanical::change::{
    BatteryChange, GasketSupportChange, MagneticRailChange, MechanicalTarget, MountChange,
    PairChange,
};
use serde_json::json;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

fn keepout(owner: &str, kind: KeepoutKind, points: Vec<Vec2>, z: (f64, f64)) -> SnapshotKeepout {
    SnapshotKeepout {
        bounds: points_bounds(&points),
        owner: owner.into(),
        kind,
        points,
        circle: None,
        z_range: z,
        courtyard_only: false,
    }
}

/// PCB 10..90 x 10..50 inside a 0..100 x 0..60 case.
fn snapshot() -> LiveClearanceSnapshot {
    LiveClearanceSnapshot {
        base_rings: vec![rectangle(10.0, 10.0, 90.0, 50.0)],
        outer: vec![rectangle(0.0, 0.0, 100.0, 60.0)],
        clearance: 0.5,
        minimum_wall: 2.05,
        settings_tolerance: 0.05,
        pcb_bottom: -1.6,
        plate_bottom: 3.5,
        suspension_top: 3.5,
        stack_range: (-6.0, 6.5),
        gasket_upper_z: Some((3.5, 5.0)),
        ..LiveClearanceSnapshot::default()
    }
}

fn mount(id: &str, at: Vec2, hole: f64, boss: f64, height: Option<f64>) -> Mount {
    Mount {
        id: id.into(),
        at,
        kind: MountKind::Boss,
        hole_diameter: hole,
        boss_diameter: Some(boss),
        height,
    }
}

fn closure(id: &str, at: Vec2) -> PlacementItem {
    PlacementItem::Mount {
        mount: mount(id, at, 2.2, 4.0, None),
        collection: MountCollection::Closure,
    }
}

fn plain_hole(id: &str, at: Vec2) -> PlacementItem {
    PlacementItem::Mount {
        mount: Mount {
            kind: MountKind::Hole,
            boss_diameter: None,
            ..mount(id, at, 2.2, 0.0, None)
        },
        collection: MountCollection::Suspension,
    }
}

fn suspension(id: &str, at: Vec2) -> PlacementItem {
    PlacementItem::Mount {
        mount: mount(id, at, 2.2, 4.0, None),
        collection: MountCollection::Suspension,
    }
}

fn support(id: &str, at: Vec2, anchor: f64) -> MechanicalGasketSupport {
    MechanicalGasketSupport {
        fit_error: None,
        placement: None,
        id: id.into(),
        region_id: "r".into(),
        outline_key: "k".into(),
        anchor,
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

fn evaluator(snapshot: LiveClearanceSnapshot, document: &ProjectDoc) -> PlacementEvaluator {
    PlacementEvaluator::from_snapshot(snapshot, document, &edit_configuration())
}

fn empty_document() -> ProjectDoc {
    switch_document(vec![], vec![])
}

fn draft(items: impl IntoIterator<Item = (PlacementItem, bool)>) -> PlacementDraft {
    PlacementDraft::from_candidates(
        items
            .into_iter()
            .map(|(item, pinned)| PlacementCandidate { item, pinned })
            .collect(),
    )
}

// Deliverable 1: full-size geometry descriptors.

#[test]
fn screw_bores_report_full_size_m2_and_m3_geometry_per_board() {
    let evaluator = evaluator(snapshot(), &empty_document());
    let m2 = PlacementItem::Mount {
        mount: mount("m2", v(5.0, 5.0), 2.2, 4.0, Some(3.0)),
        collection: MountCollection::Closure,
    };
    let Some(PlacementGeometry::ScrewBore(bore)) = evaluator.geometry(&m2) else {
        panic!("closure mount must yield a screw bore");
    };
    assert_eq!(bore.thread, ScrewThread::M2);
    assert_eq!(bore.thread.label(), "M2");
    assert_eq!(bore.board_id, "board");
    assert_eq!(bore.collection, MountCollection::Closure);
    assert_point(bore.at, v(5.0, 5.0));
    assert_close(bore.bore_radius, 1.1);
    assert_close(bore.outer_radius, 2.0);
    // A boss with a height hangs below the closure top (plate bottom).
    assert_eq!(bore.z_band, (0.5, 3.5));

    let m3 = PlacementItem::Mount {
        mount: Mount {
            kind: MountKind::Hole,
            boss_diameter: None,
            ..mount("m3", v(50.0, 30.0), 3.2, 0.0, None)
        },
        collection: MountCollection::Suspension,
    };
    let Some(PlacementGeometry::ScrewBore(bore)) = evaluator.geometry(&m3) else {
        panic!("suspension hole must yield a screw bore");
    };
    assert_eq!(bore.thread, ScrewThread::M3);
    assert_close(bore.thread.nominal_diameter(), 3.0);
    assert_close(bore.bore_radius, 1.6);
    assert_close(bore.outer_radius, 1.6);
    assert_eq!(bore.z_band, (-6.0, 6.5), "plain holes span the stack");
    assert_eq!(ScrewThread::for_hole(2.7), ScrewThread::M2_5);

    let degenerate = PlacementItem::Mount {
        mount: mount("bad", v(f64::NAN, 0.0), 2.2, 4.0, None),
        collection: MountCollection::Closure,
    };
    assert_eq!(evaluator.geometry(&degenerate), None);
}

#[test]
fn gasket_solids_reuse_the_compiled_pad_footprint_and_bands() {
    let mut snapshot = snapshot();
    snapshot.gasket_pad_inner = 0.75;
    let evaluator = evaluator(snapshot, &empty_document());
    let item = PlacementItem::GasketSupport {
        support: support("g1", v(50.0, 5.0), 0.25),
    };
    let Some(PlacementGeometry::GasketSolid(solid)) = evaluator.geometry(&item) else {
        panic!("support must yield a gasket solid");
    };
    let expected = crate::mechanical::gasket::gasket_pad_footprint(
        v(50.0, 5.0),
        v(1.0, 0.0),
        v(0.0, 1.0),
        10.0,
        3.0,
        0.75,
    );
    assert_eq!(solid.footprint, expected);
    assert_eq!(solid.support_id, "g1");
    assert_eq!(solid.board_id, "board");
    assert_close(solid.length, 10.0);
    assert_close(solid.width, 3.0);
    assert_close(solid.z_band.0, 1.8);
    assert_close(solid.z_band.1, 3.5);
    assert_eq!(solid.upper_z_band, Some((3.5, 5.0)));
}

#[test]
fn tadpole_geometry_asymmetric_mirror_and_lowering() {
    let mut primary_snap = snapshot();
    primary_snap.gasket_pad_inner = 0.75;
    primary_snap.gasket_style = Some(GasketStyle::Tadpole);
    primary_snap.gasket_tadpole_stem = Some(((5.0, 6.5), ExplosionGroup::Plate));
    primary_snap.keepouts = vec![
        // Inside the old rectangular corner (x=45.5), well clear of the circular bulb (x=50, r=1.725).
        keepout(
            "rect-corner",
            KeepoutKind::ComponentBody,
            rect(45.2, 6.0, 46.2, 8.2),
            (1.8, 3.5),
        ),
        // Just beyond the old rect top (8.75) but within clearance of the circular bulb (8.975).
        keepout(
            "bulb-tip",
            KeepoutKind::ComponentBody,
            rect(49.5, 9.1, 50.5, 9.4),
            (1.8, 3.5),
        ),
        // Above the upper bulb (5.0), overlapping the carrier stem Z band (5.0..6.5).
        keepout(
            "stem-hit",
            KeepoutKind::ComponentBody,
            rect(49.6, 7.0, 50.4, 7.6),
            (5.2, 6.2),
        ),
    ];
    primary_snap.tracks = vec![MechanicalGasketTrack {
        region_id: "r".into(),
        start: v(40.0, 5.0),
        end: v(70.0, 5.0),
        start_anchor: 0.0,
        end_anchor: 1.0,
    }];
    primary_snap.supports = vec![support("g2", v(58.0, 5.0), 0.6)];

    let mut document = empty_document();
    let mut hw = hardware(vec![], HardwareTransport::None);
    let mapping = pose(120.0, 4.0, 10.0);
    hw.pairs.push(mirror_pair(
        "pair",
        ["left", "right"],
        mapping,
        pair_construction_fixture(),
        vec![],
    ));
    document.hardware = Some(hw);
    let right = MirrorPartner::for_instance(&document, "left").expect("left partner");

    let mut companion_snap = snapshot();
    companion_snap.gasket_pad_inner = 2.0;
    companion_snap.gasket_style = Some(GasketStyle::Tadpole);
    companion_snap.gasket_tadpole_stem = Some(((2.2, 4.0), ExplosionGroup::Pcb));

    let mut ev = evaluator(primary_snap.clone(), &document)
        .with_mirror(Some(right.clone()))
        .with_mirror_snapshot(Some(companion_snap));
    let item = PlacementItem::GasketSupport {
        support: support("g1", v(50.0, 5.0), 0.25),
    };
    let eval = ev.evaluate_item(&PlacementDraft::default(), &item);

    let Some(PlacementGeometry::GasketSolid(primary)) = eval.geometry else {
        panic!("primary solid expected");
    };
    let pin = primary.tadpole.expect("tadpole pin");
    assert_point(pin.pin_at, v(50.0, 7.25));
    assert_close(pin.bulb_radius, 1.725);
    assert_close(pin.stem_radius, 1.075);
    assert_eq!(
        (pin.bulb_radius, pin.stem_radius),
        crate::mechanical::gasket::tadpole_pin_radii(3.0)
    );
    assert_eq!(pin.stem_z_band, Some((5.0, 6.5)));
    assert_eq!(pin.stem_explosion_group, ExplosionGroup::Plate);

    // Lowering uses circular bulb+stem geometry plus along-track spacing, skipping the unused rect corner.
    let ids: Vec<&str> = eval
        .obstacles
        .iter()
        .map(|o| o.blocker_id.as_str())
        .collect();
    assert!(!ids.contains(&"rect-corner"), "{ids:?}");
    assert!(
        ids.contains(&"bulb-tip") && ids.contains(&"stem-hit") && ids.contains(&"g2"),
        "{ids:?}"
    );

    // Asymmetric companion snapshot drives the mirrored pin's offset & stem band.
    let Some(PlacementGeometry::GasketSolid(mirrored)) = eval.mirrored else {
        panic!("mirrored solid expected");
    };
    let m_pin = mirrored.tadpole.expect("mirrored tadpole pin");
    assert_eq!(mirrored.board_id, "right");
    assert_point(
        m_pin.pin_at,
        add(
            pair::forward(mapping, v(50.0, 5.0)),
            scale(pair::forward_vector(mapping, v(0.0, 1.0)), 3.5),
        ),
    );
    assert_eq!(m_pin.stem_z_band, Some((2.2, 4.0)));
    assert_eq!(m_pin.stem_explosion_group, ExplosionGroup::Pcb);

    for style in [None, Some(GasketStyle::PoronStrip)] {
        let mut non_tadpole = primary_snap.clone();
        non_tadpole.gasket_style = style;
        let Some(PlacementGeometry::GasketSolid(s)) =
            evaluator(non_tadpole, &document).geometry(&item)
        else {
            panic!("solid expected");
        };
        assert_eq!(s.tadpole, None);
    }
}

#[test]
fn compiled_tadpole_pins_match_the_preview_with_zero_drift() {
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    document.mechanical.as_mut().expect("config").architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::Tadpole,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let config = document.mechanical.clone().expect("config");
    let inputs = MechanicalInputs {
        board_id: config.board_id.clone(),
        configuration: config,
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours,
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    };
    let evaluator = PlacementEvaluator::new(&document, &inputs, &assembly);
    let support = assembly.gasket_supports.first().expect("compiled support");
    let body = |suffix: &str| {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == format!("gasket:{}:{suffix}", support.id))
            .expect("compiled tadpole body")
    };
    let Some(PlacementGeometry::GasketSolid(solid)) =
        evaluator.geometry(&PlacementItem::GasketSupport {
            support: support.clone(),
        })
    else {
        panic!("support must yield a gasket solid");
    };
    let pin = solid.tadpole.expect("tadpole pin");
    let bulb = &body("tadpole").contours[0].points;
    let stem = body("tadpole-stem");
    let center = super::super::geometry::centroid(bulb);
    assert!((pin.pin_at.x - center.x).abs() < 1e-6 && (pin.pin_at.y - center.y).abs() < 1e-6);
    let radius = |pts: &[Vec2]| {
        pts.iter()
            .map(|p| ((p.x - center.x).powi(2) + (p.y - center.y).powi(2)).sqrt())
            .fold(0.0, f64::max)
    };
    assert!((radius(bulb) - pin.bulb_radius).abs() < 1e-6);
    assert!((radius(&stem.contours[0].points) - pin.stem_radius).abs() < 1e-6);
    assert_eq!(
        pin.stem_z_band,
        stem.body.z.map(|z| (z, z + stem.body.thickness))
    );
    assert_eq!(pin.stem_explosion_group, ExplosionGroup::Plate);
    let upper = body("tadpole-upper");
    assert_eq!(
        solid.upper_z_band,
        upper.body.z.map(|z| (z, z + upper.body.thickness))
    );
}

// Deliverable 2: exact obstacle attribution.

fn labelled_document() -> ProjectDoc {
    let mut usb = crate::test_support::definition("usb-def", "connector", None);
    usb.name = "USB receptacle".into();
    usb.port_interfaces = vec![PortInterface {
        id: "usb".into(),
        label: "USB-C".into(),
        at: v(0.0, 0.0),
        out: v(0.0, 1.0),
        width: 9.0,
        z_bottom: 0.0,
        height: 3.5,
        corner_radius: 1.0,
        max_reach: None,
    }];
    let mcu = crate::test_support::definition(
        "mcu-def",
        "controller",
        Some(("ceoloide/mcu_nice_nano", json!({}))),
    );
    let mut cap = crate::test_support::definition("cap-def", "passive", None);
    cap.name = "Capacitor".into();
    switch_document(
        vec![
            part_at("usb", "usb-def", 50.0, 55.0),
            part_at("mcu", "mcu-def", 30.0, 30.0),
            part_at("cap", "cap-def", 70.0, 30.0),
        ],
        vec![usb, mcu, cap],
    )
}

fn labelled_snapshot() -> LiveClearanceSnapshot {
    let mut snapshot = snapshot();
    snapshot.keepouts = vec![
        keepout(
            "usb",
            KeepoutKind::PortAccessCorridor,
            rect(45.0, 52.0, 55.0, 62.0),
            (0.0, 3.5),
        ),
        keepout(
            "mcu",
            KeepoutKind::ComponentBody,
            rect(25.0, 20.0, 35.0, 40.0),
            (0.0, 3.0),
        ),
        keepout(
            "cap",
            KeepoutKind::ComponentBody,
            rect(68.0, 28.0, 72.0, 32.0),
            (0.0, 3.0),
        ),
        keepout(
            "sw-cut",
            KeepoutKind::SwitchCutout,
            rect(60.0, 40.0, 74.0, 54.0),
            (2.0, 3.5),
        ),
        keepout(
            "sw-house",
            KeepoutKind::SwitchHousing,
            rect(15.0, 40.0, 22.0, 47.0),
            (0.0, 3.5),
        ),
    ];
    snapshot
}

fn worst(evaluator: &mut PlacementEvaluator, item: PlacementItem) -> PlacementObstacle {
    let evaluation = evaluator.evaluate_item(&PlacementDraft::default(), &item);
    assert!(!evaluation.is_clear(), "{evaluation:?}");
    evaluation.obstacles[0].clone()
}

#[test]
fn obstacles_name_the_exact_obstructing_part() {
    let document = labelled_document();
    let mut evaluator = evaluator(labelled_snapshot(), &document);

    let usb = worst(&mut evaluator, suspension("a", v(50.0, 54.0)));
    assert_eq!(usb.kind, PlacementObstacleKind::PortOpening);
    assert_eq!(usb.label, "USB-C opening");
    assert_eq!(usb.blocker_id, "usb");

    let mcu = worst(&mut evaluator, suspension("b", v(30.0, 30.0)));
    assert_eq!(mcu.kind, PlacementObstacleKind::Controller);
    assert_eq!(mcu.label, "controller");
    assert_eq!(mcu.blocker_id, "mcu");

    let cap = worst(&mut evaluator, suspension("c", v(70.0, 30.0)));
    assert_eq!(cap.kind, PlacementObstacleKind::Component);
    assert_eq!(cap.label, "Capacitor");

    let cutout = worst(&mut evaluator, suspension("d", v(67.0, 47.0)));
    assert_eq!(cutout.kind, PlacementObstacleKind::PlateCutout);
    assert_eq!(cutout.label, "plate cutout");
    assert_eq!(cutout.blocker_id, "sw-cut");

    let housing = worst(&mut evaluator, suspension("e", v(18.0, 43.0)));
    assert_eq!(housing.kind, PlacementObstacleKind::Switch);
    assert_eq!(housing.label, "switch");

    // Closure screws must clear the PCB outline; suspension screws need not.
    let pcb = worst(&mut evaluator, closure("f", v(50.0, 25.0)));
    assert_eq!(pcb.kind, PlacementObstacleKind::Pcb);
    assert_eq!(pcb.label, "PCB");
    assert!(!pcb.near && pcb.deficit_mm > 0.0);
    let floating =
        evaluator.evaluate_item(&PlacementDraft::default(), &suspension("g", v(50.0, 25.0)));
    assert!(floating.is_clear(), "{floating:?}");
    let rim = evaluator.evaluate_item(&PlacementDraft::default(), &closure("h", v(5.0, 30.0)));
    assert!(
        rim.obstacles
            .iter()
            .all(|obstacle| obstacle.kind != PlacementObstacleKind::Pcb),
        "{rim:?}"
    );
    // Shortfall inside the clearance band is amber.
    let near = evaluator.evaluate_item(&PlacementDraft::default(), &closure("i", v(7.7, 30.0)));
    let pcb = near
        .obstacles
        .iter()
        .find(|obstacle| obstacle.kind == PlacementObstacleKind::Pcb)
        .expect("PCB shortfall");
    assert!(pcb.near, "{pcb:?}");
}

#[test]
fn draft_mount_rejections_name_cutout_and_exterior_obstacles() {
    let hole = rect(40.0, 20.0, 60.0, 40.0);
    let mut snapshot = snapshot();
    snapshot.holes = vec![hole.clone()];
    let mut evaluator = evaluator(snapshot, &empty_document());
    for (at, kind, reason) in [
        (
            v(50.0, 30.0),
            PlacementObstacleKind::CutoutHole,
            "inside a cutout hole",
        ),
        (
            v(120.0, 30.0),
            PlacementObstacleKind::CaseExterior,
            "outside the case exterior",
        ),
    ] {
        let item = plain_hole("m", at);
        let evaluation = evaluator.evaluate_item(&PlacementDraft::default(), &item);
        assert!(
            evaluation
                .obstacles
                .iter()
                .any(|obstacle| obstacle.kind == kind && !obstacle.near),
            "{evaluation:?}"
        );
        let rejection = evaluation
            .kernel_rejection("plate")
            .expect("rejection names the obstacle");
        assert!(rejection.contains(reason), "{rejection}");
        assert!(rejection.contains("'m'"), "{rejection}");
    }
    let item = plain_hole("m", v(20.0, 30.0));
    let evaluation = evaluator.evaluate_item(&PlacementDraft::default(), &item);
    assert_eq!(evaluation.kernel_rejection("plate"), None);
}

#[test]
fn draft_siblings_replace_accepted_mounts_and_retired_hardware_is_ignored() {
    let mut snapshot = snapshot();
    snapshot.mounts = vec![
        (
            mount("old", v(30.0, 30.0), 2.2, 4.0, None),
            MountCollection::Suspension,
        ),
        (
            mount("kept", v(70.0, 30.0), 2.2, 4.0, None),
            MountCollection::Closure,
        ),
    ];
    // The accepted mount's own hardware keepout stays in the snapshot.
    snapshot.keepouts = vec![keepout(
        "old",
        KeepoutKind::ExistingHardware,
        rect(28.0, 28.0, 32.0, 32.0),
        (-6.0, 6.5),
    )];
    let mut evaluator = evaluator(snapshot, &empty_document());
    let draft = draft([
        (suspension("moved", v(50.0, 30.0)), true),
        (suspension("probe", v(30.0, 30.0)), false),
    ]);
    // "old" was dropped by the draft: neither it nor its hardware blocks.
    let probe = evaluator.evaluate_item(&draft, &suspension("probe", v(30.0, 30.0)));
    assert!(probe.is_clear(), "{probe:?}");
    // Draft siblings block at their draft positions.
    let onto = evaluator.evaluate_item(&draft, &suspension("probe", v(51.0, 30.0)));
    assert_eq!(onto.obstacles[0].kind, PlacementObstacleKind::SiblingMount);
    assert_eq!(onto.obstacles[0].blocker_id, "moved");
    assert_eq!(onto.obstacles[0].label, "screw mount");
    // Collections the draft does not own keep their accepted mounts.
    let closure_hit = evaluator.evaluate_item(&draft, &suspension("probe", v(70.5, 30.0)));
    assert_eq!(closure_hit.obstacles[0].blocker_id, "kept");
    // The evaluator restores the accepted snapshot after each call.
    assert_eq!(evaluator.snapshot.mounts.len(), 2);
    assert_eq!(evaluator.evaluate_draft(&draft).len(), 2);
}

// Deliverable 3: pinned-location preservation.

#[test]
fn regeneration_preserves_pinned_items_and_drops_conflicting_suggestions() {
    let evaluator = evaluator(snapshot(), &empty_document());
    let current = draft([
        (closure("pinned", v(20.0, 20.0)), true),
        (closure("auto-1", v(70.0, 30.0)), false),
        (
            PlacementItem::GasketSupport {
                support: support("g-pinned", v(50.0, 5.0), 0.5),
            },
            true,
        ),
    ]);
    let regenerated = current.regenerate_unpinned(
        &evaluator,
        [
            closure("auto-a", v(21.0, 20.0)), // overlaps the pinned bore
            closure("pinned", v(80.0, 40.0)), // reuses the pinned id
            closure("auto-b", v(60.0, 45.0)), // clear
            closure("auto-c", v(20.0, 26.0)), // clear of the pinned bore
            PlacementItem::GasketSupport {
                support: support("g-auto", v(52.0, 5.0), 0.52),
            },
        ],
    );
    let ids: Vec<&str> = regenerated
        .candidates
        .iter()
        .map(|candidate| candidate.item.id())
        .collect();
    assert_eq!(ids, ["pinned", "g-pinned", "auto-b", "auto-c"]);
    assert_eq!(regenerated.get("pinned"), current.get("pinned"));
    assert_eq!(regenerated.get("g-pinned"), current.get("g-pinned"));
    assert!(!regenerated.get("auto-b").unwrap().pinned);

    let mut placed = regenerated.clone();
    placed.place(closure("auto-b", v(61.0, 45.0)));
    assert!(placed.get("auto-b").unwrap().pinned);
    assert!(placed.set_pinned("auto-c", true));
    assert!(!placed.set_pinned("missing", true));
    let again = placed.regenerate_unpinned(&evaluator, []);
    assert_eq!(again.candidates.len(), 4);
    assert_point(again.get("auto-b").unwrap().item.at(), v(61.0, 45.0));
}

// Deliverable 4: mirrored-partner preview coordinates.

#[test]
fn mirrored_partner_coordinates_follow_the_pair_map_from_either_member() {
    let mut document = empty_document();
    let mut hardware = hardware(vec![], HardwareTransport::None);
    let mapping = pose(120.0, 4.0, 10.0);
    hardware.pairs.push(mirror_pair(
        "pair",
        ["left", "right"],
        mapping,
        pair_construction_fixture(),
        vec![],
    ));
    document.hardware = Some(hardware);

    let right = MirrorPartner::for_instance(&document, "left").expect("left partner");
    assert_eq!(right.instance_id, "right");
    let left = MirrorPartner::for_instance(&document, "right").expect("right partner");
    assert_eq!(left.instance_id, "left");
    assert_eq!(MirrorPartner::for_instance(&document, "other"), None);

    let point = v(12.5, -3.0);
    let mapped = right.project_point(point);
    assert_point(mapped, pair::forward(mapping, point));
    let back = left.project_point(mapped);
    assert!((back.x - point.x).abs() < 1e-9 && (back.y - point.y).abs() < 1e-9);

    let mut mirrored_evaluator = evaluator(snapshot(), &document).with_mirror(Some(right.clone()));
    assert_eq!(mirrored_evaluator.mirror(), Some(&right));
    let item = closure("c1", v(5.0, 5.0));
    let evaluation = mirrored_evaluator.evaluate_item(&PlacementDraft::default(), &item);
    let Some(PlacementGeometry::ScrewBore(mirrored)) = evaluation.mirrored else {
        panic!("mirrored preview expected");
    };
    assert_eq!(mirrored.board_id, "right");
    assert_eq!(mirrored.mount_id, "c1");
    assert_point(mirrored.at, pair::forward(mapping, v(5.0, 5.0)));

    let PlacementItem::GasketSupport { support: projected } =
        right.project(&PlacementItem::GasketSupport {
            support: support("g", v(10.0, 2.0), 0.1),
        })
    else {
        unreachable!()
    };
    assert_point(projected.at, pair::forward(mapping, v(10.0, 2.0)));
    assert_point(projected.normal, pair::forward_vector(mapping, v(0.0, 1.0)));
    assert_point(
        projected.tangent,
        pair::forward_vector(mapping, v(1.0, 0.0)),
    );
    assert!(
        evaluator(snapshot(), &document)
            .evaluate_item(&PlacementDraft::default(), &item)
            .mirrored
            .is_none()
    );
}

// Deliverable 5: atomic single-Undo batch commit.

fn board_target() -> MechanicalTarget {
    MechanicalTarget::Board {
        board_id: "board".into(),
    }
}

fn gasket_with(closure: CaseClosureSpec) -> EnclosureArchitecture {
    let mut architecture = EnclosureArchitecture::plate_tab_gasket_default();
    if let EnclosureArchitecture::Gasket { closure: spec, .. } = &mut architecture {
        *spec = closure;
    }
    architecture
}

#[test]
fn committed_closures_keep_their_recorded_kind_and_region() {
    let mut base = draft([(closure("generated", v(5.0, 5.0)), false)]);
    let PlacementItem::Mount { mount, .. } = closure("generated", v(5.0, 5.0)) else {
        unreachable!("closure items are mounts");
    };
    let mut generated = ClosureMount::new(ClosureMountKind::GasketScrew, mount);
    generated.region_id = Some("region-a".into());
    base.adopt_generated_closures(
        &gasket_with(CaseClosureSpec::default_screws()),
        [generated.clone()],
    );
    let mut next = base.clone();
    next.place(closure("hand-added", v(20.0, 5.0)));
    let edits = next
        .commit_edits(&base, &board_target(), None)
        .expect("placement edits");
    let PlacementItem::Mount {
        mount: hand_added, ..
    } = closure("hand-added", v(20.0, 5.0))
    else {
        unreachable!("closure items are mounts");
    };
    assert_eq!(
        edits
            .into_iter()
            .map(|edit| edit.change)
            .collect::<Vec<_>>(),
        [MechanicalChange::Mount(MountChange::SetClosureMounts(
            vec![
                generated,
                ClosureMount::new(ClosureMountKind::GasketScrew, hand_added),
            ]
        ))]
    );
}

#[test]
fn a_closure_with_no_identity_under_magnetic_rails_refuses_to_commit() {
    let mut base = draft([]);
    base.adopt_generated_closures(&gasket_with(CaseClosureSpec::default_magnetic_rails()), []);
    let mut next = base.clone();
    next.place(closure("stray", v(20.0, 5.0)));
    let error = next
        .commit_edits(&base, &board_target(), None)
        .expect_err("rails take no discrete closures");
    assert!(error.contains("no discrete closure mounts"), "{error}");
    next.place(suspension("s1", v(10.0, 10.0)));
    assert!(next.remove("stray"));
    assert!(matches!(
        &next
            .commit_edits(&base, &board_target(), None)
            .expect("suspension edits stay available")[..],
        [MechanicalEdit {
            change: MechanicalChange::Mount(MountChange::SetSuspensionMounts(_)),
            ..
        }]
    ));
}

#[test]
fn commit_edits_batch_every_changed_collection_and_linked_support() {
    let base = draft([
        (suspension("s1", v(10.0, 10.0)), false),
        (closure("c1", v(5.0, 5.0)), false),
        (
            PlacementItem::GasketSupport {
                support: MechanicalGasketSupport {
                    pair_id: Some("g2".into()),
                    ..support("g1", v(20.0, 5.0), 0.2)
                },
            },
            false,
        ),
        (
            PlacementItem::GasketSupport {
                support: MechanicalGasketSupport {
                    pair_id: Some("g1".into()),
                    ..support("g2", v(80.0, 5.0), 0.8)
                },
            },
            false,
        ),
    ]);
    assert!(
        base.commit_edits(&base, &board_target(), None)
            .expect("placement edits")
            .is_empty()
    );

    let mut next = base.clone();
    next.place(closure("c2", v(95.0, 55.0)));
    next.place(PlacementItem::GasketSupport {
        support: MechanicalGasketSupport {
            pair_id: Some("g2".into()),
            ..support("g1", v(25.0, 5.0), 0.25)
        },
    });
    let template = mounting_hole_template();
    let edits = next
        .commit_edits(&base, &board_target(), Some(&template))
        .expect("placement edits");
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert!(
        edits.iter().all(|edit| edit.target == board_target()
            && edit.mounting_hole.as_deref() == Some(&template))
    );
    let MechanicalChange::Mount(MountChange::SetClosureMounts(closures)) = &edits[0].change else {
        panic!("{:?}", edits[0].change);
    };
    assert_eq!(
        closures
            .iter()
            .map(|c| (c.mount.id.as_str(), c.kind))
            .collect::<Vec<_>>(),
        [
            ("c1", ClosureMountKind::Screw),
            ("c2", ClosureMountKind::Screw)
        ]
    );
    let MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement {
        support_id,
        anchors,
    }) = &edits[1].change
    else {
        panic!("{:?}", edits[1].change);
    };
    assert_eq!(support_id, "g1");
    assert_eq!(
        anchors
            .iter()
            .map(|a| (a.id.as_str(), a.anchor))
            .collect::<Vec<_>>(),
        [("g1", 0.25), ("g2", 0.8)]
    );
    assert!(
        anchors
            .iter()
            .all(|a| a.placement == Some(GasketPlacement::User))
    );
}

#[test]
fn unlinking_a_physical_gasket_materializes_the_selected_half_before_resizing_it() {
    let mut gasket = support("left:0", v(20.0, 5.0), 0.25);
    gasket.pair_id = Some(gasket.id.clone());
    gasket.mirror_axis = None;
    let base = draft([(
        PlacementItem::GasketSupport {
            support: gasket.clone(),
        },
        false,
    )]);
    let target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    let mut edited = base.clone();
    gasket.length += 10.0;
    edited.place(PlacementItem::GasketSupport {
        support: gasket.clone(),
    });
    assert!(
        matches!(&edited.commit_edits(&base, &target, None).expect("placement edits")[..],
        [MechanicalEdit { change: MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement { anchors, .. }), .. }] if anchors.len() == 1)
    );
    gasket.unlinked = true;
    edited.place(PlacementItem::GasketSupport { support: gasket });
    let edits = edited
        .commit_edits(&base, &target, None)
        .expect("placement edits");
    assert!(matches!(&edits[..], [
        MechanicalEdit { change: MechanicalChange::Pair(PairChange::MakeFeatureLocal { feature_id, instance_id }), .. },
        MechanicalEdit { change: MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement { anchors, .. }), .. }
    ] if instance_id == "left" && feature_id == "left:0" && anchors.len() == 1 && anchors[0].unlinked));
}

#[test]
fn applying_a_draft_commits_all_edits_atomically_or_nothing() {
    let mut document = empty_document();
    let mut config = edit_configuration();
    config.mounts = vec![mount("s1", v(10.0, 10.0), 2.2, 4.0, None)];
    config.closure_mounts = Some(vec![]);
    document.mechanical = Some(config);
    let base = draft([(suspension("s1", v(10.0, 10.0)), false)]);
    let mut next = base.clone();
    next.place(suspension("s1", v(12.0, 11.0)));
    next.place(suspension("s2", v(40.0, 20.0)));
    next.place(closure("c1", v(3.0, 3.0)));
    let template = mounting_hole_template();
    let edits = next
        .commit_edits(&base, &board_target(), Some(&template))
        .expect("placement edits");
    assert_eq!(edits.len(), 2);
    let revision = document.revision;

    // A stale revision is refused without mutation.
    let untouched = document.clone();
    assert!(
        commit_placement_draft(
            &mut document,
            &[],
            revision + 1,
            &edits,
            &MechanicalIdentityLedger::default()
        )
        .is_err()
    );
    assert_eq!(document, untouched);

    // One failing edit rolls back the whole batch.
    let mut failing = edits.clone();
    failing.push(MechanicalEdit {
        target: board_target(),
        change: MechanicalChange::Mount(MountChange::SetPosition {
            collection: MountCollection::Suspension,
            mount_id: "missing".into(),
            at: v(1.0, 1.0),
        }),
        mounting_hole: None,
    });
    assert!(
        commit_placement_draft(
            &mut document,
            &[],
            revision,
            &failing,
            &MechanicalIdentityLedger::default()
        )
        .is_err()
    );
    assert_eq!(document, untouched);

    let changed = commit_placement_draft(
        &mut document,
        &[],
        revision,
        &edits,
        &MechanicalIdentityLedger::default(),
    )
    .expect("draft applies");
    assert!(!changed.is_empty());
    let stored = document.mechanical.as_ref().unwrap();
    assert_eq!(
        stored
            .mounts
            .iter()
            .map(|m| (m.id.as_str(), m.at))
            .collect::<Vec<_>>(),
        [("s1", v(12.0, 11.0)), ("s2", v(40.0, 20.0))]
    );
    assert_eq!(
        stored
            .closure_mounts
            .iter()
            .flatten()
            .map(|m| m.mount.id.as_str())
            .collect::<Vec<_>>(),
        ["c1"]
    );
    // The same batch through one engine operation: a single Undo step.
    let operation = EditOperation::ApplyMechanicalEdits { edits };
    assert!(matches!(
        operation,
        EditOperation::ApplyMechanicalEdits { ref edits } if edits.len() == 2
    ));
}

fn rail_spec(profile: MagneticRailProfile) -> CaseClosureSpec {
    CaseClosureSpec::MagneticRails {
        strip_width_mm: 3.0,
        strip_depth_mm: 2.1,
        recess_clearance_mm: 0.1,
        min_wall_mm: 1.0,
        min_segment_length_mm: 15.0,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        profile,
    }
}

fn magnets_spec() -> CaseClosureSpec {
    CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 2,
    }
}

/// The fixture's authored gasket tuning and pad settings. Tests that replace
/// the fixture architecture must carry these over: before the v10 cutover they
/// lived on `config.internal_gasket` / `config.gasket_layout` and survived an
/// architecture override, so resetting them changes the support layout.
fn fixture_gasket_layout(config: &MechanicalConfiguration) -> (GasketTuningSpec, GasketPadSpec) {
    match &config.architecture {
        EnclosureArchitecture::Gasket { tuning, pad, .. } => (tuning.clone(), pad.clone()),
        _ => (GasketTuningSpec::default(), GasketPadSpec::default()),
    }
}

fn compiled_magnetic_draft(
    spec: CaseClosureSpec,
) -> (PlacementEvaluator, PlacementDraft, MechanicalAssembly) {
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    let (tuning, pad) = fixture_gasket_layout(config);
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: spec,
        tuning,
        pad,
        two_piece: None,
    };
    let configuration = config.clone();
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let draft = PlacementDraft::from_resolved(&configuration, &assembly);
    let inputs = MechanicalInputs {
        board_id: configuration.board_id.clone(),
        configuration,
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours,
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    };
    (
        PlacementEvaluator::new(&document, &inputs, &assembly),
        draft,
        assembly,
    )
}

fn magnetic_ops<'a>(assembly: &'a MechanicalAssembly, part: &str) -> &'a [BodyOp] {
    &assembly
        .case
        .bodies
        .iter()
        .find(|entry| entry.body.id == part)
        .unwrap()
        .body
        .ops
}

#[test]
fn compiled_bars_and_disc_arrays_lower_to_opposed_rail_geometry() {
    for profile in [
        MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        },
        MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Rounded,
        },
        MagneticRailProfile::DiscArray { spacing_mm: 5.0 },
    ] {
        let (mut evaluator, draft, assembly) = compiled_magnetic_draft(rail_spec(profile));
        let rail = assembly.magnetic_rails.first().expect("compiled rail");
        let candidate = draft.get(&rail.id).unwrap();
        assert!(!candidate.pinned);
        let evaluation = evaluator.evaluate_item(&draft, &candidate.item);
        assert!(
            evaluation.is_clear(),
            "{}: {:?}",
            rail.id,
            evaluation.obstacles
        );
        let Some(PlacementGeometry::MagneticRail(geometry)) = evaluation.geometry else {
            panic!("expected rail geometry");
        };
        assert_eq!(geometry.profile, profile);
        assert_eq!(geometry.lower_z_band, rail.lower_z_band);
        assert_eq!(geometry.upper_z_band, rail.upper_z_band);
        assert_eq!(geometry.land_z_band.1, geometry.lower_z_band.1);
        assert!(geometry.land_z_band.0 < geometry.lower_z_band.0);
        assert_close(geometry.lower_z_band.1 - geometry.lower_z_band.0, 2.1);
        assert_close(geometry.upper_z_band.1 - geometry.upper_z_band.0, 2.1);
        assert_eq!(geometry.lower_z_band.1, geometry.upper_z_band.0);
        let land = magnetic_ops(&assembly, "bottom")
            .iter()
            .find_map(|op| match op {
                BodyOp::UnionPrism { id, ring, .. }
                    if id.starts_with(&format!("magnet-rail-land:{}:", rail.id)) =>
                {
                    Some(boardstudio_core_kernel::geometry::tessellate_exact_ring(
                        ring, 0.01,
                    ))
                }
                _ => None,
            })
            .expect("compiled land");
        for preview in &geometry.land_footprint {
            assert!(
                land.iter()
                    .any(|point| crate::geometry2d::distance(*preview, *point) < 1e-8),
                "{preview:?} absent from {land:?}"
            );
        }
        assert_eq!(geometry.land_footprint.len(), land.len());
        match profile {
            MagneticRailProfile::Bar { end_cap } => {
                assert!(geometry.disc_centers.is_empty());
                assert_eq!(
                    geometry.channel_footprint.len() == 4,
                    end_cap == MagneticRailEndCap::Square
                );
            }
            MagneticRailProfile::DiscArray { .. } => {
                let compiled_discs: Vec<_> = magnetic_ops(&assembly, "top-case")
                    .iter()
                    .filter_map(|op| match op {
                        BodyOp::SubtractCylinder {
                            id,
                            at,
                            z_min,
                            z_max,
                            ..
                        } if id.starts_with(&format!("magnet-rail-disc-upper:{}:", rail.id)) => {
                            assert_eq!((*z_min, *z_max), geometry.upper_z_band);
                            Some(*at)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(compiled_discs.len() >= 2);
                assert_eq!(geometry.disc_centers, compiled_discs);
                assert_eq!(geometry.channel_footprint.len(), 4);
            }
        }
    }
}

#[test]
fn gasket_screw_closure_snaps_to_eligible_sites_and_off_track_screw_blocks() {
    let (mut evaluator, base, assembly) =
        compiled_magnetic_draft(CaseClosureSpec::default_screws());
    assert!(
        !evaluator.snapshot.closure_sites.is_empty(),
        "a compiled screw gasket must publish eligible closure sites"
    );
    let seed = assembly
        .suggested_mounts
        .iter()
        .map(|closure| &closure.mount)
        .find(|mount| base.get(&mount.id).is_some())
        .expect("resolved screw closure")
        .clone();

    // A screw closure commit lowers to typed `SetClosureMounts` - each closure
    // keeping its generated gasket-screw kind and region - not the gasket-only
    // `AdoptClosurePositions`.
    let mut removed = base.clone();
    assert!(
        removed.remove(&seed.id),
        "the seeded closure is in the draft"
    );
    let edits = removed
        .commit_edits(&base, &board_target(), Some(&mounting_hole_template()))
        .expect("placement edits");
    let closures = edits
        .iter()
        .find_map(|edit| match &edit.change {
            MechanicalChange::Mount(MountChange::SetClosureMounts(closures)) => Some(closures),
            _ => None,
        })
        .unwrap_or_else(|| {
            panic!("gasket screw commit uses the typed closure lowering: {edits:?}")
        });
    for closure in closures {
        let generated = assembly
            .suggested_mounts
            .iter()
            .find(|suggested| suggested.mount.id == closure.mount.id)
            .expect("every committed closure was generated");
        assert_eq!(closure.kind, ClosureMountKind::GasketScrew);
        assert_eq!(closure.region_id, generated.region_id);
    }

    // Drag the screw to another eligible site a few mm along its edge, but
    // 1.5 mm off the track: the live editor flags the off-track position and
    // snaps it onto that site.
    let site = evaluator
        .snapshot
        .closure_sites
        .iter()
        .min_by(|a, b| {
            crate::geometry2d::distance(a.center, seed.at)
                .total_cmp(&crate::geometry2d::distance(b.center, seed.at))
        })
        .expect("seed site")
        .clone();
    let target = evaluator
        .snapshot
        .closure_sites
        .iter()
        .find(|other| {
            let d = crate::geometry2d::distance(other.center, site.center);
            other.region_id == site.region_id
                && (other.tangent.x * site.tangent.x + other.tangent.y * site.tangent.y) > 0.99
                && (3.0..8.0).contains(&d)
        })
        .expect("another eligible site on the same edge")
        .clone();
    let off_track = add(target.center, scale(target.normal, 1.5));
    let mut draft = base.clone();
    let off_item = PlacementItem::Mount {
        mount: Mount {
            at: off_track,
            ..seed.clone()
        },
        collection: MountCollection::Closure,
    };
    draft.place(off_item.clone());
    let off_eval = evaluator.evaluate_item(&draft, &off_item);
    assert!(
        off_eval.obstacles.iter().any(|o| !o.near
            && o.blocker_id == BLOCKER_CLOSURE_SITE
            && o.kind == PlacementObstacleKind::CaseWall),
        "an off-track gasket screw must report the closure-site obstacle: {:?}",
        off_eval.obstacles
    );
    let snapped = evaluator
        .snap_closure_site(&seed.id, off_track)
        .expect("eligible screw closure site");
    assert!(
        crate::geometry2d::distance(snapped, target.center) <= 0.5 + 1e-9,
        "the snap lands on the nearest eligible site: {snapped:?} vs {:?}",
        target.center
    );
    let snapped_item = PlacementItem::Mount {
        mount: Mount {
            at: snapped,
            ..seed.clone()
        },
        collection: MountCollection::Closure,
    };
    draft.place(snapped_item.clone());
    let snapped_eval = evaluator.evaluate_item(&draft, &snapped_item);
    assert!(
        snapped_eval
            .obstacles
            .iter()
            .all(|o| o.blocker_id != BLOCKER_CLOSURE_SITE),
        "a snapped gasket screw sits on an eligible site: {:?}",
        snapped_eval.obstacles
    );

    // Applying the snapped position keeps the screw exactly where it was
    // placed; an off-track position blocks with an actionable reason instead of
    // being silently dropped from the case.
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    document.mechanical.as_mut().unwrap().architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let board_contours = [BoardContours {
        board_id: document.boards[0].id.clone(),
        contours: contours.clone(),
    }];
    let place_at = |at: Vec2| {
        let mut placed = document.clone();
        let closures = assembly
            .suggested_mounts
            .iter()
            .map(|closure| ClosureMount {
                mount: Mount {
                    at: if closure.mount.id == seed.id {
                        at
                    } else {
                        closure.mount.at
                    },
                    ..closure.mount.clone()
                },
                ..closure.clone()
            })
            .collect();
        apply_batch_with_ledger(
            &mut placed,
            &board_contours,
            &[MechanicalEdit {
                target: board_target(),
                change: MechanicalChange::Mount(MountChange::SetClosureMounts(closures)),
                mounting_hole: Some(Box::new(mounting_hole_template())),
            }],
            &MechanicalIdentityLedger::default(),
        )
        .expect("closure placement applies");
        crate::mechanical::resolve(&placed, &contours)
    };
    let on_site = place_at(snapped);
    assert!(!on_site.generation_blocked, "{:?}", on_site.diagnostics);
    assert!(
        on_site
            .suggested_mounts
            .iter()
            .map(|closure| &closure.mount)
            .any(|mount| mount.id == seed.id
                && crate::geometry2d::distance(mount.at, snapped) < 1e-6),
        "the placed screw resolves at its snapped site: {:?}",
        on_site.suggested_mounts
    );
    let off_site = place_at(off_track);
    assert!(off_site.generation_blocked);
    assert!(
        off_site
            .diagnostics
            .iter()
            .any(|finding| finding.message.contains(&seed.id)
                && finding
                    .message
                    .contains("no longer fits its fixed position")),
        "an off-track screw names itself and the fit failure: {:?}",
        off_site.diagnostics
    );
}

#[test]
fn compiled_discrete_magnets_expose_two_blind_pockets_and_mirror() {
    let (mut evaluator, draft, assembly) = compiled_magnetic_draft(magnets_spec());
    let mount = assembly
        .suggested_mounts
        .first()
        .map(|closure| &closure.mount)
        .expect("resolved magnet");
    let item = &draft.get(&mount.id).unwrap().item;
    let mirror = MirrorPartner {
        instance_id: "right".into(),
        mapping: pose(125.0, 5.0, 12.0),
        feature_links: BTreeMap::new(),
    };
    evaluator = evaluator.with_mirror(Some(mirror.clone()));
    let evaluation = evaluator.evaluate_item(&draft, item);
    assert!(evaluation.is_clear(), "{:?}", evaluation.obstacles);
    let Some(PlacementGeometry::MagnetPocket(primary)) = evaluation.geometry else {
        panic!("expected magnet pocket");
    };
    let Some(PlacementGeometry::MagnetPocket(partner)) = evaluation.mirrored else {
        panic!("expected mirrored magnet");
    };
    assert_point(partner.at, mirror.project_point(primary.at));
    assert_eq!(partner.board_id, "right");
    assert!(primary.land_radius > primary.pocket_radius);
    assert_eq!(primary.lower_z_band.1, primary.upper_z_band.0);
    for (part, side, band) in [
        ("bottom", "lower", primary.lower_z_band),
        ("top-case", "upper", primary.upper_z_band),
    ] {
        assert!(magnetic_ops(&assembly, part).iter().any(|op| matches!(op,
            BodyOp::SubtractCylinder { id, at, radius, z_min, z_max, semantic: Some(FeatureSemantic::MagnetPocket), .. }
            if id.starts_with(&format!("magnet-pocket-{side}:{}:", mount.id)) && *at == primary.at && *radius == primary.pocket_radius && (*z_min, *z_max) == band
        )));
    }
    assert!(primary.land_z_band.unwrap().0 < primary.lower_z_band.0);
    let pinned = draft.regenerate_unpinned(&evaluator, []);
    assert!(
        pinned.get(&mount.id).is_none(),
        "generated magnet must be eligible for regeneration"
    );
}

fn magnetic_snapshot(spec: CaseClosureSpec) -> LiveClearanceSnapshot {
    let mut snapshot = labelled_snapshot();
    snapshot.closure_spec = Some(spec);
    snapshot.magnetic_shell = Some(super::super::types::MagneticShell {
        floor: -5.0,
        seam: 1.0,
        roof: 6.0,
        step_interior: vec![rectangle(1.0, 1.0, 99.0, 59.0)],
        top_cutouts: vec![],
        gasket_tower: None,
        gasket_grooves: vec![],
        magnet_pocket_radius: Some(1.55),
        lower_pocket: None,
        upper_pocket: None,
        lower_bar_rounded: false,
        upper_bar_rounded: false,
    });
    snapshot
}

fn test_rail(id: &str, at: Vec2, profile: MagneticRailProfile) -> PlacementItem {
    let channel_center = add(at, v(0.0, 3.6));
    PlacementItem::MagneticRail {
        rail: ResolvedMagneticRail {
            id: id.into(),
            region_id: "r".into(),
            outline_key: "k".into(),
            anchor: 0.25,
            at,
            channel_center,
            tangent: v(1.0, 0.0),
            normal: v(0.0, 1.0),
            length: 20.0,
            channel_width: 3.2,
            pocket_depth: 2.0,
            land_width: 5.2,
            lower_z_band: (-1.0, 1.0),
            upper_z_band: (1.0, 3.0),
            profile,
            disc_centers: if matches!(profile, MagneticRailProfile::DiscArray { .. }) {
                [-5.0, 0.0, 5.0]
                    .map(|x| add(channel_center, v(x, 0.0)))
                    .to_vec()
            } else {
                vec![]
            },
            placement: Some(GasketPlacement::Generated),
            pair_id: None,
            mirror_axis: None,
            unlinked: false,
            fit_error: None,
        },
    }
}

#[test]
fn magnetic_rail_reports_obstacles_and_blind_stock_shortfalls() {
    let profile = MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    };
    let mut snapshot = magnetic_snapshot(rail_spec(profile));
    snapshot.keepouts.push(keepout(
        "cap-upper",
        KeepoutKind::KeycapEnvelope,
        rect(49.0, 55.0, 51.0, 57.0),
        (2.0, 4.0),
    ));
    let mut evaluator = evaluator(snapshot, &labelled_document());
    let rail = test_rail("active", v(50.0, 52.0), profile);
    let peers = draft([
        (test_rail("peer", v(60.0, 52.0), profile), true),
        (
            PlacementItem::GasketSupport {
                support: support("gasket", v(50.0, 55.0), 0.5),
            },
            true,
        ),
    ]);
    let evaluation = evaluator.evaluate_item(&peers, &rail);
    for (id, kind, label) in [
        ("usb", PlacementObstacleKind::PortOpening, "USB-C opening"),
        (
            "peer",
            PlacementObstacleKind::SiblingMagneticRail,
            "magnetic rail",
        ),
        (
            "gasket",
            PlacementObstacleKind::SiblingGasket,
            "gasket support",
        ),
        ("cap-upper", PlacementObstacleKind::KeycapEnvelope, "keycap"),
    ] {
        assert!(
            evaluation
                .obstacles
                .iter()
                .any(|o| o.blocker_id == id && o.kind == kind && o.label == label && !o.near),
            "missing {id}: {:?}",
            evaluation.obstacles
        );
    }
    for (at, kind, label) in [
        (
            v(30.0, 53.5),
            PlacementObstacleKind::StepLip,
            "alignment step lip",
        ),
        (v(30.0, 56.0), PlacementObstacleKind::CaseWall, "case wall"),
        (
            v(30.0, 59.0),
            PlacementObstacleKind::CaseExterior,
            "case exterior",
        ),
        (v(30.0, 25.0), PlacementObstacleKind::Pcb, "PCB"),
    ] {
        let evaluation =
            evaluator.evaluate_item(&PlacementDraft::default(), &test_rail("probe", at, profile));
        assert!(
            evaluation
                .obstacles
                .iter()
                .any(|o| o.kind == kind && o.label == label && !o.near),
            "missing {label}: {:?}",
            evaluation.obstacles
        );
    }
    let mut too_short = test_rail("short", v(30.0, 2.0), profile);
    if let PlacementItem::MagneticRail { rail } = &mut too_short {
        rail.length = 14.0;
        rail.lower_z_band.0 = -4.5;
        rail.upper_z_band.1 = 5.5;
    }
    let evaluation = evaluator.evaluate_item(&PlacementDraft::default(), &too_short);
    for (id, deficit) in [
        ("rail-length", 1.0),
        ("pocket-floor", 0.5),
        ("pocket-roof", 0.5),
    ] {
        let hit = evaluation
            .obstacles
            .iter()
            .find(|o| o.blocker_id == id)
            .unwrap();
        assert_eq!(hit.kind, PlacementObstacleKind::MagneticFit);
        assert!(!hit.near);
        assert_close(hit.deficit_mm, deficit);
    }
}

#[test]
fn disc_array_shortfall_labels_the_circular_disc_pocket_fit() {
    let profile = MagneticRailProfile::DiscArray { spacing_mm: 6.0 };
    let mut evaluator = evaluator(magnetic_snapshot(rail_spec(profile)), &empty_document());
    let mut discs = test_rail("discs", v(30.0, 2.0), profile);
    if let PlacementItem::MagneticRail { rail } = &mut discs {
        rail.disc_centers.clear();
    }
    let evaluation = evaluator.evaluate_item(&PlacementDraft::default(), &discs);
    let hit = evaluation
        .obstacles
        .iter()
        .find(|o| o.blocker_id == "rail-discs")
        .unwrap();
    assert_eq!(hit.kind, PlacementObstacleKind::MagneticFit);
    assert_eq!(hit.label, "circular disc pocket fit");
    assert!(!hit.near);
}

#[test]
fn projecting_a_disc_rail_reflects_the_basis_land_and_all_pockets() {
    let profile = MagneticRailProfile::DiscArray { spacing_mm: 5.0 };
    let mirror = MirrorPartner {
        instance_id: "right".into(),
        mapping: pose(125.0, 5.0, 12.0),
        feature_links: BTreeMap::new(),
    };
    let source = test_rail("rail", v(30.0, 5.0), profile);
    let evaluator = evaluator(magnetic_snapshot(rail_spec(profile)), &empty_document());
    let projected = mirror.project(&source);
    let geometry = |item| match evaluator.geometry(item) {
        Some(PlacementGeometry::MagneticRail(rail)) => rail,
        _ => panic!("rail geometry expected"),
    };
    let (from, to) = (geometry(&source), geometry(&projected));
    assert_point(to.at, mirror.project_point(from.at));
    assert_point(to.channel_center, mirror.project_point(from.channel_center));
    assert_point(
        to.tangent,
        pair::forward_vector(mirror.mapping, from.tangent),
    );
    assert_point(to.normal, pair::forward_vector(mirror.mapping, from.normal));
    for (from, to) in from
        .disc_centers
        .iter()
        .zip(&to.disc_centers)
        .chain(from.land_footprint.iter().zip(&to.land_footprint))
    {
        assert_point(*to, mirror.project_point(*from));
    }
}

#[test]
fn magnetic_regeneration_keeps_pins_and_the_commit_batches_anchor_changes() {
    let profile = MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    };
    let document = empty_document();
    let rails = evaluator(magnetic_snapshot(rail_spec(profile)), &document);
    let pinned = test_rail("pinned-rail", v(30.0, 4.0), profile);
    let gasket = PlacementItem::GasketSupport {
        support: support("pinned-gasket", v(60.0, 7.0), 0.5),
    };
    let base = draft([(pinned.clone(), false), (gasket.clone(), true)]);
    let mut current = base.clone();
    current.place(pinned.clone());
    let generated = current.regenerate_unpinned(
        &rails,
        [
            test_rail("rail-overlap", v(33.0, 4.0), profile),
            test_rail("gasket-overlap", v(62.0, 4.0), profile),
            test_rail("clear", v(84.0, 4.0), profile),
        ],
    );
    assert_eq!(generated.get("pinned-rail"), current.get("pinned-rail"));
    assert_eq!(generated.get("pinned-gasket"), current.get("pinned-gasket"));
    assert_eq!(generated.candidates.len(), 3);
    assert!(!generated.get("clear").unwrap().pinned);

    let mut next = generated;
    next.place(suspension("mount", v(50.0, 30.0)));
    next.place(PlacementItem::GasketSupport {
        support: support("pinned-gasket", v(61.0, 7.0), 0.51),
    });
    let edits = next
        .commit_edits(&base, &board_target(), None)
        .expect("placement edits");
    assert_eq!(edits.len(), 3);
    assert!(matches!(
        edits[1].change,
        MechanicalChange::GasketSupport(GasketSupportChange::SetPlacement { .. })
    ));
    assert!(matches!(
        edits[0].change,
        MechanicalChange::Mount(MountChange::SetSuspensionMounts(_))
    ));
    let MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails }) =
        &edits[2].change
    else {
        panic!("missing rail edit");
    };
    assert_eq!(rails.len(), 1);
    assert_eq!(rails[0].id, "pinned-rail");
    assert_eq!(rails[0].length, Some(20.0));
    assert_eq!(rails[0].anchor, 0.25);
    assert_eq!(rails[0].placement, Some(GasketPlacement::User));
    let before_unpin = next.clone();
    assert!(next.set_pinned("pinned-rail", false));
    assert!(matches!(
        next.commit_edits(&before_unpin, &board_target(), None).expect("placement edits")
            .as_slice(),
        [MechanicalEdit {
            change: MechanicalChange::MagneticRail(MagneticRailChange::Remove { rail_id }),
            ..
        }] if rail_id == "pinned-rail"
    ));

    let snapshot = magnetic_snapshot(magnets_spec());
    let mut magnets = evaluator(snapshot, &document);
    let pocket = closure("pinned-pocket", v(25.0, 5.0));
    let draft = draft([(pocket.clone(), true), (gasket, true)]);
    let overlap = closure("pocket-overlap", v(26.0, 5.0));
    let hit = magnets.evaluate_item(&draft, &overlap);
    assert!(hit.obstacles.iter().any(|o| o.blocker_id == "pinned-pocket"
        && o.kind == PlacementObstacleKind::SiblingMount
        && o.label == "magnet pocket"
        && !o.near));
    let generated =
        draft.regenerate_unpinned(&magnets, [overlap, closure("pocket-clear", v(85.0, 4.0))]);
    assert_eq!(generated.get("pinned-pocket"), draft.get("pinned-pocket"));
    assert_eq!(generated.candidates.len(), 3);
    assert!(generated.get("pocket-clear").is_some());
}

#[test]
fn draft_remove_suppresses_rail_and_unpin_uses_targeted_remove_without_clearing_removed() {
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: rail_spec(MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        }),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let initial = crate::mechanical::resolve(&document, &contours);
    assert!(!initial.generation_blocked);
    let mut base = PlacementDraft::from_resolved(document.mechanical.as_ref().unwrap(), &initial);
    let mut rail_ids: Vec<String> = base
        .candidates
        .iter()
        .filter_map(|c| match &c.item {
            PlacementItem::MagneticRail { rail } => Some(rail.id.clone()),
            _ => None,
        })
        .collect();
    assert!(rail_ids.len() >= 2);
    let removed_id = rail_ids.remove(0);
    let pinned_id = rail_ids.remove(0);

    let mut next = base.clone();
    assert!(next.remove(&removed_id));
    assert!(next.set_pinned(&pinned_id, true));
    let target = MechanicalTarget::Board {
        board_id: document.boards[0].id.clone(),
    };
    let board_contours = [BoardContours {
        board_id: document.boards[0].id.clone(),
        contours: contours.clone(),
    }];
    let edits = next
        .commit_edits(&base, &target, None)
        .expect("placement edits");
    apply_batch_with_ledger(
        &mut document,
        &board_contours,
        &edits,
        &MechanicalIdentityLedger::default(),
    )
    .unwrap();
    let after_apply = crate::mechanical::resolve(&document, &contours);
    assert!(
        !after_apply
            .magnetic_rails
            .iter()
            .any(|rail| rail.id == removed_id),
        "suppressed removed rail must stay absent after resolve"
    );
    assert_eq!(
        after_apply
            .magnetic_rails
            .iter()
            .find(|rail| rail.id == pinned_id)
            .unwrap()
            .placement,
        Some(GasketPlacement::User)
    );

    // Unpinning one pinned rail removes only that anchor while leaving suppressed removal intact.
    base = PlacementDraft::from_resolved(document.mechanical.as_ref().unwrap(), &after_apply);
    let mut unpinned = base.clone();
    assert!(unpinned.set_pinned(&pinned_id, false));
    let edits = unpinned
        .commit_edits(&base, &target, None)
        .expect("placement edits");
    assert!(matches!(
        edits.as_slice(),
        [MechanicalEdit {
            change: MechanicalChange::MagneticRail(MagneticRailChange::Remove { rail_id }),
            ..
        }] if rail_id == &pinned_id
    ));
    apply_batch_with_ledger(
        &mut document,
        &board_contours,
        &edits,
        &MechanicalIdentityLedger::default(),
    )
    .unwrap();
    let final_assembly = crate::mechanical::resolve(&document, &contours);
    assert!(
        !final_assembly
            .magnetic_rails
            .iter()
            .any(|rail| rail.id == removed_id),
        "unpinning a sibling must not resurrect suppressed rail"
    );
}

#[test]
fn generation_blocked_assembly_still_populates_magnetic_shell_for_drag_recovery() {
    for closure_spec in [
        rail_spec(MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        }),
        magnets_spec(),
    ] {
        let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
        let mut config = document.mechanical.clone().unwrap();
        config.architecture = EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: GasketCompressionSpec::poron_default(),
            closure: match closure_spec.clone() {
                CaseClosureSpec::MagneticRails {
                    strip_width_mm,
                    recess_clearance_mm,
                    min_wall_mm,
                    min_segment_length_mm,
                    step_height_mm,
                    radial_clearance_mm,
                    profile,
                    ..
                } => CaseClosureSpec::MagneticRails {
                    strip_width_mm,
                    strip_depth_mm: 50.0,
                    recess_clearance_mm,
                    min_wall_mm,
                    min_segment_length_mm,
                    step_height_mm,
                    radial_clearance_mm,
                    profile,
                },
                CaseClosureSpec::Magnets {
                    diameter_mm,
                    step_height_mm,
                    radial_clearance_mm,
                    min_per_half,
                    ..
                } => CaseClosureSpec::Magnets {
                    diameter_mm,
                    depth_mm: 50.0,
                    step_height_mm,
                    radial_clearance_mm,
                    min_per_half,
                },
                other => other,
            },
            tuning: GasketTuningSpec::default(),
            pad: GasketPadSpec::default(),
            two_piece: None,
        };
        document.mechanical = Some(config.clone());
        let blocked_assembly = crate::mechanical::resolve(&document, &contours);
        assert!(blocked_assembly.generation_blocked);
        let inputs = MechanicalInputs {
            board_id: config.board_id.clone(),
            configuration: config,
            automatic: false,
            parts: document.parts.clone(),
            board_contours: contours,
            findings: Vec::new(),
            gasket_supports: Vec::new(),
            magnetic_rails: Vec::new(),
        };
        let snap = build_live_snapshot(&document, &inputs, &blocked_assembly);
        let shell = snap
            .magnetic_shell
            .as_ref()
            .expect("magnetic shell synthesized despite blocked generation");
        assert!(shell.floor < shell.seam && shell.seam < shell.roof);
        assert!(!shell.step_interior.is_empty());
        let mut empty_bodies_assembly = blocked_assembly.clone();
        empty_bodies_assembly.case.bodies.clear();
        let empty_snap = build_live_snapshot(&document, &inputs, &empty_bodies_assembly);
        let empty_shell = empty_snap
            .magnetic_shell
            .as_ref()
            .expect("magnetic shell synthesized with no bodies");
        assert!(empty_shell.floor < empty_shell.seam && empty_shell.seam < empty_shell.roof);
        assert!(!empty_shell.step_interior.is_empty());
        if matches!(closure_spec, CaseClosureSpec::Magnets { .. }) {
            assert!(shell.magnet_pocket_radius.is_some());
            assert!(shell.lower_pocket.is_some() && shell.upper_pocket.is_some());
        }
        let mut ev = PlacementEvaluator::new(&document, &inputs, &blocked_assembly);
        if matches!(closure_spec, CaseClosureSpec::MagneticRails { .. }) {
            let item = test_rail(
                "r-test",
                v(50.0, 5.0),
                MagneticRailProfile::Bar {
                    end_cap: MagneticRailEndCap::Square,
                },
            );
            assert!(matches!(
                ev.geometry(&item),
                Some(PlacementGeometry::MagneticRail(_))
            ));
        } else {
            let eval =
                ev.evaluate_item(&PlacementDraft::default(), &closure("m-test", v(50.0, 5.0)));
            assert!(matches!(
                eval.geometry,
                Some(PlacementGeometry::MagnetPocket(_))
            ));
        }
    }
}

#[test]
fn partner_half_obstacles_surface_with_partner_attribution() {
    let document = empty_document();
    let spec = rail_spec(MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    });
    let clean_snapshot = magnetic_snapshot(spec.clone());
    let mut partner_snapshot = magnetic_snapshot(spec);
    partner_snapshot.keepouts.push(keepout(
        "partner-sw",
        KeepoutKind::SwitchCutout,
        rect(70.0, 4.0, 80.0, 12.0),
        (-2.0, 12.0),
    ));
    let mut ev = evaluator(clean_snapshot, &document)
        .with_mirror(Some(MirrorPartner {
            instance_id: "right".into(),
            mapping: pose(125.0, 0.0, 0.0),
            feature_links: BTreeMap::new(),
        }))
        .with_mirror_snapshot(Some(partner_snapshot));
    let item = test_rail(
        "r-linked",
        v(50.0, 4.0),
        MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        },
    );
    let eval = ev.evaluate_item(&draft([(item.clone(), false)]), &item);
    assert!(
        eval.obstacles
            .iter()
            .any(|o| o.label.starts_with("Partner half · ") && !o.near),
        "expected partner obstacle in {:?}",
        eval.obstacles
    );
}

#[test]
fn discrete_magnet_pins_persist_only_for_dragged_sites_across_apply_and_reopen() {
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            min_per_half: 4,
        },
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let initial = crate::mechanical::resolve(&document, &contours);
    assert!(!initial.generation_blocked);
    assert_eq!(initial.suggested_mounts.len(), 4);

    let base = PlacementDraft::from_resolved(document.mechanical.as_ref().unwrap(), &initial);
    assert!(base.candidates.iter().all(|c| !c.pinned));

    let moved_id = initial.suggested_mounts[0].mount.id.clone();
    let mut moved_mount = initial.suggested_mounts[0].mount.clone();
    moved_mount.at.x += 2.0;
    let mut next = base.clone();
    next.place(PlacementItem::Mount {
        mount: moved_mount,
        collection: MountCollection::Closure,
    });

    let target = MechanicalTarget::Board {
        board_id: document.boards[0].id.clone(),
    };
    let board_contours = [BoardContours {
        board_id: document.boards[0].id.clone(),
        contours: contours.clone(),
    }];
    let edits = next
        .commit_edits(&base, &target, Some(&mounting_hole_template()))
        .expect("placement edits");
    assert!(edits.iter().any(|edit| matches!(
        &edit.change,
        MechanicalChange::Mount(MountChange::SetClosurePins(pinned_ids))
            if pinned_ids == &vec![moved_id.clone()]
    )));
    apply_batch_with_ledger(
        &mut document,
        &board_contours,
        &edits,
        &MechanicalIdentityLedger::default(),
    )
    .unwrap();
    let after = crate::mechanical::resolve(&document, &contours);
    let reopened = PlacementDraft::from_resolved(document.mechanical.as_ref().unwrap(), &after);
    assert!(reopened.get(&moved_id).unwrap().pinned);
    let other_pinned = reopened
        .candidates
        .iter()
        .filter(|c| c.item.id() != moved_id && c.pinned)
        .count();
    assert_eq!(
        other_pinned, 0,
        "unpinned sites must remain unpinned after reopen"
    );
}

#[test]
fn discrete_magnet_drag_apply_allows_subsequent_diameter_clearance_and_wall_edits() {
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.2,
            min_per_half: 4,
        },
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let initial = crate::mechanical::resolve(&document, &contours);
    assert!(!initial.generation_blocked, "{:?}", initial.diagnostics);
    assert_eq!(initial.suggested_mounts.len(), 4);

    let board_contours = [BoardContours {
        board_id: document.boards[0].id.clone(),
        contours: contours.clone(),
    }];
    let target = MechanicalTarget::Board {
        board_id: document.boards[0].id.clone(),
    };
    let inputs = crate::mechanical::inputs::effective_inputs(&document, &board_contours, &target)
        .expect("effective inputs");
    let evaluator = PlacementEvaluator::new(&document, &inputs, &initial);
    let base = PlacementDraft::from_resolved(document.mechanical.as_ref().unwrap(), &initial);
    let moved_id = initial.suggested_mounts[0].mount.id.clone();
    let mut moved_mount = initial.suggested_mounts[0].mount.clone();
    // Pick a different valid perimeter site for the same magnet so the drag stays on-rail.
    let new_site = evaluator
        .snapshot
        .closure_sites
        .iter()
        .find(|site| {
            let d = crate::geometry2d::distance(site.center, moved_mount.at);
            d > 3.0 && d < 12.0
        })
        .expect("alternate magnet site");
    moved_mount.at = new_site.center;
    let dragged_tangent = new_site.tangent;
    let dragged_at = moved_mount.at;

    let mut next = base.clone();
    next.place(PlacementItem::Mount {
        mount: moved_mount,
        collection: MountCollection::Closure,
    });
    let edits = next
        .commit_edits(&base, &target, Some(&mounting_hole_template()))
        .expect("placement edits");
    apply_batch_with_ledger(
        &mut document,
        &board_contours,
        &edits,
        &MechanicalIdentityLedger::default(),
    )
    .unwrap();
    // Commit should persist only the dragged/pinned magnet, not freeze the unpinned ones.
    let saved_after_apply = document
        .mechanical
        .as_ref()
        .unwrap()
        .closure_mounts
        .as_ref()
        .expect("closure_mounts saved");
    assert_eq!(saved_after_apply.len(), 1);
    assert_eq!(saved_after_apply[0].mount.id, moved_id);

    // Now change magnet diameter, radial clearance, and wall thickness in Settings.
    let config = document.mechanical.as_mut().unwrap();
    config.wall_thickness += 1.5;
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 4.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.35,
            min_per_half: 4,
        },
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let after_dim_edit = crate::mechanical::resolve(&document, &contours);
    assert!(
        !after_dim_edit.generation_blocked,
        "dimension edits after dragging 1 discrete magnet must succeed: {:?}",
        after_dim_edit.diagnostics
    );
    assert!(
        after_dim_edit
            .diagnostics
            .iter()
            .all(|d| !d.message.contains("no longer fits its fixed position")),
        "must not fail with fixed-position error: {:?}",
        after_dim_edit.diagnostics
    );
    assert_eq!(after_dim_edit.suggested_mounts.len(), 4);
    let pinned_after = after_dim_edit
        .suggested_mounts
        .iter()
        .map(|closure| &closure.mount)
        .find(|m| m.id == moved_id)
        .expect("pinned magnet preserved");
    let delta = crate::geometry2d::sub(pinned_after.at, dragged_at);
    let tangential_drift = (delta.x * dragged_tangent.x + delta.y * dragged_tangent.y).abs();
    assert!(
        tangential_drift < 0.1,
        "pinned magnet should keep its tangential position across radial edits: drift={tangential_drift}"
    );
    let reopened =
        PlacementDraft::from_resolved(document.mechanical.as_ref().unwrap(), &after_dim_edit);
    assert!(reopened.get(&moved_id).unwrap().pinned);
    assert_eq!(
        reopened
            .candidates
            .iter()
            .filter(|c| c.item.id() != moved_id && c.pinned)
            .count(),
        0,
        "unpinned magnets must stay unpinned after dimension edits"
    );

    // Also verify pre-fix saved documents that stored all 4 sites in `closure_mounts`
    // alongside `pinned_closure_mount_ids = Some([moved_id])` still adapt cleanly.
    let mut pre_fix_doc = document.clone();
    pre_fix_doc.mechanical.as_mut().unwrap().closure_mounts =
        Some(initial.suggested_mounts.clone());
    pre_fix_doc
        .mechanical
        .as_mut()
        .unwrap()
        .closure_mounts
        .as_mut()
        .unwrap()[0]
        .mount
        .at = dragged_at;
    let after_pre_fix = crate::mechanical::resolve(&pre_fix_doc, &contours);
    assert!(
        !after_pre_fix.generation_blocked,
        "pre-fix doc with pinned_closure_mount_ids must unfreeze unpinned sites: {:?}",
        after_pre_fix.diagnostics
    );
    assert_eq!(after_pre_fix.suggested_mounts.len(), 4);

    // And legacy documents with `pinned_closure_mount_ids: None` preserve all saved sites.
    let mut legacy_doc = document.clone();
    legacy_doc.mechanical.as_mut().unwrap().closure_mounts = Some(initial.suggested_mounts);
    legacy_doc
        .mechanical
        .as_mut()
        .unwrap()
        .pinned_closure_mount_ids = None;
    let after_legacy = crate::mechanical::resolve(&legacy_doc, &contours);
    assert!(
        !after_legacy.generation_blocked,
        "legacy doc with pinned_closure_mount_ids: None must resolve across radial edits: {:?}",
        after_legacy.diagnostics
    );
    assert_eq!(after_legacy.suggested_mounts.len(), 4);

    // A pinned magnet moved off-board (inside the PCB cavity) is still rejected.
    let mut invalid_doc = document.clone();
    invalid_doc
        .mechanical
        .as_mut()
        .unwrap()
        .closure_mounts
        .as_mut()
        .unwrap()[0]
        .mount
        .at = Vec2 { x: 40.0, y: 25.0 };
    let after_invalid = crate::mechanical::resolve(&invalid_doc, &contours);
    assert!(after_invalid.generation_blocked);
    assert!(
        after_invalid
            .diagnostics
            .iter()
            .any(|d| d.message.contains("no longer fits its fixed position")),
        "off-rail pinned magnet must still be rejected: {:?}",
        after_invalid.diagnostics
    );
}

#[test]
fn o_ring_magnetic_rail_ignores_nominal_gasket_support_footprints() {
    let profile = MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    };
    let mut snapshot = magnetic_snapshot(rail_spec(profile));
    snapshot.gasket_style = Some(GasketStyle::ORing);
    let mut evaluator = evaluator(snapshot, &labelled_document());
    let rail = test_rail("active", v(50.0, 52.0), profile);
    let peers = draft([(
        PlacementItem::GasketSupport {
            support: support("gasket:0", v(50.0, 55.0), 0.5),
        },
        false,
    )]);
    let evaluation = evaluator.evaluate_item(&peers, &rail);
    assert!(
        !evaluation
            .obstacles
            .iter()
            .any(|o| o.kind == PlacementObstacleKind::SiblingGasket),
        "O-ring rail should not report nominal gasket support blocker: {:?}",
        evaluation.obstacles
    );

    // Also verify end-to-end against a compiled O-ring + MagneticRails assembly.
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let config_mut = document.mechanical.as_mut().unwrap();
    config_mut.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::ORing,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plateless,
        compression: GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_magnetic_rails(),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let config = document.mechanical.clone().unwrap();
    let resolved = crate::mechanical::resolve(&document, &contours);
    assert!(!resolved.generation_blocked, "{:?}", resolved.diagnostics);
    assert!(!resolved.magnetic_rails.is_empty());
    assert!(!resolved.gasket_supports.is_empty());
    let inputs = MechanicalInputs {
        board_id: config.board_id.clone(),
        configuration: config.clone(),
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours,
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    };
    let mut live_evaluator = PlacementEvaluator::new(&document, &inputs, &resolved);
    let compiled_draft = PlacementDraft::from_resolved(&config, &resolved);
    for candidate in &compiled_draft.candidates {
        let item_eval = live_evaluator.evaluate_item(&compiled_draft, &candidate.item);
        assert!(
            item_eval.obstacles.is_empty(),
            "compiled O-ring candidate {} reported unexpected obstacles: {:?}",
            candidate.item.id(),
            item_eval.obstacles
        );
    }
}

#[test]
fn mirror_partner_respects_pair_feature_membership_and_partner_feature_ids() {
    let profile = MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    };
    let anchor = |id: &str| MagneticRailAnchor {
        id: id.into(),
        region_id: "region-1".into(),
        outline_key: "outer".into(),
        anchor: 0.5,
        length: Some(20.0),
        placement: Some(GasketPlacement::User),
        unlinked: false,
        suppressed: false,
    };
    let mut document = empty_document();
    document.hardware = Some(HardwareConfiguration {
        topology: HardwareTopology::Split,
        transport: HardwareTransport::None,
        instances: vec![],
        boards: vec![],
        pairs: vec![MechanicalMirrorPair {
            id: "pair-1".into(),
            members: ["left".into(), "right".into()],
            mapping: pose(125.0, 0.0, 0.0),
            construction_source: "left".into(),
            construction: pair_construction_fixture(),
            halves: None,
            features: vec![
                MechanicalFeature {
                    id: "feat-linked".into(),
                    kind: MechanicalFeatureKind::MagneticRail,
                    author: "left".into(),
                    value: MechanicalFeatureValue::MagneticRail {
                        rail: anchor("left-rail"),
                    },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "left-rail".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "right-rail".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                    ],
                },
                MechanicalFeature {
                    id: "feat-local".into(),
                    kind: MechanicalFeatureKind::MagneticRail,
                    author: "left".into(),
                    value: MechanicalFeatureValue::MagneticRail {
                        rail: anchor("local-rail"),
                    },
                    members: vec![
                        MechanicalFeatureMember {
                            instance_id: "left".into(),
                            feature_id: "local-rail".into(),
                            state: MechanicalFeatureState::Linked,
                        },
                        MechanicalFeatureMember {
                            instance_id: "right".into(),
                            feature_id: "right-local".into(),
                            state: MechanicalFeatureState::Local,
                        },
                    ],
                },
            ],
        }],
    });
    let mirror = MirrorPartner::for_instance(&document, "left").expect("mirror partner");
    let left_item = test_rail("left-rail", v(50.0, 4.0), profile);
    let projected = mirror
        .project_for_partner(&left_item)
        .expect("linked partner projection");
    assert_eq!(projected.id(), "right-rail");

    // Partner half snapshot already carries `"right-rail"` in its own resolved set; evaluating
    // `"left-rail"` must ignore `"right-rail"` instead of flagging a false sibling hit.
    let primary_snapshot = magnetic_snapshot(rail_spec(profile));
    let mut partner_snapshot = magnetic_snapshot(rail_spec(profile));
    if let PlacementItem::MagneticRail { rail } = &projected {
        partner_snapshot.magnetic_rails = vec![rail.clone()];
    }
    let mut ev = evaluator(primary_snapshot, &document)
        .with_mirror(Some(mirror))
        .with_mirror_snapshot(Some(partner_snapshot));
    let eval = ev.evaluate_item(&draft([(left_item.clone(), true)]), &left_item);
    assert!(
        eval.mirrored.is_some(),
        "linked item must return partner geometry"
    );
    assert!(
        eval.obstacles.iter().all(|o| o.blocker_id != "right-rail"),
        "asymmetric partner id must not self-collide on partner half: {:?}",
        eval.obstacles
    );

    // Local/Omitted pair membership suppresses mirror evaluation even with `rail.unlinked == false`.
    let local_item = test_rail("local-rail", v(50.0, 4.0), profile);
    let local_eval = ev.evaluate_item(&draft([(local_item.clone(), true)]), &local_item);
    assert!(
        local_eval.mirrored.is_none(),
        "pair member marked Local must suppress mirrored preview even when rail.unlinked == false"
    );
}

#[test]
fn fill_rail_run_stops_short_of_keepouts_o_ring_and_returns_none_when_blocked() {
    let spec = rail_spec(MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    });
    let (mut evaluator, draft, _) = compiled_magnetic_draft(spec);
    let rail = draft
        .candidates
        .iter()
        .find_map(|c| match &c.item {
            PlacementItem::MagneticRail { rail } => Some(rail.clone()),
            _ => None,
        })
        .expect("compiled rail");
    let run =
        crate::mechanical::gasket::straight_rail_runs(&rail.region_id, &evaluator.snapshot.tracks);
    let (straight, _) =
        crate::mechanical::gasket::current_straight_rail_run(&rail, &run).expect("straight run");
    let baseline = evaluator
        .fill_rail_run(&draft, &rail)
        .expect("clean run fills");
    assert!(baseline.length <= straight.span - 2.0 + 1e-6);

    // Block the outer portion of the filled rail's own clear span with a keepout; Fill run
    // must stop short rather than expanding through it.
    let (p0, t, n, line_len) = straight.basis().unwrap();
    let oriented_box = |center: Vec2, half_along: f64, lo_n: f64, hi_n: f64| {
        vec![
            add(center, add(scale(t, -half_along), scale(n, lo_n))),
            add(center, add(scale(t, half_along), scale(n, lo_n))),
            add(center, add(scale(t, half_along), scale(n, hi_n))),
            add(center, add(scale(t, -half_along), scale(n, hi_n))),
        ]
    };
    let blocker_poly = oriented_box(
        add(baseline.channel_center, scale(t, baseline.length * 0.35)),
        5.0,
        -4.0,
        4.0,
    );
    evaluator.snapshot.keepouts.push(keepout(
        "usb-port",
        KeepoutKind::PortAccessCorridor,
        blocker_poly,
        (-10.0, 10.0),
    ));
    let partial = evaluator
        .fill_rail_run(&draft, &rail)
        .expect("partially blocked run fills clear span");
    assert!(
        partial.length + 0.5 < baseline.length,
        "keepout should shorten filled span: partial={} vs baseline={}",
        partial.length,
        baseline.length
    );
    assert!(
        evaluator
            .evaluate_item(&draft, &PlacementItem::MagneticRail { rail: partial })
            .is_clear(),
        "filled rail must never install blocked"
    );

    // Block the entire run: `fill_rail_run` must return None rather than installing a blocked rail.
    let full_blocker = oriented_box(
        add(p0, scale(t, line_len * 0.5)),
        line_len / 2.0 + 5.0,
        -15.0,
        15.0,
    );
    evaluator.snapshot.keepouts.push(keepout(
        "full-cutout",
        KeepoutKind::PortAccessCorridor,
        full_blocker,
        (-10.0, 10.0),
    ));
    assert!(
        evaluator.fill_rail_run(&draft, &rail).is_none(),
        "completely blocked run must return None"
    );

    // Sub-min_len boundary: leave a span of `min_len - 5e-7` (passes `b - a + 1e-6 >= min_len`)
    // that fails `eval_span` via a partner-half keepout; must return None without clamping panics.
    let (mut boundary_ev, boundary_draft, _) =
        compiled_magnetic_draft(rail_spec(MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        }));
    let boundary_rail = boundary_draft
        .candidates
        .iter()
        .find_map(|c| match &c.item {
            PlacementItem::MagneticRail { rail } => Some(rail.clone()),
            _ => None,
        })
        .expect("boundary rail");
    let runs_b = crate::mechanical::gasket::straight_rail_runs(
        &boundary_rail.region_id,
        &boundary_ev.snapshot.tracks,
    );
    let (straight_b, s_b) =
        crate::mechanical::gasket::current_straight_rail_run(&boundary_rail, &runs_b)
            .expect("boundary straight run");
    let (p0_b, t_b, n_b, _) = straight_b.basis().unwrap();
    let keep_len = 15.0 - 5e-7;
    let s_lo = s_b - keep_len / 2.0;
    let s_hi = s_b + keep_len / 2.0;
    let make_box = |a_s: f64, b_s: f64| {
        let mid = add(p0_b, scale(t_b, 0.5 * (a_s + b_s)));
        let half = 0.5 * (b_s - a_s);
        vec![
            add(mid, add(scale(t_b, -half), scale(n_b, -4.0))),
            add(mid, add(scale(t_b, half), scale(n_b, -4.0))),
            add(mid, add(scale(t_b, half), scale(n_b, 12.0))),
            add(mid, add(scale(t_b, -half), scale(n_b, 12.0))),
        ]
    };
    boundary_ev.snapshot.keepouts.clear();
    boundary_ev.snapshot.holes.clear();
    boundary_ev.snapshot.base_rings.clear();
    if let Some(shell) = boundary_ev.snapshot.magnetic_shell.as_mut() {
        shell.top_cutouts.clear();
        shell.gasket_grooves.clear();
    }
    boundary_ev.snapshot.keepouts.push(keepout(
        "left-stop",
        KeepoutKind::PortAccessCorridor,
        make_box(-20.0, s_lo - 1.0),
        (-10.0, 10.0),
    ));
    boundary_ev.snapshot.keepouts.push(keepout(
        "right-stop",
        KeepoutKind::PortAccessCorridor,
        make_box(s_hi + 1.0, straight_b.span + 20.0),
        (-10.0, 10.0),
    ));
    let mut sub_min_rail = boundary_rail.clone();
    sub_min_rail.length = keep_len;
    let sub_min_eval = boundary_ev.evaluate_item(
        &boundary_draft,
        &PlacementItem::MagneticRail { rail: sub_min_rail },
    );
    assert!(
        sub_min_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == "rail-length"),
        "live evaluation must reject rail 5e-7 mm below minimum length with rail-length: {:?}",
        sub_min_eval.obstacles
    );
    assert!(
        boundary_ev
            .fill_rail_run(&boundary_draft, &boundary_rail)
            .is_none(),
        "sub-min_len span (15.0 - 5e-7) must return None"
    );

    // [min_len - 1e-9, min_len) boundary: `15.0 - 5e-10` passes `b - a + 1e-9 >= min_len`
    // and fails `eval_span` on `"pocket-roof"`, hitting the `hi_center < lo_center` guard safely.
    let tight_keep = 15.0 - 5e-10;
    let t_lo = s_b - tight_keep / 2.0;
    let t_hi = s_b + tight_keep / 2.0;
    boundary_ev.snapshot.keepouts.clear();
    boundary_ev.snapshot.keepouts.push(keepout(
        "left-stop",
        KeepoutKind::PortAccessCorridor,
        make_box(-20.0, t_lo - 1.0),
        (-10.0, 10.0),
    ));
    boundary_ev.snapshot.keepouts.push(keepout(
        "right-stop",
        KeepoutKind::PortAccessCorridor,
        make_box(t_hi + 1.0, straight_b.span + 20.0),
        (-10.0, 10.0),
    ));
    boundary_ev.snapshot.magnetic_shell.as_mut().unwrap().roof = boundary_rail.upper_z_band.1;
    assert!(
        boundary_ev
            .fill_rail_run(&boundary_draft, &boundary_rail)
            .is_none(),
        "[min_len - 1e-9, min_len) span must return None without clamp panic"
    );

    // Compiled O-ring gasket + port opening fixture exercises actual O-ring groove + fill_rail_run.
    let (mut o_ring_doc, o_ring_contours) = crate::test_support::rectangle_gasket_fixture();
    let o_ring_cfg = o_ring_doc.mechanical.as_mut().unwrap();
    o_ring_cfg.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::ORing,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plateless,
        compression: GasketCompressionSpec::poron_default(),
        closure: rail_spec(MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Square,
        }),
        tuning: GasketTuningSpec::default(),
        pad: GasketPadSpec::default(),
        two_piece: None,
    };
    let o_ring_resolved = crate::mechanical::resolve(&o_ring_doc, &o_ring_contours);
    assert!(
        !o_ring_resolved.generation_blocked,
        "{:?}",
        o_ring_resolved.diagnostics
    );
    let o_ring_cfg = o_ring_doc.mechanical.clone().unwrap();
    let o_ring_inputs = MechanicalInputs {
        board_id: o_ring_cfg.board_id.clone(),
        configuration: o_ring_cfg,
        automatic: false,
        parts: o_ring_doc.parts.clone(),
        board_contours: o_ring_contours,
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    };
    let mut o_ring_eval = PlacementEvaluator::new(&o_ring_doc, &o_ring_inputs, &o_ring_resolved);
    assert!(
        o_ring_eval
            .snapshot
            .magnetic_shell
            .as_ref()
            .is_some_and(|s| !s.gasket_grooves.is_empty()),
        "O-ring snapshot should expose gasket_grooves"
    );
    let o_ring_draft =
        PlacementDraft::from_resolved(&o_ring_inputs.configuration, &o_ring_resolved);
    let o_ring_rail = o_ring_draft
        .candidates
        .iter()
        .find_map(|c| match &c.item {
            PlacementItem::MagneticRail { rail } => Some(rail.clone()),
            _ => None,
        })
        .expect("O-ring rail");
    let o_ring_filled = o_ring_eval
        .fill_rail_run(&o_ring_draft, &o_ring_rail)
        .expect("O-ring fill_rail_run succeeds");
    assert!(
        o_ring_eval
            .evaluate_item(
                &o_ring_draft,
                &PlacementItem::MagneticRail {
                    rail: o_ring_filled,
                },
            )
            .is_clear(),
        "O-ring filled rail must clear groove and shell keepouts"
    );
}

#[test]
fn removing_rail_keeps_it_suppressed_across_regenerate_unpinned() {
    let spec = rail_spec(MagneticRailProfile::Bar {
        end_cap: MagneticRailEndCap::Square,
    });
    let (evaluator, base, _) = compiled_magnetic_draft(spec);
    let suggestions: Vec<PlacementItem> = base.candidates.iter().map(|c| c.item.clone()).collect();
    let removed_id = suggestions
        .iter()
        .find_map(|item| match item {
            PlacementItem::MagneticRail { rail } => Some(rail.id.clone()),
            _ => None,
        })
        .expect("rail id");
    let mut draft = base.clone();
    assert!(draft.remove(&removed_id));
    assert!(
        draft
            .removed_rails()
            .iter()
            .any(|anchor| anchor.id == removed_id && anchor.suppressed)
    );
    let regenerated = draft.regenerate_unpinned(&evaluator, suggestions);
    assert!(
        regenerated.get(&removed_id).is_none(),
        "regenerate_unpinned must not resurrect removed rail {removed_id}"
    );
    let edits = regenerated
        .commit_edits(
            &base,
            &MechanicalTarget::Board {
                board_id: "board".into(),
            },
            None,
        )
        .expect("placement edits");
    assert!(edits.iter().any(|edit| matches!(
        &edit.change,
        MechanicalChange::MagneticRail(MagneticRailChange::SetPlacement { rails })
            if rails.iter().any(|anchor| anchor.id == removed_id && anchor.suppressed)
    )));
}

#[test]
fn discrete_magnet_off_perimeter_site_is_flagged_and_snap_closure_site_recovers_compilable_position()
 {
    let (mut evaluator, mut draft, assembly) = compiled_magnetic_draft(magnets_spec());
    assert!(
        !evaluator.snapshot.closure_sites.is_empty(),
        "compiled Magnets snapshot must capture closure_sites"
    );
    let mount = assembly
        .suggested_mounts
        .first()
        .map(|closure| &closure.mount)
        .expect("resolved magnet")
        .clone();
    let off_perimeter = v(mount.at.x + 0.35, mount.at.y + 0.35);
    let off_item = PlacementItem::Mount {
        mount: Mount {
            at: off_perimeter,
            ..mount.clone()
        },
        collection: MountCollection::Closure,
    };
    draft.place(off_item.clone());
    let off_eval = evaluator.evaluate_item(&draft, &off_item);
    assert!(
        off_eval.obstacles.iter().any(|o| !o.near
            && o.blocker_id == BLOCKER_CLOSURE_SITE
            && o.kind == PlacementObstacleKind::CaseWall),
        "off-perimeter discrete magnet must report magnet-site obstacle: {:?}",
        off_eval.obstacles
    );

    let snapped = evaluator
        .snap_closure_site(&mount.id, off_perimeter)
        .expect("magnet perimeter snap target");
    let snapped_item = PlacementItem::Mount {
        mount: Mount {
            at: snapped,
            ..mount.clone()
        },
        collection: MountCollection::Closure,
    };
    draft.place(snapped_item.clone());
    let snapped_eval = evaluator.evaluate_item(&draft, &snapped_item);
    assert!(
        snapped_eval
            .obstacles
            .iter()
            .all(|o| o.blocker_id != BLOCKER_CLOSURE_SITE),
        "snapped discrete magnet must satisfy magnet-site tolerance: {:?}",
        snapped_eval.obstacles
    );

    // Confirm the snapped closure position compiles without rejection.
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let config = document.mechanical.as_mut().unwrap();
    let (tuning, pad) = fixture_gasket_layout(config);
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: magnets_spec(),
        tuning,
        pad,
        two_piece: None,
    };
    config.closure_mounts = Some(
        assembly
            .suggested_mounts
            .iter()
            .map(|m| {
                let mut closure = m.clone();
                if closure.mount.id == mount.id {
                    closure.mount.at = snapped;
                }
                closure
            })
            .collect(),
    );
    let recompiled = crate::mechanical::resolve(&document, &contours);
    assert!(
        !recompiled.generation_blocked,
        "{:?}",
        recompiled.diagnostics
    );
}

#[test]
fn discrete_magnet_snap_and_site_check_stay_scoped_to_mounts_own_region_in_split_case() {
    let (mut document, left_contours) = crate::test_support::rectangle_gasket_fixture();
    let mut contours = left_contours.clone();
    for contour in &left_contours {
        let shifted = Contour {
            hole: contour.hole,
            points: contour
                .points
                .iter()
                .map(|pt| v(pt.x + 200.0, pt.y))
                .collect(),
        };
        contours.push(shifted);
    }
    let config = document.mechanical.as_mut().unwrap();
    let (tuning, pad) = fixture_gasket_layout(config);
    config.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Plate,
        plate_mode: PlateMode::Plated,
        compression: GasketCompressionSpec::poron_default(),
        closure: magnets_spec(),
        tuning,
        pad,
        two_piece: None,
    };
    let configuration = config.clone();
    let assembly = crate::mechanical::resolve(&document, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let mut draft = PlacementDraft::from_resolved(&configuration, &assembly);
    let inputs = MechanicalInputs {
        board_id: configuration.board_id.clone(),
        configuration: configuration.clone(),
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours.clone(),
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    };
    let mut evaluator = PlacementEvaluator::new(&document, &inputs, &assembly);
    let closure_a = assembly
        .suggested_mounts
        .iter()
        .find(|m| m.mount.at.x < 150.0)
        .expect("region A magnet");
    let region_a = closure_a
        .region_id
        .clone()
        .expect("generated magnets carry their region");
    let mount_a = closure_a.mount.clone();
    let site_in_b = assembly
        .suggested_mounts
        .iter()
        .find(|m| m.mount.at.x > 150.0 && m.region_id.as_deref() != Some(region_a.as_str()))
        .expect("region B magnet")
        .mount
        .at;

    // Raw coordinate in region B for a region-A magnet must fail live check with `BLOCKER_CLOSURE_SITE`.
    let cross_region_item = PlacementItem::Mount {
        mount: Mount {
            at: site_in_b,
            ..mount_a.clone()
        },
        collection: MountCollection::Closure,
    };
    draft.place(cross_region_item.clone());
    let cross_eval = evaluator.evaluate_item(&draft, &cross_region_item);
    assert!(
        cross_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == BLOCKER_CLOSURE_SITE),
        "region-B site must be rejected for region-A magnet: {:?}",
        cross_eval.obstacles
    );

    // Region-scoped snap keeps the site in region A (`x < 150.0`) when pulling from region B.
    let cross_snapped_a = evaluator
        .snap_closure_site(&mount_a.id, site_in_b)
        .expect("snapped site in region A");
    assert!(
        cross_snapped_a.x < 150.0,
        "region-A magnet must stay in region A after snap: {cross_snapped_a:?}"
    );

    // Pick an unoccupied right-edge site in region A, pull from inside region B at that Y,
    // and confirm snap lands on region A, clears live checks, and compiles cleanly.
    let max_x_a = evaluator
        .snapshot
        .closure_sites
        .iter()
        .filter(|site| site.region_id == region_a)
        .map(|site| site.center.x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        max_x_a > 100.0 && max_x_a < 150.0,
        "unexpected region A max X: {max_x_a}"
    );
    let right_edge_sites_a: Vec<_> = evaluator
        .snapshot
        .closure_sites
        .iter()
        .filter(|site| site.region_id == region_a && (site.center.x - max_x_a).abs() < 1e-3)
        .cloned()
        .collect();
    let free_site_a = right_edge_sites_a
        .into_iter()
        .find(|site| {
            let probe_item = PlacementItem::Mount {
                mount: Mount {
                    at: site.center,
                    ..mount_a.clone()
                },
                collection: MountCollection::Closure,
            };
            let mut probe_draft = draft.clone();
            probe_draft.place(probe_item.clone());
            evaluator
                .evaluate_item(&probe_draft, &probe_item)
                .is_clear()
        })
        .expect("unoccupied right-edge site in region A");
    let pull_in_b = v(210.0, free_site_a.center.y);
    let snapped_a = evaluator
        .snap_closure_site(&mount_a.id, pull_in_b)
        .expect("snapped unoccupied site in region A");
    assert!(
        snapped_a.x < 150.0,
        "region-A magnet must stay in region A after snap: {snapped_a:?}"
    );
    let snapped_item = PlacementItem::Mount {
        mount: Mount {
            at: snapped_a,
            ..mount_a.clone()
        },
        collection: MountCollection::Closure,
    };
    draft.place(snapped_item.clone());
    let snapped_eval = evaluator.evaluate_item(&draft, &snapped_item);
    assert!(
        snapped_eval.is_clear(),
        "region-A snapped site must clear all live checks: {:?}",
        snapped_eval.obstacles
    );
    document.mechanical.as_mut().unwrap().closure_mounts = Some(
        assembly
            .suggested_mounts
            .iter()
            .map(|m| {
                let mut closure = m.clone();
                if closure.mount.id == mount_a.id {
                    closure.mount.at = snapped_a;
                }
                closure
            })
            .collect(),
    );
    let recompiled = crate::mechanical::resolve(&document, &contours);
    assert!(
        !recompiled.generation_blocked,
        "{:?}",
        recompiled.diagnostics
    );
}

// Wave 3B-Prep: first-class battery placement item.

fn cell(at: Vec2, cable_exit: Vec2) -> MechanicalBattery {
    MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: 30.0,
            y: 12.0,
            z: 3.0,
        },
        at,
        cable_exit,
        angle_deg: 0.0,
        recess_in_wedge: true,
        follow_underside: false,
        preset: None,
    }
}

#[test]
fn battery_pose_moves_the_cell_rigidly_and_lowers_to_one_set_placement() {
    let base = draft([
        (suspension("s1", v(10.0, 10.0)), true),
        (
            PlacementItem::Battery {
                battery: cell(v(50.0, 30.0), v(70.0, 30.0)),
            },
            true,
        ),
    ]);
    assert_eq!(base.get(BATTERY_ITEM_ID).map(|c| c.pinned), Some(true));
    assert!(
        base.commit_edits(&base, &board_target(), None)
            .expect("placement edits")
            .is_empty()
    );

    let mut next = base.clone();
    assert!(
        !next.remove(BATTERY_ITEM_ID),
        "the battery is not removable"
    );
    assert!(next.set_battery_pose(v(40.0, 25.0), 450.0));
    let moved = next.battery().expect("battery stays in the draft").clone();
    assert_point(moved.at, v(40.0, 25.0));
    assert_close(moved.angle_deg, 90.0);
    // The +X cable exit 20 mm out turns to +Y and rides along with the cell.
    assert_point(moved.cable_exit, v(40.0, 45.0));
    assert_eq!(next.get("s1"), base.get("s1"));

    let changes: Vec<_> = next
        .commit_edits(&base, &board_target(), None)
        .expect("placement edits")
        .into_iter()
        .map(|edit| edit.change)
        .collect();
    assert_eq!(
        changes,
        [MechanicalChange::Battery(BatteryChange::SetPlacement {
            at: moved.at,
            cable_exit: moved.cable_exit,
            angle_deg: Some(moved.angle_deg),
        })]
    );

    let mut bare = draft([(suspension("s1", v(10.0, 10.0)), true)]);
    assert!(!bare.set_battery_pose(v(1.0, 1.0), 0.0));
    let mut invalid = base.clone();
    assert!(!invalid.set_battery_pose(v(f64::NAN, 1.0), 0.0));
    assert_eq!(invalid, base);
}

#[test]
fn battery_geometry_is_flat_below_the_pcb_or_posed_on_the_sloped_floor() {
    let flat = PlacementItem::Battery {
        battery: cell(v(50.0, 30.0), v(70.0, 30.0)),
    };
    let evaluator = evaluator(snapshot(), &empty_document());
    let Some(PlacementGeometry::Battery(geometry)) = evaluator.geometry(&flat) else {
        panic!("flat battery geometry");
    };
    assert_eq!(geometry.board_id, "board");
    assert_eq!(geometry.pose, None);
    assert_eq!(geometry.z_band, (-4.6, -1.6));
    let (low, high) = points_bounds(&geometry.footprint);
    assert_point(low, v(35.0, 24.0));
    assert_point(high, v(65.0, 36.0));

    let mut sloped_snapshot = snapshot();
    let plane = crate::mechanical::SlopedUnderside::from_typing_angle(6.0, v(0.0, 0.0), -8.0)
        .expect("typing angle");
    sloped_snapshot.battery_sloped_plane = Some(plane);
    let sloped_cell = MechanicalBattery {
        follow_underside: true,
        angle_deg: 30.0,
        ..cell(v(50.0, 30.0), v(70.0, 30.0))
    };
    let sloped = PlacementItem::Battery {
        battery: sloped_cell.clone(),
    };
    let evaluator = PlacementEvaluator::from_snapshot(
        sloped_snapshot,
        &empty_document(),
        &edit_configuration(),
    );
    let Some(PlacementGeometry::Battery(geometry)) = evaluator.geometry(&sloped) else {
        panic!("sloped battery geometry");
    };
    let pose = geometry.pose.expect("sloped pose");
    pose.validate().expect("rigid battery pose");
    assert_eq!(
        pose,
        plane.battery_pose_on_floor(&sloped_cell, plane.height_at(sloped_cell.at))
    );
    let (z0, z1) = geometry.z_band;
    assert!(z0 < pose.origin.z && pose.origin.z < z1, "{z0} {z1}");
}

#[test]
fn battery_evaluation_reports_crossed_case_walls_and_components() {
    let mut snapshot = snapshot();
    snapshot.keepouts = vec![keepout(
        "u1",
        KeepoutKind::ComponentBody,
        rect(48.0, 28.0, 52.0, 32.0),
        (-3.0, -1.6),
    )];
    let mut evaluator = evaluator(snapshot, &empty_document());
    let mut draft = draft([(
        PlacementItem::Battery {
            battery: cell(v(50.0, 30.0), v(70.0, 30.0)),
        },
        true,
    )]);
    let inside = evaluator.evaluate_draft(&draft);
    assert_eq!(inside.len(), 1);
    assert_eq!(inside[0].item_id, BATTERY_ITEM_ID);
    assert!(matches!(
        inside[0].geometry,
        Some(PlacementGeometry::Battery(_))
    ));
    assert!(
        inside[0]
            .obstacles
            .iter()
            .any(|obstacle| obstacle.blocker_id == "u1" && !obstacle.near),
        "{:?}",
        inside[0].obstacles
    );

    assert!(draft.set_battery_pose(v(95.0, 30.0), 0.0));
    let item = draft.get(BATTERY_ITEM_ID).unwrap().item.clone();
    let crossing = evaluator.evaluate_item(&draft, &item);
    assert!(
        crossing
            .obstacles
            .iter()
            .any(|obstacle| obstacle.kind == PlacementObstacleKind::CaseWall && !obstacle.near),
        "{:?}",
        crossing.obstacles
    );
}

#[test]
fn resolved_battery_edits_round_trip_without_disturbing_other_hardware() {
    let (mut document, contours) = crate::test_support::rectangle_gasket_fixture();
    let board_id = document.boards[0].id.clone();
    let config = document.mechanical.as_mut().unwrap();
    config.battery = Some(cell(v(60.0, 40.0), v(80.0, 40.0)));
    let assembly = crate::mechanical::resolve(&document, &contours);
    let config = document.mechanical.clone().unwrap();
    let base = PlacementDraft::from_resolved(&config, &assembly);
    assert_eq!(base.battery(), config.battery.as_ref());
    assert_eq!(base.get(BATTERY_ITEM_ID).map(|c| c.pinned), Some(true));

    let mut next = base.clone();
    assert!(next.set_battery_pose(v(62.0, 38.0), -15.0));
    let edits = next
        .commit_edits(
            &base,
            &MechanicalTarget::Board {
                board_id: board_id.clone(),
            },
            None,
        )
        .expect("placement edits");
    assert_eq!(edits.len(), 1, "{edits:?}");
    apply_batch_with_ledger(
        &mut document,
        &[BoardContours {
            board_id,
            contours: contours.clone(),
        }],
        &edits,
        &MechanicalIdentityLedger::default(),
    )
    .expect("battery placement applies");
    let applied = document.mechanical.as_ref().unwrap();
    assert_eq!(applied.battery.as_ref(), next.battery());
    assert_eq!(applied.mounts, config.mounts);
    assert_eq!(applied.closure_mounts, config.closure_mounts);
    assert_eq!(applied.gasket_supports, config.gasket_supports);
    assert_eq!(applied.magnetic_rails, config.magnetic_rails);

    let reopened =
        PlacementDraft::from_resolved(applied, &crate::mechanical::resolve(&document, &contours));
    assert_eq!(reopened.battery(), next.battery());
    assert!(
        next.commit_edits(&reopened, &board_target(), None)
            .expect("placement edits")
            .iter()
            .all(|edit| !matches!(edit.change, MechanicalChange::Battery(_)))
    );
}

#[test]
fn peers_see_the_draft_battery_footprint_not_the_saved_one() {
    let saved = cell(v(50.0, 30.0), v(70.0, 30.0));
    let mut snapshot = snapshot();
    snapshot.keepouts = vec![keepout(
        "battery",
        KeepoutKind::BatteryAndCable,
        effective_battery_keepout(&saved, None, snapshot.clearance),
        (-4.6, -1.6),
    )];
    snapshot.battery = Some(saved.clone());
    let mut evaluator = evaluator(snapshot, &empty_document());
    let blocked_by_battery = |evaluation: &PlacementEvaluation| {
        evaluation
            .obstacles
            .iter()
            .any(|obstacle| obstacle.blocker_id == "battery" && !obstacle.near)
    };
    let mut moving = draft([
        (suspension("under", v(50.0, 30.0)), true),
        (suspension("aside", v(20.0, 30.0)), true),
        (PlacementItem::Battery { battery: saved }, true),
    ]);
    let evaluation = |evaluator: &mut PlacementEvaluator, draft: &PlacementDraft, id: &str| {
        let item = draft.get(id).expect("draft item").item.clone();
        evaluator.evaluate_item(draft, &item)
    };
    assert!(blocked_by_battery(&evaluation(
        &mut evaluator,
        &moving,
        "under"
    )));
    assert!(!blocked_by_battery(&evaluation(
        &mut evaluator,
        &moving,
        "aside"
    )));

    // Moving the cell over `aside` frees `under` and blocks `aside`, and the
    // compiled snapshot keepout is restored after every call.
    assert!(moving.set_battery_pose(v(22.0, 30.0), 0.0));
    assert!(!blocked_by_battery(&evaluation(
        &mut evaluator,
        &moving,
        "under"
    )));
    assert!(blocked_by_battery(&evaluation(
        &mut evaluator,
        &moving,
        "aside"
    )));
    let unmoved = draft([(suspension("under", v(50.0, 30.0)), true)]);
    assert!(blocked_by_battery(&evaluation(
        &mut evaluator,
        &unmoved,
        "under"
    )));
}
