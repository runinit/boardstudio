//! Local SVG camera math for previews that own no workspace camera.
use crate::layout_camera::{MAX_ZOOM, MIN_ZOOM};

type Rect = (f64, f64, f64, f64);

/// Zoom plus the view-box shift (in view-box units) from the base framing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalCamera {
    pub zoom: f64,
    pub offset: (f64, f64),
}

impl Default for LocalCamera {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            offset: (0.0, 0.0),
        }
    }
}

/// The view box shown for `camera` over the `base` framing.
#[must_use]
pub fn view_of(base: Rect, camera: LocalCamera) -> Rect {
    let (x, y, w, h) = base;
    let (vw, vh) = (w / camera.zoom, h / camera.zoom);
    (
        x + (w - vw) / 2.0 + camera.offset.0,
        y + (h - vh) / 2.0 + camera.offset.1,
        vw,
        vh,
    )
}

/// Pixels per view-box unit under `xMidYMid meet`.
fn fit_scale(client: Rect, view: Rect) -> Option<f64> {
    let scale = (client.2 / view.2).min(client.3 / view.3);
    (scale.is_finite() && scale > 0.0).then_some(scale)
}

/// The camera after dragging `delta_px` from `start`, so content follows the pointer.
#[must_use]
pub fn panned(base: Rect, start: LocalCamera, client: Rect, delta_px: (f64, f64)) -> LocalCamera {
    let Some(scale) = fit_scale(client, view_of(base, start)) else {
        return start;
    };
    LocalCamera {
        offset: (
            start.offset.0 - delta_px.0 / scale,
            start.offset.1 - delta_px.1 / scale,
        ),
        ..start
    }
}

/// The camera at `zoom`, keeping the view-box point under `pointer_px` fixed.
#[must_use]
pub fn zoomed_at(
    base: Rect,
    from: LocalCamera,
    client: Rect,
    pointer_px: (f64, f64),
    zoom: f64,
) -> LocalCamera {
    let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    let view = view_of(base, from);
    let Some(scale) = fit_scale(client, view) else {
        return LocalCamera { zoom, ..from };
    };
    let content_left = client.0 + (client.2 - view.2 * scale) / 2.0;
    let content_top = client.1 + (client.3 - view.3 * scale) / 2.0;
    let anchor = (
        view.0 + (pointer_px.0 - content_left) / scale,
        view.1 + (pointer_px.1 - content_top) / scale,
    );
    let target = LocalCamera {
        zoom,
        offset: (0.0, 0.0),
    };
    let unshifted = view_of(base, target);
    let Some(next_scale) = fit_scale(client, unshifted) else {
        return target;
    };
    let next_left = client.0 + (client.2 - unshifted.2 * next_scale) / 2.0;
    let next_top = client.1 + (client.3 - unshifted.3 * next_scale) / 2.0;
    LocalCamera {
        zoom,
        offset: (
            anchor.0 - (pointer_px.0 - next_left) / next_scale - unshifted.0,
            anchor.1 - (pointer_px.1 - next_top) / next_scale - unshifted.1,
        ),
    }
}

#[cfg(test)]
fn parse_view_box(view_box: &str) -> Option<Rect> {
    let mut values = view_box
        .split_whitespace()
        .map(|part| part.parse::<f64>().ok().filter(|value| value.is_finite()));
    let rect = (
        values.next()??,
        values.next()??,
        values.next()??,
        values.next()??,
    );
    (values.next().is_none() && rect.2 > 0.0 && rect.3 > 0.0).then_some(rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Rect = (-50.0, -25.0, 100.0, 50.0);
    // A 400x200 canvas shows the base at 4 px per unit.
    const CLIENT: Rect = (10.0, 20.0, 400.0, 200.0);

    #[test]
    fn default_camera_shows_the_base_framing_and_zoom_shrinks_it_about_the_center() {
        assert_eq!(view_of(BASE, LocalCamera::default()), BASE);
        let view = view_of(
            BASE,
            LocalCamera {
                zoom: 2.0,
                offset: (0.0, 0.0),
            },
        );
        assert_eq!(view, (-25.0, -12.5, 50.0, 25.0));
    }

    #[test]
    fn dragging_moves_content_with_the_pointer() {
        let camera = panned(BASE, LocalCamera::default(), CLIENT, (40.0, -20.0));
        // Content moved right/up on screen, so the view box moves left/down.
        assert_eq!(camera.offset, (-10.0, 5.0));
        assert_eq!(view_of(BASE, camera).0, -60.0);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor_fixed_and_clamps() {
        let from = LocalCamera::default();
        let pointer = (110.0, 70.0);
        let to = zoomed_at(BASE, from, CLIENT, pointer, 2.0);
        let (view, next) = (view_of(BASE, from), view_of(BASE, to));
        let world = |view: Rect| {
            let scale = fit_scale(CLIENT, view).unwrap();
            let left = CLIENT.0 + (CLIENT.2 - view.2 * scale) / 2.0;
            let top = CLIENT.1 + (CLIENT.3 - view.3 * scale) / 2.0;
            (
                view.0 + (pointer.0 - left) / scale,
                view.1 + (pointer.1 - top) / scale,
            )
        };
        let (a, b) = (world(view), world(next));
        assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
        assert_eq!(zoomed_at(BASE, from, CLIENT, pointer, 99.0).zoom, MAX_ZOOM);
        assert_eq!(zoomed_at(BASE, from, CLIENT, pointer, 0.0).zoom, MIN_ZOOM);
    }

    #[test]
    fn view_boxes_parse_strictly() {
        assert_eq!(parse_view_box("-50 -25 100 50"), Some(BASE));
        for bad in ["", "1 2 3", "1 2 3 4 5", "a 2 3 4", "0 0 0 5"] {
            assert_eq!(parse_view_box(bad), None, "{bad:?}");
        }
    }
}
