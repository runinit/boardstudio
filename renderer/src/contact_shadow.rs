use three_d::Vec3;

const HEIGHT_FALLOFF: f32 = 0.09;
const MIN_COVERAGE: f32 = 0.28;
#[cfg(target_arch = "wasm32")]
pub(crate) const SHADOW_FALLOFF_CAP: f32 = (1.0 / MIN_COVERAGE - 1.0) / HEIGHT_FALLOFF;

pub(crate) fn rasterize_contact_shadow(
    triangles: impl Iterator<Item = [Vec3; 3]>,
    min_z: f32,
    bounds: [f32; 4],
    size: usize,
) -> Vec<[u8; 4]> {
    if size == 0 {
        return Vec::new();
    }
    let [min_x, min_y, span_x, span_y] = bounds;
    let inv_x = (size as f32) / span_x.max(1e-3);
    let inv_y = (size as f32) / span_y.max(1e-3);
    let mut grid = vec![0.0_f32; size * size];

    for [a, b, c] in triangles {
        let ax = (a.x - min_x) * inv_x;
        let ay = (a.y - min_y) * inv_y;
        let bx = (b.x - min_x) * inv_x;
        let by = (b.y - min_y) * inv_y;
        let cx = (c.x - min_x) * inv_x;
        let cy = (c.y - min_y) * inv_y;

        let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        if area.abs() < 0.25 {
            continue;
        }
        let min_x = ax.min(bx).min(cx);
        let max_x = ax.max(bx).max(cx);
        let min_y = ay.min(by).min(cy);
        let max_y = ay.max(by).max(cy);
        if max_x < 0.0 || min_x >= size as f32 || max_y < 0.0 || min_y >= size as f32 {
            continue;
        }
        let avg_z = (a.z + b.z + c.z) * (1.0 / 3.0);
        let dz = (avg_z - min_z).max(0.0);
        let weight = (1.0 / (1.0 + dz * HEIGHT_FALLOFF)).clamp(MIN_COVERAGE, 1.0);
        let sign = if area > 0.0 { 1.0 } else { -1.0 };

        let x0 = min_x.floor().max(0.0) as usize;
        let x1 = max_x.ceil().min((size - 1) as f32) as usize;
        let y0 = min_y.floor().max(0.0) as usize;
        let y1 = max_y.ceil().min((size - 1) as f32) as usize;

        for py in y0..=y1 {
            let y = py as f32 + 0.5;
            let row = py * size;
            for px in x0..=x1 {
                let x = px as f32 + 0.5;
                let e0 = ((bx - ax) * (y - ay) - (by - ay) * (x - ax)) * sign;
                let e1 = ((cx - bx) * (y - by) - (cy - by) * (x - bx)) * sign;
                let e2 = ((ax - cx) * (y - cy) - (ay - cy) * (x - cx)) * sign;
                if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                    let cell = &mut grid[row + px];
                    if weight > *cell {
                        *cell = weight;
                    }
                }
            }
        }
    }

    // Three-pass separable box blur approximates a smooth Gaussian contact shadow.
    let mut scratch = vec![0.0_f32; size * size];
    for radius in [4_isize, 3, 2] {
        blur_horizontal(&grid, &mut scratch, size, radius);
        blur_vertical(&scratch, &mut grid, size, radius);
    }

    // Texture2D::fill reverses image rows. Supply the highest world Y first
    // so the uploaded texture's lowest V samples the lowest world Y.
    grid.chunks_exact(size)
        .rev()
        .flatten()
        .copied()
        .map(|v| {
            let byte = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            [byte, byte, byte, 255]
        })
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
    fn culls_sub_texel_vertical_and_outside_triangles() {
        let horizontal = [[4., 4., 0.], [20., 4., 0.], [4., 20., 0.]].map(Vec3::from);
        let culled = [
            [[20., 20., 0.], [20., 30., 0.], [20., 30., 6.]],
            [[28.1, 28.1, 0.], [28.72, 28.48, 0.], [28.48, 28.72, 0.]],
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
        assert!(footprint.iter().any(|pixel| pixel[0] > 128));
        assert_eq!(rasterize(&culled), footprint);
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
        let sample = |x: usize, y: usize| pixels[(size - 1 - y) * size + x][0];
        assert!(sample(32, 14) > 200);
        assert_eq!(sample(32, 49), 0);
    }
}
