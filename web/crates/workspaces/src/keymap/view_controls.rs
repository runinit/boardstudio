use super::view::KeymapView;
pub use boardstudio_web_ui_shared::layout_camera::fit_camera;
use std::collections::BTreeSet;

pub fn selected_bounds(
    view: &KeymapView,
    selected_ids: &BTreeSet<String>,
) -> Option<(f64, f64, f64, f64)> {
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    for key in view
        .keys
        .iter()
        .filter(|k| selected_ids.contains(k.id.as_ref()))
    {
        let (sin, cos) = key.pose.rotation.to_radians().sin_cos();
        let (hx, hy) = (key.size.x / 2.0, key.size.y / 2.0);
        for (lx, ly) in [(-hx, -hy), (-hx, hy), (hx, -hy), (hx, hy)] {
            let (x, y) = (
                key.pose.at.x + lx * cos - ly * sin,
                key.pose.at.y + lx * sin + ly * cos,
            );
            bounds = Some(bounds.map_or((x, x, y, y), |(x0, x1, y0, y1)| {
                (x0.min(x), x1.max(x), y0.min(y), y1.max(y))
            }));
        }
    }
    bounds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_camera_frames_valid_bounds_and_rejects_degenerate() {
        let fit = fit_camera(
            (-50.0, 50.0, -50.0, 50.0),
            (-9.0, 9.0, -9.0, 9.0),
            (800.0, 600.0),
            48.0,
        )
        .expect("fit");
        assert!(fit.zoom.is_finite() && fit.zoom > 0.0);
        assert!(
            fit_camera(
                (-50.0, 50.0, -50.0, 50.0),
                (-9.0, 9.0, -9.0, 9.0),
                (0.0, 600.0),
                48.0
            )
            .is_none()
        );
    }
}
