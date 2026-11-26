use super::*;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn fit_camera_centres_on_the_target_and_zooms_to_the_tighter_axis() {
    let bounds = (-100.0, 100.0, -100.0, 100.0);
    let fit = fit_camera(bounds, bounds, (800.0, 600.0), 40.0).expect("finite inputs fit");
    // The 240x240 canvas is widened to the 4:3 surface; the height is the binding axis.
    let expected_zoom = 240.0 / 224.0 * (600.0 - 40.0 - 24.0 - 24.0) / 600.0;
    assert!(close(fit.zoom, expected_zoom));
    assert!(close(fit.center.x, 0.0));
    // The toolbar shifts the visible centre down by half the inset difference.
    assert!(close(fit.center.y, 20.0 * 240.0 / expected_zoom / 600.0));

    let smaller = fit_camera(bounds, (-10.0, 10.0, -10.0, 10.0), (800.0, 600.0), 40.0).unwrap();
    assert!(
        smaller.zoom > fit.zoom,
        "a smaller target is zoomed in further"
    );
    let tiny = fit_camera(
        (0.0, 0.0, 0.0, 0.0),
        (0.0, 1e9, 0.0, 1e9),
        (800.0, 600.0),
        0.0,
    )
    .unwrap();
    assert_eq!(tiny.zoom, 0.01, "zoom never drops below the floor");
}

#[test]
fn fit_camera_refuses_non_finite_or_empty_surfaces() {
    let bounds = (0.0, 10.0, 0.0, 10.0);
    assert!(fit_camera(bounds, bounds, (0.0, 600.0), 0.0).is_none());
    assert!(fit_camera(bounds, bounds, (800.0, -1.0), 0.0).is_none());
    assert!(fit_camera(bounds, bounds, (800.0, 600.0), f64::NAN).is_none());
    assert!(fit_camera((f64::INFINITY, 1.0, 0.0, 1.0), bounds, (800.0, 600.0), 0.0).is_none());
}

#[test]
fn a_wheel_anchor_at_the_view_centre_keeps_the_camera_centred_at_any_zoom() {
    let bounds = (0.0, 100.0, 0.0, 100.0);
    let anchor = WheelAnchor {
        world: Vec2 { x: 50.0, y: 50.0 },
        x_fraction: 0.5,
        y_fraction: 0.5,
    };
    for zoom in [0.5, 1.0, 2.0, 4.0] {
        let centre = zoom_center_for_anchor(bounds, anchor, zoom);
        assert!(close(centre.x, 0.0) && close(centre.y, 0.0), "zoom {zoom}");
    }
    let edge = WheelAnchor {
        x_fraction: 0.0,
        ..anchor
    };
    let moved = zoom_center_for_anchor(bounds, edge, 2.0);
    assert!(moved.x > 0.0, "an off-centre anchor pans toward the cursor");
}

#[test]
fn a_flush_without_samples_has_no_zoom_to_apply() {
    let mut burst = WheelZoomCoalescer::new();
    assert_eq!(burst.coalesced_zoom(1.0, 1.0), None);
    assert!(burst.take_batch().is_none());
    assert!(!burst.is_flush_scheduled());
}
