use super::*;
use boardstudio_core_mechanical::mechanical::MarkerPose;
use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::BatteryProxyGeometry;
use std::rc::Rc;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2 { x, y }
}

#[test]
fn placement_live_frame_builds_primary_and_mirrored_proxies_reuses_buffers_and_tints() {
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::ScrewThread;
    use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;

    let mut cache = PlacementLiveCache::default();
    let mirror = HalfSceneIdentity::mirror_x_pose("right", "board", 50.0, 0.0, 0.0).transform;
    let bore = ScrewBoreGeometry {
        mount_id: "m1".into(),
        board_id: "board".into(),
        collection: Collection::Suspension,
        thread: ScrewThread::M2,
        at: v(20.0, 20.0),
        bore_radius: 1.1,
        outer_radius: 2.25,
        z_band: (-2.0, 2.0),
    };
    let mirrored_bore = ScrewBoreGeometry {
        at: v(80.0, 20.0),
        board_id: "board".into(),
        ..bore.clone()
    };
    let solid = GasketSolidGeometry {
        support_id: "g1".into(),
        board_id: "board".into(),
        at: v(10.0, 30.0),
        tangent: v(1.0, 0.0),
        normal: v(0.0, 1.0),
        length: 10.0,
        width: 3.0,
        footprint: vec![v(5.0, 30.0), v(15.0, 30.0), v(15.0, 33.0), v(5.0, 33.0)],
        z_band: (1.5, 3.0),
        upper_z_band: Some((3.5, 4.5)),
        tadpole: None,
    };
    let evals = vec![
        PlacementEvaluation {
            item_id: "m1".into(),
            geometry: Some(PlacementGeometry::ScrewBore(bore.clone())),
            obstacles: vec![
                PlacementObstacle {
                    blocker_id: "port-usb".into(),
                    kind: PlacementObstacleKind::PortOpening,
                    label: "USB-C opening".into(),
                    deficit_mm: 0.7,
                    near: false,
                    qualitative: false,
                    marker_pose: MarkerPose {
                        at: v(20.0, 20.0),
                        z: 1.0,
                    },
                },
                PlacementObstacle {
                    blocker_id: "pcb".into(),
                    kind: PlacementObstacleKind::Pcb,
                    label: "PCB".into(),
                    deficit_mm: -0.2,
                    near: true,
                    qualitative: false,
                    marker_pose: MarkerPose {
                        at: v(21.0, 20.0),
                        z: 1.0,
                    },
                },
            ],
            mirrored: Some(PlacementGeometry::ScrewBore(mirrored_bore.clone())),
            battery_fit: None,
        },
        PlacementEvaluation {
            item_id: "g1".into(),
            geometry: Some(PlacementGeometry::GasketSolid(solid.clone())),
            obstacles: vec![],
            mirrored: Some(PlacementGeometry::GasketSolid(solid)),
            battery_fit: None,
        },
    ];
    let mut refs = BTreeMap::new();
    refs.insert("part-sw".into(), "SW1".into());

    let (frame1, callout1) =
        build_placement_live_frame(&mut cache, &evals, Some(mirror), &refs, Some("m1"));
    // Primary mount (1) + mirrored mount (1) + primary gasket (lower+upper=2) + mirrored gasket (2) = 6 proxies.
    assert_eq!(frame1.proxies.len(), 6);
    assert!(
        frame1
            .proxies
            .iter()
            .any(|p| p.id == "live-proxy:mount:suspension/m1")
    );
    assert!(
        frame1
            .proxies
            .iter()
            .any(|p| p.id == "live-proxy:mirror:mount:suspension/m1")
    );
    assert!(
        frame1
            .proxies
            .iter()
            .any(|p| p.id == "live-proxy:mirror:gasket:g1:upper")
    );
    // Per-obstruction severity tints on both primary & mirrored mount proxies, plus port-usb & pcb.
    assert!(frame1.highlights.iter().any(|h| {
        h.id == "live-proxy:mount:suspension/m1" && h.severity == HighlightSeverity::Red
    }));
    assert!(frame1.highlights.iter().any(|h| {
        h.id == "live-proxy:mirror:mount:suspension/m1" && h.severity == HighlightSeverity::Red
    }));
    assert!(
        frame1
            .highlights
            .iter()
            .any(|h| h.id == "port-usb" && h.severity == HighlightSeverity::Red)
    );
    assert!(
        frame1
            .highlights
            .iter()
            .any(|h| h.id == "pcb" && h.severity == HighlightSeverity::Amber)
    );
    let callout = callout1.expect("callout present");
    assert!(callout.red);
    assert!(callout.text.contains("USB-C opening"));

    // Drag/nudge move keeps Rc::ptr_eq on proxy mesh buffers and pushes live poses.
    let mut evals_moved = evals.clone();
    if let Some(PlacementGeometry::ScrewBore(ref mut b)) = evals_moved[0].geometry {
        b.at.x += 0.5;
    }
    if let Some(PlacementGeometry::ScrewBore(ref mut b)) = evals_moved[0].mirrored {
        b.at.x -= 0.5;
    }
    let (frame2, _) =
        build_placement_live_frame(&mut cache, &evals_moved, Some(mirror), &refs, Some("m1"));
    assert!(Rc::ptr_eq(
        &frame1.proxies[0].mesh.positions,
        &frame2.proxies[0].mesh.positions
    ));
    assert!(
        frame2
            .ids
            .iter()
            .any(|id| id == "live-proxy:mount:suspension/m1")
    );
    assert!(
        frame2
            .ids
            .iter()
            .any(|id| id == "live-proxy:mirror:mount:suspension/m1")
    );
    assert_eq!(frame2.matrices.len(), frame2.ids.len() * 16);
}

fn tadpole_solid(pin_at: Vec2) -> GasketSolidGeometry {
    GasketSolidGeometry {
        support_id: "t1".into(),
        board_id: "board".into(),
        at: v(10.0, 30.0),
        tangent: v(1.0, 0.0),
        normal: v(0.0, 1.0),
        length: 10.0,
        width: 3.0,
        footprint: vec![v(5.0, 30.0), v(15.0, 30.0), v(15.0, 33.0), v(5.0, 33.0)],
        z_band: (1.5, 3.0),
        upper_z_band: Some((3.5, 4.5)),
        tadpole: Some(TadpolePinGeometry {
            pin_at,
            bulb_radius: 1.725,
            stem_radius: 1.075,
            stem_z_band: Some((3.0, 3.5)),
            stem_explosion_group: ExplosionGroup::Plate,
        }),
    }
}

fn tadpole_eval(primary: Vec2, mirrored: Option<Vec2>) -> PlacementEvaluation {
    PlacementEvaluation {
        item_id: "t1".into(),
        geometry: Some(PlacementGeometry::GasketSolid(tadpole_solid(primary))),
        obstacles: vec![PlacementObstacle {
            blocker_id: "g2".into(),
            kind: PlacementObstacleKind::SiblingGasket,
            label: "g2 gasket".into(),
            deficit_mm: 0.4,
            near: false,
            qualitative: false,
            marker_pose: MarkerPose {
                at: primary,
                z: 2.0,
            },
        }],
        mirrored: mirrored.map(|at| PlacementGeometry::GasketSolid(tadpole_solid(at))),
        battery_fit: None,
    }
}

fn proxy_center(proxy: &LiveProxy) -> Vec2 {
    let positions = &proxy.mesh.positions;
    let count = (positions.len() / 3) as f64;
    let (sx, sy) = positions.chunks(3).fold((0.0, 0.0), |(x, y), p| {
        (x + f64::from(p[0]), y + f64::from(p[1]))
    });
    v(sx / count, sy / count)
}

#[test]
fn tadpole_live_preview_emits_layered_cylinders_reuses_buffers_and_mirrors() {
    use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;

    let mut cache = PlacementLiveCache::default();
    let refs = BTreeMap::new();
    let mirror = HalfSceneIdentity::mirror_x_pose("right", "board", 50.0, 0.0, 0.0).transform;
    let pin_at = v(10.0, 32.25);
    let (frame1, _) = build_placement_live_frame(
        &mut cache,
        &[tadpole_eval(pin_at, Some(pin_at))],
        Some(mirror),
        &refs,
        Some("t1"),
    );
    let primary_ids: Vec<&str> = frame1.proxies[..3].iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        primary_ids,
        [
            proxy_id("gasket", "t1", None, false),
            proxy_id("gasket", "t1", Some("stem"), false),
            proxy_id("gasket", "t1", Some("upper"), false),
        ]
    );
    let layer_ids: Vec<&str> = frame1.proxies[..3]
        .iter()
        .map(|p| p.mesh.id.as_str())
        .collect();
    assert_eq!(
        layer_ids,
        [
            "gasket:t1:tadpole",
            "gasket:t1:tadpole-stem",
            "gasket:t1:tadpole-upper"
        ]
    );
    let groups: Vec<Option<&str>> = frame1.proxies[..3]
        .iter()
        .map(|p| p.mesh.explosion_group.as_deref())
        .collect();
    assert_eq!(
        groups,
        [
            Some(ExplosionGroup::LowerGasket.as_str()),
            Some(ExplosionGroup::Plate.as_str()),
            Some(ExplosionGroup::UpperGasket.as_str()),
        ]
    );
    assert_eq!(
        cache.proxies[..3]
            .iter()
            .map(|p| &p.shape_key)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
    let expected_mirror = transform_point_2d(&mirror, pin_at);
    for (idx, id) in [
        proxy_id("gasket", "t1", None, true),
        proxy_id("gasket", "t1", Some("stem"), true),
        proxy_id("gasket", "t1", Some("upper"), true),
    ]
    .iter()
    .enumerate()
    {
        let p_center = proxy_center(&frame1.proxies[idx]);
        assert!((p_center.x - pin_at.x).abs() < 1e-3 && (p_center.y - pin_at.y).abs() < 1e-3);
        let m_proxy = frame1
            .proxies
            .iter()
            .find(|p| p.id == *id)
            .expect("mirror proxy");
        let m_center = proxy_center(m_proxy);
        assert!(
            (m_center.x - expected_mirror.x).abs() < 1e-3
                && (m_center.y - expected_mirror.y).abs() < 1e-3
        );
        assert!(
            frame1
                .highlights
                .iter()
                .any(|h| h.id == *id && h.severity == HighlightSeverity::Red)
        );
    }
    for compiled in [
        "gasket:g2:tadpole",
        "gasket:g2:tadpole-stem",
        "gasket:g2:tadpole-upper",
    ] {
        assert!(
            frame1
                .highlights
                .iter()
                .any(|h| h.id == compiled && h.severity == HighlightSeverity::Red)
        );
    }

    let (frame2, _) = build_placement_live_frame(
        &mut cache,
        &[tadpole_eval(v(12.0, 31.25), Some(v(12.0, 31.25)))],
        Some(mirror),
        &refs,
        Some("t1"),
    );
    assert_eq!(frame2.proxies.len(), 6);
    for (a, b) in frame1.proxies.iter().zip(&frame2.proxies) {
        assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions), "{}", a.id);
    }
    assert_eq!(frame2.ids.len(), 6);
    assert_eq!(frame2.matrices.len(), 6 * 16);
    for matrix in frame2.matrices[..3 * 16].chunks(16) {
        assert!((f64::from(matrix[12]) - 2.0).abs() < 1e-5);
        assert!((f64::from(matrix[13]) + 1.0).abs() < 1e-5);
    }
}

#[test]
fn magnet_pocket_and_magnetic_rail_build_opposed_proxies_mirror_and_reuse_buffers() {
    use boardstudio_model::model::MagneticRailEndCap;
    use boardstudio_web_ui_shared::viewport_3d::HalfSceneIdentity;

    let mut cache = PlacementLiveCache::default();
    let refs = BTreeMap::new();
    let mirror = HalfSceneIdentity::mirror_x_pose("right", "board", 50.0, 0.0, 0.0).transform;

    // 1. Discrete MagnetPocket: opposed lower/upper cylinders without screw bore.
    let pocket = MagnetPocketGeometry {
        mount_id: "mag-1".into(),
        board_id: "board".into(),
        at: v(12.0, 8.0),
        pocket_radius: 1.6,
        land_radius: 2.8,
        lower_z_band: (-1.1, 1.0),
        upper_z_band: (1.0, 3.1),
        land_z_band: Some((-3.0, 1.0)),
    };
    let pocket_eval = PlacementEvaluation {
        item_id: "mag-1".into(),
        geometry: Some(PlacementGeometry::MagnetPocket(pocket.clone())),
        obstacles: vec![PlacementObstacle {
            blocker_id: "port-usb".into(),
            kind: PlacementObstacleKind::PortOpening,
            label: "USB-C opening".into(),
            deficit_mm: 0.4,
            near: false,
            qualitative: false,
            marker_pose: MarkerPose {
                at: pocket.at,
                z: 1.0,
            },
        }],
        mirrored: Some(PlacementGeometry::MagnetPocket(pocket.clone())),
        battery_fit: None,
    };
    let (frame1, _) = build_placement_live_frame(
        &mut cache,
        std::slice::from_ref(&pocket_eval),
        Some(mirror),
        &refs,
        Some("mag-1"),
    );
    assert_eq!(frame1.proxies.len(), 4);
    let lower_p = frame1
        .proxies
        .iter()
        .find(|p| p.id == proxy_id("mag-pocket", "mag-1", Some("lower"), false))
        .unwrap();
    let upper_p = frame1
        .proxies
        .iter()
        .find(|p| p.id == proxy_id("mag-pocket", "mag-1", Some("upper"), false))
        .unwrap();
    assert!(
        lower_p.mesh.lines.is_none(),
        "magnet pocket must not draw screw bore"
    );
    assert!(
        upper_p.mesh.lines.is_none(),
        "magnet pocket must not draw screw bore"
    );
    assert_eq!(
        lower_p.mesh.explosion_group.as_deref(),
        Some(ExplosionGroup::BottomShell.as_str())
    );
    assert_eq!(
        upper_p.mesh.explosion_group.as_deref(),
        Some(ExplosionGroup::TopShell.as_str())
    );
    let mirror_p = frame1
        .proxies
        .iter()
        .find(|p| p.id == proxy_id("mag-pocket", "mag-1", Some("lower"), true))
        .unwrap();
    let expected_mirror_at = transform_point_2d(&mirror, pocket.at);
    let mirror_center = proxy_center(mirror_p);
    assert!((mirror_center.x - expected_mirror_at.x).abs() < 1e-3);
    assert!((mirror_center.y - expected_mirror_at.y).abs() < 1e-3);
    assert!(frame1.highlights.iter().any(|h| {
        h.id == proxy_id("mag-pocket", "mag-1", Some("upper"), true)
            && h.severity == HighlightSeverity::Red
    }));

    // Translation drag reuses GPU buffers.
    let mut pocket_moved = pocket_eval;
    if let Some(PlacementGeometry::MagnetPocket(ref mut p)) = pocket_moved.geometry {
        p.at.x += 2.5;
    }
    if let Some(PlacementGeometry::MagnetPocket(ref mut p)) = pocket_moved.mirrored {
        p.at.x += 2.5;
    }
    let (frame2, _) = build_placement_live_frame(
        &mut cache,
        &[pocket_moved],
        Some(mirror),
        &refs,
        Some("mag-1"),
    );
    for (a, b) in frame1.proxies.iter().zip(&frame2.proxies) {
        assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions));
    }
    assert_eq!(frame2.ids.len(), 4);

    // 2. MagneticRail (Bar with rounded stadium lower vs square upper, and DiscArray).
    cache.clear();
    let rounded_stadium: Vec<Vec2> = (0..16)
        .map(|i| {
            let angle = std::f64::consts::TAU * (i as f64) / 16.0;
            v(30.0 + 1.6 * angle.cos(), 63.6 + 1.6 * angle.sin())
        })
        .collect();
    let square_rect = vec![v(20.0, 62.0), v(40.0, 62.0), v(40.0, 65.2), v(20.0, 65.2)];
    let bar_rail = MagneticRailGeometry {
        rail_id: "rail-bar".into(),
        board_id: "board".into(),
        profile: MagneticRailProfile::Bar {
            end_cap: MagneticRailEndCap::Auto,
        },
        at: v(30.0, 60.0),
        channel_center: v(30.0, 63.6),
        tangent: v(1.0, 0.0),
        normal: v(0.0, 1.0),
        length: 20.0,
        channel_width: 3.2,
        pocket_depth: 2.1,
        land_width: 5.2,
        channel_footprint: rounded_stadium,
        upper_channel_footprint: Some(square_rect.clone()),
        land_footprint: vec![v(19.0, 60.0), v(41.0, 60.0), v(41.0, 66.2), v(19.0, 66.2)],
        disc_centers: Vec::new(),
        lower_z_band: (-1.1, 1.0),
        upper_z_band: (1.0, 3.1),
        land_z_band: (-3.0, 1.0),
    };
    let disc_rail = MagneticRailGeometry {
        rail_id: "rail-disc".into(),
        profile: MagneticRailProfile::DiscArray { spacing_mm: 6.0 },
        channel_footprint: square_rect,
        upper_channel_footprint: None,
        disc_centers: vec![v(24.0, 63.6), v(30.0, 63.6), v(36.0, 63.6)],
        ..bar_rail.clone()
    };
    let rail_evals = vec![
        PlacementEvaluation {
            item_id: "rail-bar".into(),
            geometry: Some(PlacementGeometry::MagneticRail(bar_rail.clone())),
            obstacles: vec![PlacementObstacle {
                blocker_id: "step-lip".into(),
                kind: PlacementObstacleKind::StepLip,
                label: "alignment step lip".into(),
                deficit_mm: -0.15,
                near: true,
                qualitative: false,
                marker_pose: MarkerPose {
                    at: bar_rail.channel_center,
                    z: 1.0,
                },
            }],
            mirrored: Some(PlacementGeometry::MagneticRail(bar_rail)),
            battery_fit: None,
        },
        PlacementEvaluation {
            item_id: "rail-disc".into(),
            geometry: Some(PlacementGeometry::MagneticRail(disc_rail.clone())),
            obstacles: vec![],
            mirrored: Some(PlacementGeometry::MagneticRail(disc_rail)),
            battery_fit: None,
        },
    ];
    let (rframe1, _) = build_placement_live_frame(
        &mut cache,
        &rail_evals,
        Some(mirror),
        &refs,
        Some("rail-bar"),
    );
    // Bar: 2 primary + 2 mirror = 4; DiscArray: 3 primary (land+lower+upper) + 3 mirror = 6 -> 10 proxies.
    assert_eq!(rframe1.proxies.len(), 10);
    let bar_lower = rframe1
        .proxies
        .iter()
        .find(|p| p.id == proxy_id("mag-rail", "rail-bar", Some("lower"), false))
        .unwrap();
    let bar_upper = rframe1
        .proxies
        .iter()
        .find(|p| p.id == proxy_id("mag-rail", "rail-bar", Some("upper"), false))
        .unwrap();
    assert_ne!(
        bar_lower.mesh.positions.len(),
        bar_upper.mesh.positions.len(),
        "lower rounded stadium and upper square box keep distinct tessellations"
    );
    assert_eq!(
        bar_lower.mesh.explosion_group.as_deref(),
        Some(ExplosionGroup::BottomShell.as_str())
    );
    assert_eq!(
        bar_upper.mesh.explosion_group.as_deref(),
        Some(ExplosionGroup::TopShell.as_str())
    );
    let disc_land = rframe1
        .proxies
        .iter()
        .find(|p| p.id == proxy_id("mag-rail", "rail-disc", Some("land"), false))
        .unwrap();
    assert_eq!(
        disc_land.mesh.explosion_group.as_deref(),
        Some(ExplosionGroup::BottomShell.as_str())
    );
    assert!(rframe1.highlights.iter().any(|h| {
        h.id == proxy_id("mag-rail", "rail-bar", Some("lower"), false)
            && h.severity == HighlightSeverity::Amber
    }));

    // Rigid2d move reuses GPU buffers while updating pose matrices.
    let mut rail_moved = rail_evals;
    if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved[0].geometry {
        r.channel_center.x += 5.0;
    }
    if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved[0].mirrored {
        r.channel_center.x += 5.0;
    }
    let (rframe2, _) = build_placement_live_frame(
        &mut cache,
        &rail_moved,
        Some(mirror),
        &refs,
        Some("rail-bar"),
    );
    for (a, b) in rframe1.proxies.iter().zip(&rframe2.proxies) {
        assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions), "{}", a.id);
    }
    assert!(
        rframe2
            .ids
            .contains(&proxy_id("mag-rail", "rail-bar", Some("lower"), false))
    );
    assert!(
        rframe2
            .ids
            .contains(&proxy_id("mag-rail", "rail-bar", Some("upper"), true))
    );

    // Cache hit path performs zero mesh extrusion rebuilds across drags, and
    // asymmetric partner feature ids keep primary eval.item_id proxy/tint alignment.
    cache.rebuild_calls = 0;
    let mut rail_moved_again = rail_moved;
    if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved_again[0].geometry {
        r.channel_center.x += 2.0;
    }
    if let Some(PlacementGeometry::MagneticRail(ref mut r)) = rail_moved_again[0].mirrored {
        r.channel_center.x += 2.0;
    }
    let (rframe3, _) = build_placement_live_frame(
        &mut cache,
        &rail_moved_again,
        Some(mirror),
        &refs,
        Some("rail-bar"),
    );
    assert_eq!(
        cache.rebuild_calls, 0,
        "cache hit drag frame must not build meshes"
    );
    for (a, b) in rframe1.proxies.iter().zip(&rframe3.proxies) {
        assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions));
    }

    cache.clear();
    cache.rebuild_calls = 0;
    let mut asym_eval = rail_moved_again[0].clone();
    if let Some(PlacementGeometry::MagneticRail(ref mut partner_geom)) = asym_eval.mirrored {
        partner_geom.rail_id = "partner-rail-renamed".into();
    }
    let (asym_frame1, _) = build_placement_live_frame(
        &mut cache,
        std::slice::from_ref(&asym_eval),
        Some(mirror),
        &refs,
        Some("rail-bar"),
    );
    assert_eq!(cache.rebuild_calls, 2);
    assert!(asym_frame1.highlights.iter().any(|h| h.id
        == proxy_id("mag-rail", "rail-bar", Some("lower"), true)
        && h.severity == HighlightSeverity::Amber));
    cache.rebuild_calls = 0;
    let (asym_frame2, _) = build_placement_live_frame(
        &mut cache,
        &[asym_eval],
        Some(mirror),
        &refs,
        Some("rail-bar"),
    );
    assert_eq!(cache.rebuild_calls, 0);
    for (a, b) in asym_frame1.proxies.iter().zip(&asym_frame2.proxies) {
        assert!(Rc::ptr_eq(&a.mesh.positions, &b.mesh.positions));
    }
}

fn bore_spec_key(bore: &ScrewBoreGeometry) -> ProxyShapeKey {
    let geometry = PlacementGeometry::ScrewBore(bore.clone());
    lower_hardware_proxies("m1", &geometry, false)
        .remove(0)
        .shape_key
}

#[test]
fn proxy_shape_key_ignores_position_and_tracks_size() {
    use boardstudio_core_mechanical::mechanical::live_interference::placement_draft::ScrewThread;
    let bore = ScrewBoreGeometry {
        mount_id: "m1".into(),
        board_id: "board".into(),
        collection: Collection::Suspension,
        thread: ScrewThread::M2,
        at: v(20.0, 20.0),
        bore_radius: 1.1,
        outer_radius: 2.25,
        z_band: (-2.0, 2.0),
    };
    let moved = ScrewBoreGeometry {
        at: v(31.0, 7.0),
        ..bore.clone()
    };
    assert_eq!(bore_spec_key(&bore), bore_spec_key(&moved));
    let resized = ScrewBoreGeometry {
        outer_radius: 2.5,
        ..bore.clone()
    };
    assert_ne!(bore_spec_key(&bore), bore_spec_key(&resized));
}

fn battery_eval(at: Vec2, angle_deg: f64, size_x: f64) -> PlacementEvaluation {
    let (sin, cos) = angle_deg.to_radians().sin_cos();
    let battery = MechanicalBattery {
        cable_width: None,
        size: Vec3 {
            x: size_x,
            y: 20.0,
            z: 6.0,
        },
        at,
        cable_exit: v(at.x + 17.0 * cos, at.y + 17.0 * sin),
        angle_deg,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    };
    PlacementEvaluation {
        item_id: "battery".into(),
        geometry: Some(PlacementGeometry::Battery(BatteryProxyGeometry {
            board_id: "board".into(),
            battery,
            footprint: vec![],
            z_band: (-7.6, -1.6),
            pose: None,
        })),
        obstacles: vec![],
        mirrored: None,
        battery_fit: None,
    }
}

#[test]
fn focus_retints_each_proxy_without_rebuilding_or_overriding_interference() {
    let mut cache = PlacementLiveCache::default();
    let mut gasket = tadpole_eval(v(10., 30.), None);
    let mut hit = gasket.obstacles.pop().unwrap();
    let mut items = [battery_eval(v(50., 50.), 0., 30.), gasket];
    assert_eq!(
        geometry_slice_z_mm(items[0].geometry.as_ref().unwrap()),
        Some(-1.0)
    );
    assert_eq!(
        geometry_slice_z_mm(items[1].geometry.as_ref().unwrap()),
        Some(5.1)
    );
    let mut frame = |items: &[PlacementEvaluation], id: &str| {
        build_placement_live_frame(&mut cache, items, None, &BTreeMap::new(), Some(id)).0
    };
    let first = frame(&items, "battery");
    let second = frame(&items, "t1");
    assert_eq!(first.proxies.len(), 4);
    for (before, after) in first.proxies.iter().zip(&second.proxies) {
        assert!(Rc::ptr_eq(&before.mesh.positions, &after.mesh.positions));
        let battery = before.id == "live-proxy:battery";
        for (frame, active) in [(&first, battery), (&second, !battery)] {
            let tint = frame.highlights.iter().find(|h| h.id == before.id).unwrap();
            assert_eq!(
                tint.severity,
                if active {
                    HighlightSeverity::Active
                } else {
                    HighlightSeverity::Dim
                }
            );
        }
    }
    for (focus, severity) in [
        ("battery", HighlightSeverity::Amber),
        ("t1", HighlightSeverity::Red),
    ] {
        hit.near = severity == HighlightSeverity::Amber;
        items[1].obstacles = vec![hit.clone()];
        let blocked = frame(&items, focus);
        for proxy in &blocked.proxies[1..] {
            assert!(
                blocked
                    .highlights
                    .iter()
                    .any(|h| h.id == proxy.id && h.severity == severity)
            );
        }
    }
}

#[test]
fn battery_moves_and_yaws_by_pose_and_rebuilds_on_resize() {
    let mut cache = PlacementLiveCache::default();
    let refs = BTreeMap::new();
    let mut frame = |eval: PlacementEvaluation| {
        build_placement_live_frame(&mut cache, &[eval], None, &refs, None).0
    };
    let start = frame(battery_eval(v(50.0, 50.0), 0.0, 30.0));
    assert_eq!(start.proxies.len(), 1);
    assert_eq!(start.proxies[0].id, "live-proxy:battery");
    assert!(start.ids.is_empty(), "the authored pose needs no matrix");

    let turned = frame(battery_eval(v(60.0, 45.0), 90.0, 30.0));
    assert!(Rc::ptr_eq(
        &start.proxies[0].mesh.positions,
        &turned.proxies[0].mesh.positions
    ));
    assert_eq!(turned.ids, ["live-proxy:battery"]);
    // The cell centre (50, 50) lands on (60, 45) after the quarter turn.
    let m = &turned.matrices;
    assert!((m[0] * 50.0 + m[4] * 50.0 + m[12] - 60.0).abs() < 1e-4);
    assert!((m[1] * 50.0 + m[5] * 50.0 + m[13] - 45.0).abs() < 1e-4);

    let resized = frame(battery_eval(v(60.0, 45.0), 90.0, 40.0));
    assert!(!Rc::ptr_eq(
        &start.proxies[0].mesh.positions,
        &resized.proxies[0].mesh.positions
    ));
}

#[test]
fn rigid_3d_delta_carries_the_authored_frame_onto_the_new_one() {
    let axis = |x, y, z| Vec3 { x, y, z };
    let from = Pose3 {
        origin: axis(1.0, 2.0, 3.0),
        x_axis: axis(1.0, 0.0, 0.0),
        y_axis: axis(0.0, 1.0, 0.0),
        z_axis: axis(0.0, 0.0, 1.0),
    };
    let to = Pose3 {
        origin: axis(10.0, 20.0, 30.0),
        x_axis: axis(0.0, 1.0, 0.0),
        y_axis: axis(0.0, 0.0, 1.0),
        z_axis: axis(1.0, 0.0, 0.0),
    };
    let m = rigid_3d_delta_matrix(from, to);
    let apply = |p: [f32; 3]| -> [f32; 3] {
        std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r])
    };
    assert_eq!(apply([1.0, 2.0, 3.0]), [10.0, 20.0, 30.0]);
    // One unit along the authored x axis lands one unit along the new one.
    assert_eq!(apply([2.0, 2.0, 3.0]), [10.0, 21.0, 30.0]);
    assert!(
        pose_delta(
            CachedProxyPose::Rigid3d(from),
            CachedProxyPose::Rigid3d(from)
        )
        .is_none()
    );
}

#[test]
fn floor_guide_reuses_mesh_across_xyz_motion_and_clears_on_close() {
    let mut cache = PlacementLiveCache::default();
    let mut draw = |x, z| {
        let mut buffers = LivePreviewBuffers::default();
        cache.update_floor_guide(
            &[v(x, 0.), v(x + 5., 0.), v(x + 5., 3.), v(x, 3.)],
            z,
            &mut buffers,
        );
        buffers
    };
    let first = draw(0., -10.);
    let moved = draw(4., -11.);
    assert_eq!(moved.ids, [FLOOR_GUIDE]);
    assert_eq!(&moved.matrices[12..15], &[4., 0., -1.]);
    assert!(Rc::ptr_eq(
        &first.proxies[0].mesh.positions,
        &moved.proxies[0].mesh.positions
    ));
    assert!(
        first.proxies[0]
            .mesh
            .positions
            .as_chunks::<3>()
            .0
            .iter()
            .all(|p| p[2] == -10. || p[2] == -10.15)
    );
    cache.clear();
    assert!(cache.floor_guide.is_none());
}

#[test]
fn qualitative_obstacle_omits_synthetic_deficit_in_callout_summary_and_blocker_row() {
    use crate::placement_types::{PlacementBlockerRow, PlacementHalf};

    let obs = PlacementObstacle {
        blocker_id: "closure-reach".into(),
        kind: PlacementObstacleKind::CaseWall,
        label: "Closure screw reach exceeded".into(),
        deficit_mm: 1.0,
        near: false,
        qualitative: true,
        marker_pose: MarkerPose {
            at: v(10.0, 20.0),
            z: -3.0,
        },
    };
    let refs = BTreeMap::new();
    let callout = placement_callout_text(&obs, &refs);
    assert_eq!(callout, "\u{26a0} Closure screw reach exceeded");
    assert!(!callout.contains("1.0"), "{callout}");

    let summary = format_obstacle_summary(&obs);
    assert_eq!(summary, "Closure screw reach exceeded");
    assert!(!summary.contains("1.0"), "{summary}");

    let row = PlacementBlockerRow {
        item_id: "battery".into(),
        half: PlacementHalf::Left,
        at: v(40.0, 30.0),
        blocker_id: obs.blocker_id.clone(),
        kind: obs.kind,
        location: "Battery at 40.0, 30.0".into(),
        label: obs.label.clone(),
        deficit_mm: obs.deficit_mm,
        near: obs.near,
        qualitative: obs.qualitative,
        blocked: true,
    };
    let detail = row.detail();
    assert_eq!(detail, "Closure screw reach exceeded");
    assert!(!detail.contains("1.0"), "{detail}");
}

#[test]
fn max_height_callout_preserves_sub_tenth_and_micro_precision_without_negative_zero() {
    let refs = BTreeMap::new();

    // 1. Qualitative 2e-6 mm max-height obstacle renders exact 6-decimal callout (never -0.0 mm).
    let real_micro = PlacementObstacle {
        blocker_id: "max-height".into(),
        kind: PlacementObstacleKind::CaseExterior,
        label: "exceeds 18.000000 mm height limit (+0.000002 mm)".into(),
        deficit_mm: 2e-6,
        near: false,
        qualitative: true,
        marker_pose: MarkerPose {
            at: v(40.0, 30.0),
            z: -3.0,
        },
    };
    let micro_callout = placement_callout_text(&real_micro, &refs);
    assert!(micro_callout.contains("+0.000002 mm"), "{micro_callout}");
    assert!(!micro_callout.contains("-0.0 mm"), "{micro_callout}");

    // 2. Non-qualitative fallback on "max-height" also avoids -0.0 mm.
    let synth_micro = PlacementObstacle {
        qualitative: false,
        label: "exceeds 18.000000 mm height limit".into(),
        ..real_micro
    };
    let evals = [PlacementEvaluation {
        item_id: "battery".into(),
        geometry: None,
        obstacles: vec![synth_micro],
        mirrored: None,
        battery_fit: None,
    }];
    let worst = placement_worst_callout(&evals, None, &refs).expect("worst callout");
    assert!(worst.text.contains("+0.000002 mm"), "{}", worst.text);
    assert!(!worst.text.contains("-0.0 mm"), "{}", worst.text);

    // 3. 20.12 vs 20.06 (0.06 mm excess) preserves 0.06 mm across callout and summary.
    let mid = PlacementObstacle {
        blocker_id: "max-height".into(),
        kind: PlacementObstacleKind::CaseExterior,
        label: "exceeds 20.06 mm height limit (+0.06 mm)".into(),
        deficit_mm: 0.06,
        near: false,
        qualitative: true,
        marker_pose: MarkerPose {
            at: v(40.0, 30.0),
            z: -3.0,
        },
    };
    let mid_evals = [PlacementEvaluation {
        item_id: "battery".into(),
        geometry: None,
        obstacles: vec![mid.clone()],
        mirrored: None,
        battery_fit: None,
    }];
    let mid_worst = placement_worst_callout(&mid_evals, None, &refs).expect("0.06 mm callout");
    assert!(mid_worst.text.contains("+0.06 mm"), "{}", mid_worst.text);
    assert!(
        format_obstacle_summary(&mid).contains("+0.06 mm"),
        "{}",
        format_obstacle_summary(&mid)
    );
}

#[test]
fn battery_proposal_and_section_cut_builders_emit_valid_non_empty_proxies() {
    use crate::placement_types::BatteryPlacementCandidatePreview;
    use boardstudio_core_mechanical::mechanical::datums::EnclosureDatums;
    use boardstudio_core_mechanical::mechanical::live_interference::battery_section::{
        BatteryVerticalSection, SectionCutLine,
    };

    let battery = MechanicalBattery {
        cable_width: Some(2.0),
        size: Vec3 {
            x: 24.0,
            y: 12.0,
            z: 6.0,
        },
        at: v(35.0, 25.0),
        cable_exit: v(49.0, 25.0),
        angle_deg: 15.0,
        recess_in_wedge: false,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: boardstudio_model::model::BatteryPlacement::Manual,
    };
    let fit = boardstudio_core_mechanical::mechanical::battery_fit::BatteryFitResult {
        datums: EnclosureDatums {
            pcb_top: 0.0,
            pcb_bottom: -1.6,
            plate_bottom: 1.5,
            plate_top: 3.0,
            plate_foam_z: 0.0,
            plate_foam_thickness: 1.5,
            bottom_foam_z: -8.0,
            bottom_foam_thickness: 0.0,
            battery_z: -7.8,
            battery_height: 6.0,
            battery_recessed: false,
            battery_sloped: false,
            battery_gasket_clearance: 0.0,
            floor_z: -8.0,
            bottom_z: -10.0,
            bottom_thickness: 2.0,
            parting_seam_z: 3.0,
            gasket_travel: 0.0,
        },
        underside_tilt: None,
        pose: None,
        physical_z_band: (-7.8, -1.8),
        collision_z_band: (-8.0, -1.6),
        envelope_polygon: vec![],
        keepout_polygon: vec![],
        battery_ceiling_z: -1.6,
        floor_z: -8.0,
        bottom_z: -10.0,
        deepest_bottom_z: -10.0,
        enclosure_top_z: 8.0,
        enclosure_height_mm: 18.0,
        recessed_in_wedge: false,
        recessed_in_floor: false,
        sloped: false,
        gasket_clearance_mm: 0.0,
        limiting_obstacles: vec![],
        findings: vec![],
        pocket_floor_stock_mm: None,
        resolved_underside_plane: None,
    };
    let preview = BatteryPlacementCandidatePreview {
        battery,
        fit: fit.clone(),
        enclosure_height_mm: 18.0,
        accepted_height_mm: Some(20.0),
        current_height_mm: Some(20.0),
        height_saving_mm: Some(2.0),
        from_blocked: false,
        from_angle_deg: 0.0,
        to_angle_deg: 15.0,
        angle_changed: true,
        from_exit_label: "+X edge".to_owned(),
        to_exit_label: "+X edge".to_owned(),
        exit_changed: false,
        min_clearance_mm: 3.5,
        displacement_mm: 8.0,
        evaluated_count: 14,
    };
    let proposal_proxy = build_battery_proposal_proxy(&preview).expect("valid proposal proxy");
    assert_eq!(proposal_proxy.id, PROPOSAL_PROXY_ID);
    assert_eq!(proposal_proxy.mesh.id, PROPOSAL_PROXY_ID);
    assert!(!proposal_proxy.mesh.positions.is_empty());

    let section = BatteryVerticalSection {
        cut_line: SectionCutLine {
            origin: v(35.0, 25.0),
            direction: v(1.0, 0.0),
            start_s_mm: -15.0,
            end_s_mm: 15.0,
            target_label: Some("SW9".to_owned()),
        },
        is_schematic: false,
        schematic_reason: None,
        pcb_spans: vec![(-20.0, 20.0)],
        pcb_z_band: (-1.6, 0.0),
        battery_outline_sz: vec![],
        battery_z_band: (-7.8, -1.8),
        cable_spans_sz: vec![],
        clearance_gap_mm: Some(0.2),
        inner_floor_z: -8.0,
        accepted_floor_z: Some(-8.0),
        deepest_bottom_z: -10.0,
        outer_bottom_profile_sz: vec![(-20.0, -10.0), (20.0, -10.0)],
        pocket_floor_profile_sz: None,
        sandwich_layers: vec![],
        enclosure_top_z: 8.0,
        enclosure_height_mm: 18.0,
        accepted_enclosure_height_mm: Some(18.0),
        height_delta_mm: Some(0.0),
        max_height_mm: None,
        obstacles: vec![],
        off_cut_obstacles: vec![],
        text_summary: vec![],
    };
    let cut_proxy = build_section_cut_proxy(&section, -1.65).expect("valid cut proxy");
    assert_eq!(cut_proxy.id, SECTION_CUT_PROXY_ID);
    assert_eq!(cut_proxy.mesh.id, SECTION_CUT_PROXY_ID);
    assert_eq!(cut_proxy.mesh.positions.len(), 18 * 3);
    assert_eq!(cut_proxy.mesh.lines.as_ref().map(|l| l.len()), Some(18));
    assert!(build_section_cut_proxy(&section, f64::NAN).is_none());
}
