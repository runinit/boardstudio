use super::*;
use crate::keymap::view::KeymapKey;
use boardstudio_model::model::{Pose2, Vec2};

fn key(id: &str, x: f64, rotation: f64) -> KeymapKey {
    KeymapKey {
        id: id.into(),
        reference: id.into(),
        pose: Pose2 {
            at: Vec2 { x, y: 0.0 },
            rotation,
        },
        binding_title: "".into(),
        color: "#fff".into(),
        size: Vec2 { x: 10.0, y: 10.0 },
        search_index: String::new(),
    }
}

#[test]
fn selected_bounds_cover_only_the_selected_keys_including_rotation() {
    let view = KeymapView {
        layers: vec![],
        keys: vec![
            key("a", 0.0, 0.0),
            key("b", 100.0, 90.0),
            key("c", 500.0, 0.0),
        ],
    };
    let selection = |ids: &[&str]| {
        ids.iter()
            .map(|id| (*id).to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(selected_bounds(&view, &selection(&[])), None);
    let (x0, x1, y0, y1) = selected_bounds(&view, &selection(&["a", "b"])).unwrap();
    assert!((x0 + 5.0).abs() < 1e-9 && (x1 - 105.0).abs() < 1e-9);
    assert!((y0 + 5.0).abs() < 1e-9 && (y1 - 5.0).abs() < 1e-9);
}
