use std::ops::Range;
use three_d::{CpuMesh, Indices, Positions, Vec3};

const HEIGHT_FALLOFF: f32 = 0.09;
const MIN_COVERAGE: f32 = 0.28;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const SHADOW_FALLOFF_CAP: f32 = (1.0 / MIN_COVERAGE - 1.0) / HEIGHT_FALLOFF;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BoardShadowCaps {
    pub(crate) cap_indices: usize,
    pub(crate) top_z: f32,
    pub(crate) bottom_z: f32,
}

impl BoardShadowCaps {
    fn from_parts(
        cap_indices: usize,
        total_indices: usize,
        top_z: Option<f32>,
        bottom_z: Option<f32>,
    ) -> Option<Self> {
        if cap_indices == 0
            || !cap_indices.is_multiple_of(3)
            || cap_indices.checked_mul(2).is_none_or(|n| n > total_indices)
        {
            return None;
        }
        let top_z = top_z?;
        let bottom_z = bottom_z?;
        (top_z.is_finite() && bottom_z.is_finite()).then_some(Self {
            cap_indices,
            top_z,
            bottom_z,
        })
    }

    pub(crate) fn from_cpu_mesh(mesh: &CpuMesh, cap_index_count: u32) -> Option<Self> {
        let cap_indices = cap_index_count as usize;
        let Positions::F32(positions) = &mesh.positions else {
            return None;
        };
        let (top_idx, bot_idx, total_indices) = match &mesh.indices {
            Indices::None => (0, cap_indices, positions.len()),
            Indices::U8(indices) => (
                *indices.first()? as usize,
                *indices.get(cap_indices)? as usize,
                indices.len(),
            ),
            Indices::U16(indices) => (
                *indices.first()? as usize,
                *indices.get(cap_indices)? as usize,
                indices.len(),
            ),
            Indices::U32(indices) => (
                *indices.first()? as usize,
                *indices.get(cap_indices)? as usize,
                indices.len(),
            ),
        };
        Self::from_parts(
            cap_indices,
            total_indices,
            positions.get(top_idx).map(|p| p.z),
            positions.get(bot_idx).map(|p| p.z),
        )
    }

    pub(crate) fn from_raw_parts(
        positions: &[[f32; 3]],
        indices: Option<&[u32]>,
        cap_index_count: u32,
    ) -> Option<Self> {
        let cap_indices = cap_index_count as usize;
        let (top_idx, bot_idx, total_indices) = match indices {
            None => (0, cap_indices, positions.len()),
            Some(indices) => (
                *indices.first()? as usize,
                *indices.get(cap_indices)? as usize,
                indices.len(),
            ),
        };
        Self::from_parts(
            cap_indices,
            total_indices,
            positions.get(top_idx).map(|p| p[2]),
            positions.get(bot_idx).map(|p| p[2]),
        )
    }
}

pub(crate) fn for_each_raw_triangle(
    positions: &[[f32; 3]],
    indices: Option<&[u32]>,
    mut visit: impl FnMut([Vec3; 3]),
) {
    match indices {
        None => positions
            .as_chunks::<3>()
            .0
            .iter()
            .for_each(|tri| visit(tri.map(Vec3::from))),
        Some(indices) => {
            for triangle in indices.as_chunks::<3>().0 {
                visit(triangle.map(|index| Vec3::from(positions[index as usize])));
            }
        }
    }
}

pub(crate) fn for_each_cpu_mesh_triangle(mesh: &CpuMesh, mut visit: impl FnMut([Vec3; 3])) {
    fn indexed<I: Copy + Into<u32>>(
        positions: &[Vec3],
        indices: &[I],
        visit: &mut impl FnMut([Vec3; 3]),
    ) {
        for triangle in indices.as_chunks::<3>().0 {
            visit(triangle.map(|index| positions[index.into() as usize]));
        }
    }
    let Positions::F32(positions) = &mesh.positions else {
        return;
    };
    match &mesh.indices {
        Indices::None => positions.as_chunks::<3>().0.iter().copied().for_each(visit),
        Indices::U8(indices) => indexed(positions, indices, &mut visit),
        Indices::U16(indices) => indexed(positions, indices, &mut visit),
        Indices::U32(indices) => indexed(positions, indices, &mut visit),
    }
}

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
        self.accumulate_mesh_iter(
            grid,
            scratch,
            triangles.len(),
            bounds,
            offset,
            cached,
            |raster, target| {
                raster.accumulate(target, triangles.iter().map(|t| t.map(|p| p + offset)));
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn accumulate_mesh_iter(
        &self,
        grid: &mut [f32],
        scratch: &mut [f32],
        tri_count: usize,
        bounds: (Vec3, Vec3),
        offset: Vec3,
        cached: &mut Option<ShadowFootprint>,
        mut rasterize: impl FnMut(&ShadowRaster, &mut [f32]),
    ) {
        let (cols, rows) = self.pixel_ranges(bounds);
        let area = cols.len() * rows.len();
        if area == 0 {
            return;
        }
        if tri_count <= area {
            rasterize(self, grid);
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
            rasterize(self, scratch);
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

    pub(crate) fn accumulate_cpu_mesh(&self, grid: &mut [f32], mesh: &CpuMesh, offset: Vec3) {
        let mut writer = self.writer(grid);
        for_each_cpu_mesh_triangle(mesh, |tri| writer.push(tri.map(|p| p + offset)));
    }

    pub(crate) fn accumulate_raw_mesh(
        &self,
        grid: &mut [f32],
        positions: &[[f32; 3]],
        indices: Option<&[u32]>,
        offset: Vec3,
    ) {
        let mut writer = self.writer(grid);
        for_each_raw_triangle(positions, indices, |tri| {
            writer.push(tri.map(|p| p + offset))
        });
    }

    fn cap_weights(&self, caps: BoardShadowCaps, offset: Vec3) -> Option<(f32, f32)> {
        let z_cap = self.min_z + SHADOW_FALLOFF_CAP;
        let top_world = caps.top_z + offset.z;
        let bot_world = caps.bottom_z + offset.z;
        if !top_world.is_finite() || !bot_world.is_finite() {
            return None;
        }
        let cap_weight = |z_world: f32| -> f32 {
            if z_world > z_cap {
                return 0.0;
            }
            let avg_z = average_height(z_world, z_world, z_world);
            let weight = coverage(avg_z, self.min_z);
            if weight <= 0.0 { 0.0 } else { weight }
        };
        Some((cap_weight(top_world), cap_weight(bot_world)))
    }

    /// Build a `[u128; 128]` mask of pixels in `grid` strictly below the board
    /// caps' dominant weight (`weight_low`) so `accumulate_board_caps_*` can
    /// skip triangles whose bounding box is already fully covered in `grid`.
    /// Returns `None` when `grid` covers zero pixels inside `bounds`, when
    /// offsets are non-finite, or when `size > 128`.
    pub(crate) fn board_cap_uncovered_mask(
        &self,
        grid: &[f32],
        bounds: (Vec3, Vec3),
        caps: BoardShadowCaps,
        offset: Vec3,
    ) -> Option<[u128; 128]> {
        if self.size == 0
            || self.size > 128
            || grid.len() < self.size * self.size
            || caps.cap_indices == 0
            || !caps.cap_indices.is_multiple_of(3)
            || !caps.top_z.is_finite()
            || !caps.bottom_z.is_finite()
            || !offset.x.is_finite()
            || !offset.y.is_finite()
            || !offset.z.is_finite()
            || !self.min_z.is_finite()
            || !self.bounds.iter().all(|value| value.is_finite())
        {
            return None;
        }
        let (weight_top, weight_bot) = self.cap_weights(caps, offset)?;
        let weight_low = weight_top.max(weight_bot);
        if weight_low <= 0.0 {
            return None;
        }
        let (cols, rows) = self.pixel_ranges(bounds);
        if cols.is_empty() || rows.is_empty() {
            return None;
        }
        let mut mask = [0u128; 128];
        let mut any_covered = false;
        for (py, row_mask) in mask.iter_mut().enumerate().take(self.size) {
            let row = &grid[py * self.size..(py + 1) * self.size];
            let mut bits = 0u128;
            let in_y = rows.contains(&py);
            for (px, &pixel) in row.iter().enumerate() {
                if pixel < weight_low {
                    bits |= 1u128 << px;
                } else if in_y && cols.contains(&px) {
                    any_covered = true;
                }
            }
            *row_mask = bits;
        }
        any_covered.then_some(mask)
    }

    /// Single-pass flat-cap rasterizer for `board_mesh`-built bodies.
    ///
    /// Walks only `0 .. cap_indices / 3` triangles instead of both caps + walls,
    /// rejecting sub-pixel triangles in one pass and only touching the higher-Z
    /// cap when `weight_high > 0.0` and at least one pixel in its bounding box
    /// still sits below `weight_high`. Output is bit-identical to rasterizing
    /// all `board_mesh` triangles.
    #[cfg(test)]
    pub(crate) fn accumulate_board_caps(
        &self,
        grid: &mut [f32],
        mesh: &CpuMesh,
        caps: BoardShadowCaps,
        offset: Vec3,
    ) {
        self.accumulate_board_caps_masked(grid, mesh, caps, offset, None);
    }

    pub(crate) fn accumulate_board_caps_masked(
        &self,
        grid: &mut [f32],
        mesh: &CpuMesh,
        caps: BoardShadowCaps,
        offset: Vec3,
        uncovered: Option<&[u128; 128]>,
    ) {
        if self.size == 0
            || caps.cap_indices == 0
            || !caps.cap_indices.is_multiple_of(3)
            || !caps.top_z.is_finite()
            || !caps.bottom_z.is_finite()
        {
            return;
        }
        let Positions::F32(positions) = &mesh.positions else {
            return;
        };
        let total_indices = match &mesh.indices {
            Indices::None => positions.len(),
            Indices::U8(indices) => indices.len(),
            Indices::U16(indices) => indices.len(),
            Indices::U32(indices) => indices.len(),
        };
        if caps
            .cap_indices
            .checked_mul(2)
            .is_none_or(|n| n > total_indices)
        {
            self.accumulate_cpu_mesh(grid, mesh, offset);
            return;
        }
        let Some((weight_top, weight_bot)) = self.cap_weights(caps, offset) else {
            self.accumulate_cpu_mesh(grid, mesh, offset);
            return;
        };
        if weight_top <= 0.0 && weight_bot <= 0.0 {
            return;
        }
        let (low_start, weight_low, high_start, weight_high) = if weight_bot >= weight_top {
            (caps.cap_indices, weight_bot, 0usize, weight_top)
        } else {
            (0usize, weight_top, caps.cap_indices, weight_bot)
        };
        let cap_tris = caps.cap_indices / 3;
        let low_base = low_start / 3;
        let high_base = high_start / 3;
        let mask = uncovered.filter(|_| self.size <= 128);

        match &mesh.indices {
            Indices::None => {
                run_board_caps(
                    self.bounds,
                    self.size,
                    offset,
                    cap_tris,
                    low_base,
                    high_base,
                    weight_low,
                    weight_high,
                    caps,
                    weight_bot,
                    weight_top,
                    mask,
                    |tri_idx| {
                        let base = tri_idx * 3;
                        Some([
                            *positions.get(base)?,
                            *positions.get(base + 1)?,
                            *positions.get(base + 2)?,
                        ])
                    },
                    grid,
                );
            }
            Indices::U8(indices) => {
                run_board_caps(
                    self.bounds,
                    self.size,
                    offset,
                    cap_tris,
                    low_base,
                    high_base,
                    weight_low,
                    weight_high,
                    caps,
                    weight_bot,
                    weight_top,
                    mask,
                    |tri_idx| {
                        let base = tri_idx * 3;
                        Some([
                            *positions.get(*indices.get(base)? as usize)?,
                            *positions.get(*indices.get(base + 1)? as usize)?,
                            *positions.get(*indices.get(base + 2)? as usize)?,
                        ])
                    },
                    grid,
                );
            }
            Indices::U16(indices) => {
                run_board_caps(
                    self.bounds,
                    self.size,
                    offset,
                    cap_tris,
                    low_base,
                    high_base,
                    weight_low,
                    weight_high,
                    caps,
                    weight_bot,
                    weight_top,
                    mask,
                    |tri_idx| {
                        let base = tri_idx * 3;
                        Some([
                            *positions.get(*indices.get(base)? as usize)?,
                            *positions.get(*indices.get(base + 1)? as usize)?,
                            *positions.get(*indices.get(base + 2)? as usize)?,
                        ])
                    },
                    grid,
                );
            }
            Indices::U32(indices) => {
                run_board_caps(
                    self.bounds,
                    self.size,
                    offset,
                    cap_tris,
                    low_base,
                    high_base,
                    weight_low,
                    weight_high,
                    caps,
                    weight_bot,
                    weight_top,
                    mask,
                    |tri_idx| {
                        let base = tri_idx * 3;
                        Some([
                            *positions.get(*indices.get(base)? as usize)?,
                            *positions.get(*indices.get(base + 1)? as usize)?,
                            *positions.get(*indices.get(base + 2)? as usize)?,
                        ])
                    },
                    grid,
                );
            }
        }
    }

    pub(crate) fn accumulate_board_caps_raw(
        &self,
        grid: &mut [f32],
        positions: &[[f32; 3]],
        indices: Option<&[u32]>,
        caps: BoardShadowCaps,
        offset: Vec3,
        uncovered: Option<&[u128; 128]>,
    ) {
        if self.size == 0
            || caps.cap_indices == 0
            || !caps.cap_indices.is_multiple_of(3)
            || !caps.top_z.is_finite()
            || !caps.bottom_z.is_finite()
        {
            return;
        }
        let total_indices = indices.map_or(positions.len(), <[u32]>::len);
        if caps
            .cap_indices
            .checked_mul(2)
            .is_none_or(|n| n > total_indices)
        {
            self.accumulate_raw_mesh(grid, positions, indices, offset);
            return;
        }
        let Some((weight_top, weight_bot)) = self.cap_weights(caps, offset) else {
            self.accumulate_raw_mesh(grid, positions, indices, offset);
            return;
        };
        if weight_top <= 0.0 && weight_bot <= 0.0 {
            return;
        }
        let (low_start, weight_low, high_start, weight_high) = if weight_bot >= weight_top {
            (caps.cap_indices, weight_bot, 0usize, weight_top)
        } else {
            (0usize, weight_top, caps.cap_indices, weight_bot)
        };
        let cap_tris = caps.cap_indices / 3;
        let low_base = low_start / 3;
        let high_base = high_start / 3;
        let mask = uncovered.filter(|_| self.size <= 128);

        match indices {
            None => run_board_caps(
                self.bounds,
                self.size,
                offset,
                cap_tris,
                low_base,
                high_base,
                weight_low,
                weight_high,
                caps,
                weight_bot,
                weight_top,
                mask,
                |tri_idx| {
                    let base = tri_idx * 3;
                    Some([
                        Vec3::from(*positions.get(base)?),
                        Vec3::from(*positions.get(base + 1)?),
                        Vec3::from(*positions.get(base + 2)?),
                    ])
                },
                grid,
            ),
            Some(indices) => run_board_caps(
                self.bounds,
                self.size,
                offset,
                cap_tris,
                low_base,
                high_base,
                weight_low,
                weight_high,
                caps,
                weight_bot,
                weight_top,
                mask,
                |tri_idx| {
                    let base = tri_idx * 3;
                    Some([
                        Vec3::from(*positions.get(*indices.get(base)? as usize)?),
                        Vec3::from(*positions.get(*indices.get(base + 1)? as usize)?),
                        Vec3::from(*positions.get(*indices.get(base + 2)? as usize)?),
                    ])
                },
                grid,
            ),
        }
    }

    pub(crate) fn writer<'a>(&self, grid: &'a mut [f32]) -> ShadowGridWriter<'a> {
        let [min_x, min_y, span_x, span_y] = self.bounds;
        ShadowGridWriter {
            grid,
            min_z: self.min_z,
            min_x,
            min_y,
            inv_x: (self.size as f32) / span_x.max(1e-3),
            inv_y: (self.size as f32) / span_y.max(1e-3),
            z_cap: self.min_z + SHADOW_FALLOFF_CAP,
            size: self.size,
        }
    }

    pub(crate) fn accumulate(&self, grid: &mut [f32], triangles: impl Iterator<Item = [Vec3; 3]>) {
        if self.size == 0 {
            return;
        }
        let mut writer = self.writer(grid);
        for tri in triangles {
            writer.push(tri);
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn run_board_caps<F: Fn(usize) -> Option<[Vec3; 3]>>(
    bounds: [f32; 4],
    size: usize,
    offset: Vec3,
    cap_tris: usize,
    low_base: usize,
    high_base: usize,
    weight_low: f32,
    weight_high: f32,
    caps: BoardShadowCaps,
    weight_bot: f32,
    weight_top: f32,
    uncovered: Option<&[u128; 128]>,
    get_tri: F,
    grid: &mut [f32],
) {
    let [min_x, min_y, span_x, span_y] = bounds;
    let inv_x = (size as f32) / span_x.max(1e-3);
    let inv_y = (size as f32) / span_y.max(1e-3);

    for t in 0..cap_tris {
        let Some([la, lb, lc]) = get_tri(low_base + t) else {
            return;
        };
        let ax = (la.x + offset.x - min_x) * inv_x;
        let ay = (la.y + offset.y - min_y) * inv_y;
        let bx = (lb.x + offset.x - min_x) * inv_x;
        let by = (lb.y + offset.y - min_y) * inv_y;
        let cx = (lc.x + offset.x - min_x) * inv_x;
        let cy = (lc.y + offset.y - min_y) * inv_y;

        let tri_min_x = ax.min(bx).min(cx);
        let tri_max_x = ax.max(bx).max(cx);
        let tri_min_y = ay.min(by).min(cy);
        let tri_max_y = ay.max(by).max(cy);
        if !(tri_max_x >= 0.0
            && tri_min_x < size as f32
            && tri_max_y >= 0.0
            && tri_min_y < size as f32)
        {
            continue;
        }
        let x0 = (tri_min_x - 0.5).ceil().max(0.0) as isize;
        let x1 = (tri_max_x - 0.5).floor().min((size - 1) as f32) as isize;
        let y0 = (tri_min_y - 0.5).ceil().max(0.0) as isize;
        let y1 = (tri_max_y - 0.5).floor().min((size - 1) as f32) as isize;
        if x0 > x1 || y0 > y1 {
            continue;
        }
        let (x0, x1, y0, y1) = (x0 as usize, x1 as usize, y0 as usize, y1 as usize);
        if let Some(mask) = uncovered {
            let row_mask = (u128::MAX >> (127 - (x1 - x0))) << x0;
            if !(y0..=y1).any(|py| (mask[py] & row_mask) != 0) {
                continue;
            }
        }
        let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        if area.abs() < 1e-4 {
            continue;
        }
        rasterize_projected_triangle(
            grid, size, ax, ay, bx, by, cx, cy, area, weight_low, x0, x1, y0, y1,
        );

        if weight_high > 0.0
            && (y0..=y1).any(|py| {
                let row = py * size;
                grid[row + x0..=row + x1]
                    .iter()
                    .any(|&cell| cell < weight_high)
            })
            && let Some([ha, hb, hc]) = get_tri(high_base + t)
        {
            #[cfg(debug_assertions)]
            {
                let low_z = if weight_bot >= weight_top {
                    caps.bottom_z
                } else {
                    caps.top_z
                };
                let high_z = if weight_bot >= weight_top {
                    caps.top_z
                } else {
                    caps.bottom_z
                };
                debug_assert_eq!(la.z, low_z);
                debug_assert_eq!(lb.z, low_z);
                debug_assert_eq!(lc.z, low_z);
                debug_assert_eq!(ha.z, high_z);
                debug_assert_eq!(hb.z, high_z);
                debug_assert_eq!(hc.z, high_z);
            }
            let _ = (caps, weight_bot, weight_top);
            let hax = (ha.x + offset.x - min_x) * inv_x;
            let hay = (ha.y + offset.y - min_y) * inv_y;
            let hbx = (hb.x + offset.x - min_x) * inv_x;
            let hby = (hb.y + offset.y - min_y) * inv_y;
            let hcx = (hc.x + offset.x - min_x) * inv_x;
            let hcy = (hc.y + offset.y - min_y) * inv_y;
            let h_area = (hbx - hax) * (hcy - hay) - (hby - hay) * (hcx - hax);
            if h_area.abs() >= 1e-4 {
                rasterize_projected_triangle(
                    grid,
                    size,
                    hax,
                    hay,
                    hbx,
                    hby,
                    hcx,
                    hcy,
                    h_area,
                    weight_high,
                    x0,
                    x1,
                    y0,
                    y1,
                );
            }
        }
    }
}

pub(crate) struct ShadowGridWriter<'a> {
    grid: &'a mut [f32],
    min_z: f32,
    min_x: f32,
    min_y: f32,
    inv_x: f32,
    inv_y: f32,
    z_cap: f32,
    size: usize,
}

impl ShadowGridWriter<'_> {
    #[inline(always)]
    pub(crate) fn push(&mut self, [a, b, c]: [Vec3; 3]) {
        if self.size == 0 || a.z.min(b.z).min(c.z) > self.z_cap {
            return;
        }
        let ax = (a.x - self.min_x) * self.inv_x;
        let ay = (a.y - self.min_y) * self.inv_y;
        let bx = (b.x - self.min_x) * self.inv_x;
        let by = (b.y - self.min_y) * self.inv_y;
        let cx = (c.x - self.min_x) * self.inv_x;
        let cy = (c.y - self.min_y) * self.inv_y;

        let tri_min_x = ax.min(bx).min(cx);
        let tri_max_x = ax.max(bx).max(cx);
        let tri_min_y = ay.min(by).min(cy);
        let tri_max_y = ay.max(by).max(cy);
        if !(tri_max_x >= 0.0
            && tri_min_x < self.size as f32
            && tri_max_y >= 0.0
            && tri_min_y < self.size as f32)
        {
            return;
        }
        // Exact pixel-center bounds: pixel `px` is covered only when its
        // center `px + 0.5` lies inside the triangle extent. Checked before
        // `area`, `avg_z`, and `coverage()` so sub-pixel triangles skip them.
        let x0 = (tri_min_x - 0.5).ceil().max(0.0) as isize;
        let x1 = (tri_max_x - 0.5).floor().min((self.size - 1) as f32) as isize;
        let y0 = (tri_min_y - 0.5).ceil().max(0.0) as isize;
        let y1 = (tri_max_y - 0.5).floor().min((self.size - 1) as f32) as isize;
        if x0 > x1 || y0 > y1 {
            return;
        }
        let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        if area.abs() < 1e-4 {
            return;
        }
        let avg_z = average_height(a.z, b.z, c.z);
        let weight = coverage(avg_z, self.min_z);
        if weight <= 0.0 {
            return;
        }
        let (x0, x1, y0, y1) = (x0 as usize, x1 as usize, y0 as usize, y1 as usize);
        rasterize_projected_triangle(
            self.grid, self.size, ax, ay, bx, by, cx, cy, area, weight, x0, x1, y0, y1,
        );
    }
}

#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn rasterize_projected_triangle(
    grid: &mut [f32],
    size: usize,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    cx: f32,
    cy: f32,
    area: f32,
    weight: f32,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
) {
    let sign = if area > 0.0 { 1.0 } else { -1.0 };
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
        let base_tris = [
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

    #[test]
    fn accumulate_board_caps_is_bit_identical_to_full_board_mesh_rasterization() {
        use boardstudio_board_mesh::{BoardContour, board_mesh_with_cap_indices};

        let assert_bit_identical = |contours: &[BoardContour<'_>],
                                    thickness: f32,
                                    min_z: f32,
                                    bounds: [f32; 4],
                                    offset: Vec3,
                                    size: usize,
                                    sequential: bool,
                                    label: &str| {
            let (data, cap_index_count) = board_mesh_with_cap_indices(contours, thickness).unwrap();
            let mesh = if sequential {
                let positions: Vec<Vec3> = data
                    .indices
                    .iter()
                    .map(|&idx| Vec3::from(data.positions[idx as usize]))
                    .collect();
                CpuMesh {
                    positions: Positions::F32(positions),
                    indices: Indices::None,
                    ..CpuMesh::default()
                }
            } else {
                CpuMesh {
                    positions: Positions::F32(
                        data.positions.iter().copied().map(Vec3::from).collect(),
                    ),
                    indices: Indices::U32(data.indices.clone()),
                    ..CpuMesh::default()
                }
            };
            let caps = BoardShadowCaps::from_cpu_mesh(&mesh, cap_index_count).unwrap();

            let mut full_tris = Vec::new();
            for_each_cpu_mesh_triangle(&mesh, |t| full_tris.push(t.map(|p| p + offset)));

            let raster = ShadowRaster::new(min_z, bounds, size);
            let mut expected_grid = vec![0.0_f32; size * size];
            raster.accumulate(&mut expected_grid, full_tris.into_iter());

            let mut fast_grid = vec![0.0_f32; size * size];
            raster.accumulate_board_caps(&mut fast_grid, &mesh, caps, offset);

            assert!(
                fast_grid
                    .iter()
                    .map(|v| v.to_bits())
                    .eq(expected_grid.iter().map(|v| v.to_bits())),
                "{label}: raw shadow_grid must be bit-identical"
            );

            let expected_pixels =
                finish_shadow(&mut expected_grid, &mut vec![0.0; size * size], size);
            let fast_pixels = finish_shadow(&mut fast_grid, &mut vec![0.0; size * size], size);
            assert_eq!(
                fast_pixels, expected_pixels,
                "{label}: finish_shadow pixels must be bit-identical"
            );
        };

        let circle = |cx: f32, cy: f32, r: f32, n: usize| -> Vec<[f32; 2]> {
            (0..n)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / n as f32;
                    [cx + r * a.cos(), cy + r * a.sin()]
                })
                .collect()
        };

        // 1. Rectangular + concave L-shape + multi-hole + rotated/diagonal contour boards
        let rect = [[0.0, 0.0], [40.0, 0.0], [40.0, 24.0], [0.0, 24.0]];
        let concave = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 14.0],
            [22.0, 14.0],
            [22.0, 28.0],
            [0.0, 28.0],
        ];
        let diagonal = [[5.0, 1.0], [37.0, 9.0], [29.0, 31.0], [-2.0, 21.0]];
        let hole_a = [[6.0, 4.0], [11.0, 4.0], [11.0, 9.0], [6.0, 9.0]];
        let hole_b = circle(17.0, 10.0, 1.8, 24);
        let degenerate_hole = [[30.0, 30.0], [30.0, 30.0], [30.0, 30.0]];

        for (name, outer) in [
            ("rect", &rect[..]),
            ("concave", &concave[..]),
            ("diagonal", &diagonal[..]),
        ] {
            let contours = [
                BoardContour {
                    points: outer,
                    hole: false,
                },
                BoardContour {
                    points: &hole_a,
                    hole: true,
                },
                BoardContour {
                    points: &hole_b,
                    hole: true,
                },
            ];
            for sequential in [false, true] {
                assert_bit_identical(
                    &contours,
                    1.6,
                    0.0,
                    [-8.0, -8.0, 56.0, 48.0],
                    Vec3::new(1.25, -0.75, 0.0),
                    128,
                    sequential,
                    &format!("{name} seq={sequential}"),
                );
            }
        }

        // 2. Stress-like dense drill board (hundreds of tiny drills -> >99% sub-pixel)
        let dense_outer = [
            [-10.0, -10.0],
            [190.0, -10.0],
            [190.0, 150.0],
            [-10.0, 150.0],
        ];
        let dense_drills: Vec<Vec<[f32; 2]>> = (0..400)
            .map(|i| {
                let cx = 2.0 + (i % 20) as f32 * 9.0;
                let cy = 2.0 + (i / 20) as f32 * 7.0;
                circle(cx, cy, 0.45, 24)
            })
            .collect();
        let mut dense_contours = vec![BoardContour {
            points: &dense_outer,
            hole: false,
        }];
        for hole in &dense_drills {
            dense_contours.push(BoardContour {
                points: hole,
                hole: true,
            });
        }
        assert_bit_identical(
            &dense_contours,
            1.6,
            -2.0,
            [-30.0, -30.0, 240.0, 200.0],
            Vec3::new(0.0, 0.0, -1.6),
            128,
            false,
            "dense drills",
        );

        // 3. offset.z where top cap > z_cap while bottom cap <= z_cap
        let tall_contours = [
            BoardContour {
                points: &diagonal,
                hole: false,
            },
            BoardContour {
                points: &hole_a,
                hole: true,
            },
        ];
        assert_bit_identical(
            &tall_contours,
            30.0,
            0.0,
            [-8.0, -8.0, 56.0, 48.0],
            Vec3::new(0.0, 0.0, 5.0),
            64,
            false,
            "top above z_cap, bottom below z_cap",
        );

        // 4. offset.z where both caps > z_cap
        assert_bit_identical(
            &tall_contours,
            1.6,
            0.0,
            [-8.0, -8.0, 56.0, 48.0],
            Vec3::new(0.0, 0.0, SHADOW_FALLOFF_CAP + 2.0),
            64,
            false,
            "both caps above z_cap",
        );

        // 5. Negative thickness and zero thickness + degenerate contour
        for (label, thickness) in [("negative thickness", -2.4), ("zero thickness", 0.0)] {
            assert_bit_identical(
                &tall_contours,
                thickness,
                -3.0,
                [-8.0, -8.0, 56.0, 48.0],
                Vec3::new(0.3, -0.2, 0.5),
                64,
                false,
                label,
            );
        }
        let deg_contours = [
            BoardContour {
                points: &diagonal,
                hole: false,
            },
            BoardContour {
                points: &degenerate_hole,
                hole: true,
            },
        ];
        assert_bit_identical(
            &deg_contours,
            1.6,
            0.0,
            [-8.0, -8.0, 56.0, 48.0],
            Vec3::new(0.0, 0.0, 0.0),
            64,
            false,
            "degenerate hole",
        );

        // 6. Non-finite translated cap heights (-inf and f32::MAX overflow) fall back cleanly.
        for (label, offset_z) in [
            ("neg-infinity offset_z", f32::NEG_INFINITY),
            ("overflow offset_z", f32::MAX),
        ] {
            assert_bit_identical(
                &tall_contours,
                1.6,
                0.0,
                [-8.0, -8.0, 56.0, 48.0],
                Vec3::new(0.0, 0.0, offset_z),
                64,
                false,
                label,
            );
        }
    }

    #[test]
    fn masked_board_caps_match_unmasked_raster_bit_identically_with_partial_lower_casters() {
        use boardstudio_board_mesh::{BoardContour, board_mesh_with_cap_indices};

        let circle = |cx: f32, cy: f32, r: f32, n: usize| -> Vec<[f32; 2]> {
            (0..n)
                .map(|i| {
                    let a = std::f32::consts::TAU * i as f32 / n as f32;
                    [cx + r * a.cos(), cy + r * a.sin()]
                })
                .collect()
        };

        let outer = [[-10.0, -10.0], [90.0, -10.0], [90.0, 70.0], [-10.0, 70.0]];
        let mut holes = Vec::new();
        for i in 0..80 {
            let cx = 2.0 + (i % 10) as f32 * 8.0;
            let cy = 2.0 + (i / 10) as f32 * 7.5;
            holes.push(circle(cx, cy, 0.6, 16));
        }
        let mut contours = vec![BoardContour {
            points: &outer,
            hole: false,
        }];
        for hole in &holes {
            contours.push(BoardContour {
                points: hole,
                hole: true,
            });
        }

        // Lower-Z partial caster covering most of the board except rounded/cutout corners
        // and right edge, so `raster.covered` is false.
        let partial_lower = [
            [[0.0, 0.0, -2.0], [76.0, 0.0, -2.0], [76.0, 58.0, -2.0]].map(Vec3::from),
            [[0.0, 0.0, -2.0], [76.0, 58.0, -2.0], [0.0, 58.0, -2.0]].map(Vec3::from),
        ];

        for (label, thickness, min_z, offset) in [
            ("positive thickness", 1.6, -2.0, Vec3::new(0.0, 0.0, -1.6)),
            ("zero thickness", 0.0, -2.0, Vec3::new(0.5, -0.25, -1.0)),
            ("negative thickness", -1.8, -2.0, Vec3::new(-0.3, 0.4, 0.2)),
            ("partial z_cap", 28.0, -2.0, Vec3::new(0.0, 0.0, 2.0)),
            (
                "full z_cap",
                1.6,
                -2.0,
                Vec3::new(0.0, 0.0, SHADOW_FALLOFF_CAP + 3.0),
            ),
            (
                "non-finite offset x",
                1.6,
                -2.0,
                Vec3::new(f32::NAN, 0.0, -1.6),
            ),
            (
                "non-finite offset z",
                1.6,
                -2.0,
                Vec3::new(0.0, 0.0, f32::INFINITY),
            ),
        ] {
            let (data, cap_index_count) =
                board_mesh_with_cap_indices(&contours, thickness).unwrap();
            let cpu_mesh = CpuMesh {
                positions: Positions::F32(data.positions.iter().copied().map(Vec3::from).collect()),
                indices: Indices::U32(data.indices.clone()),
                ..CpuMesh::default()
            };
            let caps = BoardShadowCaps::from_raw_parts(
                &data.positions,
                Some(&data.indices),
                cap_index_count,
            )
            .unwrap();
            assert_eq!(
                Some(caps),
                BoardShadowCaps::from_cpu_mesh(&cpu_mesh, cap_index_count)
            );

            let rect = [-25.0, -25.0, 130.0, 110.0];
            let size = 128;
            let raster = ShadowRaster::new(min_z, rect, size);
            let bounds = (
                Vec3::new(
                    outer[0][0] + offset.x,
                    outer[0][1] + offset.y,
                    thickness.min(0.0) + offset.z,
                ),
                Vec3::new(
                    outer[2][0] + offset.x,
                    outer[2][1] + offset.y,
                    thickness.max(0.0) + offset.z,
                ),
            );

            let mut base_grid = vec![0.0_f32; size * size];
            raster.accumulate(&mut base_grid, partial_lower.iter().copied());

            // Inject a 1-ULP-below-weight_low cell and an exact-weight_low cell on the grid
            // to verify 1-ULP boundary sensitivity.
            if let Some((w_top, w_bot)) = raster.cap_weights(caps, offset) {
                let w_low = w_top.max(w_bot);
                if w_low > 0.0 {
                    let ulp_below = f32::from_bits(w_low.to_bits() - 1);
                    base_grid[40 * size + 40] = ulp_below;
                    base_grid[40 * size + 41] = w_low;
                }
            }

            let mut expected_grid = base_grid.clone();
            raster.accumulate_raw_mesh(
                &mut expected_grid,
                &data.positions,
                Some(&data.indices),
                offset,
            );

            let mut masked_cpu_grid = base_grid.clone();
            let mask = raster.board_cap_uncovered_mask(&masked_cpu_grid, bounds, caps, offset);
            let finite_offset =
                offset.x.is_finite() && offset.y.is_finite() && offset.z.is_finite();
            if !finite_offset {
                assert!(
                    mask.is_none(),
                    "{label}: non-finite offset must decline masked rasterization"
                );
            } else if let Some((w_top, w_bot)) = raster.cap_weights(caps, offset)
                && w_top.max(w_bot) > 0.0
            {
                let active_mask = mask
                    .as_ref()
                    .expect("partial-coverage fixture must produce an active uncovered mask");
                let (cols, rows) = raster.pixel_ranges(bounds);
                let mut covered_pixels = 0usize;
                let mut uncovered_pixels = 0usize;
                for row in rows {
                    for col in cols.clone() {
                        if (active_mask[row] & (1_u128 << col)) != 0 {
                            uncovered_pixels += 1;
                        } else {
                            covered_pixels += 1;
                        }
                    }
                }
                assert!(
                    covered_pixels > 0 && uncovered_pixels > 0,
                    "{label}: mask must exercise both covered ({covered_pixels}) and uncovered ({uncovered_pixels}) pixels"
                );
                // Confirm at least one cap triangle falls entirely inside the covered region
                // so the mask-skip branch is exercised, not merely computed.
                let mut skipped_tri = false;
                let [ox, oy, w, h] = raster.bounds;
                let sx = (raster.size as f32) / w.max(1e-3);
                let sy = (raster.size as f32) / h.max(1e-3);
                let limit = (raster.size - 1) as isize;
                for tri in data.indices[..caps.cap_indices].as_chunks::<3>().0 {
                    let p = tri.map(|idx| Vec3::from(data.positions[idx as usize]) + offset);
                    let min_x = p[0].x.min(p[1].x).min(p[2].x);
                    let max_x = p[0].x.max(p[1].x).max(p[2].x);
                    let min_y = p[0].y.min(p[1].y).min(p[2].y);
                    let max_y = p[0].y.max(p[1].y).max(p[2].y);
                    let x0 = ((min_x - ox) * sx - 0.5).ceil().max(0.0) as isize;
                    let x1 = ((max_x - ox) * sx - 0.5).floor().min(limit as f32) as isize;
                    let y0 = ((min_y - oy) * sy - 0.5).ceil().max(0.0) as isize;
                    let y1 = ((max_y - oy) * sy - 0.5).floor().min(limit as f32) as isize;
                    if x0 <= x1 && y0 <= y1 {
                        let width = (x1 - x0 + 1) as u32;
                        let col_mask = if width >= 128 {
                            u128::MAX
                        } else {
                            ((1_u128 << width) - 1) << (x0 as u32)
                        };
                        if (y0 as usize..=y1 as usize).all(|row| (active_mask[row] & col_mask) == 0)
                        {
                            skipped_tri = true;
                            break;
                        }
                    }
                }
                assert!(
                    skipped_tri,
                    "{label}: partial-coverage fixture must exercise at least one fully covered triangle"
                );
            }
            raster.accumulate_board_caps_masked(
                &mut masked_cpu_grid,
                &cpu_mesh,
                caps,
                offset,
                mask.as_ref(),
            );

            let mut masked_raw_grid = base_grid;
            raster.accumulate_board_caps_raw(
                &mut masked_raw_grid,
                &data.positions,
                Some(&data.indices),
                caps,
                offset,
                mask.as_ref(),
            );

            assert!(
                masked_cpu_grid
                    .iter()
                    .map(|v| v.to_bits())
                    .eq(expected_grid.iter().map(|v| v.to_bits())),
                "{label}: masked CpuMesh shadow_grid must be bit-identical"
            );
            assert!(
                masked_raw_grid
                    .iter()
                    .map(|v| v.to_bits())
                    .eq(expected_grid.iter().map(|v| v.to_bits())),
                "{label}: masked RawBoardMesh shadow_grid must be bit-identical"
            );

            let expected_pixels =
                finish_shadow(&mut expected_grid, &mut vec![0.0; size * size], size);
            let masked_pixels =
                finish_shadow(&mut masked_raw_grid, &mut vec![0.0; size * size], size);
            assert_eq!(
                masked_pixels, expected_pixels,
                "{label}: finish_shadow pixels must be bit-identical"
            );
        }
    }
}
