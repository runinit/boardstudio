use super::super::envelope::InternalEnvelope;
use super::super::placement;
use super::super::tabs::PcbTab;
use super::*;
use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
use crate::test_support::{self, configuration, rect_points};

/// Synthetic single-region gasket over a 100×60 ring in an 8 mm outer
/// case; the bottom-edge candidate at anchor 0.15 fits by default.
pub(in crate::gasket::internal) struct FitHarness {
    document: ProjectDoc,
    config: MechanicalConfiguration,
    settings: GasketSettings,
    foam: GasketFoam,
    compression: GasketCompressionSpec,
    nominal: Vec<Contour>,
    rings: Vec<Contour>,
    pub(in crate::gasket::internal) base_rings: Vec<Contour>,
    pub(in crate::gasket::internal) outer: Vec<Contour>,
    top_opening: Vec<Contour>,
    keepouts: KeepoutMap,
    tabs: Vec<PcbTab>,
    pub(in crate::gasket::internal) shell_openings: Vec<CaseOpening>,
    env: InternalEnvelope,
    pub(in crate::gasket::internal) closure_spec: CaseClosureSpec,
    closures: Vec<(String, Candidate)>,
    exclusions: Vec<Vec<Vec2>>,
}

impl FitHarness {
    pub(in crate::gasket::internal) fn new() -> Self {
        let config = configuration("board");
        let keepouts = KeepoutMap::from_configuration(&config);
        let architecture = EnclosureArchitecture::plate_tab_gasket_default();
        let spec = GasketSpec::of(&architecture).expect("gasket architecture");
        Self {
            document: ProjectDoc::empty("doc", "Fixture"),
            config,
            settings: GasketSettings::resolve(spec),
            foam: GasketFoam::resolve(spec, &[]),
            compression: spec.compression.clone(),
            nominal: Vec::new(),
            rings: vec![test_support::rectangle(0.0, 0.0, 100.0, 60.0)],
            base_rings: Vec::new(),
            outer: vec![test_support::rectangle(-8.0, -8.0, 108.0, 68.0)],
            top_opening: Vec::new(),
            keepouts,
            tabs: Vec::new(),
            shell_openings: Vec::new(),
            env: InternalEnvelope {
                compressed: 1.7,
                front: 4.0,
                o_ring_channel_offset: 0.0,
                rail_inner: 1.0,
                groove_inner_offset: 1.0,
                seam: 0.0,
                pad_inner: 2.0,
                contact: 1.8,
                floor_z: 0.0,
                bottom_z: 0.0,
                length: 0.0,
                boss_depth: 0.0,
                top_height: 0.0,
                boss_radius: 0.0,
                closure_radius: 3.0,
                cavity_offset: 0.0,
                outer_offset: 8.0,
                clearance: 0.3,
                carrier_bottom: 0.0,
                carrier_top: 0.0,
                parting: 0.0,
                wall: 0.0,
                travel_down: 0.0,
            },
            closure_spec: CaseClosureSpec::default_screws(),
            closures: Vec::new(),
            exclusions: Vec::new(),
        }
    }

    pub(in crate::gasket::internal) fn gasket(&self) -> InternalGasket<'_> {
        InternalGasket {
            document: &self.document,
            config: &self.config,
            settings: &self.settings,
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            closure: &self.closure_spec,
            compression: &self.compression,
            foam: &self.foam,
            nominal: &self.nominal,
            rings: &self.rings,
            base_rings: &self.base_rings,
            outer: &self.outer,
            top_opening: &self.top_opening,
            keepouts: &self.keepouts,
            closures: self.closures.clone(),
            user_rail_exclusions: self.exclusions.clone(),
            suppressed_rail_ids: Vec::new(),
            suppressed_rail_zones: Vec::new(),
            pcb_tabs: &self.tabs,
            shell_openings: &self.shell_openings,
            accepted_contours: &self.base_rings,
            two_piece: None,
            env: &self.env,
        }
    }

    fn region(&self) -> Region {
        Region {
            id: "board".into(),
            key: outline_key(&self.rings[0]),
            tracks: placement::tracks(&self.rings[0], "board"),
        }
    }

    pub(in crate::gasket::internal) fn candidate(&self) -> Candidate {
        on_track(&self.region(), 0.15).expect("bottom-edge candidate")
    }

    pub(in crate::gasket::internal) fn add_keepout(&mut self, points: Vec<Vec2>) {
        self.keepouts
            .add_with_z("part", KeepoutKind::ComponentBody, points, (-2.0, 2.0));
    }
}

fn reason_of(harness: &FitHarness, candidate: &Candidate) -> Option<SupportFitFailure> {
    let gasket = harness.gasket();
    let reason = gasket.valid_support_reason(candidate, 20.0, 3.0, None);
    assert_eq!(
        gasket.valid_support(candidate, 20.0, 3.0, None),
        reason.is_none(),
        "bool wrapper matches the attributed reason"
    );
    reason
}

#[test]
fn support_fit_base_candidate_fits() {
    let harness = FitHarness::new();
    let candidate = harness.candidate();
    assert!((candidate.at.x - 48.0).abs() < 1e-6 && candidate.at.y.abs() < 1e-6);
    assert_eq!(reason_of(&harness, &candidate), None);
}

#[test]
fn support_fit_attributes_each_failure() {
    let base = FitHarness::new();
    let candidate = base.candidate();
    let pocket = base.gasket().pocket(&candidate, 20.0, 3.0);

    let mut top = FitHarness::new();
    top.top_opening = vec![test_support::rectangle(40.0, -6.0, 56.0, -1.0)];
    assert_eq!(
        reason_of(&top, &candidate),
        Some(SupportFitFailure::TopOpening)
    );

    let mut keepout = FitHarness::new();
    keepout.add_keepout(rect_points(40.0, -6.0, 56.0, -1.0));
    assert_eq!(
        reason_of(&keepout, &candidate),
        Some(SupportFitFailure::Keepout)
    );

    // A keepout overlapping only the tower (below the pocket) reports the
    // same keepout reason.
    let mut tower_keepout = FitHarness::new();
    tower_keepout.add_keepout(rect_points(40.0, -7.9, 56.0, -6.1));
    assert_eq!(
        reason_of(&tower_keepout, &candidate),
        Some(SupportFitFailure::Keepout)
    );

    let mut pcb = FitHarness::new();
    pcb.base_rings = vec![test_support::rectangle(40.0, -9.0, 56.0, -3.0)];
    assert_eq!(
        reason_of(&pcb, &candidate),
        Some(SupportFitFailure::PcbOutline)
    );

    let mut hole = FitHarness::new();
    hole.nominal = vec![Contour {
        points: rect_points(40.0, -2.0, 56.0, 1.0),
        hole: true,
    }];
    assert_eq!(
        reason_of(&hole, &candidate),
        Some(SupportFitFailure::BoardHole)
    );

    let mut closure = FitHarness::new();
    closure.closures = vec![("closure:x".into(), candidate.clone())];
    assert_eq!(
        reason_of(&closure, &candidate),
        Some(SupportFitFailure::ClosureLand)
    );

    let mut rail = FitHarness::new();
    rail.exclusions = vec![pocket];
    assert_eq!(
        reason_of(&rail, &candidate),
        Some(SupportFitFailure::MagneticRail)
    );

    let mut outer = FitHarness::new();
    outer.outer = vec![test_support::rectangle(-8.0, -5.0, 108.0, 68.0)];
    assert_eq!(
        reason_of(&outer, &candidate),
        Some(SupportFitFailure::OuterContainment)
    );

    // The outer wall 1.7 mm from the pocket side clears containment but
    // misses the 2.05 mm minimum wall.
    let mut wall = FitHarness::new();
    wall.outer = vec![test_support::rectangle(-8.0, -8.0, 61.0, 68.0)];
    match reason_of(&wall, &candidate) {
        Some(SupportFitFailure::RemainingWall {
            remaining,
            required,
        }) => {
            assert!((remaining - 1.7).abs() < 1e-6, "remaining {remaining}");
            assert!((required - 2.05).abs() < 1e-9, "required {required}");
        }
        other => panic!("expected RemainingWall, got {other:?}"),
    }

    // A chamfered outer corner keeps every vertex-to-edge distance above
    // the minimum wall but cuts the analytic wall buffer.
    let mut buffer = FitHarness::new();
    buffer.outer = vec![Contour {
        points: vec![
            Vec2 { x: -8.0, y: -8.0 },
            Vec2 { x: 61.0, y: -8.0 },
            Vec2 { x: 66.0, y: -3.0 },
            Vec2 { x: 66.0, y: 68.0 },
            Vec2 { x: -8.0, y: 68.0 },
        ],
        hole: false,
    }];
    assert_eq!(
        reason_of(&buffer, &candidate),
        Some(SupportFitFailure::WallBuffer)
    );
}

#[test]
fn support_fit_descriptions_name_the_cause() {
    for (failure, noun) in [
        (SupportFitFailure::TopOpening, "bezel"),
        (SupportFitFailure::Keepout, "keepout"),
        (SupportFitFailure::PcbOutline, "PCB"),
        (SupportFitFailure::BoardHole, "board hole"),
        (SupportFitFailure::ClosureLand, "closure land"),
        (SupportFitFailure::MagneticRail, "rail"),
        (SupportFitFailure::OuterContainment, "case outline"),
        (
            SupportFitFailure::RemainingWall {
                remaining: 1.0,
                required: 2.0,
            },
            "wall",
        ),
        (SupportFitFailure::WallBuffer, "buffer"),
    ] {
        assert!(
            failure.describe().contains(noun),
            "{failure:?} names {noun}"
        );
    }
}

#[test]
fn resolve_slot_degrades_an_invalid_saved_anchor_to_a_fit_error() {
    let mut harness = FitHarness::new();
    let region = harness.region();
    harness.foam.supports = vec![MechanicalGasketAnchor {
        length: Some(20.0),
        width: Some(3.0),
        placement: Some(GasketPlacement::User),
        id: "board:0".into(),
        region_id: region.id.clone(),
        outline_key: region.key.clone(),
        anchor: 1.5,
        unlinked: false,
    }];
    let gasket = harness.gasket();
    let mut out = CompiledEnclosure::default();
    let mut planned = Vec::new().into_iter();
    let mut chosen = Vec::new();
    gasket
        .resolve_slot(&region, &mut planned, &mut chosen, 0, &mut out)
        .unwrap();
    assert!(
        chosen.is_empty(),
        "a fallback placeholder reserves no track"
    );
    let supports = &out.gasket_outputs.as_ref().unwrap().supports;
    assert_eq!(supports.len(), 1);
    let support = &supports[0];
    assert_eq!(support.id, "board:0");
    assert!(
        support
            .fit_error
            .as_deref()
            .is_some_and(|message| message.contains("anchor")),
        "degraded fit_error: {:?}",
        support.fit_error
    );

    // A valid saved anchor still resolves cleanly.
    let mut valid = FitHarness::new();
    let region = valid.region();
    valid.foam.supports = vec![MechanicalGasketAnchor {
        length: Some(20.0),
        width: Some(3.0),
        placement: Some(GasketPlacement::User),
        id: "board:0".into(),
        region_id: region.id.clone(),
        outline_key: region.key.clone(),
        anchor: 0.15,
        unlinked: false,
    }];
    let gasket = valid.gasket();
    let mut out = CompiledEnclosure::default();
    let mut planned = Vec::new().into_iter();
    let mut chosen = Vec::new();
    gasket
        .resolve_slot(&region, &mut planned, &mut chosen, 0, &mut out)
        .unwrap();
    assert_eq!(
        out.gasket_outputs.as_ref().unwrap().supports[0].fit_error,
        None
    );

    // A region without tracks cannot place even a fallback.
    let mut trackless = FitHarness::new();
    trackless.foam.supports = vec![MechanicalGasketAnchor {
        length: Some(20.0),
        width: Some(3.0),
        placement: Some(GasketPlacement::User),
        id: "board:0".into(),
        region_id: "board".into(),
        outline_key: "key".into(),
        anchor: 1.5,
        unlinked: false,
    }];
    let gasket = trackless.gasket();
    let mut out = CompiledEnclosure::default();
    let mut planned = Vec::new().into_iter();
    let mut chosen = Vec::new();
    let region = Region {
        id: "board".into(),
        key: "key".into(),
        tracks: Vec::new(),
    };
    assert!(
        gasket
            .resolve_slot(&region, &mut planned, &mut chosen, 0, &mut out)
            .is_err()
    );
}

#[test]
fn invalid_saved_anchor_placeholder_does_not_overlap_valid_supports() {
    let mut harness = FitHarness::new();
    let region = harness.region();
    let saved = |id: &str, anchor: f64| MechanicalGasketAnchor {
        length: Some(20.0),
        width: Some(3.0),
        placement: Some(GasketPlacement::User),
        id: id.into(),
        region_id: region.id.clone(),
        outline_key: region.key.clone(),
        anchor,
        unlinked: false,
    };
    // `1.15` falls back to the same track position as the valid `0.15`.
    harness.foam.supports = vec![saved("board:0", 0.15), saved("board:1", 1.15)];
    let gasket = harness.gasket();
    let mut out = CompiledEnclosure::default();
    let mut planned = Vec::new().into_iter();
    let mut chosen = Vec::new();
    for slot in [1, 0] {
        gasket
            .resolve_slot(&region, &mut planned, &mut chosen, slot, &mut out)
            .unwrap();
    }
    let error = |id: &str| {
        out.gasket_outputs
            .as_ref()
            .unwrap()
            .supports
            .iter()
            .find(|support| support.id == id)
            .and_then(|support| support.fit_error.clone())
    };
    assert!(error("board:1").is_some_and(|message| message.contains("anchor")));
    assert_eq!(
        error("board:0"),
        None,
        "no spurious overlap with the placeholder"
    );
    assert_eq!(
        chosen
            .iter()
            .map(|(id, ..)| id.as_str())
            .collect::<Vec<_>>(),
        ["board:0"]
    );
}

#[test]
fn is_pcb_tab_support_id_parses_canonical_mirrored_and_custom_tab_ids() {
    let cases = [
        ("board:0", false),
        ("left:3", false),
        ("right/left:0", false),
        ("outline-0:1", false),
        ("region", false),
        ("", false),
        ("board:", false),
        ("board::tab", false),
        ("board:custom", false),
        ("board:gasket-tab/1:tab", true),
        ("left:gasket-tab/left/e0/f33:tab", true),
        ("right:5/right/part/gasket-tab/left/e0/f33:tab", true),
        ("right:4/pair/part/custom-tab:tab", true),
        ("board:tab-bottom:tab", true),
        ("board:tab-bottom:left:pad-0", true),
        ("board:custom-tab:0", true),
        ("board:synth:0:2", true),
    ];
    for (id, expected) in cases {
        assert_eq!(is_pcb_tab_support_id(id), expected, "id = {id:?}");
    }
}

#[test]
fn plate_transition_ignores_mirrored_prefix_and_custom_saved_pcb_tab_supports() {
    let mut harness = FitHarness::new();
    let region = harness.region();
    let saved_tab = |id: &str, anchor: f64| MechanicalGasketAnchor {
        length: Some(12.0),
        width: Some(3.0),
        placement: Some(GasketPlacement::User),
        id: id.into(),
        region_id: region.id.clone(),
        outline_key: region.key.clone(),
        anchor,
        unlinked: false,
    };
    harness.foam.supports = vec![
        saved_tab("board:gasket-tab/left/e0/f33:tab", 0.10),
        saved_tab("board:5/right/part/gasket-tab/left/e0/f33:tab", 0.25),
        saved_tab("board:custom-hand-tab:tab", 0.40),
        saved_tab("board:custom-hand-tab:left:pad-0", 0.60),
    ];
    let projected_tab = MechanicalGasketSupport {
        id: "board:5/right/part/gasket-tab/left/e0/f33:tab".into(),
        region_id: region.id.clone(),
        outline_key: region.key.clone(),
        anchor: 0.25,
        at: Vec2 { x: 50.0, y: 0.0 },
        tangent: Vec2 { x: 1.0, y: 0.0 },
        normal: Vec2 { x: 0.0, y: -1.0 },
        length: 12.0,
        width: 3.0,
        z: 1.8,
        thickness: 1.7,
        placement: Some(GasketPlacement::User),
        fit_error: None,
        pair_id: Some("pair".into()),
        mirror_axis: None,
        unlinked: false,
    };
    let gasket = harness.gasket();
    let mut out = CompiledEnclosure::default();
    let chosen = gasket
        .resolve_support_layout(&[projected_tab], &mut out)
        .expect("Pcb -> Plate transition must ignore saved and projected PCB-tab supports");
    assert!(!chosen.is_empty());
    let supports = &out.gasket_outputs.as_ref().unwrap().supports;
    assert!(
        supports
            .iter()
            .all(|support| !is_pcb_tab_support_id(&support.id)),
        "plate supports must exclude all PCB-tab supports: {supports:?}"
    );
}
