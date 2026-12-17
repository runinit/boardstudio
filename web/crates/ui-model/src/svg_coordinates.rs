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

#[cfg(test)]
mod tests {
}
