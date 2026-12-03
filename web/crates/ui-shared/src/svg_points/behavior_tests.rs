use super::*;

#[test]
fn polygon_points_join_x_y_pairs_with_spaces() {
    assert_eq!(polygon_points(&[]), "");
    let points = [Vec2 { x: 0.0, y: 1.5 }, Vec2 { x: -2.0, y: 3.0 }];
    assert_eq!(polygon_points(&points), "0,1.5 -2,3");
    assert_eq!(polygon_points_joined(&points, "L"), "0,1.5L-2,3");
    assert_eq!(join_xy_pairs([(1.0, 2.0), (3.0, 4.0)], " "), "1,2 3,4");
}

#[test]
fn polygon_points_display_simplifies_dense_collinear_contours() {
    let mut ring = Vec::new();
    for i in 0..40 {
        ring.push(Vec2 {
            x: i as f64 * 0.5,
            y: 0.0,
        });
    }
    ring.push(Vec2 { x: 20.0, y: 10.0 });
    ring.push(Vec2 { x: 0.0, y: 10.0 });
    let raw_count = polygon_points(&ring).split_whitespace().count();
    let display_count = polygon_points_display(&ring).split_whitespace().count();
    assert_eq!(raw_count, 42);
    assert!(
        display_count <= 5,
        "expected dense collinear edge to collapse, got {display_count} vertices"
    );
}
