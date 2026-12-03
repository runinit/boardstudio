//! Shared 2D axis-aligned bounding-box accumulator used by canvas fit and navigation helpers.

use boardstudio_model::model::{Contour, Pose2, Vec2};

/// Axis-aligned 2D bounding box accumulator `(min_x, max_x, min_y, max_y)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds2(Option<(f64, f64, f64, f64)>);

impl Bounds2 {
    pub const fn new() -> Self {
        Self(None)
    }

    pub fn include_xy(&mut self, x: f64, y: f64) {
        self.0 = Some(self.0.map_or((x, x, y, y), |(x0, x1, y0, y1)| {
            (x0.min(x), x1.max(x), y0.min(y), y1.max(y))
        }));
    }

    pub fn include_point(&mut self, pt: Vec2) {
        self.include_xy(pt.x, pt.y);
    }

    pub fn include_local_point(&mut self, pose: Pose2, mirrored: bool, pt: Vec2) {
        let lx = if mirrored { -pt.x } else { pt.x };
        let (sin, cos) = pose.rotation.to_radians().sin_cos();
        self.include_xy(
            pose.at.x + lx * cos - pt.y * sin,
            pose.at.y + lx * sin + pt.y * cos,
        );
    }

    pub fn include_rotated_rect(&mut self, pose: Pose2, size: Vec2) {
        let (hx, hy) = (size.x / 2.0, size.y / 2.0);
        let (sin, cos) = pose.rotation.to_radians().sin_cos();
        for (lx, ly) in [(-hx, -hy), (-hx, hy), (hx, -hy), (hx, hy)] {
            self.include_xy(
                pose.at.x + lx * cos - ly * sin,
                pose.at.y + lx * sin + ly * cos,
            );
        }
    }

    pub fn include_contours<'a>(&mut self, contours: impl IntoIterator<Item = &'a Contour>) {
        for contour in contours {
            for pt in &contour.points {
                self.include_point(*pt);
            }
        }
    }

    pub const fn into_tuple(self) -> Option<(f64, f64, f64, f64)> {
        self.0
    }

    pub fn pad(self, margin: f64) -> Option<(f64, f64, f64, f64)> {
        self.0
            .map(|(x0, x1, y0, y1)| (x0 - margin, x1 + margin, y0 - margin, y1 + margin))
    }

    pub fn pad_or(self, default: (f64, f64, f64, f64), margin: f64) -> (f64, f64, f64, f64) {
        let (x0, x1, y0, y1) = self.0.unwrap_or(default);
        (x0 - margin, x1 + margin, y0 - margin, y1 + margin)
    }

    pub fn aspect(bounds: (f64, f64, f64, f64), surface: (f64, f64)) -> (f64, f64, f64, f64) {
        let (x0, x1, y0, y1) = bounds;
        let ratio = surface.0.max(1.0) / surface.1.max(1.0);
        let w = (x1 - x0).max((y1 - y0) * ratio);
        let h = (y1 - y0).max((x1 - x0) / ratio);
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        (cx - w * 0.5, cx + w * 0.5, cy - h * 0.5, cy + h * 0.5)
    }
}
