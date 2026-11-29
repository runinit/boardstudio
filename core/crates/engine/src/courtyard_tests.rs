//! Live validation, outline-validation markers and the kernel part envelope all
//! read the shared effective courtyard for an authored part without one.
use super::*;
use serde_json::{from_value, json};

fn bounds(points: &[Vec2]) -> (f64, f64, f64, f64) {
    points.iter().fold(
        (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ),
        |(x0, y0, x1, y1), p| (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
    )
}

fn assert_bounds(actual: (f64, f64, f64, f64), expected: (f64, f64, f64, f64), what: &str) {
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(
        close(actual.0, expected.0)
            && close(actual.1, expected.1)
            && close(actual.2, expected.2)
            && close(actual.3, expected.3),
        "{what}: {actual:?} != {expected:?}"
    );
}

fn document(properties: serde_json::Value) -> ProjectDoc {
    let mut doc = ProjectDoc::empty("courtyard", "Courtyard");
    doc.boards.push(
        from_value(json!({
            "id": "pcb", "name": "PCB", "outlineIds": ["edge"], "partIds": ["u1"],
            "netIds": [], "thickness": 1.6
        }))
        .unwrap(),
    );
    doc.outline.push(
        from_value(json!({
            "kind": "part-envelope", "id": "edge", "partIds": ["u1"], "margin": 0,
            "operation": "add"
        }))
        .unwrap(),
    );
    doc.definitions.push(
        from_value(json!({
            "id": "pad-part", "name": "Pad part", "kind": "custom", "courtyard": [],
            "keycap": {"x": 10, "y": 6},
            "pads": [{"id": "a", "number": "1", "shape": "rect",
                "at": {"x": -6, "y": 0}, "size": {"x": 2, "y": 2}}]
        }))
        .unwrap(),
    );
    doc.parts.push(
        from_value(json!({
            "id": "u1", "definitionId": "pad-part", "reference": "U1",
            "pose": {"at": {"x": 50, "y": 50}, "rotation": 0}, "side": "front",
            "properties": properties
        }))
        .unwrap(),
    );
    doc
}

#[test]
fn board_without_routing_or_outline_is_case_ready_if_enabled_and_populated() {
    let mut doc = document(json!({}));
    doc.outline.clear();
    doc.boards[0].outline_ids.clear();
    let mut empty = doc.boards[0].clone();
    empty.id = "empty".into();
    empty.part_ids.clear();
    doc.boards.push(empty);

    for disabled in [false, true] {
        doc.mechanical_disabled = disabled;
        let scene = CoreEngine::new().open(doc.clone()).unwrap().scene;
        assert!(!scene.readiness.pcb);
        assert_eq!(scene.readiness.case_ready, !disabled);
        let populated = &scene.board_readiness[0];
        assert_eq!(populated.board_id, "pcb");
        assert!(!populated.outline);
        assert!(!populated.pcb);
        assert_eq!(populated.case_ready, !disabled);
        let empty = &scene.board_readiness[1];
        assert_eq!(empty.board_id, "empty");
        assert!(!empty.case_ready);
    }

    doc.mechanical_disabled = false;
    doc.definitions[0].hardware_profile = Some(
        from_value(json!({
            "source": {"repository": "fixture", "revision": "1", "path": "part", "license": "MIT"},
            "gates": [{"output": "mechanical", "code": "mount", "message": "Mount geometry missing"}]
        }))
        .unwrap(),
    );
    let scene = CoreEngine::new().open(doc).unwrap().scene;
    assert!(scene.findings.iter().any(|finding| {
        finding.scope == Scope::Case
            && finding.severity == Severity::Error
            && finding.target_ids == ["u1"]
    }));
    assert!(!scene.board_readiness[0].case_ready);
    assert!(!scene.readiness.case_ready);
}

#[test]
fn validation_outline_and_markers_agree_on_an_inferred_courtyard() {
    let doc = document(json!({}));
    let local = bounds(&doc.definitions[0].effective_courtyard(None).points);
    assert_bounds(local, (-7.25, -3.0, 5.0, 3.0), "effective courtyard");
    let world = (
        local.0 + 50.0,
        local.1 + 50.0,
        local.2 + 50.0,
        local.3 + 50.0,
    );

    let scene = CoreEngine::new().open(doc).unwrap().scene;
    let finding = scene
        .findings
        .iter()
        .find(|finding| finding.id == "definition:pad-part:courtyard-inferred")
        .expect("inferred courtyard warning");
    assert_eq!(finding.severity, Severity::Warning);
    assert_eq!(finding.target_ids, ["pad-part", "u1"]);
    assert!(
        !scene
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error),
        "an authored part with pads and no courtyard is not a blocker: {:?}",
        scene.findings
    );

    let outline = scene
        .board_contours
        .iter()
        .find(|board| board.board_id == "pcb")
        .and_then(|board| board.contours.iter().find(|contour| !contour.hole))
        .expect("part envelope outline");
    assert_bounds(bounds(&outline.points), world, "kernel part envelope");

    let marker = scene
        .finding_markers
        .iter()
        .find(|marker| marker.finding_id == finding.id)
        .expect("courtyard warning marker");
    assert_bounds(bounds(&marker.contours[0].points), world, "finding marker");
}

#[test]
fn open_regenerates_stale_generator_courtyards_but_keeps_authored_ones() {
    let catalogue = generators::catalogue().unwrap();
    let template = |id: &str| {
        let mut definition = catalogue
            .iter()
            .find(|definition| {
                definition
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "ceoloide/mounting_hole_npth")
            })
            .expect("bundled mounting hole")
            .clone();
        definition.id = id.into();
        // A saved pre-stack projection: fallback triangle, stale notice and
        // saved pad identity.
        definition.courtyard = vec![
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 1.0, y: 0.0 },
            Vec2 { x: 0.0, y: 1.0 },
        ];
        definition.envelope_notice = Some("stale fallback".into());
        for (index, pad) in definition.pads.iter_mut().enumerate() {
            pad.id = format!("saved-{index}");
            pad.net_id = Some(format!("net-{index}"));
        }
        definition
    };
    let stale = template("stale-hole");
    let mut unknown = template("unknown-hole");
    unknown.envelope_source = None;
    let mut authored = template("authored-hole");
    authored.courtyard = vec![
        Vec2 { x: -5.0, y: -5.0 },
        Vec2 { x: 5.0, y: -5.0 },
        Vec2 { x: 5.0, y: 5.0 },
        Vec2 { x: -5.0, y: 5.0 },
    ];
    authored.envelope_source = Some(EnvelopeSource {
        courtyard: Some(EnvelopeOrigin::Authored),
        keycap: None,
    });
    let mut unrenderable = catalogue
        .iter()
        .find(|definition| {
            definition
                .generator
                .as_ref()
                .is_some_and(|generator| generator.source == "ceoloide/switch_gateron_ks27_ks33")
        })
        .expect("bundled gateron switch")
        .clone();
    unrenderable.id = "legacy-unrenderable".into();
    unrenderable.courtyard = vec![
        Vec2 { x: -4.0, y: -4.0 },
        Vec2 { x: 4.0, y: -4.0 },
        Vec2 { x: 4.0, y: 4.0 },
        Vec2 { x: -4.0, y: 4.0 },
    ];
    unrenderable.envelope_source = None;
    let params = &mut unrenderable
        .generator
        .as_mut()
        .expect("generator")
        .parameters;
    params.insert("hotswap".into(), json!(true));
    params.insert("reversible".into(), json!(true));
    assert!(
        generators::normalize_definition(unrenderable.clone()).is_err(),
        "test fixture must fail generator normalization"
    );

    let mut doc = ProjectDoc::empty("stale", "Stale");
    doc.definitions = vec![
        stale.clone(),
        unknown.clone(),
        authored.clone(),
        unrenderable.clone(),
    ];

    let opened = CoreEngine::new().open(doc).unwrap().document;
    for (id, input) in [("stale-hole", stale), ("unknown-hole", unknown)] {
        let actual = opened
            .definitions
            .iter()
            .find(|definition| definition.id == id)
            .expect("opened definition");
        let expected = generators::normalize_definition(input).unwrap();
        assert_eq!(actual.courtyard, expected.courtyard, "{id} courtyard");
        assert_eq!(actual.pads, expected.pads, "{id} pads");
        assert_eq!(
            actual.envelope_source, expected.envelope_source,
            "{id} envelope source"
        );
        assert_eq!(
            actual.envelope_notice, expected.envelope_notice,
            "{id} envelope notice"
        );
        assert!(
            actual
                .pads
                .iter()
                .all(|pad| pad.id.starts_with("saved-") && pad.net_id.is_some()),
            "{id} keeps saved pad IDs and nets"
        );
    }
    let kept = opened
        .definitions
        .iter()
        .find(|definition| definition.id == "authored-hole")
        .expect("authored definition");
    assert_eq!(kept.courtyard, authored.courtyard);
    assert_eq!(kept.pads, authored.pads);
    let preserved = opened
        .definitions
        .iter()
        .find(|definition| definition.id == "legacy-unrenderable")
        .expect("legacy unrenderable definition");
    assert_eq!(preserved.courtyard, unrenderable.courtyard);
    assert_eq!(preserved.pads, unrenderable.pads);
}

#[test]
fn visual_only_parts_do_not_warn_about_courtyards() {
    let scene = CoreEngine::new()
        .open(document(json!({"visualOnly": true})))
        .unwrap()
        .scene;
    assert!(
        !scene
            .findings
            .iter()
            .any(|finding| finding.id.ends_with("courtyard-inferred"))
    );
}

#[test]
fn inferred_switch_courtyard_does_not_raise_blocking_body_overhang_error() {
    let mut doc = ProjectDoc::empty("tight-switch", "Tight Switch");
    doc.boards.push(
        from_value(json!({
            "id": "pcb", "name": "PCB", "outlineIds": ["edge"], "partIds": ["k1"],
            "netIds": [], "thickness": 1.6
        }))
        .unwrap(),
    );
    // 14 x 14 mm outline around a switch with an 18 x 18 mm keycap and no authored courtyard.
    doc.outline.push(
        from_value(json!({
            "kind": "rect", "id": "edge", "center": {"x": 50, "y": 50},
            "size": {"x": 14, "y": 14}, "radius": 0, "operation": "add"
        }))
        .unwrap(),
    );
    doc.definitions.push(
        from_value(json!({
            "id": "bare-switch", "name": "Bare Switch", "kind": "switch", "courtyard": [],
            "keycap": {"x": 18, "y": 18},
            "pads": [{"id": "1", "number": "1", "shape": "rect",
                "at": {"x": 0, "y": 0}, "size": {"x": 2, "y": 2}}]
        }))
        .unwrap(),
    );
    doc.parts.push(
        from_value(json!({
            "id": "k1", "definitionId": "bare-switch", "reference": "K1",
            "pose": {"at": {"x": 50, "y": 50}, "rotation": 0}, "side": "front"
        }))
        .unwrap(),
    );
    let scene = CoreEngine::new().open(doc).unwrap().scene;
    assert!(
        !scene
            .findings
            .iter()
            .any(|finding| finding.severity == Severity::Error),
        "inferred courtyard should not trigger blocking body-overhang errors: {:?}",
        scene.findings
    );
}
