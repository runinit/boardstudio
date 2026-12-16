use boardstudio_model::model::*;

fn part_endpoint(id: &str) -> ConstraintEndpoint {
    ConstraintEndpoint::Part {
        part_id: id.to_owned(),
    }
}

fn held(axes: Option<OffsetAxes>, x: f64, rotation: f64) -> Constraint {
    let relation = match axes {
        Some(OffsetAxes::Board) => ConstraintRelation::Offset {
            offset: Vec2 { x, y: -4.0 },
            rotation,
        },
        Some(OffsetAxes::Part) => ConstraintRelation::PartOffset {
            offset: Vec2 { x, y: -4.0 },
            rotation,
        },
        None => ConstraintRelation::MirrorLine {
            at: Vec2 { x, y: 0.0 },
            angle: 90.0,
        },
    };
    Constraint::Framed {
        id: "c".into(),
        source: part_endpoint("a"),
        target: part_endpoint("b"),
        relation,
    }
}

#[test]
fn offset_builds_the_kind_its_axes_name_and_carries_every_field() {
    let offset = Vec2 { x: 3.0, y: -4.0 };
    let build = |axes| {
        Constraint::offset(
            axes,
            "c".into(),
            part_endpoint("a"),
            part_endpoint("b"),
            offset,
            5.0,
        )
    };
    assert_eq!(
        build(OffsetAxes::Board),
        Constraint::Framed {
            id: "c".into(),
            source: part_endpoint("a"),
            target: part_endpoint("b"),
            relation: ConstraintRelation::Offset {
                offset,
                rotation: 5.0
            },
        }
    );
    assert_eq!(
        build(OffsetAxes::Part),
        Constraint::Framed {
            id: "c".into(),
            source: part_endpoint("a"),
            target: part_endpoint("b"),
            relation: ConstraintRelation::PartOffset {
                offset,
                rotation: 5.0
            },
        }
    );
}

#[test]
fn offset_axes_and_numbers_read_both_offset_kinds_and_nothing_for_a_mirror() {
    let numbers = Some((Vec2 { x: 1.0, y: -4.0 }, 5.0));
    let board = held(Some(OffsetAxes::Board), 1.0, 5.0);
    let part = held(Some(OffsetAxes::Part), 1.0, 5.0);
    let mirror = held(None, 1.0, 5.0);
    assert_eq!(board.offset_axes(), Some(OffsetAxes::Board));
    assert_eq!(part.offset_axes(), Some(OffsetAxes::Part));
    assert_eq!(mirror.offset_axes(), None);
    assert_eq!(board.offset_numbers(), numbers);
    assert_eq!(part.offset_numbers(), numbers);
    assert_eq!(mirror.offset_numbers(), None);
    assert!(!board.is_mirror() && !part.is_mirror() && mirror.is_mirror());
}

#[test]
fn framed_records_reject_legacy_kinds_at_the_wire() {
    for kind in ["offset", "part-offset", "mirror"] {
        let value = serde_json::json!({
            "kind": kind,
            "id": "c",
            "sourcePartId": "a",
            "targetPartId": "b",
            "offset": {"x": 1.0, "y": 0.0},
            "rotation": 0.0,
        });
        assert!(
            serde_json::from_value::<Constraint>(value).is_err(),
            "{kind} must not deserialize as a Constraint"
        );
    }
    let framed = serde_json::json!({
        "kind": "framed",
        "id": "c",
        "source": {"kind": "part", "partId": "a"},
        "target": {"kind": "part", "partId": "b"},
        "relation": {"kind": "offset", "offset": {"x": 1.0, "y": -4.0}, "rotation": 5.0},
    });
    assert!(serde_json::from_value::<Constraint>(framed).is_ok());
}

#[test]
fn a_non_finite_number_in_any_kind_is_not_finite() {
    for axes in [Some(OffsetAxes::Board), Some(OffsetAxes::Part), None] {
        assert!(held(axes, 1.0, 5.0).is_finite(), "{axes:?} finite");
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!held(axes, bad, 5.0).is_finite(), "{axes:?} x {bad}");
        }
    }
    for axes in [OffsetAxes::Board, OffsetAxes::Part] {
        assert!(
            !held(Some(axes), 1.0, f64::NAN).is_finite(),
            "{axes:?} rotation"
        );
    }
}
