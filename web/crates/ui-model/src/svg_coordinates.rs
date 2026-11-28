//! Maps pointer positions on a letterboxed SVG canvas to model coordinates.
use boardstudio_model::model::Vec2;
use boardstudio_web_host::dom::{self, Element};

pub struct PointerLocation {
    pub world: Vec2,
    pub x_fraction: f64,
    pub y_fraction: f64,
}

pub fn coordinates(
    svg: Option<&Element>,
    client_x: i32,
    client_y: i32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<Vec2> {
    coordinates_at_with_scale(svg, client_x, client_y, x, y, width, height).map(|(world, _)| world)
}

pub fn coordinates_at(
    svg: Option<&Element>,
    client_x: i32,
    client_y: i32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<Vec2> {
    coordinates_at_with_scale(svg, client_x, client_y, x, y, width, height).map(|(world, _)| world)
}

pub fn coordinates_with_scale(
    svg: Option<&Element>,
    client_x: i32,
    client_y: i32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<(Vec2, f64)> {
    coordinates_at_with_scale(svg, client_x, client_y, x, y, width, height)
}

pub fn coordinates_at_with_scale(
    svg: Option<&Element>,
    client_x: i32,
    client_y: i32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<(Vec2, f64)> {
    let rect = dom::client_rect(svg?)?;
    let scale = rect_scale(rect, width, height)?;
    pointer_location(rect, client_x, client_y, x, y, width, height)
        .map(|location| (location.world, scale))
}

fn rect_scale(rect: (f64, f64, f64, f64), width: f64, height: f64) -> Option<f64> {
    let (_, _, rect_width, rect_height) = rect;
    let scale = (rect_width / width).min(rect_height / height);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Some(scale)
}

pub fn pointer_location(
    rect: (f64, f64, f64, f64),
    client_x: i32,
    client_y: i32,
    view_x: f64,
    view_y: f64,
    width: f64,
    height: f64,
) -> Option<PointerLocation> {
    let (rect_left, rect_top, rect_width, rect_height) = rect;
    if rect_width <= 0.0 || rect_height <= 0.0 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (rect_width / width).min(rect_height / height);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let content_width = width * scale;
    let content_height = height * scale;
    let left = rect_left + (rect_width - content_width) * 0.5;
    let top = rect_top + (rect_height - content_height) * 0.5;
    let x_fraction = (f64::from(client_x) - left) / content_width;
    let y_fraction = (f64::from(client_y) - top) / content_height;
    Some(PointerLocation {
        world: Vec2 {
            x: view_x + x_fraction * width,
            y: -(view_y + y_fraction * height),
        },
        x_fraction,
        y_fraction,
    })
}

/// Canonical 2D forward projection: world point (y up) to CSS pixels in a
/// letterboxed surface of `(sw, sh)` showing SVG view `(vx, vy, vw, vh)`.
/// Inverse of [`pointer_location`] with rect `(0, 0, sw, sh)` up to client-pixel rounding.
pub fn project_2d_world_point(
    pt: Vec2,
    (vx, vy, vw, vh): (f64, f64, f64, f64),
    (sw, sh): (f64, f64),
) -> Option<(f64, f64)> {
    if ![pt.x, pt.y, vx, vy, vw, vh, sw, sh]
        .into_iter()
        .all(f64::is_finite)
        || vw <= 0.0
        || vh <= 0.0
        || sw <= 0.0
        || sh <= 0.0
    {
        return None;
    }
    let scale = (sw / vw).min(sh / vh);
    let pad_x = (sw - vw * scale) * 0.5;
    let pad_y = (sh - vh * scale) * 0.5;
    Some((pad_x + (pt.x - vx) * scale, pad_y + (-pt.y - vy) * scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_2d_world_point_roundtrips_through_pointer_location() {
        let view: (f64, f64, f64, f64) = (10.0, -50.0, 200.0, 100.0);
        let size: (f64, f64) = (800.0, 600.0);
        let scale: f64 = (size.0 / view.2).min(size.1 / view.3);
        for pt in [
            Vec2 { x: 10.0, y: 50.0 },
            Vec2 { x: 210.0, y: -50.0 },
            Vec2 { x: 110.0, y: 0.0 },
            Vec2 { x: 55.5, y: 12.25 },
        ] {
            let (sx, sy) = project_2d_world_point(pt, view, size).expect("projects");
            let back = pointer_location(
                (0.0, 0.0, size.0, size.1),
                sx.round() as i32,
                sy.round() as i32,
                view.0,
                view.1,
                view.2,
                view.3,
            )
            .expect("inverts")
            .world;
            assert!(
                (back.x - pt.x).abs() < 0.6 / scale,
                "x round-trip: {pt:?} -> ({sx}, {sy}) -> {back:?}"
            );
            assert!(
                (back.y - pt.y).abs() < 0.6 / scale,
                "y round-trip: {pt:?} -> ({sx}, {sy}) -> {back:?}"
            );
        }
        assert!(
            project_2d_world_point(Vec2 { x: 0.0, y: 0.0 }, (0.0, 0.0, 0.0, 100.0), size).is_none()
        );
    }
}
