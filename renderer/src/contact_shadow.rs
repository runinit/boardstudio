use three_d::Vec3;

const HEIGHT_FALLOFF: f32 = 0.09;
const MIN_COVERAGE: f32 = 0.28;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const SHADOW_FALLOFF_CAP: f32 = (1.0 / MIN_COVERAGE - 1.0) / HEIGHT_FALLOFF;

/// Test entry point with owned scratch buffers; production calls
/// `rasterize_contact_shadow_into` with the `GroundStage` reuse buffers.
#[cfg(test)]
pub(crate) fn rasterize_contact_shadow(
    triangles: impl Iterator<Item = [Vec3; 3]>,
    min_z: f32,
    bounds: [f32; 4],
    size: usize,
) -> Vec<u8> {
    let mut grid = vec![0.0_f32; size * size];
    let mut scratch = vec![0.0_f32; size * size];
    rasterize_contact_shadow_into(triangles, min_z, bounds, size, &mut grid, &mut scratch)
}

/// Single-channel (`R8`) rasterization; the ground shader already samples `.r`.
/// `grid`/`scratch` are caller-owned buffers reused across frames so
/// rasterization allocates only the returned bytes.
pub(crate) fn rasterize_contact_shadow_into(
    triangles: impl Iterator<Item = [Vec3; 3]>,
    min_z: f32,
    bounds: [f32; 4],
    size: usize,
    grid: &mut [f32],
    scratch: &mut [f32],
) -> Vec<u8> {
    if size == 0 || grid.len() < size * size || scratch.len() < size * size {
        return Vec::new();
    }
    let grid = &mut grid[..size * size];
    let scratch = &mut scratch[..size * size];
    grid.fill(0.0);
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
        let avg_z = (a.z + b.z + c.z) * (1.0 / 3.0);
        let dz = (avg_z - min_z).max(0.0);
        // Remap the falloff so coverage reaches 0 exactly at the cull cap:
        // clamping to MIN_COVERAGE made triangles pop 0.28 -> 0 at the cap.
        let weight = ((1.0 / (1.0 + dz * HEIGHT_FALLOFF) - MIN_COVERAGE) / (1.0 - MIN_COVERAGE))
            .clamp(0.0, 1.0);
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
}
