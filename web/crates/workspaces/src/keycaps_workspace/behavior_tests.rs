use super::*;
use crate::keycaps_scene::{KeycapsKey, LegendSource};
use boardstudio_model::model::{KeycapBoardSettings, Pose2, Vec2};

fn key(id: &str, x: f64, y: f64, rotation: f64) -> KeycapsKey {
    KeycapsKey {
        id: id.into(),
        reference: id.into(),
        pose: Pose2 {
            at: Vec2 { x, y },
            rotation,
        },
        size: Vec2 { x: 10.0, y: 10.0 },
        color: "#fff".into(),
        legend_color: "#000".into(),
        legend: "".into(),
        legend_source: LegendSource::Binding,
        binding_label: "".into(),
        search_text: String::new(),
    }
}

#[test]
fn keycap_bounds_cover_keys_and_contours_or_nothing() {
    let view = |keys| KeycapsView {
        board_id: "b".into(),
        board_settings: KeycapBoardSettings::default(),
        keys,
        matrices: vec![],
        assigned_count: 0,
    };
    assert_eq!(keycaps_bounds(&view(vec![]), &[]), None);
    assert_eq!(
        keycaps_bounds(
            &view(vec![key("a", 0.0, 0.0, 0.0), key("b", 20.0, 0.0, 0.0)]),
            &[]
        ),
        Some((-5.0, 25.0, -5.0, 5.0))
    );
    let contour = Contour {
        points: vec![Vec2 { x: -50.0, y: 40.0 }],
        hole: false,
    };
    let (min_x, _, _, max_y) =
        keycaps_bounds(&view(vec![key("a", 0.0, 0.0, 0.0)]), &[contour]).unwrap();
    assert_eq!((min_x, max_y), (-50.0, 40.0));
}
