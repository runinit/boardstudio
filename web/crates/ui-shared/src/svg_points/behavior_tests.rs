use super::*;

#[test]
fn polygon_points_join_x_y_pairs_with_spaces() {
    assert_eq!(polygon_points(&[]), "");
    let points = [Vec2 { x: 0.0, y: 1.5 }, Vec2 { x: -2.0, y: 3.0 }];
    assert_eq!(polygon_points(&points), "0,1.5 -2,3");
}
