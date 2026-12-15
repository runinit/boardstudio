use super::*;
use crate::test_support::{assert_close, battery as battery_fixture};

fn cell(angle_deg: f64) -> MechanicalBattery {
    MechanicalBattery {
        at: Vec2 { x: 1.0, y: 2.0 },
        cable_exit: Vec2 { x: 21.0, y: 2.0 },
        size: Vec3 {
            x: 20.0,
            y: 10.0,
            z: 6.0,
        },
        cable_width: Some(2.0),
        angle_deg,
        recess_in_wedge: true,
        follow_underside: false,
        recess_in_floor: false,
        preset: None,
        placement: BatteryPlacement::Manual,
    }
}

#[test]
fn local_frame_is_exact_identity_at_zero_and_orthonormal_when_rotated() {
    assert_eq!(
        battery_local_frame(0.0),
        (Vec2 { x: 1.0, y: 0.0 }, Vec2 { x: 0.0, y: 1.0 },)
    );
    let (x_axis, y_axis) = battery_local_frame(90.0);
    assert_close(x_axis.x, 0.0);
    assert_close(x_axis.y, 1.0);
    assert_close(y_axis.x, -1.0);
    assert_close(y_axis.y, 0.0);
    let (x_axis, y_axis) = battery_local_frame(30.0);
    let theta = 30.0f64.to_radians();
    assert_close(x_axis.x, theta.cos());
    assert_close(x_axis.y, theta.sin());
    assert_close(y_axis.x, -theta.sin());
    assert_close(y_axis.y, theta.cos());
}

#[test]
fn edge_exits_keep_placement_order_and_rotate_with_the_cell() {
    let at = Vec2 { x: 1.0, y: 2.0 };
    let size = Vec2 { x: 20.0, y: 10.0 };
    let straight = battery_edge_exits(at, size, 0.0, 2.0);
    assert_eq!(
        straight,
        [
            Vec2 { x: 13.0, y: 2.0 },
            Vec2 { x: -11.0, y: 2.0 },
            Vec2 { x: 1.0, y: 9.0 },
            Vec2 { x: 1.0, y: -5.0 },
        ]
    );
    let rotated = battery_edge_exits(at, size, 90.0, 2.0);
    assert_close(rotated[0].x, 1.0);
    assert_close(rotated[0].y, 14.0);
    assert_close(rotated[1].x, 1.0);
    assert_close(rotated[1].y, -10.0);
    assert_close(rotated[2].x, -6.0);
    assert_close(rotated[2].y, 2.0);
    assert_close(rotated[3].x, 8.0);
    assert_close(rotated[3].y, 2.0);
}

#[test]
fn rotated_envelope_matches_the_rotated_cell_corners() {
    let mut battery = cell(0.0);
    assert_eq!(
        battery_envelope(&battery, 0.0),
        crate::geometry2d::rect_corners(Vec2 { x: -9.0, y: -3.0 }, Vec2 { x: 11.0, y: 7.0 },)
            .to_vec()
    );
    battery.angle_deg = 90.0;
    let envelope = battery_envelope(&battery, 0.0);
    for (actual, expected) in envelope.iter().zip([
        Vec2 { x: 6.0, y: -8.0 },
        Vec2 { x: 6.0, y: 12.0 },
        Vec2 { x: -4.0, y: 12.0 },
        Vec2 { x: -4.0, y: -8.0 },
    ]) {
        assert_close(actual.x, expected.x);
        assert_close(actual.y, expected.y);
    }
}

#[test]
fn rotated_battery_exit_rotates_the_exit_about_the_cell() {
    let mut battery = cell(0.0);
    battery.at = Vec2 { x: 0.0, y: 0.0 };
    battery.cable_exit = Vec2 { x: 12.0, y: 0.0 };
    assert_eq!(
        rotated_battery_exit(&battery, 0.0),
        Vec2 { x: 12.0, y: 0.0 }
    );
    let rotated = rotated_battery_exit(&battery, 90.0);
    assert_close(rotated.x, 0.0);
    assert_close(rotated.y, 12.0);
    battery.angle_deg = 90.0;
    assert_close(rotated_battery_exit(&battery, 90.0).x, 12.0);
    assert_close(rotated_battery_exit(&battery, 90.0).y, 0.0);
}

#[test]
fn rotated_battery_exit_preserves_rotate_point_order_at_non_axis_angle() {
    let mut battery = cell(0.0);
    battery.at = Vec2 { x: 1.3, y: 2.7 };
    battery.cable_exit = Vec2 { x: 13.9, y: 4.1 };
    let rel = Vec2 {
        x: battery.cable_exit.x - battery.at.x,
        y: battery.cable_exit.y - battery.at.y,
    };
    let (sin, cos) = 30.0_f64.to_radians().sin_cos();
    let rot = crate::geometry2d::rotate_point(rel, sin, cos);
    let expected = Vec2 {
        x: battery.at.x + rot.x,
        y: battery.at.y + rot.y,
    };
    assert_eq!(rotated_battery_exit(&battery, 30.0), expected);
}

#[test]
fn resized_battery_exit_keeps_the_same_cell_edge_after_rotation() {
    let mut battery = cell(0.0);
    battery.at = Vec2 { x: 0.0, y: 0.0 };
    battery.cable_exit = Vec2 { x: 12.0, y: 0.0 };
    let resized = Vec3 {
        x: 30.0,
        y: 10.0,
        z: 6.0,
    };
    let axis_aligned = resized_battery_exit(&battery, resized);
    assert_close(axis_aligned.x, 17.0);
    assert_close(axis_aligned.y, 0.0);
    battery.angle_deg = 90.0;
    battery.cable_exit = Vec2 { x: 0.0, y: 12.0 };
    let rotated = resized_battery_exit(&battery, resized);
    assert_close(rotated.x, 0.0);
    assert_close(rotated.y, 17.0);
    battery.cable_exit = Vec2 { x: 1.0, y: 2.0 };
    assert_eq!(
        resized_battery_exit(&battery, resized),
        Vec2 { x: 1.0, y: 2.0 }
    );
}

#[test]
fn rotated_keepout_uses_world_cable_exit_and_a_convex_envelope() {
    let mut battery = battery_fixture();
    battery.angle_deg = 45.0;
    battery.cable_exit = Vec2 { x: 40.0, y: 3.0 };
    let keepout = battery_keepout(&battery, 0.4);
    assert!(keepout.len() >= 4);
    assert!(crate::geometry2d::polygon_within_contours(
        &keepout,
        &[Contour {
            hole: false,
            points: crate::test_support::rect_points(-200.0, -200.0, 200.0, 200.0),
        }]
    ));
    let (_, max) = crate::geometry2d::points_bounds(&keepout);
    assert!(max.x >= 40.4);
    assert!(max.y >= 3.4);
}

#[test]
fn sloped_battery_envelope_and_keepout_enclose_all_eight_tilted_corners() {
    let margin = 0.3;
    let assert_encloses = |typing_deg: f64, tenting_deg: f64, angle_deg: f64| {
        let mut battery = battery_fixture();
        battery.angle_deg = angle_deg;
        battery.follow_underside = true;
        let sloped = SlopedUnderside::from_tilt_angles(
            typing_deg,
            tenting_deg,
            Vec2 { x: 0.0, y: 0.0 },
            Vec2 { x: 100.0, y: 60.0 },
            0.0,
        )
        .expect("tilted plane");
        let env = sloped_battery_envelope(&battery, &sloped, margin);
        let keepout = effective_battery_keepout(&battery, Some(&sloped), margin);
        let pose = sloped.battery_pose_on_floor(&battery, 0.0);
        for poly in [&env, &keepout] {
            for sx in [-1.0, 1.0] {
                for sy in [-1.0, 1.0] {
                    for sz in [-1.0, 1.0] {
                        let corner = pose.transform_point(Vec3 {
                            x: sx * battery.size.x / 2.0,
                            y: sy * battery.size.y / 2.0,
                            z: sz * battery.size.z / 2.0,
                        });
                        let xy = Vec2 {
                            x: corner.x,
                            y: corner.y,
                        };
                        assert!(
                            boardstudio_contracts::polygon_contains(poly, xy),
                            "tilted ({typing_deg}, {tenting_deg}, yaw {angle_deg}) corner {xy:?} outside polygon"
                        );
                        let dist = crate::geometry2d::point_ring_distance(xy, poly);
                        assert!(
                            dist >= margin - 1e-6,
                            "tilted ({typing_deg}, {tenting_deg}, yaw {angle_deg}) corner {xy:?} distance {dist} < {margin}"
                        );
                    }
                }
            }
        }
    };

    assert_encloses(6.0, 0.0, 0.0);
    assert_encloses(0.0, 10.0, 0.0);
    assert_encloses(0.0, -10.0, 0.0);
    assert_encloses(6.0, 8.0, 30.0);

    let battery = battery_fixture();
    assert_eq!(
        effective_battery_envelope(&battery, None, margin),
        battery_envelope(&battery, margin)
    );
    assert_eq!(
        effective_battery_keepout(&battery, None, margin),
        battery_keepout(&battery, margin)
    );
}

#[test]
fn effective_battery_access_envelope_rotates_cable_exit_box_with_yaw() {
    let mut battery = battery_fixture();
    // Zero height collapses the 8 tilted corners onto the 4 planar corners so
    // this test isolates the cable-exit clearance box orientation at 45 deg yaw.
    battery.size.z = 0.0;
    battery.follow_underside = true;
    battery.recess_in_wedge = true;
    battery.angle_deg = 45.0;
    let (x_axis, _) = battery_local_frame(battery.angle_deg);
    battery.cable_exit = Vec2 {
        x: battery.at.x + x_axis.x * (battery.size.x / 2.0 + 4.0),
        y: battery.at.y + x_axis.y * (battery.size.x / 2.0 + 4.0),
    };
    let tiny_slope = SlopedUnderside::from_tilt_angles(
        0.001,
        0.0,
        Vec2 { x: 0.0, y: 0.0 },
        Vec2 { x: 100.0, y: 100.0 },
        0.0,
    )
    .expect("tiny slope");
    let sloped_keepout = effective_battery_keepout(&battery, Some(&tiny_slope), 0.5);
    let flat_keepout = battery_keepout(&battery, 0.5);
    let area = |pts: &[Vec2]| boardstudio_contracts::polygon_signed_area(pts).abs();
    assert!(
        (area(&sloped_keepout) - area(&flat_keepout)).abs() < 1e-3,
        "sloped cable exit box at 45 deg should match rotated flat keepout area: sloped={} flat={}",
        area(&sloped_keepout),
        area(&flat_keepout),
    );
}
