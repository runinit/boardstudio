use super::super::types::{BLOCKER_CLOSURE_SITE, SnapshotKeepout};
use super::*;
use crate::geometry2d::{add, points_bounds, scale};
use crate::mechanical::{build_live_snapshot, effective_battery_keepout};
use crate::test_support::{
    assert_close, assert_point, configuration, edit_configuration, framed_sandwich_layers,
    generator_definition, hardware, mirror_pair, mounting_hole_template, pair_construction_fixture,
    part_at, pose, rect_points as rect, rectangle, rectangle_gasket_fixture, rigid_configuration,
    switch_document, switch_part,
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
        purpose: kind.default_purpose(),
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

    let mut pair_cfg = rigid_configuration("board");
    pair_construction_fixture().apply_to(&mut pair_cfg);
    let mapping = pose(120.0, 4.0, 10.0);
    let mut document = empty_document();
    document.hardware = Some(valid_pair_hardware(&pair_cfg, &pair_cfg, mapping, vec![]));
    features::validate(&document).expect("valid tadpole split fixture");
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
        cable_access: None,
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
    let mut pair_cfg = rigid_configuration("board");
    pair_construction_fixture().apply_to(&mut pair_cfg);
    let mapping = pose(120.0, 4.0, 10.0);
    let mut document = empty_document();
    document.hardware = Some(valid_pair_hardware(&pair_cfg, &pair_cfg, mapping, vec![]));
    features::validate(&document).expect("valid mirror coordinate fixture");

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
        local_only_features: BTreeSet::new(),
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
        local_only_features: BTreeSet::new(),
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
            local_only_features: BTreeSet::new(),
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
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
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

// Step 1A: Shared battery-fit regression suite.

fn battery_cell(
    at: Vec2,
    cable_exit: Vec2,
    size: Vec3,
    angle_deg: f64,
    recess_in_wedge: bool,
    follow_underside: bool,
) -> MechanicalBattery {
    MechanicalBattery {
        cable_width: Some(2.0),
        size,
        at,
        cable_exit,
        angle_deg,
        recess_in_wedge,
        follow_underside,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

fn inputs_for_doc(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
) -> MechanicalInputs {
    MechanicalInputs {
        board_id: config.board_id.clone(),
        configuration: config.clone(),
        automatic: false,
        parts: document.parts.clone(),
        board_contours: contours.to_vec(),
        findings: Vec::new(),
        gasket_supports: Vec::new(),
        magnetic_rails: Vec::new(),
    }
}

fn switch_under_doc(config: MechanicalConfiguration) -> ProjectDoc {
    let mut sw9 = switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
    sw9.pose.at = v(80.0, 35.0);
    let mut sw10 = switch_part("sw10", "sw-def", Some(json!({ "hotswap": false })));
    sw10.pose.at = v(110.0, 35.0);
    let mut doc = switch_document(
        vec![sw9, sw10],
        vec![generator_definition(
            "sw-def",
            "ceoloide/switch_mx",
            json!({}),
        )],
    );
    doc.mechanical = Some(config);
    doc
}

#[test]
fn battery_flush_to_under_sw9_and_back_clears_sockets_pins_and_restores() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut cfg = rigid_configuration("board");
    let flush_cell = battery_cell(
        v(30.0, 35.0),
        v(47.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    cfg.battery = Some(flush_cell.clone());
    cfg.mounts = vec![
        Mount {
            id: "m_keep".into(),
            at: v(10.0, 10.0),
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        },
        Mount {
            id: "m_deep".into(),
            at: v(80.0, 35.0),
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        },
    ];
    let doc = switch_under_doc(cfg.clone());
    let assembly = crate::mechanical::resolve(&doc, &contours);
    let inputs = inputs_for_doc(&doc, &cfg, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs, &assembly);
    let mut draft = PlacementDraft::from_resolved(&cfg, &assembly);

    let eval_at = |evaluator: &mut PlacementEvaluator, draft: &PlacementDraft| {
        let item = draft.get(BATTERY_ITEM_ID).unwrap().item.clone();
        evaluator.evaluate_item(draft, &item)
    };

    let flush_eval = eval_at(&mut ev, &draft);
    assert!(
        flush_eval.is_clear(),
        "flush clear: {:?}",
        flush_eval.obstacles
    );
    let Some(PlacementGeometry::Battery(flush_geom)) = &flush_eval.geometry else {
        panic!("expected battery geometry");
    };
    assert_close(flush_geom.z_band.0, -7.6);
    assert_close(flush_geom.z_band.1, -1.6);
    let flush_fit = flush_eval.battery_fit.as_ref().expect("flush battery_fit");
    assert_close(flush_fit.battery_ceiling_z, -1.6);
    assert!(flush_fit.limiting_obstacles.is_empty());
    assert_eq!(
        ev.accepted_enclosure_height_mm(),
        assembly.enclosure_height_mm
    );
    assert_eq!(ev.accepted_floor_z(), Some(flush_fit.floor_z));

    // Move under SW9 (hotswap socket at -3.6..-1.6, clearance 0.3 -> ceiling -3.9, cell -9.9..-3.9).
    assert!(draft.set_battery_pose(v(80.0, 35.0), 0.0));
    let mut sw9_doc = doc.clone();
    sw9_doc.mechanical.as_mut().unwrap().battery = draft.battery().cloned();
    let sw9_compiled = crate::mechanical::resolve(&sw9_doc, &contours);
    let sw9_expected_band = sw9_compiled
        .live_placement
        .as_ref()
        .unwrap()
        .datums
        .battery_z_band
        .unwrap();

    // Remove the mount at (80, 35) while testing switch clearance, then re-test with peer mount.
    draft.remove("m_deep");
    let sw9_eval = eval_at(&mut ev, &draft);
    assert!(
        sw9_eval.is_clear(),
        "under SW9 socket should clear: {:?}",
        sw9_eval.obstacles
    );
    let Some(PlacementGeometry::Battery(sw9_geom)) = &sw9_eval.geometry else {
        panic!("expected battery geometry");
    };
    assert_close(sw9_geom.z_band.0, sw9_expected_band.0);
    assert_close(sw9_geom.z_band.1, sw9_expected_band.1);
    assert_close(sw9_geom.z_band.1, -3.9);
    let sw9_fit = sw9_eval.battery_fit.as_ref().expect("sw9 battery_fit");
    assert_close(sw9_fit.physical_z_band.0, -9.9);
    assert_close(sw9_fit.physical_z_band.1, -3.9);
    assert_close(sw9_fit.battery_ceiling_z, -3.9);
    assert_close(
        sw9_fit.enclosure_height_mm,
        sw9_compiled.enclosure_height_mm.unwrap(),
    );
    assert_eq!(
        sw9_fit
            .limiting_obstacles
            .iter()
            .map(|o| o.owner_id.as_str())
            .collect::<Vec<_>>(),
        ["sw9"]
    );

    // Peer mount at (80, 35) sees the lowered draft battery (and fallback when keepout is absent).
    let peer_at_sw9 = suspension("m_deep", v(80.0, 35.0));
    let mut peer_draft = draft.clone();
    peer_draft.place(peer_at_sw9.clone());
    let peer_eval = ev.evaluate_item(&peer_draft, &peer_at_sw9);
    assert!(
        peer_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == BATTERY_ITEM_ID),
        "peer mount must see lowered draft battery: {:?}",
        peer_eval.obstacles
    );
    let saved_keepouts = ev.snapshot.keepouts.clone();
    ev.snapshot
        .keepouts
        .retain(|k| k.kind != KeepoutKind::BatteryAndCable);
    let fallback_peer_eval = ev.evaluate_item(&peer_draft, &peer_at_sw9);
    assert!(
        fallback_peer_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == BATTERY_ITEM_ID),
        "check_siblings fallback must see lowered draft battery: {:?}",
        fallback_peer_eval.obstacles
    );
    ev.snapshot.keepouts = saved_keepouts;

    // Move under SW10 (switch pin at -4.1..-1.6, clearance 0.3 -> ceiling -4.4, cell -10.4..-4.4).
    assert!(draft.set_battery_pose(v(110.0, 35.0), 0.0));
    let mut sw10_doc = doc.clone();
    sw10_doc.mechanical.as_mut().unwrap().battery = draft.battery().cloned();
    let sw10_compiled = crate::mechanical::resolve(&sw10_doc, &contours);
    let sw10_expected_band = sw10_compiled
        .live_placement
        .as_ref()
        .unwrap()
        .datums
        .battery_z_band
        .unwrap();

    let sw10_eval = eval_at(&mut ev, &draft);
    assert!(
        sw10_eval.is_clear(),
        "under SW10 pin should clear: {:?}",
        sw10_eval.obstacles
    );
    let Some(PlacementGeometry::Battery(sw10_geom)) = &sw10_eval.geometry else {
        panic!("expected battery geometry");
    };
    assert_close(sw10_geom.z_band.0, sw10_expected_band.0);
    assert_close(sw10_geom.z_band.1, sw10_expected_band.1);
    assert_close(sw10_geom.z_band.1, -4.4);
    let sw10_fit = sw10_eval.battery_fit.as_ref().expect("sw10 battery_fit");
    assert_close(sw10_fit.battery_ceiling_z, -4.4);
    assert_close(
        sw10_fit.enclosure_height_mm,
        sw10_compiled.enclosure_height_mm.unwrap(),
    );
    assert_eq!(
        sw10_fit
            .limiting_obstacles
            .iter()
            .map(|o| o.owner_id.as_str())
            .collect::<Vec<_>>(),
        ["sw10"]
    );

    // Move back to flush (30, 35): exact restoration of geometry, fit, and peer clearance.
    assert!(draft.set_battery_pose(v(30.0, 35.0), 0.0));
    let restored_eval = eval_at(&mut ev, &draft);
    assert!(restored_eval.is_clear(), "{:?}", restored_eval.obstacles);
    assert_eq!(restored_eval.geometry, flush_eval.geometry);
    assert_eq!(restored_eval.battery_fit, flush_eval.battery_fit);
    let mut restored_peer_draft = draft.clone();
    restored_peer_draft.place(peer_at_sw9.clone());
    let restored_peer = ev.evaluate_item(&restored_peer_draft, &peer_at_sw9);
    assert!(
        restored_peer
            .obstacles
            .iter()
            .all(|o| o.blocker_id != BATTERY_ITEM_ID),
        "moving battery back to flush must restore peer clearance: {:?}",
        restored_peer.obstacles
    );
}

#[test]
fn battery_under_switch_preserves_adjacent_mount_component_hole_and_cable_blockers() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut cfg = rigid_configuration("board");
    let flush_cell = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    cfg.battery = Some(flush_cell);
    let doc = switch_under_doc(cfg.clone());
    let assembly = crate::mechanical::resolve(&doc, &contours);
    let inputs = inputs_for_doc(&doc, &cfg, &contours);

    // 1. Non-switch underside ComponentBody strictly below the flush -7.6 band (-9.0..-7.8):
    // flush lowering misses it, solved under-SW9 lowering (-9.9..-3.9) catches it.
    let mut ev = PlacementEvaluator::new(&doc, &inputs, &assembly);
    ev.snapshot.keepouts.push(keepout(
        "u_deep",
        KeepoutKind::ComponentBody,
        rect(78.0, 33.0, 82.0, 37.0),
        (-9.0, -7.8),
    ));
    let mut draft = PlacementDraft::from_resolved(&cfg, &assembly);
    assert!(draft.set_battery_pose(v(80.0, 35.0), 0.0));
    let item = draft.get(BATTERY_ITEM_ID).unwrap().item.clone();
    let comp_eval = ev.evaluate_item(&draft, &item);
    assert!(
        comp_eval.obstacles.iter().any(|o| !o.near
            && o.blocker_id == "u_deep"
            && o.kind == PlacementObstacleKind::Component),
        "lowered battery must catch deep underside ComponentBody u_deep: {:?}",
        comp_eval.obstacles
    );
    assert!(
        comp_eval.obstacles.iter().all(|o| o.blocker_id != "sw9"),
        "cleared SW9 socket must not appear as obstacle: {:?}",
        comp_eval.obstacles
    );

    // 2. Adjacent mount boss beside the switch.
    let mut ev_mount = PlacementEvaluator::new(&doc, &inputs, &assembly);
    let mut mount_draft = draft.clone();
    mount_draft.place(suspension("m_adj", v(91.0, 35.0)));
    let mount_eval = ev_mount.evaluate_item(&mount_draft, &item);
    assert!(
        mount_eval.obstacles.iter().any(|o| !o.near
            && o.blocker_id == "m_adj"
            && o.kind == PlacementObstacleKind::SiblingMount),
        "adjacent mount boss must block: {:?}",
        mount_eval.obstacles
    );

    // 3. Cutout hole overlapping the battery edge.
    let mut ev_hole = PlacementEvaluator::new(&doc, &inputs, &assembly);
    ev_hole.snapshot.holes.push(rect(88.0, 33.0, 91.0, 37.0));
    let hole_eval = ev_hole.evaluate_item(&draft, &item);
    assert!(
        hole_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.kind == PlacementObstacleKind::CutoutHole),
        "interior cutout hole must block: {:?}",
        hole_eval.obstacles
    );

    // 4. Cable-only overlap: cell body sits at x=43..67, cable extends to x=85, hitting u_cable at x=78..82.
    let mut ev_cable = PlacementEvaluator::new(&doc, &inputs, &assembly);
    ev_cable.snapshot.keepouts.push(keepout(
        "u_cable",
        KeepoutKind::ComponentBody,
        rect(78.0, 34.0, 82.0, 36.0),
        (-7.0, -5.0),
    ));
    let mut cable_draft = PlacementDraft::from_resolved(&cfg, &assembly);
    let mut cable_only = cable_draft.battery().unwrap().clone();
    cable_only.at = v(55.0, 35.0);
    cable_only.cable_exit = v(85.0, 35.0);
    let cable_item = PlacementItem::Battery {
        battery: cable_only,
    };
    cable_draft.place(cable_item.clone());
    let cable_eval = ev_cable.evaluate_item(&cable_draft, &cable_item);
    assert!(
        cable_eval.obstacles.iter().any(|o| !o.near
            && o.blocker_id == "u_cable"
            && o.kind == PlacementObstacleKind::Component),
        "cable-only overlap must block: {:?}",
        cable_eval.obstacles
    );
}

#[test]
fn battery_foam_and_wedge_37deg_nonzero_origin_match_compiler_resolve() {
    // Part A: spare bottom foam absorbs part of the cell drop, so enclosure growth < cell drop.
    let contours_a = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut cfg_a = rigid_configuration("board");
    cfg_a.bottom_foam_thickness = 8.0; // nominal floor -9.6
    let flush_a = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    cfg_a.battery = Some(flush_a);
    let doc_a = switch_under_doc(cfg_a.clone());
    let base_a = crate::mechanical::resolve(&doc_a, &contours_a);
    let mut ev_a = PlacementEvaluator::new(
        &doc_a,
        &inputs_for_doc(&doc_a, &cfg_a, &contours_a),
        &base_a,
    );
    let mut draft_a = PlacementDraft::from_resolved(&cfg_a, &base_a);
    assert!(draft_a.set_battery_pose(v(80.0, 35.0), 0.0));
    let eval_a = ev_a.evaluate_item(&draft_a, &draft_a.get(BATTERY_ITEM_ID).unwrap().item);
    assert!(eval_a.is_clear(), "{:?}", eval_a.obstacles);
    let Some(PlacementGeometry::Battery(geom_a)) = &eval_a.geometry else {
        panic!("expected battery geometry");
    };
    let mut moved_doc_a = doc_a.clone();
    moved_doc_a.mechanical.as_mut().unwrap().battery = draft_a.battery().cloned();
    let compiled_a = crate::mechanical::resolve(&moved_doc_a, &contours_a);
    let expected_band_a = compiled_a
        .live_placement
        .as_ref()
        .unwrap()
        .datums
        .battery_z_band
        .unwrap();
    assert_close(geom_a.z_band.0, expected_band_a.0);
    assert_close(geom_a.z_band.1, expected_band_a.1);
    let growth_a = compiled_a.enclosure_height_mm.unwrap() - base_a.enclosure_height_mm.unwrap();
    assert!(
        growth_a < 2.3 - 1.0,
        "spare foam depth must absorb cell drop: growth={growth_a}"
    );

    // Part B: 6° typing + 3° tenting wedge at 37° yaw with non-zero board origin (10, 20)..(150, 90).
    let contours_b = vec![rectangle(10.0, 20.0, 150.0, 90.0)];
    for follow_underside in [false, true] {
        let mut cfg_b = configuration("board");
        cfg_b.method = PlateMethod::Cnc;
        cfg_b.bottom_thickness = 2.0;
        cfg_b.exterior_profile.typing_angle_deg = 6.0;
        cfg_b.exterior_profile.tenting_angle_deg = 3.0;
        let flush_b = battery_cell(
            v(40.0, 50.0),
            v(54.0, 50.0),
            Vec3 {
                x: 24.0,
                y: 12.0,
                z: 6.0,
            },
            37.0,
            true,
            follow_underside,
        );
        // Place SW9 at (100, 60) inside non-zero board.
        let mut sw9 = switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
        sw9.pose.at = v(100.0, 60.0);
        let mut doc_b = switch_document(
            vec![sw9],
            vec![generator_definition(
                "sw-def",
                "ceoloide/switch_mx",
                json!({}),
            )],
        );
        let mut init_b = flush_b.clone();
        init_b.cable_exit = crate::mechanical::rotated_battery_exit(&init_b, 37.0);
        cfg_b.battery = Some(init_b);
        doc_b.mechanical = Some(cfg_b.clone());

        let base_b = crate::mechanical::resolve(&doc_b, &contours_b);
        assert!(!base_b.generation_blocked, "{:?}", base_b.diagnostics);
        let mut ev_b = PlacementEvaluator::new(
            &doc_b,
            &inputs_for_doc(&doc_b, &cfg_b, &contours_b),
            &base_b,
        );
        let mut draft_b = PlacementDraft::from_resolved(&cfg_b, &base_b);
        assert!(draft_b.set_battery_pose(v(100.0, 60.0), 37.0));
        let eval_b = ev_b.evaluate_item(&draft_b, &draft_b.get(BATTERY_ITEM_ID).unwrap().item);
        assert!(
            eval_b.is_clear(),
            "follow_underside={follow_underside} should clear SW9: {:?}",
            eval_b.obstacles
        );
        let Some(PlacementGeometry::Battery(geom_b)) = &eval_b.geometry else {
            panic!("expected battery geometry");
        };

        let mut moved_doc_b = doc_b.clone();
        moved_doc_b.mechanical.as_mut().unwrap().battery = draft_b.battery().cloned();
        let compiled_b = crate::mechanical::resolve(&moved_doc_b, &contours_b);
        assert!(
            !compiled_b.generation_blocked,
            "{:?}",
            compiled_b.diagnostics
        );
        assert_eq!(geom_b.pose, compiled_b.battery_pose);
        let compiled_band = compiled_b
            .live_placement
            .as_ref()
            .unwrap()
            .datums
            .battery_z_band
            .unwrap();
        if let Some(p) = geom_b.pose {
            let sz = draft_b.battery().unwrap().size;
            let half_z = 0.5 * sz.x * p.x_axis.z.abs()
                + 0.5 * sz.y * p.y_axis.z.abs()
                + 0.5 * sz.z * p.z_axis.z.abs();
            assert_close(geom_b.z_band.0, p.origin.z - half_z);
            assert_close(geom_b.z_band.1, p.origin.z + half_z);
        } else {
            assert_close(geom_b.z_band.0, compiled_band.0);
            assert_close(geom_b.z_band.1, compiled_band.1);
        }
    }
}

#[test]
fn battery_gasket_travel_and_closure_reach_match_compiler() {
    let (mut doc, contours) = rectangle_gasket_fixture();
    let cfg = doc.mechanical.as_mut().unwrap();
    cfg.exterior_profile.typing_angle_deg = 6.0;
    if let EnclosureArchitecture::Gasket { compression, .. } = &mut cfg.architecture {
        compression.free_thickness_mm = 3.0;
        compression.preload_ratio = 0.25;
        compression.max_compression_ratio = 0.6;
        compression.downward_travel_mm = 0.5;
        compression.tolerance_mm = 0.05;
    }
    let cell = battery_cell(
        v(50.0, 30.0),
        v(65.0, 30.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        true,
        false,
    );
    cfg.battery = Some(cell);
    let cfg_clone = cfg.clone();
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);

    // 1. Component sitting inside the gasket travel clearance band above the battery must trigger red hit.
    let mut ev = PlacementEvaluator::new(
        &doc,
        &inputs_for_doc(&doc, &cfg_clone, &contours),
        &assembly,
    );
    let (bat_lo, bat_hi) = assembly
        .live_placement
        .as_ref()
        .unwrap()
        .datums
        .battery_z_band
        .unwrap();
    // Gasket clearance = 0.5 + 0.05 = 0.55 above bat_hi. Put a component at (bat_hi + 0.1, bat_hi + 0.45).
    ev.snapshot.keepouts.push(keepout(
        "gasket_swept_ic",
        KeepoutKind::ComponentBody,
        rect(48.0, 28.0, 52.0, 32.0),
        (bat_hi + 0.1, bat_hi + 0.45),
    ));
    assert!(bat_lo < bat_hi);
    let draft = PlacementDraft::from_resolved(&cfg_clone, &assembly);
    let item = draft.get(BATTERY_ITEM_ID).unwrap().item.clone();
    let swept_eval = ev.evaluate_item(&draft, &item);
    let swept_fit = swept_eval.battery_fit.as_ref().expect("gasket fit");
    assert_close(swept_fit.gasket_clearance_mm, 0.55);
    assert_eq!(
        swept_eval.geometry.as_ref().map(|g| match g {
            PlacementGeometry::Battery(b) => b.z_band,
            _ => unreachable!(),
        }),
        Some(swept_fit.physical_z_band)
    );
    assert!(
        swept_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == "gasket_swept_ic"),
        "gasket downward travel + tolerance band above battery must catch gasket_swept_ic: {:?}",
        swept_eval.obstacles
    );

    // 2. Unsupported screw length (fixed_length = 500.0) must surface ClosureReach in evaluate_item.
    let mut bad_doc = doc.clone();
    let EnclosureArchitecture::Gasket {
        closure: CaseClosureSpec::Screws { hardware, .. },
        ..
    } = &mut bad_doc.mechanical.as_mut().unwrap().architecture
    else {
        panic!("expected screws");
    };
    hardware.fixed_length = Some(500.0);
    let bad_cfg = bad_doc.mechanical.clone().unwrap();
    let bad_assembly = crate::mechanical::resolve(&bad_doc, &contours);
    let mut bad_ev = PlacementEvaluator::new(
        &bad_doc,
        &inputs_for_doc(&bad_doc, &bad_cfg, &contours),
        &bad_assembly,
    );
    let bad_draft = PlacementDraft::from_resolved(&bad_cfg, &bad_assembly);
    let bad_eval = bad_ev.evaluate_item(&bad_draft, &bad_draft.get(BATTERY_ITEM_ID).unwrap().item);
    assert!(
        !bad_eval.is_clear()
            && bad_eval
                .obstacles
                .iter()
                .any(|o| !o.near && o.blocker_id == "closure-reach"),
        "ClosureReach must block in evaluate_item: {:?}",
        bad_eval.obstacles
    );
}

#[test]
fn battery_sandwich_both_anchors_solid_layer_below_bottom_and_suggestion() {
    let contours = vec![rectangle(0.0, 0.0, 100.0, 70.0)];
    let cell = battery_cell(
        v(50.0, 35.0),
        v(65.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );

    // Variant 1: SwitchPlate-anchored Sandwich (mid = 8.1 mm, battery = 6.0 mm -> hits base & below bottom).
    let mut cfg1 = rigid_configuration("board");
    cfg1.battery = Some(cell.clone());
    cfg1.architecture = EnclosureArchitecture::Sandwich {
        layers: framed_sandwich_layers(),
    };
    let mut doc1 = switch_document(vec![], vec![]);
    doc1.mechanical = Some(cfg1.clone());
    let a1 = crate::mechanical::resolve(&doc1, &contours);
    let mut ev1 = PlacementEvaluator::new(&doc1, &inputs_for_doc(&doc1, &cfg1, &contours), &a1);
    let draft1 = PlacementDraft::from_resolved(&cfg1, &a1);
    let eval1 = ev1.evaluate_item(&draft1, &draft1.get(BATTERY_ITEM_ID).unwrap().item);
    assert!(
        !eval1.is_clear()
            && eval1.obstacles.iter().any(|o| !o.near
                && (o.blocker_id.starts_with("sandwich-layer")
                    || o.blocker_id == "sandwich-bottom")),
        "SwitchPlate-anchored Sandwich overlap must block: {:?}",
        eval1.obstacles
    );
    let suggestion = eval1
        .battery_fit
        .as_ref()
        .expect("sandwich fit")
        .findings
        .iter()
        .find_map(|f| f.suggestion.as_ref())
        .expect("spacer suggestion");
    assert_eq!(suggestion.layer_id, "mid");
    let mut fixed_layers = framed_sandwich_layers();
    fixed_layers[1].thickness += suggestion.additional_mm;
    cfg1.architecture = EnclosureArchitecture::Sandwich {
        layers: fixed_layers,
    };
    doc1.mechanical = Some(cfg1.clone());
    let fixed_a = crate::mechanical::resolve(&doc1, &contours);
    let mut fixed_ev =
        PlacementEvaluator::new(&doc1, &inputs_for_doc(&doc1, &cfg1, &contours), &fixed_a);
    let fixed_draft = PlacementDraft::from_resolved(&cfg1, &fixed_a);
    let fixed_eval = fixed_ev.evaluate_item(
        &fixed_draft,
        &fixed_draft.get(BATTERY_ITEM_ID).unwrap().item,
    );
    assert!(
        fixed_eval.is_clear(),
        "applying SandwichSpacerSuggestion must clear evaluate_item: {:?}",
        fixed_eval.obstacles
    );

    // Variant 2: Bottom-anchored Sandwich (no SwitchPlate layer).
    let mut cfg2 = rigid_configuration("board");
    cfg2.battery = Some(cell);
    cfg2.architecture = EnclosureArchitecture::Sandwich {
        layers: vec![
            StackLayerSpec {
                id: "base".into(),
                name: "Base".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 2.0,
                inset: None,
            },
            StackLayerSpec {
                id: "mid".into(),
                name: "Mid".into(),
                kind: StackLayerKind::OpenMidFrame,
                thickness: 4.0,
                inset: None,
            },
            StackLayerSpec {
                id: "lid".into(),
                name: "Lid".into(),
                kind: StackLayerKind::ClosedPlate,
                thickness: 2.0,
                inset: None,
            },
        ],
    };
    let mut doc2 = switch_document(vec![], vec![]);
    doc2.mechanical = Some(cfg2.clone());
    let a2 = crate::mechanical::resolve(&doc2, &contours);
    let mut ev2 = PlacementEvaluator::new(&doc2, &inputs_for_doc(&doc2, &cfg2, &contours), &a2);
    let draft2 = PlacementDraft::from_resolved(&cfg2, &a2);
    let eval2 = ev2.evaluate_item(&draft2, &draft2.get(BATTERY_ITEM_ID).unwrap().item);
    assert!(
        !eval2.is_clear()
            && eval2.obstacles.iter().any(|o| !o.near
                && (o.blocker_id.starts_with("sandwich-layer")
                    || o.blocker_id == "sandwich-bottom")),
        "Bottom-anchored Sandwich overlap must block: {:?}",
        eval2.obstacles
    );
}

#[test]
fn battery_split_mirrored_halves_handle_asymmetric_cells_and_caps() {
    let contours = vec![rectangle(0.0, 0.0, 120.0, 70.0)];

    // Left half: 24x12x6 battery under a hotswap switch -> lowered to (-9.9, -3.9).
    let mut left_cfg = rigid_configuration("board");
    let left_cell = battery_cell(
        v(80.0, 35.0),
        v(94.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    left_cfg.battery = Some(left_cell.clone());
    let left_doc = switch_under_doc(left_cfg.clone());
    let left_assembly = crate::mechanical::resolve(&left_doc, &contours);
    let left_inputs = inputs_for_doc(&left_doc, &left_cfg, &contours);
    let left_snap = build_live_snapshot(&left_doc, &left_inputs, &left_assembly);

    // Right half: asymmetric 20x10x8 battery flush at (40, 35) (-9.6..-1.6) + asymmetric cap.
    let mut right_cfg = rigid_configuration("board");
    let right_cell = battery_cell(
        v(40.0, 35.0),
        v(52.0, 35.0),
        Vec3 {
            x: 20.0,
            y: 10.0,
            z: 8.0,
        },
        0.0,
        false,
        false,
    );
    right_cfg.battery = Some(right_cell.clone());
    let mut doc = empty_document();
    let mapping = pose(130.0, 0.0, 0.0);
    doc.hardware = Some(valid_pair_hardware(&left_cfg, &right_cfg, mapping, vec![]));
    features::validate(&doc).expect("valid asymmetric battery split fixture");
    let left_mirror = MirrorPartner::for_instance(&doc, "left").expect("left mirror");
    let right_mirror = MirrorPartner::for_instance(&doc, "right").expect("right mirror");
    let mut right_doc = switch_under_doc(right_cfg.clone());
    right_doc.parts.clear();
    let right_assembly = crate::mechanical::resolve(&right_doc, &contours);
    let right_inputs = inputs_for_doc(&right_doc, &right_cfg, &contours);
    let mut right_snap = build_live_snapshot(&right_doc, &right_inputs, &right_assembly);
    right_snap.keepouts.push(keepout(
        "right_ic",
        KeepoutKind::ComponentBody,
        rect(78.0, 33.0, 82.0, 37.0),
        (-9.0, -7.8),
    ));

    let mut ev_left = PlacementEvaluator::from_snapshot(left_snap.clone(), &left_doc, &left_cfg)
        .with_mirror(Some(left_mirror))
        .with_mirror_snapshot(Some(right_snap.clone()));
    let mut ev_right = PlacementEvaluator::from_snapshot(right_snap, &right_doc, &right_cfg)
        .with_mirror(Some(right_mirror))
        .with_mirror_snapshot(Some(left_snap));

    let left_draft = PlacementDraft::from_resolved(&left_cfg, &left_assembly);
    let left_eval =
        ev_left.evaluate_item(&left_draft, &left_draft.get(BATTERY_ITEM_ID).unwrap().item);
    assert!(left_eval.is_clear(), "{:?}", left_eval.obstacles);
    assert!(left_eval.mirrored.is_none());
    let left_fit = left_eval.battery_fit.as_ref().expect("left fit");
    assert_close(left_fit.physical_z_band.0, -9.9);
    assert_close(left_fit.physical_z_band.1, -3.9);
    assert_close(
        left_fit.enclosure_height_mm,
        left_assembly.enclosure_height_mm.unwrap(),
    );

    let right_draft = PlacementDraft::from_resolved(&right_cfg, &right_assembly);
    let right_eval = ev_right.evaluate_item(
        &right_draft,
        &right_draft.get(BATTERY_ITEM_ID).unwrap().item,
    );
    assert!(right_eval.is_clear(), "{:?}", right_eval.obstacles);
    let right_fit = right_eval.battery_fit.as_ref().expect("right fit");
    assert_close(right_fit.physical_z_band.0, -9.6);
    assert_close(right_fit.physical_z_band.1, -1.6);
    assert_close(
        right_fit.enclosure_height_mm,
        right_assembly.enclosure_height_mm.unwrap(),
    );

    // A linked mount at (80, 35) evaluates against left's lowered battery (-9.9..-3.9) and
    // right's asymmetric cap/cell on the partner snapshot independently.
    let linked_mount = suspension("m_shared", v(80.0, 35.0));
    let mut linked_draft = left_draft.clone();
    linked_draft.place(linked_mount.clone());
    let mount_eval = ev_left.evaluate_item(&linked_draft, &linked_mount);
    assert!(
        mount_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == BATTERY_ITEM_ID),
        "{:?}",
        mount_eval.obstacles
    );
}

#[test]
fn missing_compiler_fit_context_stays_none_in_production_snapshot() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut cfg = rigid_configuration("board");
    let cell = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    cfg.battery = Some(cell.clone());
    let doc = switch_under_doc(cfg.clone());
    let inputs = inputs_for_doc(&doc, &cfg, &contours);

    // 1. Bare / failed assembly with no live_placement at all.
    let resolved = crate::mechanical::resolve(&doc, &contours);
    let mut empty_assembly = resolved.clone();
    empty_assembly.live_placement = None;
    let empty_snap = build_live_snapshot(&doc, &inputs, &empty_assembly);
    assert_eq!(empty_snap.accepted_enclosure_height_mm(), None);
    assert!(empty_snap.solve_battery_fit(&cell).is_none());

    // 2. Assembly where resolve stripped unavailable battery_fit (e.g. early error / invalid bounds).
    let mut blocked_assembly = resolved;
    blocked_assembly
        .live_placement
        .as_mut()
        .unwrap()
        .battery_fit = None;
    let mut ev = PlacementEvaluator::new(&doc, &inputs, &blocked_assembly);
    assert_eq!(ev.accepted_enclosure_height_mm(), None);
    let draft = PlacementDraft::from_resolved(&cfg, &blocked_assembly);
    let eval = ev.evaluate_item(&draft, &draft.get(BATTERY_ITEM_ID).unwrap().item);
    assert!(
        eval.battery_fit.is_none(),
        "production snapshot must never fabricate verified fit when compiler omitted battery_fit"
    );
}

#[test]
fn short_saved_suspension_boss_grows_to_candidate_floor_and_attributes_battery_hit() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut cfg = rigid_configuration("board");
    let flush_cell = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    cfg.battery = Some(flush_cell);
    // Saved suspension boss has a short explicit height; compiler/evaluator must span it to floor_z.
    cfg.mounts = vec![Mount {
        id: "m_short".into(),
        at: v(10.0, 10.0),
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.4),
        height: Some(2.0),
    }];
    let doc = switch_under_doc(cfg.clone());
    let assembly = crate::mechanical::resolve(&doc, &contours);
    let inputs = inputs_for_doc(&doc, &cfg, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs, &assembly);
    let mut draft = PlacementDraft::from_resolved(&cfg, &assembly);

    // Move battery under SW9 (lowering floor_z to -9.9) and also move m_short over SW9/battery.
    assert!(draft.set_battery_pose(v(80.0, 35.0), 0.0));
    let moved_mount = PlacementItem::Mount {
        mount: Mount {
            id: "m_short".into(),
            at: v(80.0, 35.0),
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.4),
            height: Some(2.0),
        },
        collection: MountCollection::Suspension,
    };
    draft.place(moved_mount.clone());
    let eval_moved = ev.evaluate_item(&draft, &moved_mount);
    let Some(PlacementGeometry::ScrewBore(bore)) = &eval_moved.geometry else {
        panic!("expected screw bore");
    };
    assert_close(bore.z_band.0, -9.9);
    assert!(
        eval_moved
            .obstacles
            .iter()
            .any(|o| !o.near && o.kind == PlacementObstacleKind::Battery),
        "floor-extended mount must catch lowered battery: {:?}",
        eval_moved.obstacles
    );

    // Moving ONLY m_short over the untouched saved flush battery attributes the red battery hit to m_short.
    let mut mount_only_draft = PlacementDraft::from_resolved(&cfg, &assembly);
    let onto_saved_battery = PlacementItem::Mount {
        mount: Mount {
            id: "m_short".into(),
            at: v(30.0, 35.0),
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.4),
            height: Some(2.0),
        },
        collection: MountCollection::Suspension,
    };
    mount_only_draft.place(onto_saved_battery.clone());
    let eval_mount_only = ev.evaluate_item(&mount_only_draft, &onto_saved_battery);
    assert!(
        eval_mount_only
            .obstacles
            .iter()
            .any(|o| !o.near && o.kind == PlacementObstacleKind::Battery),
        "moving only mount onto untouched battery must blame the moved mount: {:?}",
        eval_mount_only.obstacles
    );
}

#[test]
fn gasket_pcb_carrier_updates_and_restores_tower_floor_and_sloped_collision_band() {
    let (mut doc, contours) = rectangle_gasket_fixture();
    let cfg = doc.mechanical.as_mut().unwrap();
    cfg.exterior_profile.typing_angle_deg = 6.0;
    let EnclosureArchitecture::Gasket {
        carrier,
        compression,
        ..
    } = &mut cfg.architecture
    else {
        panic!("expected gasket");
    };
    *carrier = GasketCarrier::Pcb;
    compression.free_thickness_mm = 3.0;
    compression.preload_ratio = 0.25;
    compression.max_compression_ratio = 0.6;
    compression.downward_travel_mm = 0.5;
    compression.tolerance_mm = 0.05;
    let saved_cell = battery_cell(
        v(50.0, 30.0),
        v(64.0, 30.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        true,
        true,
    );
    cfg.battery = Some(saved_cell.clone());
    let cfg_clone = cfg.clone();
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
    let mut ev = PlacementEvaluator::new(
        &doc,
        &inputs_for_doc(&doc, &cfg_clone, &contours),
        &assembly,
    );
    let saved_keepout_band = ev
        .snapshot
        .keepouts
        .iter()
        .find(|k| k.kind == KeepoutKind::BatteryAndCable)
        .unwrap()
        .z_range;
    let draft = PlacementDraft::from_resolved(&cfg_clone, &assembly);
    let saved_eval = ev.evaluate_item(&draft, &draft.get(BATTERY_ITEM_ID).unwrap().item);
    let saved_fit = saved_eval.battery_fit.as_ref().expect("saved fit");
    assert_eq!(saved_keepout_band, saved_fit.collision_z_band);
    assert_close(
        saved_fit.collision_z_band.1,
        saved_fit.physical_z_band.1 + saved_fit.gasket_clearance_mm,
    );
    assert_close(ev.accepted_floor_z().unwrap(), saved_fit.floor_z);

    let orig_shell = ev.snapshot.magnetic_shell.clone();
    let mut moved_draft = draft.clone();
    assert!(moved_draft.set_battery_pose(v(60.0, 35.0), 15.0));
    let moved_eval = ev.evaluate_item(
        &moved_draft,
        &moved_draft.get(BATTERY_ITEM_ID).unwrap().item,
    );
    assert!(moved_eval.battery_fit.is_some());
    // Shell + tower floor must be completely restored after evaluating a moved battery.
    assert_eq!(
        ev.snapshot.magnetic_shell.as_ref().map(|s| (
            s.floor,
            s.roof,
            s.gasket_tower.as_ref().map(|t| t.z_band)
        )),
        orig_shell
            .as_ref()
            .map(|s| (s.floor, s.roof, s.gasket_tower.as_ref().map(|t| t.z_band)))
    );

    // Moving back to exact saved pose produces the same collision_z_band.
    assert!(moved_draft.set_battery_pose(saved_cell.at, saved_cell.angle_deg));
    let returned_eval = ev.evaluate_item(
        &moved_draft,
        &moved_draft.get(BATTERY_ITEM_ID).unwrap().item,
    );
    assert_eq!(
        returned_eval.battery_fit.as_ref().unwrap().collision_z_band,
        saved_keepout_band
    );

    // Non-vacuous magnetic-shell + PCB-carrier tower floor mutation & restoration check.
    let mut mag_doc = switch_under_doc(rigid_configuration("board"));
    let mag_contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut mag_cfg = mag_doc.mechanical.as_mut().unwrap().clone();
    mag_cfg.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec {
            free_thickness_mm: 3.0,
            preload_ratio: 0.25,
            max_compression_ratio: 0.6,
            downward_travel_mm: 0.5,
            tolerance_mm: 0.05,
            ..boardstudio_model::model::GasketCompressionSpec::poron_default()
        },
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    let flush_mag_cell = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    mag_cfg.battery = Some(flush_mag_cell.clone());
    mag_doc.mechanical = Some(mag_cfg.clone());
    let mag_assembly = crate::mechanical::resolve(&mag_doc, &mag_contours);
    assert!(
        !mag_assembly.generation_blocked,
        "{:?}",
        mag_assembly.diagnostics
    );
    let mut mag_ev = PlacementEvaluator::new(
        &mag_doc,
        &inputs_for_doc(&mag_doc, &mag_cfg, &mag_contours),
        &mag_assembly,
    );
    let orig_mag_shell = mag_ev
        .snapshot
        .magnetic_shell
        .clone()
        .expect("magnetic gasket must populate magnetic_shell");
    let orig_tower = orig_mag_shell
        .gasket_tower
        .expect("PoronStrip PCB carrier must populate gasket_tower");
    let mut under_sw9_cell = flush_mag_cell;
    under_sw9_cell.at = v(80.0, 35.0);
    under_sw9_cell.cable_exit = v(94.0, 35.0);
    let (saved_swap, swap_fit) = mag_ev.swap_battery(under_sw9_cell);
    let swap_fit = swap_fit.expect("swapped magnetic gasket fit");
    assert!(swap_fit.floor_z < orig_mag_shell.floor - 0.5);
    let swapped_shell = mag_ev.snapshot.magnetic_shell.as_ref().unwrap();
    assert_close(swapped_shell.floor, swap_fit.floor_z);
    let swapped_tower = swapped_shell
        .gasket_tower
        .as_ref()
        .expect("swapped gasket_tower");
    assert_close(swapped_tower.z_band.0, swap_fit.floor_z);
    assert!(swapped_shell.floor < orig_mag_shell.floor - 0.5);
    assert!(swapped_tower.z_band.0 < orig_tower.z_band.0 - 0.5);
    mag_ev.restore_battery(saved_swap);
    let restored_shell = mag_ev.snapshot.magnetic_shell.as_ref().unwrap();
    assert_close(restored_shell.floor, orig_mag_shell.floor);
    assert_close(restored_shell.roof, orig_mag_shell.roof);
    let restored_tower = restored_shell
        .gasket_tower
        .as_ref()
        .expect("restored gasket_tower");
    assert_close(restored_tower.z_band.0, orig_tower.z_band.0);
    assert_close(restored_tower.z_band.1, orig_tower.z_band.1);
    assert_close(restored_tower.inner, orig_tower.inner);
    assert_close(restored_tower.width, orig_tower.width);
}

#[test]
fn mirrored_split_mount_uses_partner_floor_and_attributes_partner_battery_overlap() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];

    // Left half has a shallow flush battery away from (80, 35).
    let mut left_cfg = rigid_configuration("board");
    left_cfg.battery = Some(battery_cell(
        v(25.0, 35.0),
        v(35.0, 35.0),
        Vec3 {
            x: 14.0,
            y: 10.0,
            z: 2.0,
        },
        0.0,
        false,
        false,
    ));
    let m_shared_mount = Mount {
        id: "m_shared".into(),
        at: v(15.0, 15.0),
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.4),
        height: Some(2.0),
    };
    left_cfg.mounts = vec![m_shared_mount.clone()];
    let left_doc = switch_under_doc(left_cfg.clone());
    let left_assembly = crate::mechanical::resolve(&left_doc, &contours);
    let left_snap = build_live_snapshot(
        &left_doc,
        &inputs_for_doc(&left_doc, &left_cfg, &contours),
        &left_assembly,
    );

    // Right partner has a deeper battery under SW9 at (80, 35) -> partner floor drops sharply.
    let mut right_cfg = rigid_configuration("board");
    right_cfg.mounts = vec![m_shared_mount.clone()];
    right_cfg.battery = Some(battery_cell(
        v(80.0, 35.0),
        v(94.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 7.5,
        },
        0.0,
        false,
        false,
    ));
    let mut doc = empty_document();
    let mut pair_left_cfg = left_cfg.clone();
    pair_left_cfg.mounts.clear();
    let mut pair_right_cfg = right_cfg.clone();
    pair_right_cfg.mounts.clear();
    let shared_feature = MechanicalFeature {
        id: "pair-m-shared".into(),
        kind: MechanicalFeatureKind::Mount,
        author: "left".into(),
        value: MechanicalFeatureValue::Mount {
            mount: m_shared_mount,
        },
        members: vec![
            MechanicalFeatureMember {
                instance_id: "left".into(),
                feature_id: "m_shared".into(),
                state: MechanicalFeatureState::Linked,
            },
            MechanicalFeatureMember {
                instance_id: "right".into(),
                feature_id: "m_shared".into(),
                state: MechanicalFeatureState::Linked,
            },
        ],
    };
    doc.hardware = Some(valid_pair_hardware(
        &pair_left_cfg,
        &pair_right_cfg,
        pose(150.0, 0.0, 0.0),
        vec![shared_feature],
    ));
    features::validate(&doc).expect("valid split mount pair fixture");
    let left_mirror = MirrorPartner::for_instance(&doc, "left").expect("left mirror");
    let right_doc = switch_under_doc(right_cfg.clone());
    let right_assembly = crate::mechanical::resolve(&right_doc, &contours);
    let right_floor = right_assembly
        .live_placement
        .as_ref()
        .unwrap()
        .battery_fit
        .as_ref()
        .unwrap()
        .accepted_floor_z;
    assert!(
        right_floor < left_snap.accepted_floor_z().unwrap() - 4.0,
        "right floor {right_floor} should be much deeper than left {:?}",
        left_snap.accepted_floor_z()
    );
    let right_snap = build_live_snapshot(
        &right_doc,
        &inputs_for_doc(&right_doc, &right_cfg, &contours),
        &right_assembly,
    );

    let mut ev_left = PlacementEvaluator::from_snapshot(left_snap, &left_doc, &left_cfg)
        .with_mirror(Some(left_mirror))
        .with_mirror_snapshot(Some(right_snap));
    let mut draft = PlacementDraft::from_resolved(&left_cfg, &left_assembly);
    let moved_mount = PlacementItem::Mount {
        mount: Mount {
            id: "m_shared".into(),
            at: v(80.0, 35.0),
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.4),
            height: Some(2.0),
        },
        collection: MountCollection::Suspension,
    };
    draft.place(moved_mount.clone());
    let eval = ev_left.evaluate_item(&draft, &moved_mount);
    let Some(PlacementGeometry::ScrewBore(partner_bore)) = &eval.mirrored else {
        panic!("expected mirrored partner screw bore");
    };
    assert_close(partner_bore.z_band.0, right_floor);
    assert!(
        eval.obstacles.iter().any(|o| !o.near
            && o.kind == PlacementObstacleKind::Battery
            && o.label.starts_with("Partner half · ")),
        "expected partner battery overlap attribution, got {:?}",
        eval.obstacles
    );
}

#[test]
fn closure_boss_preview_matches_compiled_joints_for_authored_mt_proposal_and_unauthored_closures() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let under_sw9 = battery_cell(
        v(80.0, 35.0),
        v(94.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );

    for (label, authored_closures) in [
        (
            "authored-mt",
            Some(vec![ClosureMount::new(
                ClosureMountKind::Screw,
                Mount {
                    id: "mt-1".into(),
                    at: v(15.0, 15.0),
                    kind: MountKind::Boss,
                    hole_diameter: 2.2,
                    boss_diameter: Some(4.4),
                    height: Some(3.0),
                },
            )]),
        ),
        (
            "authored-proposal-prefix",
            Some(vec![ClosureMount::new(
                ClosureMountKind::Screw,
                Mount {
                    id: format!("{}1", crate::mechanical::placement::MOUNT_PROPOSAL_PREFIX),
                    at: v(15.0, 15.0),
                    kind: MountKind::Boss,
                    hole_diameter: 2.2,
                    boss_diameter: Some(4.4),
                    height: Some(3.0),
                },
            )]),
        ),
        ("unauthored-auto-generated", None),
    ] {
        let mut flush_cfg = rigid_configuration("board");
        let mut flush_cell = under_sw9.clone();
        flush_cell.at = v(30.0, 35.0);
        flush_cell.cable_exit = v(44.0, 35.0);
        flush_cfg.battery = Some(flush_cell);
        flush_cfg.closure_mounts = authored_closures.clone();
        let flush_doc = switch_under_doc(flush_cfg.clone());
        let flush_assembly = crate::mechanical::resolve(&flush_doc, &contours);
        let mut ev = PlacementEvaluator::new(
            &flush_doc,
            &inputs_for_doc(&flush_doc, &flush_cfg, &contours),
            &flush_assembly,
        );
        let mut draft = PlacementDraft::from_resolved(&flush_cfg, &flush_assembly);
        assert!(draft.set_battery_pose(under_sw9.at, under_sw9.angle_deg));

        let mut grew_cfg = flush_cfg;
        grew_cfg.battery = Some(under_sw9.clone());
        let grew_doc = switch_under_doc(grew_cfg);
        let grew_assembly = crate::mechanical::resolve(&grew_doc, &contours);
        assert!(
            !grew_assembly.generation_blocked,
            "{label}: {:?}",
            grew_assembly.diagnostics
        );

        let closure_item = draft
            .candidates
            .iter()
            .find(|c| {
                matches!(
                    c.item,
                    PlacementItem::Mount {
                        collection: MountCollection::Closure,
                        ..
                    }
                )
            })
            .map(|c| c.item.clone())
            .expect("closure item in draft");
        let eval = ev.evaluate_item(&draft, &closure_item);
        let Some(PlacementGeometry::ScrewBore(bore)) = &eval.geometry else {
            panic!("{label}: expected screw bore closure preview");
        };
        let bottom = grew_assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.role == BodyRole::BottomCase)
            .expect("compiled bottom body");
        let boss_prefix = format!("boss:{}", bore.mount_id);
        let (compiled_z_from, compiled_z_to) = bottom
            .body
            .ops
            .iter()
            .find_map(|op| match op {
                BodyOp::UnionCylinder {
                    id, z_min, z_max, ..
                } if id == &boss_prefix || id.starts_with(&format!("{boss_prefix}:")) => {
                    Some((*z_min, *z_max))
                }
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!(
                    "{label}: missing compiled boss op {boss_prefix} in {:?}",
                    bottom.body.ops
                )
            });
        assert_close(bore.z_band.0, compiled_z_from);
        assert_close(bore.z_band.1, compiled_z_to);
    }
}

#[test]
fn mirrored_magnet_closure_mount_attributes_partner_battery_overlap() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];

    let gasket_arch = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        },
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };

    let mut left_cfg = rigid_configuration("board");
    left_cfg.architecture = gasket_arch.clone();
    left_cfg.closure_mounts = None;
    left_cfg.battery = Some(battery_cell(
        v(25.0, 35.0),
        v(35.0, 35.0),
        Vec3 {
            x: 14.0,
            y: 10.0,
            z: 2.0,
        },
        0.0,
        false,
        false,
    ));
    let left_doc = switch_under_doc(left_cfg.clone());
    let left_assembly = crate::mechanical::resolve(&left_doc, &contours);
    assert!(
        !left_assembly.generation_blocked,
        "{:?}",
        left_assembly.diagnostics
    );
    let left_snap = build_live_snapshot(
        &left_doc,
        &inputs_for_doc(&left_doc, &left_cfg, &contours),
        &left_assembly,
    );

    let mut right_cfg = rigid_configuration("board");
    right_cfg.architecture = gasket_arch;
    right_cfg.closure_mounts = None;
    right_cfg.battery = Some(battery_cell(
        v(80.0, 35.0),
        v(94.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    ));
    let mut doc = empty_document();
    doc.hardware = Some(valid_pair_hardware(
        &left_cfg,
        &right_cfg,
        pose(150.0, 0.0, 0.0),
        vec![],
    ));
    features::validate(&doc).expect("valid mirrored magnet pair fixture");
    let left_mirror = MirrorPartner::for_instance(&doc, "left").expect("left mirror");
    let right_doc = switch_under_doc(right_cfg.clone());
    let right_assembly = crate::mechanical::resolve(&right_doc, &contours);
    assert!(
        !right_assembly.generation_blocked,
        "{:?}",
        right_assembly.diagnostics
    );
    let right_snap = build_live_snapshot(
        &right_doc,
        &inputs_for_doc(&right_doc, &right_cfg, &contours),
        &right_assembly,
    );

    let mut ev_left = PlacementEvaluator::from_snapshot(left_snap, &left_doc, &left_cfg)
        .with_mirror(Some(left_mirror))
        .with_mirror_snapshot(Some(right_snap));
    let mut draft = PlacementDraft::from_resolved(&left_cfg, &left_assembly);
    let mut moved_closure = left_assembly
        .suggested_mounts
        .first()
        .expect("gasket magnet suggested closure")
        .mount
        .clone();
    moved_closure.at = v(80.0, 35.0);
    let moved_item = PlacementItem::Mount {
        mount: moved_closure,
        collection: MountCollection::Closure,
    };
    draft.place(moved_item.clone());

    let eval = ev_left.evaluate_item(&draft, &moved_item);
    assert!(
        matches!(eval.mirrored, Some(PlacementGeometry::MagnetPocket(_))),
        "gasket magnet closure must take MagnetPocket geometry, got {:?}",
        eval.mirrored
    );
    assert!(
        eval.obstacles.iter().any(|o| !o.near
            && o.kind == PlacementObstacleKind::Battery
            && o.label == "Partner half · battery"),
        "expected partner battery overlap attribution on magnet closure, got {:?}",
        eval.obstacles
    );
}

fn compiled_closure_boss_span(assembly: &MechanicalAssembly, mount_id: &str) -> (f64, f64) {
    let bottom = assembly
        .case
        .bodies
        .iter()
        .find(|b| b.body.role == BodyRole::BottomCase)
        .expect("compiled bottom body");
    let boss_prefix = format!("boss:{mount_id}");
    bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::UnionCylinder {
                id, z_min, z_max, ..
            } if id == &boss_prefix || id.starts_with(&format!("{boss_prefix}:")) => {
                Some((*z_min, *z_max))
            }
            _ => None,
        })
        .expect("compiled Rigid closure boss op")
}

#[test]
fn combined_unauthored_closure_and_battery_edit_persists_deeper_boss_heights() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let board_contours = [BoardContours {
        board_id: "board".into(),
        contours: contours.clone(),
    }];
    let flush_cell = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    let deeper_pose = (v(80.0, 35.0), 0.0);

    // 1. Unauthored Rigid: moving closure + deeper battery together persists deeper boss height.
    let mut unauthored_cfg = rigid_configuration("board");
    unauthored_cfg.closure_mounts = None;
    unauthored_cfg.battery = Some(flush_cell.clone());
    let unauthored_doc = switch_under_doc(unauthored_cfg.clone());
    let unauthored_assembly = crate::mechanical::resolve(&unauthored_doc, &contours);
    let mut ev = PlacementEvaluator::new(
        &unauthored_doc,
        &inputs_for_doc(&unauthored_doc, &unauthored_cfg, &contours),
        &unauthored_assembly,
    );
    let base = PlacementDraft::from_resolved(&unauthored_cfg, &unauthored_assembly);
    let orig_closure = unauthored_assembly
        .suggested_mounts
        .first()
        .expect("suggested closure")
        .mount
        .clone();
    let orig_height = orig_closure.height.expect("suggested closure height");

    // Battery-only edit must NOT materialize SetClosureMounts even with a mounting-hole
    // template, and moving the battery back shallower shrinks compiled closure bosses back.
    let mut battery_only_draft = base.clone();
    assert!(battery_only_draft.set_battery_pose(deeper_pose.0, deeper_pose.1));
    let battery_only_floor = ev
        .candidate_floor_z(&battery_only_draft)
        .expect("battery-only candidate floor");
    let orig_floor = ev.accepted_floor_z().expect("original floor");
    assert!(battery_only_floor < orig_floor - 1.0);
    let battery_only_edits = battery_only_draft
        .commit_edits_with_floor(
            &base,
            &board_target(),
            Some(&mounting_hole_template()),
            Some(battery_only_floor),
        )
        .expect("battery-only edits");
    assert!(
        !battery_only_edits.iter().any(|e| matches!(
            e.change,
            MechanicalChange::Mount(MountChange::SetClosureMounts(_))
        )),
        "battery-only edit must not materialize SetClosureMounts: {battery_only_edits:?}"
    );
    let mut battery_only_doc = unauthored_doc.clone();
    for edit in &battery_only_edits {
        crate::mechanical::edit::apply(&mut battery_only_doc, &board_contours, edit)
            .expect("apply battery-only edit");
    }
    assert!(
        battery_only_doc
            .mechanical
            .as_ref()
            .unwrap()
            .closure_mounts
            .is_none(),
        "battery-only Apply with mounting-hole template must keep closure_mounts absent"
    );
    let deeper_resolved = crate::mechanical::resolve(&battery_only_doc, &contours);
    let (deeper_boss_from, deeper_boss_to) =
        compiled_closure_boss_span(&deeper_resolved, &orig_closure.id);
    assert_close(deeper_boss_from, battery_only_floor);
    assert_close(deeper_boss_to, unauthored_cfg.plate_to_pcb);

    let deeper_cfg = battery_only_doc.mechanical.clone().unwrap();
    let deeper_ev = PlacementEvaluator::new(
        &battery_only_doc,
        &inputs_for_doc(&battery_only_doc, &deeper_cfg, &contours),
        &deeper_resolved,
    );
    let deeper_base = PlacementDraft::from_resolved(&deeper_cfg, &deeper_resolved);
    let mut restore_draft = deeper_base.clone();
    assert!(restore_draft.set_battery_pose(flush_cell.at, flush_cell.angle_deg));
    let restore_edits = restore_draft
        .commit_edits_with_floor(
            &deeper_base,
            &board_target(),
            Some(&mounting_hole_template()),
            deeper_ev.candidate_floor_z(&restore_draft),
        )
        .expect("restore shallower battery edits");
    for edit in &restore_edits {
        crate::mechanical::edit::apply(&mut battery_only_doc, &board_contours, edit)
            .expect("apply shallow battery restore edit");
    }
    assert!(
        battery_only_doc
            .mechanical
            .as_ref()
            .unwrap()
            .closure_mounts
            .is_none(),
        "returning battery to shallow pose must still keep closure_mounts absent"
    );
    let restored_resolved = crate::mechanical::resolve(&battery_only_doc, &contours);
    let (restored_boss_from, restored_boss_to) =
        compiled_closure_boss_span(&restored_resolved, &orig_closure.id);
    assert_close(restored_boss_from, orig_floor);
    assert_close(restored_boss_to, unauthored_cfg.plate_to_pcb);

    // Combined closure + battery edit persists updated deeper height matching compiled joint.
    let mut combined_draft = base.clone();
    assert!(combined_draft.set_battery_pose(deeper_pose.0, deeper_pose.1));
    let mut moved_closure = orig_closure.clone();
    moved_closure.at = v(orig_closure.at.x + 1.0, orig_closure.at.y);
    let moved_item = PlacementItem::Mount {
        mount: moved_closure.clone(),
        collection: MountCollection::Closure,
    };
    combined_draft.place(moved_item.clone());
    let candidate_floor = ev
        .candidate_floor_z(&combined_draft)
        .expect("candidate floor");
    assert!(candidate_floor < ev.accepted_floor_z().unwrap() - 1.0);
    let combined_eval = ev.evaluate_item(&combined_draft, &moved_item);
    let Some(PlacementGeometry::ScrewBore(preview_bore)) = &combined_eval.geometry else {
        panic!("expected ScrewBore preview geometry");
    };
    let combined_edits = combined_draft
        .commit_edits_with_floor(
            &base,
            &board_target(),
            Some(&mounting_hole_template()),
            Some(candidate_floor),
        )
        .expect("combined edits");
    let mut next_doc = unauthored_doc.clone();
    for edit in &combined_edits {
        crate::mechanical::edit::apply(&mut next_doc, &board_contours, edit)
            .expect("apply combined edit");
    }
    let next_cfg = next_doc.mechanical.as_ref().unwrap();
    let persisted_closure = next_cfg
        .effective_closure_mounts()
        .expect("materialized closures")
        .into_iter()
        .find(|c| c.mount.id == moved_closure.id)
        .expect("persisted closure")
        .mount;
    assert!(
        persisted_closure.height.unwrap() > orig_height + 1.0,
        "persisted height must grow with deeper battery floor (orig={orig_height}, saved={:?})",
        persisted_closure.height
    );
    assert_close(
        persisted_closure.height.unwrap(),
        next_cfg.plate_to_pcb - candidate_floor,
    );
    let resolved_after = crate::mechanical::resolve(&next_doc, &contours);
    let (compiled_z_from, compiled_z_to) =
        compiled_closure_boss_span(&resolved_after, &moved_closure.id);
    assert_close(compiled_z_from, candidate_floor);
    assert_close(compiled_z_to, next_cfg.plate_to_pcb);
    assert_close(preview_bore.z_band.0, compiled_z_from);
    assert_close(preview_bore.z_band.1, compiled_z_to);

    // 2. Authored custom closure height is preserved across combined closure + battery move.
    let mut authored_cfg = unauthored_cfg;
    authored_cfg.closure_mounts = Some(vec![ClosureMount::new(
        ClosureMountKind::Screw,
        Mount {
            id: "c-custom".into(),
            at: v(15.0, 15.0),
            kind: MountKind::Boss,
            hole_diameter: 2.2,
            boss_diameter: Some(4.4),
            height: Some(3.0),
        },
    )]);
    let authored_doc = switch_under_doc(authored_cfg.clone());
    let authored_assembly = crate::mechanical::resolve(&authored_doc, &contours);
    let mut authored_ev = PlacementEvaluator::new(
        &authored_doc,
        &inputs_for_doc(&authored_doc, &authored_cfg, &contours),
        &authored_assembly,
    );
    let authored_base = PlacementDraft::from_resolved(&authored_cfg, &authored_assembly);
    let mut authored_draft = authored_base.clone();
    assert!(authored_draft.set_battery_pose(deeper_pose.0, deeper_pose.1));
    let mut moved_custom = authored_cfg.closure_mounts.as_ref().unwrap()[0]
        .mount
        .clone();
    moved_custom.at = v(16.0, 15.0);
    let moved_custom_item = PlacementItem::Mount {
        mount: moved_custom,
        collection: MountCollection::Closure,
    };
    authored_draft.place(moved_custom_item.clone());
    let authored_floor = authored_ev
        .candidate_floor_z(&authored_draft)
        .expect("authored floor");
    let authored_preview = authored_ev.evaluate_item(&authored_draft, &moved_custom_item);
    let Some(PlacementGeometry::ScrewBore(authored_bore)) = &authored_preview.geometry else {
        panic!("expected ScrewBore preview for authored mount");
    };
    let authored_edits = authored_draft
        .commit_edits_with_floor(
            &authored_base,
            &board_target(),
            Some(&mounting_hole_template()),
            Some(authored_floor),
        )
        .expect("authored combined edits");
    let mut authored_next = authored_doc.clone();
    for edit in &authored_edits {
        crate::mechanical::edit::apply(&mut authored_next, &board_contours, edit)
            .expect("apply authored edit");
    }
    let saved_custom = authored_next
        .mechanical
        .as_ref()
        .unwrap()
        .effective_closure_mounts()
        .unwrap()
        .into_iter()
        .next()
        .unwrap()
        .mount;
    assert_eq!(saved_custom.height, Some(3.0));
    let authored_resolved = crate::mechanical::resolve(&authored_next, &contours);
    let authored_bottom = authored_resolved
        .case
        .bodies
        .iter()
        .find(|b| b.body.role == BodyRole::BottomCase)
        .expect("compiled authored bottom body");
    let (authored_z_from, authored_z_to) = authored_bottom
        .body
        .ops
        .iter()
        .find_map(|op| match op {
            BodyOp::UnionCylinder {
                id, z_min, z_max, ..
            } if id == "boss:c-custom" || id.starts_with("boss:c-custom:") => {
                Some((*z_min, *z_max))
            }
            _ => None,
        })
        .expect("compiled authored custom boss op");
    assert_close(authored_z_from, authored_floor);
    assert_close(authored_z_to, authored_floor + 3.0);
    assert_close(authored_bore.z_band.0, authored_z_from);
    assert_close(authored_bore.z_band.1, authored_z_to);
}

#[test]
fn asymmetric_split_unauthored_linked_closure_matches_persisted_span_and_withholds_mismatch() {
    use crate::mechanical::inputs::effective_document;
    use boardstudio_model::model::{
        HardwareTransport, MechanicalConstructionOwnership, Operation, OutlineFeature,
        PhysicalBoardInstance, SharedEnclosureSpec,
    };

    let board_contours = [BoardContours {
        board_id: "board".into(),
        contours: vec![rectangle(-70.0, -35.0, 70.0, 35.0)],
    }];
    let left_shallow_cell = battery_cell(
        v(-40.0, 0.0),
        v(-26.0, 0.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    let mut left_deeper_cell = left_shallow_cell.clone();
    left_deeper_cell.at = v(15.0, 0.0);
    left_deeper_cell.cable_exit = v(29.0, 0.0);
    let mut right_shallow_cell = left_shallow_cell.clone();
    right_shallow_cell.at = v(40.0, 0.0);
    right_shallow_cell.cable_exit = v(54.0, 0.0);
    let mut right_deeper_cell = right_shallow_cell.clone();
    right_deeper_cell.size.z = 10.0;

    let left_target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    let right_target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };

    let split_pair_doc =
        |left_bat: MechanicalBattery, right_bat: MechanicalBattery, wall_thickness: f64| {
            let mut left_cfg = rigid_configuration("board");
            left_cfg.wall_thickness = wall_thickness;
            left_cfg.closure_mounts = None;
            left_cfg.battery = Some(left_bat);
            let mut right_cfg = left_cfg.clone();
            right_cfg.battery = Some(right_bat);

            let mut sw9 = switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
            sw9.pose.at = v(15.0, 0.0);
            let mut sw10 = switch_part("sw10", "sw-def", Some(json!({ "hotswap": false })));
            sw10.pose.at = v(15.0, 20.0);
            let mut doc = switch_document(
                vec![sw9, sw10],
                vec![generator_definition(
                    "sw-def",
                    "ceoloide/switch_mx",
                    json!({}),
                )],
            );
            doc.mechanical = Some(left_cfg.clone());
            doc.outline = vec![OutlineFeature::Rect {
                anchor_part_id: None,
                id: "outline-0".into(),
                center: v(0.0, 0.0),
                size: v(140.0, 70.0),
                radius: 0.0,
                rotation: None,
                operation: Operation::Add,
            }];
            doc.boards[0].outline_ids = vec!["outline-0".into()];

            let left_inst = PhysicalBoardInstance {
                id: "left".into(),
                name: "Left".into(),
                board_id: "board".into(),
                half: "left".into(),
                role: String::new(),
                flipped: false,
                controller_part_id: None,
                mechanical: Some(left_cfg.clone()),
                mechanical_disabled: false,
                construction_ownership: MechanicalConstructionOwnership::Pair,
                mechanical_identity_reservation: None,
            };
            let mut right_inst = left_inst.clone();
            right_inst.id = "right".into();
            right_inst.name = "Right".into();
            right_inst.half = "right".into();
            right_inst.flipped = true;
            right_inst.mechanical = Some(right_cfg);

            let mut hw = hardware(vec![left_inst, right_inst], HardwareTransport::None);
            hw.pairs.push(mirror_pair(
                "pair",
                ["left", "right"],
                pose(0.0, 0.0, 0.0),
                SharedEnclosureSpec::from_configuration(&left_cfg),
                vec![],
            ));
            doc.hardware = Some(hw);
            doc
        };

    let build_half_state = |doc: &ProjectDoc, target: &MechanicalTarget| {
        let (eff_doc, eff_contours) = effective_document(doc, target).expect("effective doc");
        let cfg = eff_doc.mechanical.clone().expect("effective cfg");
        let assembly = crate::mechanical::resolve(&eff_doc, &eff_contours);
        assert!(
            !assembly.generation_blocked,
            "{target:?} blocked: {:?}",
            assembly.diagnostics
        );
        let snap = build_live_snapshot(
            &eff_doc,
            &inputs_for_doc(&eff_doc, &cfg, &eff_contours),
            &assembly,
        );
        (eff_doc, cfg, assembly, snap)
    };

    // Sub-case A: Both halves start shallow; left moves battery deeper and moves an unauthored
    // closure while right stays shallow (active shared boss overshoots partner's plate).
    let doc_a = split_pair_doc(left_shallow_cell.clone(), right_shallow_cell.clone(), 2.0);
    let (eff_left_a, cfg_left_a, asm_left_a, snap_left_a) = build_half_state(&doc_a, &left_target);
    let (_, _, _, snap_right_a) = build_half_state(&doc_a, &right_target);
    let floor_right_a = snap_right_a.accepted_floor_z().expect("right floor");
    let left_mirror_a = MirrorPartner::for_instance(&doc_a, "left").expect("left mirror");

    let mut ev_left_a = PlacementEvaluator::from_snapshot(snap_left_a, &eff_left_a, &cfg_left_a)
        .with_mirror(Some(left_mirror_a))
        .with_mirror_snapshot(Some(snap_right_a));
    let base_a = PlacementDraft::from_resolved(&cfg_left_a, &asm_left_a);

    // 1. Battery-only move on an asymmetric split keeps closure_mounts: None on both halves
    // and emits NO partner-closure-height blocker on battery or untouched closures.
    let mut bat_only_a = base_a.clone();
    assert!(bat_only_a.set_battery_pose(left_deeper_cell.at, left_deeper_cell.angle_deg));
    let bat_eval = ev_left_a.evaluate_item(
        &bat_only_a,
        &bat_only_a.get(BATTERY_ITEM_ID).unwrap().item.clone(),
    );
    assert!(
        bat_eval.is_clear(),
        "battery eval: {:?}",
        bat_eval.obstacles
    );
    let orig_closure = asm_left_a
        .suggested_mounts
        .first()
        .expect("suggested closure")
        .mount
        .clone();
    let untouched_closure_eval = ev_left_a.evaluate_item(
        &bat_only_a,
        &bat_only_a.get(&orig_closure.id).unwrap().item.clone(),
    );
    assert!(
        untouched_closure_eval
            .obstacles
            .iter()
            .all(|o| o.blocker_id != "partner-closure-height"),
        "battery-only draft must not block untouched closures: {:?}",
        untouched_closure_eval.obstacles
    );
    let bat_only_edits = bat_only_a
        .commit_edits_with_floor(
            &base_a,
            &left_target,
            Some(&mounting_hole_template()),
            ev_left_a.candidate_floor_z(&bat_only_a),
        )
        .expect("battery-only edits");
    let mut doc_bat_only = doc_a.clone();
    for edit in &bat_only_edits {
        crate::mechanical::edit::apply(&mut doc_bat_only, &board_contours, edit)
            .expect("apply split battery-only edit");
    }
    for inst_id in ["left", "right"] {
        let inst = doc_bat_only
            .hardware
            .as_ref()
            .unwrap()
            .instances
            .iter()
            .find(|i| i.id == inst_id)
            .unwrap();
        assert!(
            inst.mechanical.as_ref().unwrap().closure_mounts.is_none(),
            "{inst_id} closure_mounts must remain None after battery-only Apply"
        );
    }

    // 2. Combined deeper battery + moved closure on left: partner preview uses persisted height,
    // emits blocking `partner-closure-height` obstacle, and matches post-Apply compiled spans.
    let mut combined_a = base_a.clone();
    assert!(combined_a.set_battery_pose(left_deeper_cell.at, left_deeper_cell.angle_deg));
    let mut moved_closure_a = orig_closure.clone();
    moved_closure_a.at = v(orig_closure.at.x + 1.0, orig_closure.at.y);
    let moved_item_a = PlacementItem::Mount {
        mount: moved_closure_a.clone(),
        collection: MountCollection::Closure,
    };
    combined_a.place(moved_item_a.clone());
    let floor_left_a = ev_left_a
        .candidate_floor_z(&combined_a)
        .expect("deeper candidate floor");
    assert!(floor_left_a < floor_right_a - 1.0);
    let eval_a = ev_left_a.evaluate_item(&combined_a, &moved_item_a);
    let (
        Some(PlacementGeometry::ScrewBore(bore_left_a)),
        Some(PlacementGeometry::ScrewBore(bore_right_a)),
    ) = (&eval_a.geometry, &eval_a.mirrored)
    else {
        panic!("expected left and mirrored ScrewBore geometry, got {eval_a:?}");
    };
    let shared_height_a = cfg_left_a.plate_to_pcb - floor_left_a;
    assert_close(bore_left_a.z_band.0, floor_left_a);
    assert_close(bore_left_a.z_band.1, cfg_left_a.plate_to_pcb);
    assert_close(bore_right_a.z_band.0, floor_right_a);
    assert_close(bore_right_a.z_band.1, floor_right_a + shared_height_a);
    assert!(!eval_a.is_clear());
    let overshoot_obs = eval_a
        .obstacles
        .iter()
        .find(|o| o.blocker_id == "partner-closure-height")
        .expect("expected partner-closure-height overshoot obstacle");
    assert!(!overshoot_obs.near && overshoot_obs.qualitative);
    assert!(
        overshoot_obs.label.contains("overshoots plate"),
        "{}",
        overshoot_obs.label
    );

    let edits_a = combined_a
        .commit_edits_with_floor(
            &base_a,
            &left_target,
            Some(&mounting_hole_template()),
            Some(floor_left_a),
        )
        .expect("combined edits");
    let mut doc_a_applied = doc_a.clone();
    for edit in &edits_a {
        crate::mechanical::edit::apply(&mut doc_a_applied, &board_contours, edit)
            .expect("apply combined edit on clone");
    }
    let (_, _, resolved_left_a, _) = build_half_state(&doc_a_applied, &left_target);
    let (_, _, resolved_right_a, _) = build_half_state(&doc_a_applied, &right_target);
    let compiled_left_a = compiled_closure_boss_span(&resolved_left_a, &moved_closure_a.id);
    let compiled_right_a = compiled_closure_boss_span(&resolved_right_a, &moved_closure_a.id);
    assert_close(bore_left_a.z_band.0, compiled_left_a.0);
    assert_close(bore_left_a.z_band.1, compiled_left_a.1);
    assert_close(bore_right_a.z_band.0, compiled_right_a.0);
    assert_close(bore_right_a.z_band.1, compiled_right_a.1);

    // Sub-case B: Reverse asymmetry — right starts deeper than left; moving closure on left
    // projects a shorter boss onto right (falls short of partner's plate) and blocks commit.
    let doc_b = split_pair_doc(left_shallow_cell.clone(), right_deeper_cell.clone(), 2.0);
    let (eff_left_b, cfg_left_b, asm_left_b, snap_left_b) = build_half_state(&doc_b, &left_target);
    let (_, _, _, snap_right_b) = build_half_state(&doc_b, &right_target);
    let floor_left_b = snap_left_b.accepted_floor_z().expect("left shallow floor");
    let floor_right_b = snap_right_b.accepted_floor_z().expect("right deeper floor");
    assert!(floor_right_b < floor_left_b - 1.0);
    let left_mirror_b = MirrorPartner::for_instance(&doc_b, "left").expect("left mirror B");
    let mut ev_left_b = PlacementEvaluator::from_snapshot(snap_left_b, &eff_left_b, &cfg_left_b)
        .with_mirror(Some(left_mirror_b))
        .with_mirror_snapshot(Some(snap_right_b));
    let mut draft_b = PlacementDraft::from_resolved(&cfg_left_b, &asm_left_b);
    let mut moved_closure_b = asm_left_b.suggested_mounts[0].mount.clone();
    moved_closure_b.at = v(moved_closure_b.at.x + 1.0, moved_closure_b.at.y);
    let moved_item_b = PlacementItem::Mount {
        mount: moved_closure_b,
        collection: MountCollection::Closure,
    };
    draft_b.place(moved_item_b.clone());
    let eval_b = ev_left_b.evaluate_item(&draft_b, &moved_item_b);
    let Some(PlacementGeometry::ScrewBore(bore_right_b)) = &eval_b.mirrored else {
        panic!("expected partner ScrewBore geometry, got {eval_b:?}");
    };
    let shared_height_b = cfg_left_b.plate_to_pcb - floor_left_b;
    assert_close(bore_right_b.z_band.0, floor_right_b);
    assert_close(bore_right_b.z_band.1, floor_right_b + shared_height_b);
    let short_obs = eval_b
        .obstacles
        .iter()
        .find(|o| o.blocker_id == "partner-closure-height")
        .expect("expected partner-closure-height shortfall obstacle");
    assert!(!short_obs.near && short_obs.qualitative);
    assert!(
        short_obs.label.contains("short of plate"),
        "{}",
        short_obs.label
    );

    // Sub-case C: Equal deeper floors on both halves — moving closure is clear and both halves'
    // post-Apply compiled closure bosses match preview spans identically.
    let mut left_equal_deeper = left_shallow_cell;
    left_equal_deeper.size.z = 10.0;
    let mut doc_c = split_pair_doc(left_equal_deeper, right_deeper_cell, 10.0);
    let (eff_left_c, cfg_left_c, asm_left_c, snap_left_c) = build_half_state(&doc_c, &left_target);
    let (_, _, _, snap_right_c) = build_half_state(&doc_c, &right_target);
    let left_mirror_c = MirrorPartner::for_instance(&doc_c, "left").expect("left mirror C");
    let mut ev_left_c = PlacementEvaluator::from_snapshot(snap_left_c, &eff_left_c, &cfg_left_c)
        .with_mirror(Some(left_mirror_c))
        .with_mirror_snapshot(Some(snap_right_c));
    let base_c = PlacementDraft::from_resolved(&cfg_left_c, &asm_left_c);
    let mut draft_c = base_c.clone();
    let mut moved_closure_c = asm_left_c.suggested_mounts[0].mount.clone();
    moved_closure_c.at = v(73.8, 0.0);
    let moved_item_c = PlacementItem::Mount {
        mount: moved_closure_c.clone(),
        collection: MountCollection::Closure,
    };
    draft_c.place(moved_item_c.clone());
    let floor_c = ev_left_c.candidate_floor_z(&draft_c).expect("equal floor");
    let eval_c = ev_left_c.evaluate_item(&draft_c, &moved_item_c);
    assert!(
        eval_c.is_clear(),
        "equal-floor linked closure move must be clear, got {:?}",
        eval_c.obstacles
    );
    let (
        Some(PlacementGeometry::ScrewBore(bore_left_c)),
        Some(PlacementGeometry::ScrewBore(bore_right_c)),
    ) = (&eval_c.geometry, &eval_c.mirrored)
    else {
        panic!("expected left and mirrored ScrewBore geometry");
    };
    let edits_c = draft_c
        .commit_edits_with_floor(
            &base_c,
            &left_target,
            Some(&mounting_hole_template()),
            Some(floor_c),
        )
        .expect("equal-floor edits");
    for edit in &edits_c {
        crate::mechanical::edit::apply(&mut doc_c, &board_contours, edit)
            .expect("apply equal-floor edit");
    }
    let (_, _, resolved_left_c, _) = build_half_state(&doc_c, &left_target);
    let (_, _, resolved_right_c, _) = build_half_state(&doc_c, &right_target);
    let compiled_left_c = compiled_closure_boss_span(&resolved_left_c, &moved_closure_c.id);
    let compiled_right_c = compiled_closure_boss_span(&resolved_right_c, &moved_closure_c.id);
    assert_close(bore_left_c.z_band.0, compiled_left_c.0);
    assert_close(bore_left_c.z_band.1, compiled_left_c.1);
    assert_close(bore_right_c.z_band.0, compiled_right_c.0);
    assert_close(bore_right_c.z_band.1, compiled_right_c.1);
    assert_close(compiled_right_c.1, cfg_left_c.plate_to_pcb);
}

#[test]
fn closure_boss_preview_matches_compiled_joints_across_architectures() {
    fn op_span_across_bodies(bodies: &[CaseIR], prefixes: &[&str]) -> Option<(f64, f64)> {
        let mut z_min = f64::INFINITY;
        let mut z_max = f64::NEG_INFINITY;
        let mut found = false;
        for body in bodies {
            for op in &body.body.ops {
                if let BodyOp::SubtractCylinder {
                    id,
                    z_min: lo,
                    z_max: hi,
                    ..
                } = op
                    && prefixes
                        .iter()
                        .any(|p| id == p || id.starts_with(&format!("{p}:")))
                {
                    z_min = z_min.min(*lo);
                    z_max = z_max.max(*hi);
                    found = true;
                }
            }
        }
        found.then_some((z_min, z_max))
    }

    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let flush_cell = battery_cell(
        v(30.0, 35.0),
        v(44.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    let under_sw9 = battery_cell(
        v(80.0, 35.0),
        v(94.0, 35.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );

    // 1. TwoPiece + TopMount (closure and TopMount suspension joints) after moving battery deeper.
    for (label, arch) in [
        (
            "two-piece",
            EnclosureArchitecture::TwoPiece {
                spec: crate::test_support::two_piece_spec(6.0, None, None),
            },
        ),
        (
            "top-mount",
            EnclosureArchitecture::TopMount {
                two_piece: crate::test_support::two_piece_spec(6.0, None, None),
            },
        ),
    ] {
        let mut flush_cfg = configuration("board");
        flush_cfg.architecture = arch.clone();
        flush_cfg.closure_mounts = None;
        flush_cfg.battery = Some(flush_cell.clone());
        let flush_doc = switch_under_doc(flush_cfg.clone());
        let flush_assembly = crate::mechanical::resolve(&flush_doc, &contours);
        let mut ev = PlacementEvaluator::new(
            &flush_doc,
            &inputs_for_doc(&flush_doc, &flush_cfg, &contours),
            &flush_assembly,
        );
        let mut draft = PlacementDraft::from_resolved(&flush_cfg, &flush_assembly);
        assert!(draft.set_battery_pose(under_sw9.at, under_sw9.angle_deg));

        let mut grew_cfg = flush_cfg;
        grew_cfg.battery = Some(under_sw9.clone());
        let grew_doc = switch_under_doc(grew_cfg);
        let grew_assembly = crate::mechanical::resolve(&grew_doc, &contours);
        assert!(
            !grew_assembly.generation_blocked,
            "{label}: {:?}",
            grew_assembly.diagnostics
        );

        let closure_item = draft
            .candidates
            .iter()
            .find(|c| {
                matches!(
                    c.item,
                    PlacementItem::Mount {
                        collection: MountCollection::Closure,
                        ..
                    }
                )
            })
            .map(|c| c.item.clone())
            .expect("closure item");
        let eval = ev.evaluate_item(&draft, &closure_item);
        let Some(PlacementGeometry::ScrewBore(bore)) = &eval.geometry else {
            panic!("{label}: expected closure ScrewBore");
        };
        let hole_id = format!("hole:{}", bore.mount_id);
        let seat_id = format!("seat:{}", bore.mount_id);
        let (op_min, op_max) = op_span_across_bodies(
            &grew_assembly.case.bodies,
            &[hole_id.as_str(), seat_id.as_str()],
        )
        .expect("compiled closure drill/seat ops");
        assert_close(bore.z_band.0, op_min);
        if matches!(arch, EnclosureArchitecture::TopMount { .. }) {
            assert_close(bore.z_band.1, op_max);

            let top_body = grew_assembly
                .case
                .bodies
                .iter()
                .find(|b| b.body.role == BodyRole::TopCase)
                .expect("top-case body");
            let (seat_id, seat_at, seat_min) = top_body
                .body
                .ops
                .iter()
                .find_map(|op| match op {
                    BodyOp::SubtractCylinder { id, at, z_min, .. }
                        if id.starts_with("seat:plate-mount-") =>
                    {
                        Some((id.trim_start_matches("seat:").to_owned(), *at, *z_min))
                    }
                    _ => None,
                })
                .expect("top-mount suspension seat op");
            let susp_item = PlacementItem::Mount {
                mount: mount(&seat_id, seat_at, 2.2, 4.4, None),
                collection: MountCollection::Suspension,
            };
            let susp_eval = ev.evaluate_item(&draft, &susp_item);
            let Some(PlacementGeometry::ScrewBore(susp_bore)) = &susp_eval.geometry else {
                panic!("{label}: expected suspension ScrewBore");
            };
            let (_, top_hi) =
                crate::mechanical::datums::body_z_span(top_body).expect("top-case z span");
            assert_close(susp_bore.z_band.0, seat_min);
            assert_close(susp_bore.z_band.1, top_hi);
        } else {
            let top_body = grew_assembly
                .case
                .bodies
                .iter()
                .find(|b| b.body.role == BodyRole::TopCase)
                .expect("two-piece top-case body");
            let (_, top_hi) = crate::mechanical::datums::body_z_span(top_body)
                .expect("two-piece top-case z span");
            assert_close(bore.z_band.1, top_hi);
        }
    }

    // 2. Sandwich architecture through-bolt span parity.
    let mut sandwich_layers = framed_sandwich_layers();
    sandwich_layers[1].thickness = 14.0;
    let mut sw_cfg = rigid_configuration("board");
    sw_cfg.architecture = EnclosureArchitecture::Sandwich {
        layers: sandwich_layers,
    };
    sw_cfg.closure_mounts = None;
    sw_cfg.battery = Some(flush_cell.clone());
    let sw_doc = switch_under_doc(sw_cfg.clone());
    let sw_assembly = crate::mechanical::resolve(&sw_doc, &contours);
    assert!(
        !sw_assembly.generation_blocked,
        "{:?}",
        sw_assembly.diagnostics
    );
    let mut sw_ev = PlacementEvaluator::new(
        &sw_doc,
        &inputs_for_doc(&sw_doc, &sw_cfg, &contours),
        &sw_assembly,
    );
    let sw_draft = PlacementDraft::from_resolved(&sw_cfg, &sw_assembly);
    let sw_closure = sw_draft
        .candidates
        .iter()
        .find(|c| {
            matches!(
                c.item,
                PlacementItem::Mount {
                    collection: MountCollection::Closure,
                    ..
                }
            )
        })
        .map(|c| c.item.clone())
        .expect("sandwich closure");
    let sw_eval = sw_ev.evaluate_item(&sw_draft, &sw_closure);
    let Some(PlacementGeometry::ScrewBore(sw_bore)) = &sw_eval.geometry else {
        panic!("expected sandwich ScrewBore");
    };
    let sw_hole = format!("hole:{}", sw_bore.mount_id);
    let (sw_min, sw_max) = op_span_across_bodies(&sw_assembly.case.bodies, &[sw_hole.as_str()])
        .expect("compiled SandwichThroughBolt ops");
    assert_close(sw_bore.z_band.0, sw_min);
    assert_close(sw_bore.z_band.1, sw_max);

    // 3. Gasket (Screws) architecture closure span parity.
    let mut gk_cfg = rigid_configuration("board");
    gk_cfg.architecture = EnclosureArchitecture::Gasket {
        style: GasketStyle::PoronStrip,
        carrier: GasketCarrier::Pcb,
        plate_mode: PlateMode::Plated,
        compression: boardstudio_model::model::GasketCompressionSpec::poron_default(),
        closure: CaseClosureSpec::default_screws(),
        tuning: Default::default(),
        pad: Default::default(),
        two_piece: None,
    };
    gk_cfg.closure_mounts = None;
    gk_cfg.battery = Some(flush_cell);
    let gk_doc = switch_under_doc(gk_cfg.clone());
    let gk_assembly = crate::mechanical::resolve(&gk_doc, &contours);
    assert!(
        !gk_assembly.generation_blocked,
        "{:?}",
        gk_assembly.diagnostics
    );
    let mut gk_ev = PlacementEvaluator::new(
        &gk_doc,
        &inputs_for_doc(&gk_doc, &gk_cfg, &contours),
        &gk_assembly,
    );
    let mut gk_draft = PlacementDraft::from_resolved(&gk_cfg, &gk_assembly);
    assert!(gk_draft.set_battery_pose(under_sw9.at, under_sw9.angle_deg));
    let mut gk_grew_cfg = gk_cfg;
    gk_grew_cfg.battery = Some(under_sw9);
    let gk_grew_doc = switch_under_doc(gk_grew_cfg);
    let gk_grew_assembly = crate::mechanical::resolve(&gk_grew_doc, &contours);
    assert!(
        !gk_grew_assembly.generation_blocked,
        "{:?}",
        gk_grew_assembly.diagnostics
    );
    let gk_closure = gk_draft
        .candidates
        .iter()
        .find(|c| {
            matches!(
                c.item,
                PlacementItem::Mount {
                    collection: MountCollection::Closure,
                    ..
                }
            )
        })
        .map(|c| c.item.clone())
        .expect("gasket closure");
    let gk_eval = gk_ev.evaluate_item(&gk_draft, &gk_closure);
    let Some(PlacementGeometry::ScrewBore(gk_bore)) = &gk_eval.geometry else {
        panic!("expected gasket ScrewBore");
    };
    let gk_bore_id = format!("bore:{}", gk_bore.mount_id);
    let (gk_min, gk_max) =
        op_span_across_bodies(&gk_grew_assembly.case.bodies, &[gk_bore_id.as_str()])
            .expect("compiled gasket ClosureScrew bore op");
    assert_close(gk_bore.z_band.0, gk_min);
    assert_close(gk_bore.z_band.1, gk_max);
}

fn split_pair_rigid_fixture(
    left_bat: MechanicalBattery,
    right_bat: MechanicalBattery,
    extra_left_mounts: Vec<Mount>,
    features: Vec<MechanicalFeature>,
) -> (ProjectDoc, Vec<BoardContours>) {
    use boardstudio_model::model::{
        HardwareTransport, MechanicalConstructionOwnership, Operation, OutlineFeature,
        PhysicalBoardInstance, SharedEnclosureSpec,
    };

    let board_contours = vec![BoardContours {
        board_id: "board".into(),
        contours: vec![rectangle(-70.0, -35.0, 70.0, 35.0)],
    }];
    let mut left_cfg = rigid_configuration("board");
    left_cfg.mounts = extra_left_mounts;
    left_cfg.closure_mounts = None;
    left_cfg.battery = Some(left_bat);
    let mut right_cfg = left_cfg.clone();
    right_cfg.mounts = Vec::new();
    right_cfg.battery = Some(right_bat);

    let mut sw9 = switch_part("sw9", "sw-def", Some(json!({ "hotswap": true })));
    sw9.pose.at = v(15.0, 0.0);
    let mut sw10 = switch_part("sw10", "sw-def", Some(json!({ "hotswap": false })));
    sw10.pose.at = v(15.0, 20.0);
    let mut doc = switch_document(
        vec![sw9, sw10],
        vec![generator_definition(
            "sw-def",
            "ceoloide/switch_mx",
            json!({}),
        )],
    );
    doc.mechanical = Some(left_cfg.clone());
    doc.outline = vec![OutlineFeature::Rect {
        anchor_part_id: None,
        id: "outline-0".into(),
        center: v(0.0, 0.0),
        size: v(140.0, 70.0),
        radius: 0.0,
        rotation: None,
        operation: Operation::Add,
    }];
    doc.boards[0].outline_ids = vec!["outline-0".into()];

    let left_inst = PhysicalBoardInstance {
        id: "left".into(),
        name: "Left".into(),
        board_id: "board".into(),
        half: "left".into(),
        role: String::new(),
        flipped: false,
        controller_part_id: None,
        mechanical: Some(left_cfg.clone()),
        mechanical_disabled: false,
        construction_ownership: MechanicalConstructionOwnership::Pair,
        mechanical_identity_reservation: None,
    };
    let mut right_inst = left_inst.clone();
    right_inst.id = "right".into();
    right_inst.name = "Right".into();
    right_inst.half = "right".into();
    right_inst.flipped = true;
    right_inst.mechanical = Some(right_cfg);

    let mut hw = hardware(vec![left_inst, right_inst], HardwareTransport::None);
    hw.pairs.push(mirror_pair(
        "pair",
        ["left", "right"],
        pose(0.0, 0.0, 0.0),
        SharedEnclosureSpec::from_configuration(&left_cfg),
        features,
    ));
    doc.hardware = Some(hw);
    features::validate(&doc).expect("valid split rigid fixture");
    (doc, board_contours)
}

#[test]
fn suspension_plus_deeper_battery_edit_does_not_initialize_unauthored_closures() {
    use crate::mechanical::inputs::effective_document;

    let shallow_left = battery_cell(
        v(-40.0, 0.0),
        v(-26.0, 0.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    let mut deeper_left = shallow_left.clone();
    deeper_left.at = v(15.0, 0.0);
    deeper_left.cable_exit = v(29.0, 0.0);
    let mut shallow_right = shallow_left.clone();
    shallow_right.at = v(40.0, 0.0);
    shallow_right.cable_exit = v(54.0, 0.0);

    let linked_susp = Mount {
        id: "m-susp".into(),
        at: v(-35.0, -20.0),
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.4),
        height: None,
    };
    let left_target = MechanicalTarget::Instance {
        instance_id: "left".into(),
    };
    let right_target = MechanicalTarget::Instance {
        instance_id: "right".into(),
    };
    let feature = MechanicalFeature {
        id: "pair-susp".into(),
        kind: MechanicalFeatureKind::Mount,
        author: "left".into(),
        value: MechanicalFeatureValue::Mount {
            mount: linked_susp.clone(),
        },
        members: vec![
            MechanicalFeatureMember {
                instance_id: "left".into(),
                feature_id: "m-susp".into(),
                state: MechanicalFeatureState::Linked,
            },
            MechanicalFeatureMember {
                instance_id: "right".into(),
                feature_id: "m-susp".into(),
                state: MechanicalFeatureState::Linked,
            },
        ],
    };

    let (mut doc, board_contours) =
        split_pair_rigid_fixture(shallow_left, shallow_right, vec![], vec![feature]);
    let (eff_left, eff_contours) = effective_document(&doc, &left_target).expect("left effective");
    let cfg_left = eff_left.mechanical.clone().unwrap();
    let asm_left = crate::mechanical::resolve(&eff_left, &eff_contours);
    let ev = PlacementEvaluator::new(
        &eff_left,
        &inputs_for_doc(&eff_left, &cfg_left, &eff_contours),
        &asm_left,
    );
    let orig_closure_id = asm_left.suggested_mounts[0].mount.id.clone();

    // Combined suspension move + deeper battery emits SetSuspensionMounts before Battery.
    let base = PlacementDraft::from_resolved(&cfg_left, &asm_left);
    let mut draft = base.clone();
    let mut moved_susp = linked_susp;
    moved_susp.at = v(-35.0, -18.0);
    draft.place(PlacementItem::Mount {
        mount: moved_susp,
        collection: MountCollection::Suspension,
    });
    assert!(draft.set_battery_pose(deeper_left.at, deeper_left.angle_deg));
    let edits = draft
        .commit_edits_with_floor(
            &base,
            &left_target,
            Some(&mounting_hole_template()),
            ev.candidate_floor_z(&draft),
        )
        .expect("suspension + deeper battery edits");
    assert!(!edits.iter().any(|e| matches!(
        e.change,
        MechanicalChange::Mount(MountChange::SetClosureMounts(_))
    )));
    for edit in &edits {
        crate::mechanical::edit::apply(&mut doc, &board_contours, edit)
            .expect("apply suspension + deeper battery edit");
    }

    let hw = doc.hardware.as_ref().unwrap();
    for inst in &hw.instances {
        assert!(
            inst.mechanical.as_ref().unwrap().closure_mounts.is_none(),
            "{}: SetSuspensionMounts + Battery must keep closure_mounts absent",
            inst.id
        );
    }
    assert!(
        !hw.pairs[0]
            .features
            .iter()
            .any(|f| f.kind == MechanicalFeatureKind::ClosureMount),
        "pair must not materialize unauthored closures"
    );

    let (left_after, lc) = effective_document(&doc, &left_target).unwrap();
    let (right_after, rc) = effective_document(&doc, &right_target).unwrap();
    let left_resolved = crate::mechanical::resolve(&left_after, &lc);
    let right_resolved = crate::mechanical::resolve(&right_after, &rc);
    let left_span = compiled_closure_boss_span(&left_resolved, &orig_closure_id);
    let right_span = compiled_closure_boss_span(&right_resolved, &orig_closure_id);
    assert!(left_span.0 < right_span.0 - 1.0);
    assert_close(left_span.1, cfg_left.plate_to_pcb);
    assert_close(right_span.1, cfg_left.plate_to_pcb);
}

#[test]
fn reordered_unauthored_closures_after_pin_and_regenerate_do_not_materialize() {
    let mut cfg = rigid_configuration("board");
    cfg.closure_mounts = None;
    let doc = switch_under_doc(cfg.clone());
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let assembly = crate::mechanical::resolve(&doc, &contours);
    assert!(assembly.suggested_mounts.len() >= 2);
    let base = PlacementDraft::from_resolved(&cfg, &assembly);
    let ev = PlacementEvaluator::new(&doc, &inputs_for_doc(&doc, &cfg, &contours), &assembly);

    let mut draft = base.clone();
    let second_id = assembly.suggested_mounts[1].mount.id.clone();
    assert!(draft.set_pinned(&second_id, true));
    let suggestions: Vec<PlacementItem> = base
        .candidates
        .iter()
        .filter(|c| {
            matches!(
                c.item,
                PlacementItem::Mount {
                    collection: MountCollection::Closure,
                    ..
                }
            )
        })
        .map(|c| c.item.clone())
        .collect();
    let regenerated = draft.regenerate_unpinned(&ev, suggestions);
    assert_eq!(regenerated.candidates[0].item.id(), second_id);
    assert!(!regenerated.will_materialize_unauthored_closures(&base));
    let edits = regenerated
        .commit_edits_with_floor(
            &base,
            &board_target(),
            Some(&mounting_hole_template()),
            ev.candidate_floor_z(&regenerated),
        )
        .expect("reordered closures commit edits");
    assert!(
        edits.is_empty(),
        "reordering identical unauthored closures must not emit SetClosureMounts: {edits:?}"
    );
}

#[test]
fn loaded_partner_snapshot_without_floor_datum_blocks_linked_edits() {
    let shallow_left = battery_cell(
        v(-40.0, 0.0),
        v(-26.0, 0.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    let mut shallow_right = shallow_left.clone();
    shallow_right.at = v(40.0, 0.0);
    shallow_right.cable_exit = v(54.0, 0.0);
    let linked_susp = Mount {
        id: "m-susp".into(),
        at: v(-35.0, -20.0),
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.4),
        height: None,
    };
    let feature = MechanicalFeature {
        id: "pair-susp".into(),
        kind: MechanicalFeatureKind::Mount,
        author: "left".into(),
        value: MechanicalFeatureValue::Mount {
            mount: linked_susp.clone(),
        },
        members: vec![
            MechanicalFeatureMember {
                instance_id: "left".into(),
                feature_id: "m-susp".into(),
                state: MechanicalFeatureState::Linked,
            },
            MechanicalFeatureMember {
                instance_id: "right".into(),
                feature_id: "m-susp".into(),
                state: MechanicalFeatureState::Linked,
            },
        ],
    };
    let (doc, _) = split_pair_rigid_fixture(shallow_left, shallow_right, vec![], vec![feature]);
    let (eff_left, contours) = crate::mechanical::inputs::effective_document(
        &doc,
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .unwrap();
    let cfg_left = eff_left.mechanical.clone().unwrap();
    let asm_left = crate::mechanical::resolve(&eff_left, &contours);
    let snap_left = build_live_snapshot(
        &eff_left,
        &inputs_for_doc(&eff_left, &cfg_left, &contours),
        &asm_left,
    );

    let (eff_right, rc) = crate::mechanical::inputs::effective_document(
        &doc,
        &MechanicalTarget::Instance {
            instance_id: "right".into(),
        },
    )
    .unwrap();
    let cfg_right = eff_right.mechanical.clone().unwrap();
    let asm_right = crate::mechanical::resolve(&eff_right, &rc);
    let mut incomplete_partner = build_live_snapshot(
        &eff_right,
        &inputs_for_doc(&eff_right, &cfg_right, &rc),
        &asm_right,
    );
    incomplete_partner.battery_fit_context = None;
    assert_eq!(incomplete_partner.accepted_floor_z(), None);

    let mirror = MirrorPartner::for_instance(&doc, "left").expect("left mirror");
    let mut ev = PlacementEvaluator::from_snapshot(snap_left, &eff_left, &cfg_left)
        .with_mirror(Some(mirror))
        .with_mirror_snapshot(Some(incomplete_partner));
    assert!(ev.partner_validation_error().is_some());

    // Linked suspension mount must block and omit mirrored fallback geometry.
    let base = PlacementDraft::from_resolved(&cfg_left, &asm_left);
    let eval_susp = ev.evaluate_item(
        &base,
        &PlacementItem::Mount {
            mount: linked_susp,
            collection: MountCollection::Suspension,
        },
    );
    assert!(eval_susp.mirrored.is_none());
    assert!(
        eval_susp
            .obstacles
            .iter()
            .any(|o| !o.near && o.qualitative && o.blocker_id == "partner-clearance-unavailable")
    );

    // Materialized unauthored closure must likewise block instead of skipping mismatch check.
    let mut closure_draft = base.clone();
    let mut moved_closure = asm_left.suggested_mounts[0].mount.clone();
    moved_closure.at.x += 1.0;
    let closure_item = PlacementItem::Mount {
        mount: moved_closure,
        collection: MountCollection::Closure,
    };
    closure_draft.place(closure_item.clone());
    let eval_closure = ev.evaluate_item(&closure_draft, &closure_item);
    assert!(eval_closure.mirrored.is_none());
    assert!(
        eval_closure
            .obstacles
            .iter()
            .any(|o| !o.near && o.qualitative && o.blocker_id == "partner-clearance-unavailable")
    );
}

#[test]
fn existing_member_local_mount_without_pair_record_stays_unmirrored() {
    let shallow_left = battery_cell(
        v(-40.0, 0.0),
        v(-26.0, 0.0),
        Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        0.0,
        false,
        false,
    );
    let mut shallow_right = shallow_left.clone();
    shallow_right.at = v(40.0, 0.0);
    shallow_right.cable_exit = v(54.0, 0.0);
    let local_mount = Mount {
        id: "m-local".into(),
        at: v(-40.0, 0.0), // Mirroring onto (40, 0) would hit partner battery.
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.4),
        height: None,
    };
    let (doc, _) = split_pair_rigid_fixture(
        shallow_left,
        shallow_right,
        vec![local_mount.clone()],
        vec![],
    );
    let mirror = MirrorPartner::for_instance(&doc, "left").expect("left mirror");
    assert!(
        mirror
            .local_only_features
            .contains(&(MechanicalFeatureKind::Mount, "m-local".into()))
    );
    let item = PlacementItem::Mount {
        mount: local_mount,
        collection: MountCollection::Suspension,
    };
    assert!(mirror.project_for_partner(&item).is_none());

    let (eff_left, contours) = crate::mechanical::inputs::effective_document(
        &doc,
        &MechanicalTarget::Instance {
            instance_id: "left".into(),
        },
    )
    .unwrap();
    let cfg_left = eff_left.mechanical.clone().unwrap();
    let asm_left = crate::mechanical::resolve(&eff_left, &contours);
    let snap_left = build_live_snapshot(
        &eff_left,
        &inputs_for_doc(&eff_left, &cfg_left, &contours),
        &asm_left,
    );
    let mut ev = PlacementEvaluator::from_snapshot(snap_left, &eff_left, &cfg_left)
        .with_mirror(Some(mirror))
        .with_mirror_snapshot_result(Err("partner unavailable".into()));
    let draft = PlacementDraft::from_resolved(&cfg_left, &asm_left);
    let eval = ev.evaluate_item(&draft, &item);
    assert!(eval.mirrored.is_none());
    assert!(
        eval.obstacles
            .iter()
            .all(|o| o.blocker_id != "partner-clearance-unavailable"),
        "ordinary member-local mount must not be blocked by unavailable partner clearance: {:?}",
        eval.obstacles
    );
}

fn valid_pair_hardware(
    left_cfg: &MechanicalConfiguration,
    right_cfg: &MechanicalConfiguration,
    mapping: boardstudio_model::model::Pose2,
    features: Vec<MechanicalFeature>,
) -> HardwareConfiguration {
    use boardstudio_model::model::{
        HardwareTransport, MechanicalConstructionOwnership, PhysicalBoardInstance,
        SharedEnclosureSpec,
    };

    let left = PhysicalBoardInstance {
        id: "left".into(),
        name: "Left".into(),
        board_id: left_cfg.board_id.clone(),
        half: "left".into(),
        role: String::new(),
        flipped: false,
        controller_part_id: None,
        mechanical: Some(left_cfg.clone()),
        mechanical_disabled: false,
        construction_ownership: MechanicalConstructionOwnership::Pair,
        mechanical_identity_reservation: None,
    };
    let right = PhysicalBoardInstance {
        id: "right".into(),
        name: "Right".into(),
        board_id: right_cfg.board_id.clone(),
        half: "right".into(),
        role: String::new(),
        flipped: true,
        controller_part_id: None,
        mechanical: Some(right_cfg.clone()),
        mechanical_disabled: false,
        construction_ownership: MechanicalConstructionOwnership::Pair,
        mechanical_identity_reservation: None,
    };
    let mut hw = hardware(vec![left, right], HardwareTransport::None);
    hw.pairs.push(mirror_pair(
        "pair",
        ["left", "right"],
        mapping,
        SharedEnclosureSpec::from_configuration(left_cfg),
        features,
    ));
    hw
}

#[test]
fn materialized_item_ids_tracks_pinned_rails_and_only_pinned_discrete_magnets() {
    // 1. Discrete magnets with closure_mounts: None -> pinning only m0 materializes only m0.
    let (mut mag_doc, mag_contours) = crate::test_support::rectangle_gasket_fixture();
    mag_doc.mechanical.as_mut().unwrap().architecture = gasket_with(CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 4,
    });
    let mag_cfg = mag_doc.mechanical.clone().unwrap();
    let mag_asm = crate::mechanical::resolve(&mag_doc, &mag_contours);
    assert!(mag_asm.suggested_mounts.len() >= 2);
    let mag_base = PlacementDraft::from_resolved(&mag_cfg, &mag_asm);
    let m0_id = mag_asm.suggested_mounts[0].mount.id.clone();

    let mut pin_one = mag_base.clone();
    assert!(pin_one.set_pinned(&m0_id, true));
    assert_eq!(
        pin_one.materialized_item_ids(&mag_base),
        vec![m0_id.clone()]
    );

    let mut move_one = mag_base.clone();
    let mut moved_m0 = mag_asm.suggested_mounts[0].mount.clone();
    moved_m0.at.x += 0.5;
    move_one.place(PlacementItem::Mount {
        mount: moved_m0,
        collection: MountCollection::Closure,
    });
    assert!(
        move_one.materialized_item_ids(&mag_base).is_empty(),
        "moving one magnet must not mark unpinned magnets materialized: {:?}",
        move_one.materialized_item_ids(&mag_base)
    );

    // 2. Already-authored closure_mounts: Some([m0]) -> pinning generated m1 materializes only m1.
    let mut authored_doc = mag_doc.clone();
    authored_doc.mechanical.as_mut().unwrap().closure_mounts =
        Some(vec![mag_asm.suggested_mounts[0].clone()]);
    let authored_cfg = authored_doc.mechanical.clone().unwrap();
    let authored_asm = crate::mechanical::resolve(&authored_doc, &mag_contours);
    let authored_base = PlacementDraft::from_accepted(&authored_cfg, &authored_asm);
    let m1_id = authored_base
        .candidates
        .iter()
        .find_map(|c| match &c.item {
            PlacementItem::Mount {
                mount,
                collection: MountCollection::Closure,
            } if !c.pinned && mount.id != m0_id => Some(mount.id.clone()),
            _ => None,
        })
        .expect("unpinned generated magnet m1");
    let mut pin_second = authored_base.clone();
    assert!(pin_second.set_pinned(&m1_id, true));
    assert_eq!(
        pin_second.materialized_item_ids(&authored_base),
        vec![m1_id]
    );

    // 3. Magnetic rails -> pinning generated rail r0 marks r0 materialized; unpinning does not.
    let (mut rail_doc, rail_contours) = crate::test_support::rectangle_gasket_fixture();
    rail_doc.mechanical.as_mut().unwrap().architecture =
        gasket_with(CaseClosureSpec::default_magnetic_rails());
    let rail_cfg = rail_doc.mechanical.clone().unwrap();
    let rail_asm = crate::mechanical::resolve(&rail_doc, &rail_contours);
    assert!(!rail_asm.magnetic_rails.is_empty());
    let rail_base = PlacementDraft::from_accepted(&rail_cfg, &rail_asm);
    let r0_id = rail_base
        .candidates
        .iter()
        .find_map(|c| match &c.item {
            PlacementItem::MagneticRail { rail } if !c.pinned => Some(rail.id.clone()),
            _ => None,
        })
        .expect("unpinned generated magnetic rail");
    let mut pin_rail = rail_base.clone();
    assert!(pin_rail.set_pinned(&r0_id, true));
    assert_eq!(
        pin_rail.materialized_item_ids(&rail_base),
        vec![r0_id.clone()]
    );

    let mut unpin_rail = pin_rail.clone();
    assert!(unpin_rail.set_pinned(&r0_id, false));
    assert!(unpin_rail.materialized_item_ids(&pin_rail).is_empty());
}

#[test]
fn sync_closure_metadata_from_refreshes_stale_unauthored_and_height_policy_after_regenerate() {
    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut old_cfg = rigid_configuration("board");
    old_cfg.plate_to_pcb = 3.5;
    old_cfg.closure_mounts = None;
    let old_doc = switch_under_doc(old_cfg.clone());
    let old_asm = crate::mechanical::resolve(&old_doc, &contours);
    let old_draft = PlacementDraft::from_accepted(&old_cfg, &old_asm);

    // Raise plate_to_pcb to 5.0 -> regenerate + sync_closure_metadata_from must adopt new boss top_z.
    let mut new_cfg = old_cfg.clone();
    new_cfg.plate_to_pcb = 5.0;
    let new_doc = switch_under_doc(new_cfg.clone());
    let new_asm = crate::mechanical::resolve(&new_doc, &contours);
    let new_ev = PlacementEvaluator::new(
        &new_doc,
        &inputs_for_doc(&new_doc, &new_cfg, &contours),
        &new_asm,
    );
    let new_base = PlacementDraft::from_accepted(&new_cfg, &new_asm);
    let new_suggestions: Vec<PlacementItem> = new_asm
        .suggested_mounts
        .iter()
        .map(|c| PlacementItem::Mount {
            mount: c.mount.clone(),
            collection: MountCollection::Closure,
        })
        .collect();

    let mut regenerated = old_draft.regenerate_unpinned(&new_ev, new_suggestions);
    regenerated.adopt_generated_closures(&new_cfg.architecture, new_asm.suggested_mounts.clone());
    regenerated.sync_closure_metadata_from(&new_base);
    let drop_id = new_asm.suggested_mounts[0].mount.id.clone();
    assert!(regenerated.remove(&drop_id));
    let new_floor_z = new_ev
        .candidate_floor_z(&regenerated)
        .expect("new candidate floor_z");
    let edits = regenerated
        .commit_edits_with_floor(
            &new_base,
            &board_target(),
            Some(&mounting_hole_template()),
            Some(new_floor_z),
        )
        .expect("regenerated edits");
    let closure_mounts = edits
        .iter()
        .find_map(|edit| match &edit.change {
            MechanicalChange::Mount(MountChange::SetClosureMounts(mounts)) => Some(mounts),
            _ => None,
        })
        .expect("SetClosureMounts after removal");
    for closure in closure_mounts {
        assert_close(closure.mount.height.unwrap(), 5.0 - new_floor_z);
    }

    // Authored baseline (closure_mounts: Some(...)) must clear closures_were_unauthored.
    let mut authored_cfg = new_cfg.clone();
    authored_cfg.closure_mounts = Some(new_asm.suggested_mounts.clone());
    let authored_doc = switch_under_doc(authored_cfg.clone());
    let authored_asm = crate::mechanical::resolve(&authored_doc, &contours);
    let authored_base = PlacementDraft::from_accepted(&authored_cfg, &authored_asm);
    let mut synced_authored = old_draft.regenerate_unpinned(&new_ev, []);
    synced_authored.sync_closure_metadata_from(&authored_base);
    assert!(!synced_authored.will_materialize_unauthored_closures(&authored_base));

    // Magnets baseline must enable track_closure_pins so pinning one magnet emits only pinned + SetClosurePins.
    let (mut mag_doc, mag_contours) = crate::test_support::rectangle_gasket_fixture();
    mag_doc.mechanical.as_mut().unwrap().architecture = gasket_with(CaseClosureSpec::Magnets {
        diameter_mm: 3.0,
        depth_mm: 2.1,
        step_height_mm: 3.0,
        radial_clearance_mm: 0.2,
        min_per_half: 4,
    });
    let mag_cfg = mag_doc.mechanical.clone().unwrap();
    let mag_asm = crate::mechanical::resolve(&mag_doc, &mag_contours);
    let mag_ev = PlacementEvaluator::new(
        &mag_doc,
        &inputs_for_doc(&mag_doc, &mag_cfg, &mag_contours),
        &mag_asm,
    );
    let mag_base = PlacementDraft::from_accepted(&mag_cfg, &mag_asm);
    let mag_suggestions: Vec<PlacementItem> = mag_asm
        .suggested_mounts
        .iter()
        .map(|c| PlacementItem::Mount {
            mount: c.mount.clone(),
            collection: MountCollection::Closure,
        })
        .collect();
    let mut mag_regen = old_draft.regenerate_unpinned(&mag_ev, mag_suggestions);
    mag_regen.adopt_generated_closures(&mag_cfg.architecture, mag_asm.suggested_mounts.clone());
    mag_regen.sync_closure_metadata_from(&mag_base);
    let mag_id = mag_asm.suggested_mounts[0].mount.id.clone();
    assert!(mag_regen.set_pinned(&mag_id, true));
    let mag_edits = mag_regen
        .commit_edits(&mag_base, &board_target(), Some(&mounting_hole_template()))
        .expect("magnet edits after regenerate");
    assert!(mag_edits.iter().any(|edit| matches!(
        &edit.change,
        MechanicalChange::Mount(MountChange::SetClosureMounts(mounts))
            if mounts.len() == 1 && mounts[0].mount.id == mag_id
    )));
    assert!(mag_edits.iter().any(|edit| matches!(
        &edit.change,
        MechanicalChange::Mount(MountChange::SetClosurePins(pins)) if pins == &vec![mag_id.clone()]
    )));
}

#[test]
fn live_battery_evaluator_unmasks_multi_hits_and_preserves_micro_height_deficit() {
    use crate::test_support::{battery, definition, part_full};
    use boardstudio_model::model::KicadSource;

    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut base_doc = switch_document(vec![], vec![]);
    let mut cfg = rigid_configuration("board");
    let mut cell = battery();
    cell.at = Vec2 { x: 50.0, y: 35.0 };
    cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };
    cfg.battery = Some(cell.clone());
    base_doc.mechanical = Some(cfg.clone());

    let baseline_h = crate::mechanical::resolve(&base_doc, &contours)
        .enclosure_height_mm
        .unwrap();
    let micro_limit = baseline_h - 0.000002;
    let mut cap_cfg = cfg.clone();
    cap_cfg.exterior_profile.max_height_mm = Some(micro_limit);
    let mut cap_doc = base_doc.clone();
    cap_doc.mechanical = Some(cap_cfg.clone());
    let cap_asm = crate::mechanical::resolve(&cap_doc, &contours);
    let mut cap_ev = PlacementEvaluator::new(
        &cap_doc,
        &inputs_for_doc(&cap_doc, &cap_cfg, &contours),
        &cap_asm,
    );
    let cap_draft = PlacementDraft::from_resolved(&cap_cfg, &cap_asm);
    let cap_eval = cap_ev.evaluate_item(
        &cap_draft,
        &PlacementItem::Battery {
            battery: cell.clone(),
        },
    );
    let max_h_obs = cap_eval
        .obstacles
        .iter()
        .find(|o| o.blocker_id == "max-height")
        .expect("max-height obstacle");
    assert!(
        max_h_obs.deficit_mm > 0.0 && max_h_obs.deficit_mm < 1e-5,
        "deficit must remain uninflated near 2e-6 mm: {}",
        max_h_obs.deficit_mm
    );
    assert!(
        max_h_obs.qualitative && max_h_obs.label.contains("+0.000002 mm"),
        "expected qualitative 6-decimal micro-excess label: {:?}",
        max_h_obs
    );
    assert!(
        max_h_obs.label.contains(&format!("{micro_limit:.6}")),
        "expected 6-decimal limit label: {}",
        max_h_obs.label
    );

    // Multi-hit Stabilizer + ComponentBody both surface without masking.
    let mut stab_def = definition("stab-2u", "custom", None);
    stab_def.kind = PartKind::Passive;
    stab_def.kicad_source = Some(KicadSource {
        format_version: 2,
        source: "(footprint \"STAB_MX_2u\")".into(),
    });
    stab_def.courtyard = rectangle(-4.0, -4.0, 4.0, 4.0).points;
    let mut enc_def = definition("enc", "custom", None);
    enc_def.kind = PartKind::Encoder;
    enc_def.courtyard = rectangle(-3.0, -3.0, 3.0, 3.0).points;
    enc_def.mechanical_profile = Some(MechanicalPartProfile {
        clearance_volumes: Some(vec![CaseOpening {
            points: rectangle(-3.0, -3.0, 3.0, 3.0).points,
            z: -2.5,
            height: 0.9,
        }]),
        ..crate::test_support::profile("enc")
    });
    let mut multi_doc = switch_document(
        vec![
            part_full("STAB1", "stab-2u", "STAB1", 45.0, 35.0, 0.0, Side::Front),
            part_full("ENC1", "enc", "ENC1", 55.0, 35.0, 0.0, Side::Back),
        ],
        vec![stab_def, enc_def],
    );
    multi_doc.mechanical = Some(cfg.clone());
    let multi_asm = crate::mechanical::resolve(&multi_doc, &contours);
    let mut multi_ev = PlacementEvaluator::new(
        &multi_doc,
        &inputs_for_doc(&multi_doc, &cfg, &contours),
        &multi_asm,
    );
    let multi_draft = PlacementDraft::from_resolved(&cfg, &multi_asm);
    let multi_eval =
        multi_ev.evaluate_item(&multi_draft, &PlacementItem::Battery { battery: cell });
    assert!(
        multi_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id == "STAB1")
            && multi_eval
                .obstacles
                .iter()
                .any(|o| !o.near && o.blocker_id == "ENC1"),
        "expected both STAB1 and ENC1 unmasked: {:?}",
        multi_eval.obstacles
    );
}

#[test]
fn live_battery_evaluator_enforces_battery_named_opening_and_dedups_anonymous_ports() {
    use crate::test_support::{battery, definition, part_full};

    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut cell = battery();
    cell.at = Vec2 { x: 50.0, y: 35.0 };
    cell.cable_exit = Vec2 { x: 65.0, y: 35.0 };

    // 1. Authored opening named "battery" still blocks battery drag as PortOpening.
    let opening = MechanicalOpening {
        id: "battery".into(),
        vertices: rectangle(45.0, 30.0, 55.0, 40.0)
            .points
            .into_iter()
            .enumerate()
            .map(|(i, point)| MechanicalOpeningVertex {
                id: format!("v{i}"),
                point,
            })
            .collect(),
        z: -4.0,
        height: 2.5,
        next_vertex_identity: 4,
    };
    let mut cfg = rigid_configuration("board");
    cfg.battery = Some(cell.clone());
    cfg.openings = Some(vec![opening]);
    let mut doc = switch_document(vec![], vec![]);
    doc.mechanical = Some(cfg.clone());
    let asm = crate::mechanical::resolve(&doc, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs_for_doc(&doc, &cfg, &contours), &asm);
    let draft = PlacementDraft::from_resolved(&cfg, &asm);
    let eval = ev.evaluate_item(
        &draft,
        &PlacementItem::Battery {
            battery: cell.clone(),
        },
    );
    assert!(!eval.is_clear());
    assert!(
        eval.obstacles.iter().any(|o| {
            !o.near && o.kind == PlacementObstacleKind::PortOpening && o.blocker_id == "battery"
        }),
        "expected battery-named opening conflict, got {:?}",
        eval.obstacles
    );

    // 2. Anonymous profile opening overlaps battery once under normalized "port" blocker_id.
    let mut anon_def = definition("anon-port", "connector", None);
    anon_def.mechanical_profile = Some(MechanicalPartProfile {
        openings: Some(vec![CaseOpening {
            points: rectangle(-4.0, -4.0, 4.0, 4.0).points,
            z: 0.0,
            height: 2.5,
        }]),
        ..crate::test_support::profile("anon-port")
    });
    let mut anon_cfg = rigid_configuration("board");
    anon_cfg.battery = Some(cell.clone());
    let mut anon_doc = switch_document(
        vec![part_full(
            "J_ANON",
            "anon-port",
            "J_ANON",
            50.0,
            35.0,
            0.0,
            Side::Back,
        )],
        vec![anon_def],
    );
    anon_doc.mechanical = Some(anon_cfg.clone());
    let anon_asm = crate::mechanical::resolve(&anon_doc, &contours);
    let mut anon_ev = PlacementEvaluator::new(
        &anon_doc,
        &inputs_for_doc(&anon_doc, &anon_cfg, &contours),
        &anon_asm,
    );
    let anon_draft = PlacementDraft::from_resolved(&anon_cfg, &anon_asm);
    let anon_eval = anon_ev.evaluate_item(&anon_draft, &PlacementItem::Battery { battery: cell });
    let port_hits: Vec<_> = anon_eval
        .obstacles
        .iter()
        .filter(|o| !o.near && o.kind == PlacementObstacleKind::PortOpening)
        .collect();
    assert_eq!(
        port_hits.len(),
        1,
        "expected exactly one hard anonymous PortOpening blocker, got {:?}",
        anon_eval.obstacles
    );
    assert_eq!(port_hits[0].blocker_id, "port");
}

#[test]
fn find_best_battery_placement_validates_against_draft_peers_and_respects_locked_constraints() {
    use crate::mechanical::battery_search::{BatteryReferencePose, BatterySearchOptions};
    use crate::test_support::battery;

    let contours = vec![rectangle(0.0, 0.0, 140.0, 90.0)];
    let mut cfg = rigid_configuration("board");
    cfg.exterior_profile.typing_angle_deg = 8.0;
    let mut front_bat = battery();
    front_bat.size = Vec3 {
        x: 32.0,
        y: 20.0,
        z: 6.0,
    };
    front_bat.at = Vec2 { x: 70.0, y: 18.0 };
    front_bat.cable_exit = Vec2 { x: 88.0, y: 18.0 };
    front_bat.recess_in_wedge = true;
    cfg.battery = Some(front_bat.clone());
    // Add an initial suspension mount at the far bottom-left corner so draft mounts exist.
    cfg.mounts = vec![mount("sus-1", Vec2 { x: 10.0, y: 10.0 }, 2.2, 4.0, None)];

    let doc = switch_document(
        vec![part_at("sw-rear-1", "mx", 110.0, 72.0)],
        vec![generator_definition("mx", "ceoloide/switch_mx", json!({}))],
    );
    let mut doc = doc;
    doc.mechanical = Some(cfg.clone());
    let asm = crate::mechanical::resolve(&doc, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs_for_doc(&doc, &cfg, &contours), &asm);
    let mut draft = PlacementDraft::from_resolved(&cfg, &asm);

    let options = BatterySearchOptions {
        size: front_bat.size,
        cable_width: front_bat.cable_width,
        reference_pose: Some(BatteryReferencePose {
            at: front_bat.at,
            angle_deg: 0.0,
            cable_exit: front_bat.cable_exit,
        }),
        allowed_angles_deg: Some(vec![0.0]),
        locked_local_exit: Some(Vec2 { x: 18.0, y: 0.0 }),
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        search_margin_mm: cfg.clearance,
        preset: None,
        allow_dimension_swap: false,
    };
    let clean = ev.find_best_battery_placement(&draft, &options, None);
    let top_spot = clean.best.expect("finds rear wedge spot").battery;
    assert!(
        top_spot.at.y > 45.0,
        "moved toward deep wedge: {:?}",
        top_spot.at
    );
    assert_eq!(top_spot.size.x, 32.0, "dimension swap disallowed");
    assert_eq!(top_spot.angle_deg, 0.0);
    assert!((top_spot.cable_exit.x - (top_spot.at.x + 18.0)).abs() < 1e-6);

    // Move a draft suspension mount onto the winning spot so the mount itself is clear
    // (not pre-blocked) while blocking finalist #1; full-draft validation must promote #2.
    assert!(
        ev.evaluate_item(&draft, &suspension("sus-1", top_spot.at))
            .is_clear()
    );
    draft.place(suspension("sus-1", top_spot.at));
    let baseline_blocked: BTreeSet<String> = ev
        .evaluate_draft(&draft)
        .into_iter()
        .filter(|e| e.item_id != BATTERY_ITEM_ID && !e.is_clear())
        .map(|e| e.item_id)
        .collect();
    let shifted = ev.find_best_battery_placement(&draft, &options, None);
    let alt = shifted
        .best
        .expect("promotes clear finalist avoiding draft mount")
        .battery;
    assert!(
        (alt.at.x - top_spot.at.x).hypot(alt.at.y - top_spot.at.y) >= 1.5,
        "must avoid moved draft mount: alt={:?}, blocked={:?}",
        alt.at,
        top_spot.at
    );
    let mut check_draft = draft.clone();
    check_draft.place(PlacementItem::Battery { battery: alt });
    let evals = ev.evaluate_draft(&check_draft);
    assert!(
        evals
            .iter()
            .find(|e| e.item_id == BATTERY_ITEM_ID)
            .is_some_and(PlacementEvaluation::is_clear),
        "battery must be clear: {:?}",
        evals
    );
    assert!(
        evals.iter().all(|e| e.item_id == BATTERY_ITEM_ID
            || e.is_clear()
            || baseline_blocked.contains(&e.item_id)),
        "no previously clear peer may become blocked: {:?}",
        evals
    );
}

#[test]
fn battery_height_map_matches_exact_evaluate_item_across_holes_unknowns_and_draft_mounts() {
    use crate::mechanical::battery_height_map::{
        HeightMapResolution, HeightMapSampleKind, classify_fit,
    };
    use crate::test_support::{battery, definition, part_full};

    let mut hole = rectangle(42.0, 22.0, 58.0, 38.0);
    hole.hole = true;
    let contours = vec![rectangle(0.0, 0.0, 120.0, 65.0), hole];

    let mut cfg = rigid_configuration("board");
    cfg.exterior_profile.typing_angle_deg = 6.0;
    cfg.exterior_profile.max_height_mm = Some(21.0);
    cfg.mounts = vec![mount(
        "retired-mnt",
        Vec2 { x: 24.0, y: 20.0 },
        2.2,
        4.0,
        None,
    )];
    let mut cell = battery();
    cell.at = Vec2 { x: 80.0, y: 45.0 };
    cell.cable_exit = Vec2 { x: 97.0, y: 45.0 };
    cfg.battery = Some(cell.clone());

    let mut unk_def = definition("unk", "custom", None);
    unk_def.courtyard = rectangle(-5.0, -5.0, 5.0, 5.0).points;
    let mut doc = switch_document(
        vec![part_full(
            "unk-part",
            "unk",
            "U1",
            96.0,
            30.0,
            0.0,
            Side::Back,
        )],
        vec![unk_def],
    );
    doc.mechanical = Some(cfg.clone());
    let asm = crate::mechanical::resolve(&doc, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs_for_doc(&doc, &cfg, &contours), &asm);
    let mut draft = PlacementDraft::from_resolved(&cfg, &asm);
    // Remove retired mount from draft so its old snapshot keepout must NOT block cells, and add a new draft mount.
    draft.remove("retired-mnt");
    draft.place(suspension("draft-mnt", Vec2 { x: 25.0, y: 45.0 }));

    let mut job = ev
        .start_battery_height_map(&draft, HeightMapResolution::Standard)
        .expect("height map job starts");
    while ev.step_battery_height_map(&draft, &mut job, 16) {}
    assert!(job.is_complete());

    let cells = job.cells();
    assert!(!cells.is_empty());
    assert!(
        !cells.iter().any(|c| c.center.x > 42.0
            && c.center.x < 58.0
            && c.center.y > 22.0
            && c.center.y < 38.0),
        "interior hole must emit zero interpolated cells"
    );
    assert!(
        cells
            .iter()
            .any(|c| matches!(c.kind, HeightMapSampleKind::Unknown { .. })),
        "missing-geometry custom part must yield Unknown cells"
    );

    let accepted = job.accepted_height_mm();
    for cell_sample in &cells {
        let cand = job.battery_at(cell_sample.center);
        let mut exact_draft = draft.clone();
        exact_draft.place(PlacementItem::Battery {
            battery: cand.clone(),
        });
        let exact_eval = ev.evaluate_item(&exact_draft, &PlacementItem::Battery { battery: cand });
        let exact_fit = exact_eval.battery_fit.as_ref().expect("fit present");
        let has_extra_blocker = exact_eval
            .obstacles
            .iter()
            .any(|o| !o.near && o.blocker_id != "max-height");
        assert_eq!(
            cell_sample.kind,
            classify_fit(exact_fit, has_extra_blocker, accepted),
            "height map sample at {:?} drifted from exact evaluate_item: obstacles={:?}",
            cell_sample.center,
            exact_eval.obstacles
        );
    }
}

#[test]
fn find_best_battery_placement_continues_past_draft_peer_blocked_finalists() {
    use crate::mechanical::battery_search::{BatteryReferencePose, BatterySearchOptions};
    use crate::test_support::{battery, rectangle_gasket_fixture};

    let (mut doc, contours) = rectangle_gasket_fixture();
    let (lo, hi) = crate::geometry2d::contour_bounds(&contours);
    let cx = 0.5 * (lo.x + hi.x);
    let front_y = lo.y + 18.0;
    let rear_band_y = hi.y - 18.0;

    let mut cell = battery();
    cell.size = Vec3 {
        x: 24.0,
        y: 12.0,
        z: 6.0,
    };
    cell.at = Vec2 { x: cx, y: front_y };
    cell.cable_exit = Vec2 {
        x: cx + 15.0,
        y: front_y,
    };
    cell.recess_in_wedge = true;
    {
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.exterior_profile.typing_angle_deg = 8.0;
        cfg.battery = Some(cell.clone());
    }
    let cfg = doc.mechanical.clone().unwrap();
    let asm = crate::mechanical::resolve(&doc, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs_for_doc(&doc, &cfg, &contours), &asm);
    let mut draft = PlacementDraft::from_resolved(&cfg, &asm);

    // Move multiple draft gasket supports into the deep rear band overlapping the battery Z range.
    // `search_best_battery_placement` only sees snapshot keepouts (not draft supports), so Round 1
    // finalists land in the deep band, fail full-draft validation, and continuation rounds recover
    // a clear front spot.
    let mut support_template = draft
        .supports()
        .next()
        .cloned()
        .expect("gasket fixture produces default supports");
    support_template.z = -10.0;
    support_template.thickness = 8.4;
    support_template.width = 16.0;
    support_template.length = 22.0;
    for idx in 0..5 {
        let mut s = support_template.clone();
        s.id = format!("rear-draft-support-{idx}");
        s.pair_id = None;
        s.at = Vec2 {
            x: lo.x + 16.0 + idx as f64 * ((hi.x - lo.x - 32.0) / 4.0),
            y: rear_band_y,
        };
        s.tangent = v(1.0, 0.0);
        s.normal = v(0.0, 1.0);
        draft.place(PlacementItem::GasketSupport { support: s });
    }

    let options = BatterySearchOptions {
        size: cell.size,
        cable_width: cell.cable_width,
        reference_pose: Some(BatteryReferencePose {
            at: cell.at,
            angle_deg: 0.0,
            cable_exit: cell.cable_exit,
        }),
        allowed_angles_deg: Some(vec![0.0]),
        locked_local_exit: Some(Vec2 { x: 15.0, y: 0.0 }),
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        search_margin_mm: cfg.clearance,
        preset: None,
        allow_dimension_swap: false,
    };
    let outcome = ev.find_best_battery_placement(&draft, &options, None);
    let best = outcome.best.expect(
        "bounded continuation must discover clear placement after Round 1 draft-peer rejections",
    );
    let mut check_draft = draft.clone();
    check_draft.place(PlacementItem::Battery {
        battery: best.battery.clone(),
    });
    let evals = ev.evaluate_draft(&check_draft);
    assert!(
        evals
            .iter()
            .find(|e| e.item_id == BATTERY_ITEM_ID)
            .is_some_and(PlacementEvaluation::is_clear),
        "recovered battery placement must clear draft gasket supports: evals={evals:?}"
    );
}

#[test]
fn find_best_battery_placement_uses_fine_grid_fallback_when_all_coarse_finalists_fail_draft_peers()
{
    use crate::mechanical::battery_search::{BatteryReferencePose, BatterySearchOptions};
    use crate::test_support::{battery, definition, part_full};

    // 53 x 61 mm board keeps X inset = 6.5 so every 4 mm coarse and 1 mm refined X sample is
    // .5-aligned while 1.25 mm fine-grid lands on x = 27.75 and y = 50.8077.
    let contours = vec![rectangle(0.0, 0.0, 53.0, 61.0)];
    let (mut doc, _) = rectangle_gasket_fixture();
    doc.outline = vec![OutlineFeature::Rect {
        id: "board-outline".into(),
        center: Vec2 { x: 26.5, y: 30.5 },
        size: Vec2 { x: 53.0, y: 61.0 },
        radius: 0.0,
        operation: Operation::Add,
        rotation: None,
        anchor_part_id: None,
    }];
    let mut north_def = definition("north-conn", "connector", None);
    north_def.kind = PartKind::Connector;
    north_def.courtyard = rectangle(-27.0, -1.75, 27.0, 1.75).points;
    north_def.mechanical_profile = Some(MechanicalPartProfile {
        clearance_volumes: Some(vec![CaseOpening {
            points: rectangle(-27.0, -1.75, 27.0, 1.75).points,
            z: -6.6,
            height: 5.0,
        }]),
        ..crate::test_support::profile("north-conn")
    });
    doc.definitions.push(north_def);
    doc.parts.push(part_full(
        "north-blocker",
        "north-conn",
        "J_N",
        26.5,
        59.25,
        0.0,
        Side::Back,
    ));
    doc.boards[0].part_ids.push("north-blocker".into());

    let mut cell = battery();
    cell.size = Vec3 {
        x: 24.0,
        y: 12.0,
        z: 6.0,
    };
    cell.cable_width = Some(2.0);
    cell.at = Vec2 { x: 26.5, y: 50.5 };
    cell.cable_exit = cell.at;
    cell.recess_in_wedge = true;
    {
        let cfg = doc.mechanical.as_mut().unwrap();
        cfg.exterior_profile.typing_angle_deg = 8.0;
        cfg.clearance = 0.5;
        cfg.mounts.clear();
        cfg.battery = Some(cell.clone());
    }
    let cfg = doc.mechanical.clone().unwrap();
    let asm = crate::mechanical::resolve(&doc, &contours);
    let mut ev = PlacementEvaluator::new(&doc, &inputs_for_doc(&doc, &cfg, &contours), &asm);
    let mut draft = PlacementDraft::from_resolved(&cfg, &asm);

    let mut tmpl = draft
        .supports()
        .next()
        .cloned()
        .expect("gasket fixture produces default supports");
    tmpl.z = -10.0;
    tmpl.thickness = 8.4;
    tmpl.tangent = Vec2 { x: 1.0, y: 0.0 };
    tmpl.normal = Vec2 { x: 0.0, y: 1.0 };
    tmpl.at = Vec2 { x: 0.0, y: 0.0 };
    let pad_inner = match ev.geometry(&PlacementItem::GasketSupport {
        support: tmpl.clone(),
    }) {
        Some(PlacementGeometry::GasketSolid(solid)) => solid
            .footprint
            .iter()
            .map(|p| p.y)
            .fold(f64::INFINITY, f64::min),
        _ => panic!("expected gasket solid geometry for support probe"),
    };
    let make_bar = |id: &str, x0: f64, y0: f64, x1: f64, y1: f64| {
        let mut s = tmpl.clone();
        s.id = id.into();
        s.pair_id = None;
        s.at = Vec2 {
            x: 0.5 * (x0 + x1),
            y: y0 - pad_inner,
        };
        s.length = x1 - x0;
        s.width = y1 - y0;
        PlacementItem::GasketSupport { support: s }
    };
    // Remove default perimeter supports so we control exact channel geometry around (27.75, 50.81):
    let existing_ids: Vec<String> = draft.supports().map(|s| s.id.clone()).collect();
    for id in existing_ids {
        draft.remove(&id);
    }
    // North Protected snapshot connector blocks cy >= 51.0 (57.5 - 6.5) on base snapshot; draft bars
    // block every .5-aligned x <= 27.5 (west = 15.10 > 27.5 - 12.5) and x >= 28.5 (east = 40.50 < 28.5 + 12.5)
    // plus every y <= 50.5 (south = 44.15 > 50.5 - 6.5), leaving only the 1.25 mm fine pocket near (27.75, 50.81).
    draft.place(make_bar("west", 0.0, 0.0, 15.10, 61.0));
    draft.place(make_bar("south", 0.0, 0.0, 53.0, 44.15));
    draft.place(make_bar("east", 40.50, 0.0, 53.0, 61.0));

    let options = BatterySearchOptions {
        size: cell.size,
        cable_width: cell.cable_width,
        reference_pose: Some(BatteryReferencePose {
            at: cell.at,
            angle_deg: 0.0,
            cable_exit: cell.cable_exit,
        }),
        allowed_angles_deg: Some(vec![0.0]),
        locked_local_exit: Some(Vec2 { x: 0.0, y: 0.0 }),
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        search_margin_mm: cfg.clearance,
        preset: None,
        allow_dimension_swap: false,
    };

    // Confirm starting coarse point (26.5, 50.5) is base-clear yet draft-blocked against `west`,
    // and verify the off-coarse pocket (27.75, 50.80769) is clear in the full draft.
    assert!(
        ev.evaluate_item(
            &draft,
            &PlacementItem::Battery {
                battery: cell.clone()
            }
        )
        .obstacles
        .iter()
        .any(|o| !o.near)
    );
    let mut fine_probe = cell.clone();
    fine_probe.at = Vec2 {
        x: 27.75,
        y: 6.5 + 36.0 * (48.0 / 39.0),
    };
    fine_probe.cable_exit = fine_probe.at;
    let probe_eval = ev.evaluate_item(
        &draft,
        &PlacementItem::Battery {
            battery: fine_probe,
        },
    );
    assert!(
        probe_eval.is_clear(),
        "fine-grid pocket must clear full draft: obstacles={:?}",
        probe_eval.obstacles
    );

    let outcome = ev.find_best_battery_placement(&draft, &options, None);
    let best = outcome.best.unwrap_or_else(|| {
        panic!(
            "fine-grid continuation must discover the off-coarse (27.75, 50.81) pocket: stats={:?}, ranked_len={}",
            outcome.stats,
            outcome.finalists.len()
        )
    });
    assert!(
        best.battery.at.x > 27.55 && best.battery.at.x < 27.95,
        "expected fine-grid x inside (27.55, 27.95), got {:?}",
        best.battery.at
    );
    assert!(
        best.battery.at.y > 50.60 && best.battery.at.y < 51.05,
        "expected fine-grid y inside (50.60, 51.05), got {:?}",
        best.battery.at
    );
    let mut check_draft = draft.clone();
    check_draft.place(PlacementItem::Battery {
        battery: best.battery.clone(),
    });
    let evals = ev.evaluate_draft(&check_draft);
    assert!(
        evals
            .iter()
            .find(|e| e.item_id == BATTERY_ITEM_ID)
            .is_some_and(PlacementEvaluation::is_clear),
        "fine-grid winner must clear full draft: evals={evals:?}"
    );
}

#[test]
fn mount_moved_into_cnc_pocket_annulus_blocks_local_and_mirrored_partner() {
    use crate::mechanical::profiles::default_layer_process;
    use boardstudio_model::model::{ManufacturingProcessProfile, PlateMethod};

    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let cnc_cfg_with = |bat_at: Vec2, cable_exit: Vec2, mount: Mount| {
        let mut cfg = rigid_configuration("board");
        cfg.exterior_profile.typing_angle_deg = 0.0;
        cfg.method = PlateMethod::Cnc;
        cfg.bottom_thickness = 3.0;
        cfg.clearance = 0.3;
        let mut proc = default_layer_process("bottom", PlateMethod::Cnc, 3.0);
        proc.profile = Some(ManufacturingProcessProfile::JlcCncMetal);
        proc.material = ManufacturingProcessProfile::JlcCncMetal.material_options()[0].into();
        cfg.part_processes = Some(vec![proc]);
        cfg.mounts = vec![mount];
        cfg.closure_mounts = None;
        cfg.battery = Some(MechanicalBattery {
            at: bat_at,
            cable_exit,
            size: Vec3 {
                x: 20.0,
                y: 12.0,
                z: 6.0,
            },
            cable_width: Some(2.0),
            angle_deg: 0.0,
            recess_in_wedge: false,
            follow_underside: false,
            recess_in_floor: true,
            preset: None,
            placement: BatteryPlacement::Manual,
        });
        cfg
    };

    // 1. Local half: move ONLY mount into CNC annulus (inner edge 41.5: outside 41.3 keepout, inside 41.7213 pocket).
    let local_mount = Mount {
        id: "m_local".into(),
        at: v(20.0, 50.0),
        kind: MountKind::Boss,
        hole_diameter: 2.0,
        boss_diameter: Some(4.4),
        height: Some(2.0),
    };
    let local_cfg = cnc_cfg_with(v(50.0, 35.0), v(62.0, 35.0), local_mount.clone());
    let mut local_doc = switch_document(vec![], vec![]);
    local_doc.mechanical = Some(local_cfg.clone());
    let local_asm = crate::mechanical::resolve(&local_doc, &contours);
    assert!(!local_asm.generation_blocked, "{:?}", local_asm.diagnostics);
    let local_snap = build_live_snapshot(
        &local_doc,
        &inputs_for_doc(&local_doc, &local_cfg, &contours),
        &local_asm,
    );
    let mut ev = PlacementEvaluator::from_snapshot(local_snap, &local_doc, &local_cfg);
    let mut draft = PlacementDraft::from_resolved(&local_cfg, &local_asm);
    let hit_item = PlacementItem::Mount {
        mount: Mount {
            at: v(50.0, 43.7),
            ..local_mount.clone()
        },
        collection: MountCollection::Suspension,
    };
    draft.place(hit_item.clone());
    let hit_eval = ev.evaluate_item(&draft, &hit_item);
    assert!(
        hit_eval.obstacles.iter().any(|o| !o.near
            && o.kind == PlacementObstacleKind::Battery
            && o.blocker_id == BATTERY_ITEM_ID
            && o.label == "battery pocket"),
        "expected hard CNC pocket obstacle on mount moved into annulus, got {:?}",
        hit_eval.obstacles
    );

    let clear_item = PlacementItem::Mount {
        mount: Mount {
            at: v(50.0, 44.1),
            ..local_mount
        },
        collection: MountCollection::Suspension,
    };
    draft.place(clear_item.clone());
    let clear_eval = ev.evaluate_item(&draft, &clear_item);
    assert!(
        clear_eval.is_clear(),
        "mount outside CNC pocket must clear: {:?}",
        clear_eval.obstacles
    );

    // 2. Mirrored split partner: move left mount so mirrored partner enters right half's CNC pocket annulus.
    let m_shared_mount = Mount {
        id: "m_shared".into(),
        at: v(20.0, 50.0),
        kind: MountKind::Boss,
        hole_diameter: 2.0,
        boss_diameter: Some(4.4),
        height: Some(2.0),
    };
    let mut left_cfg = rigid_configuration("board");
    left_cfg.mounts = vec![m_shared_mount.clone()];
    left_cfg.closure_mounts = None;
    left_cfg.battery = None;
    let mut left_doc = switch_document(vec![], vec![]);
    left_doc.mechanical = Some(left_cfg.clone());
    let left_asm = crate::mechanical::resolve(&left_doc, &contours);
    assert!(!left_asm.generation_blocked, "{:?}", left_asm.diagnostics);
    let left_snap = build_live_snapshot(
        &left_doc,
        &inputs_for_doc(&left_doc, &left_cfg, &contours),
        &left_asm,
    );

    let right_mount = Mount {
        at: v(130.0, 50.0),
        ..m_shared_mount.clone()
    };
    let right_cfg = cnc_cfg_with(v(50.0, 35.0), v(62.0, 35.0), right_mount);
    let mut right_doc = switch_document(vec![], vec![]);
    right_doc.mechanical = Some(right_cfg.clone());
    let right_asm = crate::mechanical::resolve(&right_doc, &contours);
    assert!(!right_asm.generation_blocked, "{:?}", right_asm.diagnostics);
    let right_snap = build_live_snapshot(
        &right_doc,
        &inputs_for_doc(&right_doc, &right_cfg, &contours),
        &right_asm,
    );

    let mut pair_doc = empty_document();
    let mut pair_left_cfg = left_cfg.clone();
    pair_left_cfg.mounts.clear();
    let mut pair_right_cfg = right_cfg.clone();
    pair_right_cfg.mounts.clear();
    let shared_feature = MechanicalFeature {
        id: "pair-m-shared".into(),
        kind: MechanicalFeatureKind::Mount,
        author: "left".into(),
        value: MechanicalFeatureValue::Mount {
            mount: m_shared_mount.clone(),
        },
        members: vec![
            MechanicalFeatureMember {
                instance_id: "left".into(),
                feature_id: "m_shared".into(),
                state: MechanicalFeatureState::Linked,
            },
            MechanicalFeatureMember {
                instance_id: "right".into(),
                feature_id: "m_shared".into(),
                state: MechanicalFeatureState::Linked,
            },
        ],
    };
    pair_doc.hardware = Some(valid_pair_hardware(
        &pair_left_cfg,
        &pair_right_cfg,
        pose(150.0, 0.0, 0.0),
        vec![shared_feature],
    ));
    features::validate(&pair_doc).expect("valid split CNC pair fixture");
    let left_mirror = MirrorPartner::for_instance(&pair_doc, "left").expect("left mirror");

    let mut ev_pair = PlacementEvaluator::from_snapshot(left_snap, &left_doc, &left_cfg)
        .with_mirror(Some(left_mirror))
        .with_mirror_snapshot(Some(right_snap));
    let mut pair_draft = PlacementDraft::from_resolved(&left_cfg, &left_asm);
    // Moving left mount to (100, 43.7) projects across x -> 150 - x to right (50, 43.7),
    // inside right's CNC pocket annulus.
    let pair_hit = PlacementItem::Mount {
        mount: Mount {
            at: v(100.0, 43.7),
            ..m_shared_mount.clone()
        },
        collection: MountCollection::Suspension,
    };
    pair_draft.place(pair_hit.clone());
    let pair_hit_eval = ev_pair.evaluate_item(&pair_draft, &pair_hit);
    assert!(
        pair_hit_eval.obstacles.iter().any(|o| !o.near
            && o.kind == PlacementObstacleKind::Battery
            && o.blocker_id == BATTERY_ITEM_ID
            && o.label == "Partner half · battery pocket"),
        "expected mirrored partner CNC pocket block, got {:?}",
        pair_hit_eval.obstacles
    );

    let pair_clear = PlacementItem::Mount {
        mount: Mount {
            at: v(100.0, 44.1),
            ..m_shared_mount
        },
        collection: MountCollection::Suspension,
    };
    pair_draft.place(pair_clear.clone());
    let pair_clear_eval = ev_pair.evaluate_item(&pair_draft, &pair_clear);
    assert!(
        pair_clear_eval.is_clear(),
        "{:?}",
        pair_clear_eval.obstacles
    );
}

// Wave 3G: mirror-built snapshots carry the structural split on both halves
// (flush rigid control: structural equals exterior), and wall checks run on
// the structural skeleton through the mirrored evaluator wiring.
#[test]
fn mirrored_snapshots_carry_the_structural_split_on_both_halves() {
    use crate::mechanical::{DragTarget, evaluate_drag};
    use boardstudio_model::mechanical::change::MountCollection;

    let contours = vec![rectangle(0.0, 0.0, 140.0, 70.0)];
    let mut left_cfg = rigid_configuration("board");
    left_cfg.battery = Some(battery_cell(
        v(25.0, 35.0),
        v(35.0, 35.0),
        Vec3 {
            x: 14.0,
            y: 10.0,
            z: 2.0,
        },
        0.0,
        false,
        false,
    ));
    let left_doc = switch_under_doc(left_cfg.clone());
    let left_assembly = crate::mechanical::resolve(&left_doc, &contours);
    let left_snap = build_live_snapshot(
        &left_doc,
        &inputs_for_doc(&left_doc, &left_cfg, &contours),
        &left_assembly,
    );
    let right_cfg = left_cfg.clone();
    let right_doc = switch_under_doc(right_cfg.clone());
    let right_assembly = crate::mechanical::resolve(&right_doc, &contours);
    let right_snap = build_live_snapshot(
        &right_doc,
        &inputs_for_doc(&right_doc, &right_cfg, &contours),
        &right_assembly,
    );
    for snap in [&left_snap, &right_snap] {
        assert!(!snap.structural.is_empty());
        assert_eq!(snap.structural, snap.outer);
    }
    // The partner snapshot evaluates structural wall deficits directly: the
    // boss edge touches the wall, below the required setback.
    let wall_mount = Mount {
        id: "m_wall".into(),
        at: v(0.0, 10.0),
        kind: MountKind::Boss,
        hole_diameter: 2.2,
        boss_diameter: Some(4.4),
        height: None,
    };
    let hits = evaluate_drag(
        &right_snap,
        &DragTarget::Mount {
            mount: wall_mount.clone(),
            collection: MountCollection::Suspension,
        },
    );
    assert!(
        hits.iter().any(|h| h.blocker_id == "case-wall"),
        "partner wall margin missing: {hits:?}"
    );
    // And through the mirrored evaluator wiring on the left half.
    let mut doc = empty_document();
    doc.hardware = Some(valid_pair_hardware(
        &left_cfg,
        &right_cfg,
        pose(150.0, 0.0, 0.0),
        Vec::new(),
    ));
    let left_mirror = MirrorPartner::for_instance(&doc, "left").expect("left mirror");
    let mut ev_left = PlacementEvaluator::from_snapshot(left_snap, &left_doc, &left_cfg)
        .with_mirror(Some(left_mirror))
        .with_mirror_snapshot(Some(right_snap));
    let mut draft = PlacementDraft::from_resolved(&left_cfg, &left_assembly);
    let item = PlacementItem::Mount {
        mount: wall_mount,
        collection: MountCollection::Suspension,
    };
    draft.place(item.clone());
    let eval = ev_left.evaluate_item(&draft, &item);
    assert!(
        eval.obstacles
            .iter()
            .any(|o| o.blocker_id == "case-wall" && o.kind == PlacementObstacleKind::CaseWall),
        "{:?}",
        eval.obstacles
    );
}
