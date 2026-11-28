use boardstudio_model::courtyard::{CourtyardSource, ResolvedCourtyard};
use boardstudio_model::model::{Part, PartDefinition, Vec2};
use std::borrow::Cow;

fn definition(kind: &str, courtyard: &[(f64, f64)], pads: serde_json::Value) -> PartDefinition {
    serde_json::from_value(serde_json::json!({
        "id": "def", "name": "Def", "kind": kind,
        "courtyard": courtyard.iter().map(|(x, y)| serde_json::json!({"x": x, "y": y})).collect::<Vec<_>>(),
        "pads": pads,
    }))
    .unwrap()
}

fn pad(at: (f64, f64), size: (f64, f64), rotation: Option<f64>) -> serde_json::Value {
    let mut pad = serde_json::json!({
        "id": format!("{}:{}", at.0, at.1), "number": "1", "shape": "rect",
        "at": {"x": at.0, "y": at.1}, "size": {"x": size.0, "y": size.1},
    });
    if let Some(rotation) = rotation {
        pad["rotation"] = rotation.into();
    }
    pad
}

fn rect(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Vec<Vec2> {
    vec![
        Vec2 { x: min_x, y: min_y },
        Vec2 { x: max_x, y: min_y },
        Vec2 { x: max_x, y: max_y },
        Vec2 { x: min_x, y: max_y },
    ]
}

fn assert_rect(actual: &ResolvedCourtyard<'_>, expected: &[Vec2], case: &str) {
    assert_eq!(actual.points.len(), expected.len(), "{case}");
    for (a, e) in actual.points.iter().zip(expected) {
        assert!(
            (a.x - e.x).abs() < 1e-9 && (a.y - e.y).abs() < 1e-9,
            "{case}: {a:?} != {e:?}"
        );
    }
}

/// `(name, definition, part keycap, expected source, expected points)`.
type Case = (
    &'static str,
    PartDefinition,
    Option<Vec2>,
    CourtyardSource,
    Vec<Vec2>,
);

#[test]
fn effective_courtyard_resolves_every_source() {
    let square = [(-3.0, -1.5), (3.0, -1.5), (3.0, 1.5), (-3.0, 1.5)];
    let one_pad = serde_json::json!([pad((-1.5, 0.0), (1.0, 1.0), None)]);
    let cases: Vec<Case> = vec![
        (
            "authored polygon is preserved",
            definition("passive", &square, one_pad.clone()),
            Some(Vec2 { x: 40.0, y: 40.0 }),
            CourtyardSource::Authored,
            rect(-3.0, -1.5, 3.0, 1.5),
        ),
        (
            "utility never infers",
            definition("utility", &[], one_pad.clone()),
            None,
            CourtyardSource::Missing,
            vec![],
        ),
        (
            "switch with a small pad keeps its 14 mm housing",
            definition("switch", &[], one_pad.clone()),
            None,
            CourtyardSource::Inferred,
            rect(-7.0, -7.0, 7.0, 7.0),
        ),
        (
            "switch pad beyond the housing widens it by pad + 0.25",
            definition(
                "switch",
                &[],
                serde_json::json!([pad((-7.0, 0.0), (1.0, 1.0), None)]),
            ),
            None,
            CourtyardSource::Inferred,
            rect(-7.75, -7.0, 7.0, 7.0),
        ),
        (
            "switch keycap unions rotated pads + 0.25",
            definition(
                "switch",
                &[],
                serde_json::json!([pad((-9.5, 0.0), (2.0, 1.0), Some(90.0))]),
            ),
            Some(Vec2 { x: 18.0, y: 18.0 }),
            CourtyardSource::Inferred,
            rect(-10.25, -9.0, 9.0, 9.0),
        ),
        (
            "non-switch pad-only uses rotated pad bounds + 0.25",
            definition(
                "passive",
                &[],
                serde_json::json!([
                    pad((-2.0, 0.0), (2.0, 1.0), Some(90.0)),
                    pad((2.0, 0.0), (2.0, 1.0), None),
                ]),
            ),
            None,
            CourtyardSource::Inferred,
            rect(-2.75, -1.25, 3.25, 1.25),
        ),
        (
            "bare part is missing",
            definition("passive", &[], serde_json::json!([])),
            None,
            CourtyardSource::Missing,
            vec![],
        ),
    ];
    for (case, definition, keycap, source, expected) in cases {
        let resolved = definition.effective_courtyard(keycap);
        assert_eq!(resolved.source, source, "{case}");
        assert_rect(&resolved, &expected, case);
    }
}

#[test]
fn authored_courtyard_is_borrowed_and_part_keycap_overrides_definition() {
    let square = [(-3.0, -1.5), (3.0, -1.5), (3.0, 1.5), (-3.0, 1.5)];
    let authored = definition("passive", &square, serde_json::json!([]));
    let resolved = authored.effective_courtyard(None);
    assert!(
        matches!(resolved.points, Cow::Borrowed(points) if std::ptr::eq(points, authored.courtyard.as_slice()))
    );

    let mut keyed = definition("custom", &[], serde_json::json!([]));
    keyed.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
    assert_rect(
        &keyed.effective_courtyard(Some(Vec2 { x: 36.0, y: 18.0 })),
        &rect(-18.0, -9.0, 18.0, 9.0),
        "part keycap wins",
    );
    assert_rect(
        &keyed.effective_courtyard(Some(Vec2 {
            x: f64::NAN,
            y: 18.0,
        })),
        &[],
        "a non-finite part keycap is ignored, not replaced by the definition one",
    );
}

#[test]
fn visual_only_reads_the_part_property() {
    let part = |properties: serde_json::Value| -> Part {
        serde_json::from_value(serde_json::json!({
            "id": "p", "definitionId": "def", "reference": "P1",
            "pose": {"at": {"x": 0, "y": 0}, "rotation": 0}, "side": "front",
            "properties": properties,
        }))
        .unwrap()
    };
    assert!(part(serde_json::json!({"visualOnly": true})).is_visual_only());
    assert!(!part(serde_json::json!({"visualOnly": false})).is_visual_only());
    assert!(!part(serde_json::json!({"visualOnly": "true"})).is_visual_only());
    assert!(!part(serde_json::json!({})).is_visual_only());
}

#[test]
fn effective_courtyard_handles_degenerate_and_non_finite_inputs() {
    let one_pad = serde_json::json!([pad((0.0, 0.0), (2.0, 2.0), None)]);
    // 1–2 point authored courtyard falls back to inferred.
    let two_pts = definition("passive", &[(0.0, 0.0), (1.0, 0.0)], one_pad);
    let resolved = two_pts.effective_courtyard(None);
    assert_eq!(resolved.source, CourtyardSource::Inferred);
    assert_rect(&resolved, &rect(-1.25, -1.25, 1.25, 1.25), "2-pt fallback");

    // Negative / non-finite pad sizes and non-finite rotation are skipped.
    let mut bad_pads = definition(
        "passive",
        &[],
        serde_json::json!([pad((0.0, 0.0), (-2.0, 2.0), None)]),
    );
    bad_pads.pads[0].rotation = Some(f64::NAN);
    assert_eq!(
        bad_pads.effective_courtyard(None).source,
        CourtyardSource::Missing
    );

    // Overflowing pad coordinates do not produce infinite corners.
    let overflow = definition(
        "passive",
        &[],
        serde_json::json!([pad((1.5e308, 0.0), (1e308, 2.0), None)]),
    );
    assert_eq!(
        overflow.effective_courtyard(None).source,
        CourtyardSource::Missing
    );

    // Negative switch keycap falls back to 14 mm housing.
    let sw = definition("switch", &[], serde_json::json!([]));
    assert_rect(
        &sw.effective_courtyard(Some(Vec2 { x: -18.0, y: 18.0 })),
        &rect(-7.0, -7.0, 7.0, 7.0),
        "negative switch keycap falls back to 14 mm housing",
    );
}
