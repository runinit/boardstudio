use std::ops::Range;
use three_d::Vec3;

const HEIGHT_FALLOFF: f32 = 0.09;
const MIN_COVERAGE: f32 = 0.28;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const SHADOW_FALLOFF_CAP: f32 = (1.0 / MIN_COVERAGE - 1.0) / HEIGHT_FALLOFF;

#[cfg(test)]
pub(crate) fn rasterize_contact_shadow(
    triangles: impl Iterator<Item = [Vec3; 3]>,
    min_z: f32,
    bounds: [f32; 4],
    size: usize,
) -> Vec<u8> {
    if size == 0 {
        return Vec::new();
    }
    let mut grid = vec![0.0; size * size];
    let raster = ShadowRaster::new(min_z, bounds, size);
    raster.accumulate(&mut grid, triangles);
    finish_shadow(&mut grid, &mut vec![0.0; size * size], size)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct ShadowRaster {
    min_z: f32,
    bounds: [f32; 4],
    size: usize,
}

/// Owned by the uploaded mesh. Replacing its geometry drops this footprint.
pub(crate) struct ShadowFootprint {
    raster: ShadowRaster,
    offset: Vec3,
    pixels: Vec<f32>,
}

impl ShadowFootprint {
    pub(crate) fn matches(&self, raster: ShadowRaster, offset: Vec3) -> bool {
        self.raster == raster && self.offset == offset
    }
}

fn average_height(a: f32, b: f32, c: f32) -> f32 {
    (a + b + c) * (1.0 / 3.0)
}

fn coverage(avg_z: f32, min_z: f32) -> f32 {
    let dz = (avg_z - min_z).max(0.0);
    ((1.0 / (1.0 + dz * HEIGHT_FALLOFF) - MIN_COVERAGE) / (1.0 - MIN_COVERAGE)).clamp(0.0, 1.0)
}

impl ShadowRaster {
    pub(crate) fn new(min_z: f32, bounds: [f32; 4], size: usize) -> Self {
        Self {
            min_z,
            bounds,
            size,
        }
    }

    fn pixel_ranges(&self, (low, high): (Vec3, Vec3)) -> (Range<usize>, Range<usize>) {
        let [x, y, w, h] = self.bounds;
        let limit = self.size as f32;
        let range = |low: f32, high: f32, origin: f32, span: f32| {
            let scale = limit / span.max(1e-3);
            let begin = ((low - origin) * scale - 0.5).ceil().clamp(0., limit) as usize;
            let end = (((high - origin) * scale - 0.5).floor() + 1.).clamp(0., limit) as usize;
            begin..end
        };
        (range(low.x, high.x, x, w), range(low.y, high.y, y, h))
    }

    /// Bounds must enclose finite vertices after any translation-only pose
    /// (rounded `p + offset` is monotone in `p`). The rounded additions and
    /// positive multiply in average_height are monotone in each operand, and
    /// coverage decreases with height. Test the unblurred maximum directly.
    pub(crate) fn covered(
        &self,
        grid: &[f32],
        bounds: (Vec3, Vec3),
        triangle_count: usize,
    ) -> bool {
        let (low, high) = bounds;
        let [x, y, w, h] = self.bounds;
        let limit = self.size as f32;
        let min_height = average_height(low.z, low.z, low.z);
        let max_height = average_height(high.z, high.z, high.z);
        if !(self.min_z.is_finite()
            && self.bounds.iter().all(|value| value.is_finite())
            && w > 0.
            && h > 0.
            && min_height.is_finite()
            && max_height.is_finite()
            && low.x >= x
            && low.y >= y
            && (high.x - x) * (limit / w.max(1e-3)) < limit
            && (high.y - y) * (limit / h.max(1e-3)) < limit)
        {
            return false;
        }
        let (cols, rows) = self.pixel_ranges(bounds);
        let area = cols.len() * rows.len();
        if area == 0 || area >= triangle_count {
            return false;
        }
        let weight = coverage(min_height, self.min_z);
        rows.into_iter().all(|row| {
            let start = row * self.size;
            grid[start + cols.start..start + cols.end]
                .iter()
                .all(|&pixel| pixel >= weight)
        })
    }

    /// Merge an already-cached [`ShadowFootprint`] into `grid` without touching triangles.
    pub(crate) fn merge_footprint(
        &self,
        grid: &mut [f32],
        bounds: (Vec3, Vec3),
        footprint: &ShadowFootprint,
    ) {
        let (cols, rows) = self.pixel_ranges(bounds);
        if cols.is_empty() || rows.is_empty() {
            return;
        }
        let row_range = |row| row * self.size + cols.start..row * self.size + cols.end;
        for (row, coverage) in rows.zip(footprint.pixels.chunks_exact(cols.len())) {
            for (dst, &src) in grid[row_range(row)].iter_mut().zip(coverage) {
                *dst = dst.max(src);
            }
        }
    }

    /// Cache dense geometry under a translation-only pose (`offset`, zero when
    /// unposed) when its projected footprint costs less to retain and merge
    /// than walking the triangle soup. `bounds` are the translated bounds.
    /// Scratch rows use the original raster coordinates to keep the
    /// pixel-center arithmetic exact.
    pub(crate) fn accumulate_mesh(
        &self,
        grid: &mut [f32],
        scratch: &mut [f32],
        triangles: &[[Vec3; 3]],
        offset: Vec3,
        bounds: (Vec3, Vec3),
        cached: &mut Option<ShadowFootprint>,
    ) {
        let (cols, rows) = self.pixel_ranges(bounds);
        let area = cols.len() * rows.len();
        if area == 0 {
            return;
        }
        let posed = || triangles.iter().map(move |t| t.map(|p| p + offset));
        if triangles.len() <= area {
            self.accumulate(grid, posed());
            return;
        }
        let row_range = |row| row * self.size + cols.start..row * self.size + cols.end;
        if cached
            .as_ref()
            .is_none_or(|entry| !entry.matches(*self, offset))
        {
            for row in rows.clone() {
                scratch[row_range(row)].fill(0.);
            }
            self.accumulate(scratch, posed());
            let mut pixels = Vec::with_capacity(area);
            for row in rows.clone() {
                pixels.extend_from_slice(&scratch[row_range(row)]);
            }
            *cached = Some(ShadowFootprint {
                raster: *self,
                offset,
                pixels,
            });
        }
        if let Some(footprint) = cached {
            self.merge_footprint(grid, bounds, footprint);
        }
    }

    pub(crate) fn accumulate(&self, grid: &mut [f32], triangles: impl Iterator<Item = [Vec3; 3]>) {
        let Self {
            min_z,
            bounds,
            size,
        } = *self;
        let [min_x, min_y, span_x, span_y] = bounds;
        let inv_x = (size as f32) / span_x.max(1e-3);
        let inv_y = (size as f32) / span_y.max(1e-3);
        // Triangles entirely above the falloff cap fade to zero coverage.
        let z_cap = min_z + SHADOW_FALLOFF_CAP;

        for [a, b, c] in triangles {
            if a.z.min(b.z).min(c.z) > z_cap {
                continue;
            }
            let ax = (a.x - min_x) * inv_x;
            let ay = (a.y - min_y) * inv_y;
            let bx = (b.x - min_x) * inv_x;
            let by = (b.y - min_y) * inv_y;
            let cx = (c.x - min_x) * inv_x;
            let cy = (c.y - min_y) * inv_y;

            let tri_min_x = ax.min(bx).min(cx);
            let tri_max_x = ax.max(bx).max(cx);
            let tri_min_y = ay.min(by).min(cy);
            let tri_max_y = ay.max(by).max(cy);
            if tri_max_x < 0.0
                || tri_min_x >= size as f32
                || tri_max_y < 0.0
                || tri_min_y >= size as f32
            {
                continue;
            }
            let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
            if area.abs() < 1e-4 {
                continue;
            }
            let avg_z = average_height(a.z, b.z, c.z);
            let weight = coverage(avg_z, min_z);
            if weight <= 0.0 {
                continue;
            }
            let sign = if area > 0.0 { 1.0 } else { -1.0 };

            // Exact pixel-center bounds: pixel `px` is covered only when its
            // center `px + 0.5` lies inside the triangle extent. Pixels outside
            // fail the edge tests below, so iterating them only burns sub-texel
            // fill work; the raster output is bit-identical.
            let x0 = (tri_min_x - 0.5).ceil().max(0.0) as isize;
            let x1 = (tri_max_x - 0.5).floor().min((size - 1) as f32) as isize;
            let y0 = (tri_min_y - 0.5).ceil().max(0.0) as isize;
            let y1 = (tri_max_y - 0.5).floor().min((size - 1) as f32) as isize;
            if x0 > x1 || y0 > y1 {
                continue;
            }
            let (x0, x1, y0, y1) = (x0 as usize, x1 as usize, y0 as usize, y1 as usize);

            // Edge functions seeded at the left pixel center, then stepped by
            // dE/dx across the row instead of re-evaluating the full products.
            let e0_dx = -(by - ay) * sign;
            let e1_dx = -(cy - by) * sign;
            let e2_dx = -(ay - cy) * sign;
            let x_left = x0 as f32 + 0.5;
            for py in y0..=y1 {
                let y = py as f32 + 0.5;
                let row = py * size;
                let mut e0 = ((bx - ax) * (y - ay) - (by - ay) * (x_left - ax)) * sign;
                let mut e1 = ((cx - bx) * (y - by) - (cy - by) * (x_left - bx)) * sign;
                let mut e2 = ((ax - cx) * (y - cy) - (ay - cy) * (x_left - cx)) * sign;
                for px in x0..=x1 {
                    if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                        let cell = &mut grid[row + px];
                        if weight > *cell {
                            *cell = weight;
                        }
                    }
                    e0 += e0_dx;
                    e1 += e1_dx;
                    e2 += e2_dx;
                }
            }
        }
    }
}

pub(crate) fn finish_shadow(grid: &mut [f32], scratch: &mut [f32], size: usize) -> Vec<u8> {
    // Three-pass separable box blur approximates a smooth Gaussian contact shadow.
    for radius in [4_isize, 3, 2] {
        blur_horizontal(grid, scratch, size, radius);
        blur_vertical(scratch, grid, size, radius);
    }

    // Texture2D::fill reverses image rows. Supply the highest world Y first
    // so the uploaded texture's lowest V samples the lowest world Y.
    grid.chunks_exact(size)
        .rev()
        .flatten()
        .copied()
        .map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
        .collect()
}

fn blur_horizontal(src: &[f32], dst: &mut [f32], size: usize, radius: isize) {
    let inv = 1.0 / (2 * radius + 1) as f32;
    let last = (size - 1) as isize;
    for y in 0..size {
        let row = y * size;
        let mut sum = 0.0_f32;
        for dx in -radius..=radius {
            sum += src[row + dx.clamp(0, last) as usize];
        }
        dst[row] = sum * inv;
        for x in 1..size {
            let add = (x as isize + radius).clamp(0, last) as usize;
            let sub = (x as isize - radius - 1).clamp(0, last) as usize;
            sum += src[row + add] - src[row + sub];
            dst[row + x] = sum * inv;
        }
    }
}

fn blur_vertical(src: &[f32], dst: &mut [f32], size: usize, radius: isize) {
    let inv = 1.0 / (2 * radius + 1) as f32;
    let last = (size - 1) as isize;
    for x in 0..size {
        let mut sum = 0.0_f32;
        for dy in -radius..=radius {
            sum += src[dy.clamp(0, last) as usize * size + x];
        }
        dst[x] = sum * inv;
        for y in 1..size {
            let add = (y as isize + radius).clamp(0, last) as usize;
            let sub = (y as isize - radius - 1).clamp(0, last) as usize;
            sum += src[add * size + x] - src[sub * size + x];
            dst[y * size + x] = sum * inv;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn culls_degenerate_vertical_and_outside_triangles_while_keeping_fine_meshes() {
        let horizontal = [[4., 4., 0.], [20., 4., 0.], [4., 20., 0.]].map(Vec3::from);
        let culled = [
            [[20., 20., 0.], [20., 30., 0.], [20., 30., 6.]],
            [[28.1, 28.1, 0.], [28.101, 28.101, 0.], [28.102, 28.102, 0.]],
            [[40., 4., 0.], [50., 4., 0.], [40., 14., 0.]],
        ]
        .map(|triangle| triangle.map(Vec3::from));
        let rasterize = |extra: &[[Vec3; 3]]| {
            rasterize_contact_shadow(
                std::iter::once(horizontal).chain(extra.iter().copied()),
                0.0,
                [0.0, 0.0, 32.0, 32.0],
                32,
            )
        };
        let footprint = rasterize(&[]);
        assert!(footprint.iter().any(|pixel| *pixel > 128));
        assert_eq!(rasterize(&culled), footprint);

        // A finely subdivided horizontal quad whose triangles are individually
        // < 0.25 texel^2 must still cast a solid footprint collectively.
        let mut fine_tris = Vec::new();
        let steps = 40;
        let x0 = 10.0_f32;
        let step = 8.0_f32 / steps as f32;
        for iy in 0..steps {
            for ix in 0..steps {
                let px0 = x0 + ix as f32 * step;
                let px1 = px0 + step;
                let py0 = x0 + iy as f32 * step;
                let py1 = py0 + step;
                fine_tris.push([
                    Vec3::new(px0, py0, 0.0),
                    Vec3::new(px1, py0, 0.0),
                    Vec3::new(px1, py1, 0.0),
                ]);
                fine_tris.push([
                    Vec3::new(px0, py0, 0.0),
                    Vec3::new(px1, py1, 0.0),
                    Vec3::new(px0, py1, 0.0),
                ]);
            }
        }
        let fine_pixels =
            rasterize_contact_shadow(fine_tris.into_iter(), 0.0, [0.0, 0.0, 32.0, 32.0], 32);
        let coarse_pixels = rasterize_contact_shadow(
            [
                [
                    Vec3::new(10.0, 10.0, 0.0),
                    Vec3::new(18.0, 10.0, 0.0),
                    Vec3::new(18.0, 18.0, 0.0),
                ],
                [
                    Vec3::new(10.0, 10.0, 0.0),
                    Vec3::new(18.0, 18.0, 0.0),
                    Vec3::new(10.0, 18.0, 0.0),
                ],
            ]
            .into_iter(),
            0.0,
            [0.0, 0.0, 32.0, 32.0],
            32,
        );
        let center = fine_pixels[(31 - 14) * 32 + 14];
        assert!(
            center > 120,
            "expected fine mesh shadow coverage, got {center}"
        );
        assert_eq!(fine_pixels, coarse_pixels);
    }

    #[test]
    fn retained_footprints_match_fresh_coverage_across_edits_and_reframing() {
        // Two disconnected islands leave an opening inside the mesh AABB.
        let left = [[-6., -3., 1.], [-3., -3., 1.], [-4., 3., 2.]].map(Vec3::from);
        let right = [[2., -2., 4.], [5., -2., 3.], [3., 2., 4.]].map(Vec3::from);
        let dense: Vec<_> = [left, right].into_iter().cycle().take(400).collect();
        let bounds = (Vec3::new(-6., -3., 1.), Vec3::new(5., 3., 4.));
        let mut cached = None;
        for (min_z, rect, offset, size) in [
            (0., [-8., -8., 16., 16.], 0., 16),
            (0., [-8., -8., 16., 16.], 2., 16),
            (-2., [-8., -8., 16., 16.], 2., 16),
            (-2., [-7.25, -6., 19., 13.], 2., 16),
            (-2., [-3.5, -2.5, 15., 14.], 1., 32),
            (-2., [-3.5, -2.5, 15., 14.], 1., 16),
        ] {
            let edited = left.map(|p| p + Vec3::new(offset, 0., -1.));
            let raster = ShadowRaster::new(min_z, rect, size);
            let mut expected = vec![0.; size * size];
            raster.accumulate(&mut expected, dense.iter().copied().chain([edited]));
            let mut grid = vec![0.; size * size];
            let mut scratch = vec![9.; size * size];
            raster.accumulate(&mut grid, [edited].into_iter());
            raster.accumulate_mesh(
                &mut grid,
                &mut scratch,
                &dense,
                Vec3::new(0., 0., 0.),
                bounds,
                &mut cached,
            );
            assert!(cached.is_some());
            assert_eq!(grid, expected);
            assert_eq!(
                finish_shadow(&mut grid, &mut scratch, size),
                finish_shadow(&mut expected, &mut vec![0.; size * size], size)
            );
        }
    }

    #[test]
    fn translated_footprints_match_posed_triangles_and_invalidate_on_new_offsets() {
        // Board-placed models keep board-local vertices under a translation
        // (`pcb_transform`); their retained footprint must equal rasterizing
        // the translated soup and refresh when the translation changes.
        let tri = [[-3., -2., 1.], [3., -2., 1.], [0., 3., 2.]].map(Vec3::from);
        let dense: Vec<_> = std::iter::repeat_n(tri, 400).collect();
        let local = (Vec3::new(-3., -2., 1.), Vec3::new(3., 3., 2.));
        let raster = ShadowRaster::new(-2., [-8., -8., 16., 16.], 16);
        let mut cached = None;
        for offset in [
            Vec3::new(0., 0., -1.6),
            Vec3::new(0., 0., -1.6),
            Vec3::new(1.5, -0.5, -3.2),
        ] {
            let mut expected = vec![0.; 16 * 16];
            raster.accumulate(&mut expected, dense.iter().map(|t| t.map(|p| p + offset)));
            let mut grid = vec![0.; 16 * 16];
            raster.accumulate_mesh(
                &mut grid,
                &mut vec![7.; 16 * 16],
                &dense,
                offset,
                (local.0 + offset, local.1 + offset),
                &mut cached,
            );
            assert!(cached.as_ref().is_some_and(|c| c.matches(raster, offset)));
            assert_eq!(grid, expected);
        }
    }

    #[test]
    fn coverage_proof_preserves_raw_maximum_with_slopes_and_holes() {
        let size = 32;
        let raster = ShadowRaster::new(0., [0., 0., 32., 32.], size);
        let [a, b, c, d] = [
            [4.5, 6.5, 1.125],
            [20.5, 6.5, 6.5],
            [20.5, 20.5, 2.25],
            [4.5, 20.5, 3.75],
        ]
        .map(Vec3::from);
        let flat = |point: Vec3| Vec3::new(point.x, point.y, 0.);
        let dense: Vec<_> = [[a, b, c], [a, c, d]]
            .into_iter()
            .cycle()
            .take(800)
            .collect();
        let bounds = (a, Vec3::new(c.x, c.y, b.z));
        for hole in [false, true] {
            let mut grid = vec![0.; size * size];
            raster.accumulate(
                &mut grid,
                [[a, b, c].map(flat), [a, c, d].map(flat)].into_iter(),
            );
            if hole {
                grid[9 * size + 12] = 0.;
            }
            let mut expected = grid.clone();
            raster.accumulate(&mut expected, dense.iter().copied());
            let covered = raster.covered(&grid, bounds, dense.len());
            assert_eq!(covered, !hole);
            if !covered {
                raster.accumulate_mesh(
                    &mut grid,
                    &mut vec![0.; size * size],
                    &dense,
                    Vec3::new(0., 0., 0.),
                    bounds,
                    &mut None,
                );
            }
            assert!(
                grid.iter()
                    .map(|v| v.to_bits())
                    .eq(expected.iter().map(|v| v.to_bits()))
            );
        }
    }

    #[test]
    fn coverage_proof_declines_clipped_expensive_and_uncertain_rectangles() {
        let raster = ShadowRaster::new(0., [0., 0., 32., 32.], 32);
        let grid = vec![1.; 32 * 32];
        let low = Vec3::new(4., 5., 1.);
        let high = Vec3::new(20., 22., 2.);
        for (bounds, triangles) in [
            ((Vec3::new(-0.125, low.y, low.z), high), 800),
            ((low, Vec3::new(32., high.y, high.z)), 800),
            ((low, Vec3::new(high.x, high.y, f32::INFINITY)), 800),
            ((low, Vec3::new(high.x, high.y, f32::MAX)), 800),
            ((low, high), 129),
            ((low, low), 800),
        ] {
            assert!(!raster.covered(&grid, bounds, triangles));
        }
        assert!(raster.covered(&grid, (low, high), 800));
        let near = ShadowRaster::new(-1., [0., 0., 32., 32.], 32);
        let middle_coverage = vec![coverage(3., -1.); 32 * 32];
        assert!(!near.covered(&middle_coverage, (low, high), 800));
    }

    #[test]
    fn uploaded_shadow_stays_on_the_low_y_side_of_an_asymmetric_footprint() {
        let size = 64;
        let [a, b, c, d] = [
            [14.0, 6.0, 0.0],
            [50.0, 6.0, 0.0],
            [50.0, 24.0, 0.0],
            [14.0, 24.0, 0.0],
        ]
        .map(Vec3::from);
        let pixels = rasterize_contact_shadow(
            [[a, b, c], [a, c, d]].into_iter(),
            0.0,
            [0.0, 0.0, 64.0, 64.0],
            size,
        );
        // Sample in increasing world Y after the upload's row flip.
        let sample = |x: usize, y: usize| pixels[(size - 1 - y) * size + x];
        assert!(sample(32, 14) > 200);
        assert_eq!(sample(32, 49), 0);
    }

    #[test]
    fn wall_and_z_cap_prefiltering_and_coverage_order_match_unfiltered_grid_bit_identically() {
        let size = 64;
        let bounds = [0.0, 0.0, 64.0, 64.0];
        let min_z = 0.0_f32;
        let cap = min_z + SHADOW_FALLOFF_CAP;
        let raster = ShadowRaster::new(min_z, bounds, size);

        // Low wide base slab at z=0..0.5 covering [10..50, 10..50].
        let base_tris = vec![
            [[10., 10., 0.], [50., 10., 0.], [50., 50., 0.]].map(Vec3::from),
            [[10., 10., 0.], [50., 50., 0.], [10., 50., 0.]].map(Vec3::from),
        ];

        // Dense upper mesh with:
        // - horizontal caps inside [14..44, 14..44] at z=2.0 (covered by base),
        // - vertical walls (two vertices sharing XY),
        // - triangles strictly above SHADOW_FALLOFF_CAP (z > cap),
        // - plus an uncovered wing [52..60, 20..30] at z=1.0.
        let mut dense_tris = Vec::new();
        for i in 0..400 {
            let x = 14.0 + (i % 20) as f32 * 1.1;
            let y = 14.0 + (i / 20) as f32 * 1.1;
            dense_tris
                .push([[x, y, 2.0], [x + 1.0, y, 2.0], [x + 1.0, y + 1.0, 2.0]].map(Vec3::from));
            // Vertical wall sharing XY on edge (x, y).
            dense_tris.push([[x, y, 2.0], [x, y, 4.0], [x + 1.0, y, 4.0]].map(Vec3::from));
            // Above Z cap.
            let high_z = cap + 5.0;
            dense_tris
                .push([[x, y, high_z], [x + 1.0, y, high_z], [x, y + 1.0, high_z]].map(Vec3::from));
        }
        let wing_tris: Vec<[Vec3; 3]> = (0..150)
            .flat_map(|i| {
                let x = 52.0 + (i % 10) as f32 * 0.7;
                let y = 20.0 + (i / 10) as f32 * 0.6;
                [
                    [[x, y, 1.0], [x + 0.5, y, 1.0], [x, y + 0.5, 1.0]].map(Vec3::from),
                    // Vertical wall + above-cap tri on the uncovered wing too.
                    [[x, y, 1.0], [x, y, 5.0], [x + 0.5, y, 5.0]].map(Vec3::from),
                    [
                        [x, y, cap + 3.0],
                        [x + 0.5, y, cap + 3.0],
                        [x, y + 0.5, cap + 3.0],
                    ]
                    .map(Vec3::from),
                ]
            })
            .collect();

        // Reference: unfiltered, no coverage skip.
        let mut expected_grid = vec![0.0; size * size];
        raster.accumulate(
            &mut expected_grid,
            base_tris
                .iter()
                .chain(&dense_tris)
                .chain(&wing_tris)
                .copied(),
        );
        let expected_pixels = finish_shadow(
            &mut expected_grid.clone(),
            &mut vec![0.0; size * size],
            size,
        );

        // Prefiltered + coverage-first order (dense covered mesh skipped, uncovered wing prefiltered).
        let is_wall = |[a, b, c]: &[Vec3; 3]| {
            (a.x == b.x && a.y == b.y) || (b.x == c.x && b.y == c.y) || (a.x == c.x && a.y == c.y)
        };
        let prefilter = |tris: &[[Vec3; 3]]| -> Vec<[Vec3; 3]> {
            tris.iter()
                .copied()
                .filter(|t| !is_wall(t) && t[0].z.min(t[1].z).min(t[2].z) <= cap)
                .collect()
        };

        let mut fast_grid = vec![0.0; size * size];
        let mut scratch = vec![0.0; size * size];
        raster.accumulate(&mut fast_grid, base_tris.iter().copied());

        let dense_bounds = (Vec3::new(14., 14., 2.0), Vec3::new(38.5, 38.5, cap + 5.0));
        assert!(raster.covered(&fast_grid, dense_bounds, dense_tris.len()));
        if !raster.covered(&fast_grid, dense_bounds, dense_tris.len()) {
            let filtered = prefilter(&dense_tris);
            raster.accumulate_mesh(
                &mut fast_grid,
                &mut scratch,
                &filtered,
                Vec3::new(0., 0., 0.),
                dense_bounds,
                &mut None,
            );
        }

        let wing_bounds = (Vec3::new(52.0, 20.0, 1.0), Vec3::new(59.0, 29.0, cap + 3.0));
        assert!(!raster.covered(&fast_grid, wing_bounds, wing_tris.len()));
        let filtered_wing = prefilter(&wing_tris);
        let mut cached_wing = None;
        raster.accumulate_mesh(
            &mut fast_grid,
            &mut scratch,
            &filtered_wing,
            Vec3::new(0., 0., 0.),
            wing_bounds,
            &mut cached_wing,
        );
        assert!(cached_wing.is_some());

        assert!(
            fast_grid
                .iter()
                .map(|v| v.to_bits())
                .eq(expected_grid.iter().map(|v| v.to_bits())),
            "raw contact-shadow grid must be bit-identical after prefiltering and coverage skip"
        );
        let fast_pixels = finish_shadow(&mut fast_grid, &mut scratch, size);
        assert_eq!(fast_pixels, expected_pixels);
    }
}
