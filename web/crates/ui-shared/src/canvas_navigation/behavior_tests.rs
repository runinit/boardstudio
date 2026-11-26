use super::*;

#[test]
fn panning_moves_the_centre_against_the_drag_in_world_units() {
    let start = Vec2 { x: 10.0, y: 20.0 };
    let centre = CanvasNavigationState::pan_center(start, (40.0, 20.0), 2.0).unwrap();
    assert_eq!((centre.x, centre.y), (-10.0, 30.0));
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(CanvasNavigationState::pan_center(start, (1.0, 1.0), scale).is_none());
    }
}
