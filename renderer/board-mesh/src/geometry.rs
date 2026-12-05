use std::cell::{Cell, OnceCell, RefCell};

use i_overlay::{
    core::{fill_rule::FillRule as OverlayFill, overlay_rule::OverlayRule},
    float::overlay::FloatOverlay,
};

use lyon_path::{Path, math::point};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, StrokeOptions,
    StrokeTessellator, StrokeVertex, VertexBuffers,
};

mod containment;

use containment::polygon_near_edge;
use containment::{
    CONTAINMENT_TOLERANCE, EdgeIndex, Side, edge_end, edge_ray_x, polygon_contains, segments_cross,
    triangle_fully_inside,
};

const MIN_INDEXED_EDGES: usize = 256;
const MIN_CLIPPED_TRIANGLES: usize = 2_048;
const MIN_SURFACE_TRIANGLES_WITH_INDEX: usize = 16;
const HOLE_GRID_DIM: usize = 16;

#[derive(Clone, Debug, Default)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub colors: Option<Vec<[f32; 3]>>,
}

pub struct BoardContour<'a> {
    pub points: &'a [[f32; 2]],
    pub hole: bool,
}

pub fn polygon_area(points: &[[f32; 2]]) -> f32 {
    if points.len() < 3 {
        return 0.0;
    }
    signed_polygon_area(points).abs() * 0.5
}

fn signed_polygon_area(points: &[[f32; 2]]) -> f32 {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let next = points[(index + 1) % points.len()];
            point[0] * next[1] - next[0] * point[1]
        })
        .sum()
}

struct ClipRing {
    points: Vec<[f32; 2]>,
    bounds: [f32; 4],
}

fn bounds(points: &[[f32; 2]]) -> [f32; 4] {
    points.iter().fold(
        [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
        |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        },
    )
}
fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
}

fn tessellate_contours(
    contours: &[BoardContour<'_>],
    fill_rule: lyon_tessellation::FillRule,
    context: &str,
) -> Result<VertexBuffers<[f32; 2], u32>, String> {
    tessellate_contours_with(&mut FillTessellator::new(), contours, fill_rule, context)
}

fn tessellate_contours_with(
    tessellator: &mut FillTessellator,
    contours: &[BoardContour<'_>],
    fill_rule: lyon_tessellation::FillRule,
    context: &str,
) -> Result<VertexBuffers<[f32; 2], u32>, String> {
    let mut buffers = VertexBuffers::new();
    tessellate_contours_into(tessellator, &mut buffers, contours, fill_rule, context)?;
    Ok(buffers)
}

/// Fill `buffers` with the tessellation, clearing first: lyon appends, so a
/// shared scratch buffer must reset here (the single choke point) and never
/// rely on callers to clear.
fn tessellate_contours_into(
    tessellator: &mut FillTessellator,
    buffers: &mut VertexBuffers<[f32; 2], u32>,
    contours: &[BoardContour<'_>],
    fill_rule: lyon_tessellation::FillRule,
    context: &str,
) -> Result<(), String> {
    buffers.vertices.clear();
    buffers.indices.clear();
    tessellate_rings(
        tessellator,
        contours.iter().map(|contour| contour.points),
        fill_rule,
        buffers,
    )
    .map_err(|error| format!("{context} failed: {error}"))
}

fn tessellate_rings<'a>(
    tessellator: &mut FillTessellator,
    rings: impl Iterator<Item = &'a [[f32; 2]]>,
    fill_rule: FillRule,
    buffers: &mut VertexBuffers<[f32; 2], u32>,
) -> Result<(), lyon_tessellation::TessellationError> {
    use lyon_path::PathEvent;

    let events = rings.filter(|ring| ring.len() >= 3).flat_map(|ring| {
        let first = point(ring[0][0], ring[0][1]);
        let last = ring[ring.len() - 1];
        [PathEvent::Begin { at: first }]
            .into_iter()
            .chain(ring.windows(2).map(|edge| PathEvent::Line {
                from: point(edge[0][0], edge[0][1]),
                to: point(edge[1][0], edge[1][1]),
            }))
            .chain([PathEvent::End {
                last: point(last[0], last[1]),
                first,
                close: true,
            }])
    });
    tessellator.tessellate(
        events,
        &FillOptions::default().with_fill_rule(fill_rule),
        &mut BuffersBuilder::new(buffers, |vertex: FillVertex<'_>| {
            [vertex.position().x, vertex.position().y]
        }),
    )
}

struct HoleGrid {
    bounds: [f32; 4],
    inv_cell_x: f32,
    inv_cell_y: f32,
    cells: Box<[Vec<usize>]>,
}

impl HoleGrid {
    fn new(holes: &[ClipRing]) -> Option<Self> {
        if holes.is_empty() {
            return None;
        }
        let mut grid_bounds = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        for hole in holes {
            if !hole.bounds.iter().all(|v| v.is_finite()) {
                return None;
            }
            grid_bounds[0] = grid_bounds[0].min(hole.bounds[0]);
            grid_bounds[1] = grid_bounds[1].min(hole.bounds[1]);
            grid_bounds[2] = grid_bounds[2].max(hole.bounds[2]);
            grid_bounds[3] = grid_bounds[3].max(hole.bounds[3]);
        }
        let width = (grid_bounds[2] - grid_bounds[0]).max(f32::EPSILON);
        let height = (grid_bounds[3] - grid_bounds[1]).max(f32::EPSILON);
        let inv_cell_x = HOLE_GRID_DIM as f32 / width;
        let inv_cell_y = HOLE_GRID_DIM as f32 / height;
        let mut grid = Self {
            bounds: grid_bounds,
            inv_cell_x,
            inv_cell_y,
            cells: vec![Vec::new(); HOLE_GRID_DIM * HOLE_GRID_DIM].into_boxed_slice(),
        };
        for (idx, hole) in holes.iter().enumerate() {
            let (cx0, cx1, cy0, cy1) = grid.clamped_range(hole.bounds);
            for cy in cy0..=cy1 {
                let row = cy * HOLE_GRID_DIM;
                for cx in cx0..=cx1 {
                    grid.cells[row + cx].push(idx);
                }
            }
        }
        Some(grid)
    }

    #[inline]
    fn clamped_range(&self, bbox: [f32; 4]) -> (usize, usize, usize, usize) {
        let max_cell = HOLE_GRID_DIM - 1;
        let cx0 = (((bbox[0] - self.bounds[0]) * self.inv_cell_x).floor() as isize)
            .clamp(0, max_cell as isize) as usize;
        let cx1 = (((bbox[2] - self.bounds[0]) * self.inv_cell_x).floor() as isize)
            .clamp(0, max_cell as isize) as usize;
        let cy0 = (((bbox[1] - self.bounds[1]) * self.inv_cell_y).floor() as isize)
            .clamp(0, max_cell as isize) as usize;
        let cy1 = (((bbox[3] - self.bounds[1]) * self.inv_cell_y).floor() as isize)
            .clamp(0, max_cell as isize) as usize;
        (cx0, cx1, cy0, cy1)
    }

    #[inline]
    fn any_overlap(&self, bbox: [f32; 4], holes: &[ClipRing]) -> bool {
        if !overlap(bbox, self.bounds) {
            return false;
        }
        let (cx0, cx1, cy0, cy1) = self.clamped_range(bbox);
        for cy in cy0..=cy1 {
            let row = cy * HOLE_GRID_DIM;
            for cx in cx0..=cx1 {
                for &idx in &self.cells[row + cx] {
                    if overlap(bbox, holes[idx].bounds) {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[inline]
    fn collect_overlapping(&self, bbox: [f32; 4], holes: &[ClipRing], out: &mut Vec<usize>) {
        out.clear();
        if !overlap(bbox, self.bounds) {
            return;
        }
        let (cx0, cx1, cy0, cy1) = self.clamped_range(bbox);
        for cy in cy0..=cy1 {
            let row = cy * HOLE_GRID_DIM;
            for cx in cx0..=cx1 {
                for &idx in &self.cells[row + cx] {
                    if overlap(bbox, holes[idx].bounds) && !out.contains(&idx) {
                        out.push(idx);
                    }
                }
            }
        }
    }
}

fn hole_key(points: &[[f32; 2]]) -> Vec<[u32; 2]> {
    points
        .iter()
        .map(|&[x, y]| {
            [
                (if x == 0.0 { 0.0 } else { x }).to_bits(),
                (if y == 0.0 { 0.0 } else { y }).to_bits(),
            ]
        })
        .collect()
}

#[derive(Clone, Copy)]
struct ClipFlags {
    surface_inside: bool,
    possible_holes: bool,
}

/// Reused lyon scratch state for the surface pipeline: the fill tessellator
/// plus its output buffers, threaded as one argument.
pub(crate) struct FillScratch<'a> {
    pub(crate) tessellator: &'a mut FillTessellator,
    pub(crate) buffers: &'a mut VertexBuffers<[f32; 2], u32>,
}

pub struct SurfaceClipper {
    outlines: Vec<ClipRing>,
    holes: Vec<ClipRing>,
    hole_grid: Option<HoleGrid>,
    promotion: Option<IndexPromotion>,
    convex_holes: Vec<Option<Vec<HalfPlane>>>,
    overlay: RefCell<FloatOverlay<[f32; 2]>>,
}

#[derive(Default)]
struct IndexPromotion {
    clipped_triangles: Cell<usize>,
    indexes: OnceCell<Option<Box<[Option<EdgeIndex>]>>>,
}

impl IndexPromotion {
    fn record(&self, triangles: usize) {
        let previous = self.clipped_triangles.get();
        if previous < MIN_CLIPPED_TRIANGLES {
            self.clipped_triangles
                .set((previous + triangles).min(MIN_CLIPPED_TRIANGLES));
        }
    }
}

impl SurfaceClipper {
    pub(crate) fn new(contours: &[BoardContour<'_>], holes: &[Vec<[f32; 2]>]) -> Self {
        let ring = |points: &[[f32; 2]]| ClipRing {
            points: points.to_vec(),
            bounds: bounds(points),
        };
        let outlines: Vec<_> = contours
            .iter()
            .filter(|c| !c.hole)
            .map(|c| ring(c.points))
            .collect();
        let contour_holes = contours.iter().filter(|c| c.hole).count();
        let mut seen = std::collections::HashSet::with_capacity_and_hasher(
            contour_holes + holes.len(),
            FxBuildHasher,
        );
        let mut deduped_holes = Vec::with_capacity(contour_holes + holes.len());
        for contour in contours.iter().filter(|c| c.hole) {
            seen.insert(hole_key(contour.points));
            deduped_holes.push(ring(contour.points));
        }
        for hole in holes {
            if seen.insert(hole_key(hole)) {
                deduped_holes.push(ring(hole));
            }
        }
        let hole_grid = HoleGrid::new(&deduped_holes);
        Self {
            promotion: outlines
                .iter()
                .any(|ring| ring.points.len() >= MIN_INDEXED_EDGES)
                .then(IndexPromotion::default),
            outlines,
            convex_holes: deduped_holes
                .iter()
                .map(|ring| convex_edges(&ring.points))
                .collect(),
            holes: deduped_holes,
            hole_grid,
            overlay: RefCell::new(FloatOverlay::new_empty(
                Default::default(),
                Default::default(),
                0,
            )),
        }
    }

    #[inline]
    fn has_hole_overlap(&self, bbox: [f32; 4]) -> bool {
        match &self.hole_grid {
            Some(grid) => grid.any_overlap(bbox, &self.holes),
            None => self.holes.iter().any(|r| overlap(bbox, r.bounds)),
        }
    }

    /// Whether the outline edge indexes are built. Clipped results are
    /// computed identically either way, but the ring cache keys on it so a
    /// mesh clipped before promotion is never reused after (or vice versa).
    pub(crate) fn clip_state_token(&self) -> bool {
        let Some(promotion) = self.promotion.as_ref() else {
            return false;
        };
        let Some(Some(list)) = promotion.indexes.get() else {
            return false;
        };
        list.iter().any(Option::is_some)
    }

    #[inline]
    fn collect_overlapping_holes(&self, bbox: [f32; 4], out: &mut Vec<usize>) {
        match &self.hole_grid {
            Some(grid) => grid.collect_overlapping(bbox, &self.holes, out),
            None => {
                out.clear();
                for (idx, r) in self.holes.iter().enumerate() {
                    if overlap(bbox, r.bounds) {
                        out.push(idx);
                    }
                }
            }
        }
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    #[cfg(test)]
    pub(crate) fn clip(&self, mesh: &mut MeshData) -> Result<(), String> {
        self.clip_with_tessellator(mesh, &mut FillTessellator::new(), &mut VertexBuffers::new())
    }

    /// Fast path for a filled surface (e.g. a THT pad) that lies strictly inside
    /// a board outline and strictly contains every overlapping drill hole.
    /// Tessellates the single surface plus its own contained holes in one
    /// EvenOdd lyon pass instead of running a full boolean clip. Returns `None`
    /// when any hole partially overlaps or when multiple overlapping holes meet.
    pub(crate) fn try_tessellate_filled_with_holes(
        &self,
        points: &[[f32; 2]],
        z: f32,
        normal: [f32; 3],
        tessellator: &mut FillTessellator,
        buffers: &mut VertexBuffers<[f32; 2], u32>,
    ) -> Result<Option<MeshData>, String> {
        if self.outlines.is_empty() || points.len() < 3 {
            return Ok(None);
        }
        let bbox = bounds(points);
        if !bbox.iter().all(|v| v.is_finite()) {
            return Ok(None);
        }
        let inside_outline = self.outlines.iter().any(|ring| {
            ring.points.len() >= 3
                && strictly_contains(ring.bounds, bbox)
                && ring_strictly_contains_ring(&ring.points, points)
        });
        if !inside_outline {
            return Ok(None);
        }
        let mut overlapping = Vec::new();
        self.collect_overlapping_holes(bbox, &mut overlapping);
        if overlapping.is_empty() {
            return surface_mesh_into(tessellator, buffers, points, z, normal).map(Some);
        }
        // Only apply when every overlapping hole is strictly inside this single
        // surface (and for >1 holes, pairwise disjoint by bbox).
        for (i, &hole_idx) in overlapping.iter().enumerate() {
            let hole = &self.holes[hole_idx];
            if hole.points.len() < 3
                || !strictly_contains(bbox, hole.bounds)
                || !ring_strictly_contains_ring(points, &hole.points)
            {
                return Ok(None);
            }
            for &other_idx in &overlapping[i + 1..] {
                if overlap(hole.bounds, self.holes[other_idx].bounds) {
                    return Ok(None);
                }
            }
        }
        let mut contours = Vec::with_capacity(1 + overlapping.len());
        contours.push(BoardContour {
            points,
            hole: false,
        });
        for hole_idx in overlapping {
            contours.push(BoardContour {
                points: &self.holes[hole_idx].points,
                hole: true,
            });
        }
        tessellate_contours_into(
            tessellator,
            buffers,
            &contours,
            FillRule::EvenOdd,
            "PCB surface-with-holes tessellation",
        )?;
        let mut mesh = MeshData::default();
        append_layer(&mut mesh, buffers, z, normal);
        Ok(Some(mesh))
    }

    pub(crate) fn clip_with_tessellator(
        &self,
        mesh: &mut MeshData,
        tessellator: &mut FillTessellator,
        buffers: &mut VertexBuffers<[f32; 2], u32>,
    ) -> Result<(), String> {
        let promotion = self.promotion.as_ref();
        // Require more triangles to amortize a scan of an index-eligible outline.
        let min_surface_triangles = if promotion.is_some() {
            MIN_SURFACE_TRIANGLES_WITH_INDEX
        } else {
            1
        };
        if self.outlines.is_empty() {
            return Ok(());
        }
        let bbox = surface_bounds(&mesh.positions);
        let surface_inside = mesh.indices.len() >= 3 * min_surface_triangles
            && mesh.indices.len() <= u32::MAX as usize
            && bbox.is_some_and(|bbox| self.surface_inside_outline(bbox, mesh));
        let possible_holes = bbox.is_none_or(|bbox| self.has_hole_overlap(bbox));
        if surface_inside && !possible_holes {
            if let Some(promotion) = promotion {
                promotion.record(mesh.indices.len() / 3);
            }
            if !is_expanded_triangle_mesh(mesh) {
                *mesh = expand_triangles(mesh);
            }
            return Ok(());
        }
        if !surface_inside
            && let Some(promotion) = promotion
            && promotion.clipped_triangles.get() >= MIN_CLIPPED_TRIANGLES
            && let Some(indexes) = promotion.indexes.get_or_init(|| self.index_outlines())
        {
            return self.clip_with(
                mesh,
                FillScratch {
                    tessellator,
                    buffers,
                },
                self.outlines.iter().zip(indexes.iter()),
                |(ring, _)| ring,
                |(ring, index), polygon| match index {
                    Some(index) => index.contains(polygon, &ring.points),
                    None => triangle_fully_inside(polygon, &ring.points),
                },
                ClipFlags {
                    surface_inside: false,
                    possible_holes,
                },
            );
        }

        let input_indices = mesh.indices.len();
        self.clip_with(
            mesh,
            FillScratch {
                tessellator,
                buffers,
            },
            self.outlines.iter(),
            |ring| ring,
            |ring, polygon| triangle_fully_inside(polygon, &ring.points),
            ClipFlags {
                surface_inside,
                possible_holes,
            },
        )?;
        // An exterior-only surface earns no credit, and subdivision cannot count
        // its output as more work than the entire source surface.
        if let Some(promotion) = promotion {
            promotion.record(input_indices.min(mesh.indices.len()) / 3);
        }
        Ok(())
    }

    fn surface_inside_outline(&self, bbox: [f32; 4], mesh: &MeshData) -> bool {
        self.outlines
            .iter()
            .find(|ring| strictly_contains(ring.bounds, bbox))
            .is_some_and(|ring| {
                ring.points.len() >= 3 && outline_contains_surface(bbox, &ring.points, mesh)
            })
    }

    fn index_outlines(&self) -> Option<Box<[Option<EdgeIndex>]>> {
        let indexes: Box<[_]> = self
            .outlines
            .iter()
            .map(|ring| {
                if ring.points.len() >= MIN_INDEXED_EDGES {
                    EdgeIndex::new(&ring.points)
                } else {
                    None
                }
            })
            .collect();
        indexes.iter().any(Option::is_some).then_some(indexes)
    }

    // Specialize once per surface so the linear triangle loop never checks index state.
    fn clip_with<'a, R: Copy>(
        &self,
        mesh: &mut MeshData,
        scratch: FillScratch<'_>,
        outlines: impl Iterator<Item = R> + Clone,
        ring: impl Fn(R) -> &'a ClipRing,
        contains: impl Fn(R, &[[f32; 2]; 3]) -> bool,
        flags: ClipFlags,
    ) -> Result<(), String> {
        let mut result = MeshData::default();
        let mut overlapping = Vec::new();
        let mut clip_rings = Vec::new();
        let mut hole_indices = Vec::new();
        let mut overlay = self.overlay.borrow_mut();
        'triangles: for triangle in mesh.indices.as_chunks::<3>().0 {
            let positions = triangle.map(|i| mesh.positions[i as usize]);
            let polygon = positions.map(|p| [p[0], p[1]]);
            let bbox = bounds(&polygon);
            if !flags.surface_inside {
                overlapping.clear();
                overlapping.extend(outlines.clone().filter(|&r| overlap(bbox, ring(r).bounds)));
                if overlapping.is_empty() {
                    continue;
                }
            }
            let fully_inside =
                flags.surface_inside || overlapping.iter().any(|&r| contains(r, &polygon));
            if flags.possible_holes {
                self.collect_overlapping_holes(bbox, &mut hole_indices);
                if !hole_indices.is_empty() {
                    let triangle_edges = triangle_half_planes(&polygon);
                    let mut contained = false;
                    hole_indices.retain(|&idx| {
                        let hole = &self.holes[idx];
                        let margin = overlap_margin(bbox, hole.bounds);
                        match triangle_in_hole(
                            &polygon,
                            triangle_edges.as_ref(),
                            hole,
                            self.convex_holes[idx].as_deref(),
                            margin,
                        ) {
                            HoleRelation::Disjoint => false,
                            HoleRelation::Contains => {
                                contained = true;
                                true
                            }
                            HoleRelation::MayIntersect => true,
                        }
                    });
                    if contained && hole_indices.len() == 1 {
                        continue 'triangles;
                    }
                }
            }

            if fully_inside && hole_indices.is_empty() {
                append_triangle(&mut result, mesh, triangle);
                continue;
            }

            let mut holes = hole_indices.iter();
            let mut shapes = if fully_inside {
                let Some(&first) = holes.next() else {
                    continue;
                };
                overlay.reinit_with_subj_and_clip(&polygon, &self.holes[first].points);
                overlay.overlay(OverlayRule::Difference, OverlayFill::EvenOdd)
            } else {
                clip_rings.clear();
                clip_rings.extend(overlapping.iter().map(|&r| ring(r).points.as_slice()));
                overlay.reinit_with_subj_and_clip(&polygon, &clip_rings);
                overlay.overlay(OverlayRule::Intersect, OverlayFill::EvenOdd)
            };
            // Subtract each overlapping hole sequentially so overlapping holes
            // never toggle back to solid under EvenOdd.
            for &idx in holes {
                if shapes.is_empty() {
                    break;
                }
                overlay.reinit_with_subj_and_clip(&shapes, &self.holes[idx].points);
                shapes = overlay.overlay(OverlayRule::Difference, OverlayFill::EvenOdd);
            }
            let normal = mesh.normals[triangle[0] as usize];
            for shape in shapes {
                scratch.buffers.vertices.clear();
                scratch.buffers.indices.clear();
                tessellate_rings(
                    &mut *scratch.tessellator,
                    shape.iter().map(Vec::as_slice),
                    FillRule::EvenOdd,
                    &mut *scratch.buffers,
                )
                .map_err(|error| format!("PCB surface clipping failed: {error}"))?;
                append_layer(&mut result, scratch.buffers, positions[0][2], normal);
            }
        }
        *mesh = result;
        Ok(())
    }
}

fn surface_bounds(positions: &[[f32; 3]]) -> Option<[f32; 4]> {
    let mut bbox = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for &[x, y, _] in positions {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        bbox = [
            bbox[0].min(x),
            bbox[1].min(y),
            bbox[2].max(x),
            bbox[3].max(y),
        ];
    }
    (!positions.is_empty()).then_some(bbox)
}

fn is_expanded_triangle_mesh(mesh: &MeshData) -> bool {
    mesh.colors.is_none()
        && mesh.indices.len().is_multiple_of(3)
        && mesh.positions.len() == mesh.indices.len()
        && mesh.normals.len() == mesh.indices.len()
        && mesh
            .indices
            .iter()
            .enumerate()
            .all(|(i, &index)| i == index as usize)
}

fn expand_triangles(mesh: &MeshData) -> MeshData {
    let count = mesh.indices.len() / 3 * 3;
    let mut result = MeshData {
        positions: Vec::with_capacity(count),
        normals: Vec::with_capacity(count),
        indices: Vec::with_capacity(count),
        colors: None,
    };
    for triangle in mesh.indices.as_chunks::<3>().0 {
        append_triangle(&mut result, mesh, triangle);
    }
    result
}

fn append_triangle(result: &mut MeshData, mesh: &MeshData, triangle: &[u32; 3]) {
    let start = result.positions.len() as u32;
    result
        .positions
        .extend(triangle.map(|index| mesh.positions[index as usize]));
    result
        .normals
        .extend(triangle.map(|index| mesh.normals[index as usize]));
    result.indices.extend([start, start + 1, start + 2]);
}

#[derive(Clone, Copy)]
struct HalfPlane {
    origin: [f64; 2],
    normal: [f64; 2],
}

impl HalfPlane {
    fn new(a: [f32; 2], b: [f32; 2], winding: f64) -> Option<Self> {
        let origin = a.map(f64::from);
        let b = b.map(f64::from);
        let dx = b[0] - origin[0];
        let dy = b[1] - origin[1];
        let size = dx.hypot(dy);
        (size > 0.0 && size.is_finite()).then(|| Self {
            origin,
            normal: [-dy / size * winding, dx / size * winding],
        })
    }

    #[inline]
    fn distance(self, [x, y]: [f32; 2]) -> f64 {
        self.normal[0] * (f64::from(x) - self.origin[0])
            + self.normal[1] * (f64::from(y) - self.origin[1])
    }
}

fn convex_edges(points: &[[f32; 2]]) -> Option<Vec<HalfPlane>> {
    // Verifying every half-plane is cheap for drill rings. General
    // contours use the linear segment test without a quadratic setup.
    if !(3..=64).contains(&points.len()) || !points.iter().flatten().all(|p| p.is_finite()) {
        return None;
    }
    let [ox, oy] = points[0].map(f64::from);
    let signed_area: f64 = points[1..]
        .windows(2)
        .map(|pair| {
            let [ax, ay] = pair[0].map(f64::from);
            let [bx, by] = pair[1].map(f64::from);
            (ax - ox) * (by - oy) - (ay - oy) * (bx - ox)
        })
        .sum();
    if signed_area == 0.0 {
        return None;
    }
    let winding = signed_area.signum();
    let edges = points
        .iter()
        .enumerate()
        .filter_map(|(i, &a)| HalfPlane::new(a, edge_end(points, i), winding))
        .collect::<Vec<_>>();
    (edges.len() >= 3
        && edges
            .iter()
            .all(|edge| points.iter().all(|&p| edge.distance(p) >= -1e-12)))
    .then_some(edges)
}

fn triangle_half_planes(polygon: &[[f32; 2]; 3]) -> Option<[HalfPlane; 3]> {
    let [a, b, c] = *polygon;
    let first = HalfPlane::new(a, b, 1.0)?;
    let side = first.distance(c);
    if side == 0.0 || !side.is_finite() {
        return None;
    }
    let winding = side.signum();
    Some([
        HalfPlane::new(a, b, winding)?,
        HalfPlane::new(b, c, winding)?,
        HalfPlane::new(c, a, winding)?,
    ])
}

enum HoleRelation {
    Disjoint,
    Contains,
    MayIntersect,
}

fn triangle_in_hole(
    triangle: &[[f32; 2]; 3],
    triangle_edges: Option<&[HalfPlane; 3]>,
    hole: &ClipRing,
    hull_edges: Option<&[HalfPlane]>,
    margin: f64,
) -> HoleRelation {
    if let Some(edges) = hull_edges {
        let mut inside = true;
        for edge in edges {
            let distances = triangle.map(|p| edge.distance(p));
            if distances.iter().all(|&distance| distance < -margin) {
                return HoleRelation::Disjoint;
            }
            inside &= distances.iter().all(|&distance| distance > margin);
        }
        // A contour can trace the convex boundary more than once. Check its
        // even-odd fill before accepting strict containment by the hull.
        if inside && polygon_contains(triangle[0], &hole.points) {
            return HoleRelation::Contains;
        }
    }
    let Some(edges) = triangle_edges else {
        return HoleRelation::MayIntersect;
    };
    if edges
        .iter()
        .any(|edge| hole.points.iter().all(|&p| edge.distance(p) < -margin))
    {
        return HoleRelation::Disjoint;
    }
    // For arbitrary rings, separate contours with no boundary inside the
    // triangle, then check whether the triangle lies in the hole's fill.
    if hull_edges.is_none()
        && hole.points.iter().flatten().all(|p| p.is_finite())
        && !hole
            .points
            .iter()
            .enumerate()
            .any(|(i, &a)| segment_meets_triangle(a, edge_end(&hole.points, i), edges, margin))
        && !polygon_contains(triangle[0], &hole.points)
    {
        return HoleRelation::Disjoint;
    }
    HoleRelation::MayIntersect
}

fn segment_meets_triangle(a: [f32; 2], b: [f32; 2], edges: &[HalfPlane; 3], margin: f64) -> bool {
    // Intersect the parameter intervals allowed by each expanded triangle edge.
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for edge in edges {
        let start = edge.distance(a) + margin;
        let end = edge.distance(b) + margin;
        if start < 0.0 {
            if end < 0.0 {
                return false;
            }
            lo = lo.max(start / (start - end));
        } else if end < 0.0 {
            hi = hi.min(start / (start - end));
        }
    }
    lo <= hi
}

fn overlap_margin(a: [f32; 4], b: [f32; 4]) -> f64 {
    // Keep touching and near-touching geometry on the overlay path. The
    // margin also covers the float round trip through its integer adapter.
    let magnitude = a.into_iter().chain(b).fold(1.0_f32, |m, x| m.max(x.abs()));
    f64::from(CONTAINMENT_TOLERANCE + 4.0 * f32::EPSILON * magnitude)
}

/// Strict AABB containment: every side of `inner` clears `outer`.
fn strictly_contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    outer[0] < inner[0] && outer[1] < inner[1] && outer[2] > inner[2] && outer[3] > inner[3]
}

fn ring_strictly_contains_ring(outer: &[[f32; 2]], inner: &[[f32; 2]]) -> bool {
    const EDGE_TOLERANCE: f32 = 0.00001;
    let first = inner[0];
    if !polygon_contains(first, outer) {
        return false;
    }
    let inner_bbox = bounds(inner);
    let expanded = [
        inner_bbox[0] - EDGE_TOLERANCE,
        inner_bbox[1] - EDGE_TOLERANCE,
        inner_bbox[2] + EDGE_TOLERANCE,
        inner_bbox[3] + EDGE_TOLERANCE,
    ];
    for j in 0..outer.len() {
        let c = outer[j];
        let d = edge_end(outer, j);
        // Reject outer edges far from `inner` in O(1) before touching inner vertices/edges.
        if !overlap(expanded, bounds(&[c, d])) {
            continue;
        }
        if containment::polygon_near_edge(c, inner, EDGE_TOLERANCE) {
            return false;
        }
        for i in 0..inner.len() {
            let a = inner[i];
            let b = edge_end(inner, i);
            if segments_cross(a, b, c, d) {
                return false;
            }
        }
        for &p in inner {
            if containment::polygon_near_edge(p, &[c, d], EDGE_TOLERANCE) {
                return false;
            }
        }
    }
    true
}

fn outline_contains_surface(bbox: [f32; 4], outline: &[[f32; 2]], mesh: &MeshData) -> bool {
    let [left, bottom, right, top] = bbox;
    let mut inside = false;
    for (i, &a) in outline.iter().enumerate() {
        let b = edge_end(outline, i);
        let side = Side::new(a, b);
        if !side.is_finite() {
            return false;
        }
        if side.may_straddle(bbox) {
            // Disjoint AABBs alone cannot rule out rounded proper crossings.
            // Use the stock test where its orientation bound is inconclusive.
            let edge_bounds = bounds(&[a, b]);
            if overlap(bbox, edge_bounds)
                || mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
                    let [p, q, r] = triangle.map(|i| {
                        let [x, y, _] = mesh.positions[i as usize];
                        [x, y]
                    });
                    segments_cross(a, b, p, q)
                        || segments_cross(a, b, q, r)
                        || segments_cross(a, b, r, p)
                })
            {
                return false;
            }
        }

        let low = a[1].min(b[1]);
        let high = a[1].max(b[1]);
        if low > top || high < bottom {
            continue;
        }
        if low == high {
            if a[0].min(b[0]) <= right && a[0].max(b[0]) >= left {
                return false;
            }
            continue;
        }
        // The stock rounded ray intersection is monotone over the active Y
        // interval. Keep it to one side across the full interval. At vertex
        // heights, incident right-hand edges toggle in pairs, including across
        // horizontal runs. Check rounded endpoint classification to prove this.
        let lo_x = edge_ray_x(a, b, bottom.max(low));
        let hi_x = edge_ray_x(a, b, top.min(high));
        let to_right = if lo_x > right && hi_x > right {
            true
        } else if lo_x < left && hi_x < left {
            false
        } else {
            return false;
        };
        for [x, y] in [a, b] {
            if bottom <= y && y <= top && !(if to_right { x > right } else { x < left }) {
                return false;
            }
        }
        inside ^= to_right && low <= bottom && bottom < high;
    }
    inside
}

/// Keep only retained drills wholly inside the board material. Appending an
/// exterior or overlapping hole to an even-odd path would add solid material.
pub fn append_retained_drills<'a>(
    contours: &mut Vec<BoardContour<'a>>,
    drills: &'a [Vec<[f32; 2]>],
) {
    const EDGE_TOLERANCE: f32 = 0.00001;
    fn edges(ring: &[[f32; 2]]) -> impl Iterator<Item = ([f32; 2], [f32; 2])> + '_ {
        ring.iter()
            .copied()
            .zip(ring.iter().copied().cycle().skip(1))
    }
    fn boundaries_meet(a: &[[f32; 2]], b: &[[f32; 2]]) -> bool {
        a.iter()
            .any(|&point| polygon_near_edge(point, b, EDGE_TOLERANCE))
            || b.iter()
                .any(|&point| polygon_near_edge(point, a, EDGE_TOLERANCE))
            || edges(a).any(|(p, q)| edges(b).any(|(r, s)| segments_cross(p, q, r, s)))
    }
    let mut contour_bounds: Vec<[f32; 4]> = contours
        .iter()
        .map(|contour| bounds(contour.points))
        .collect();
    for drill in drills.iter().filter(|drill| drill.len() >= 3) {
        let drill_bounds = bounds(drill);
        let inside = contours.iter().zip(&contour_bounds).any(|(contour, &cb)| {
            !contour.hole
                && cb[0] <= drill_bounds[0]
                && cb[1] <= drill_bounds[1]
                && cb[2] >= drill_bounds[2]
                && cb[3] >= drill_bounds[3]
                && drill
                    .iter()
                    .all(|&point| polygon_contains(point, contour.points))
        });
        if !inside {
            continue;
        }
        let padded_drill_bounds = [
            drill_bounds[0] - EDGE_TOLERANCE,
            drill_bounds[1] - EDGE_TOLERANCE,
            drill_bounds[2] + EDGE_TOLERANCE,
            drill_bounds[3] + EDGE_TOLERANCE,
        ];
        let conflicts = contours.iter().zip(&contour_bounds).any(|(contour, &cb)| {
            overlap(padded_drill_bounds, cb)
                && (boundaries_meet(drill, contour.points)
                    || (contour.hole
                        && (polygon_contains(drill[0], contour.points)
                            || contour
                                .points
                                .first()
                                .is_some_and(|&point| polygon_contains(point, drill)))))
        });
        if !conflicts {
            contours.push(BoardContour {
                points: drill,
                hole: true,
            });
            contour_bounds.push(drill_bounds);
        }
    }
}

/// The eight corners of an axis-aligned box centered on the origin.
pub fn box_corners(size: [f32; 3]) -> [[f32; 3]; 8] {
    let half = size.map(|value| value / 2.0);
    [
        [-half[0], -half[1], -half[2]],
        [half[0], -half[1], -half[2]],
        [half[0], half[1], -half[2]],
        [-half[0], half[1], -half[2]],
        [-half[0], -half[1], half[2]],
        [half[0], -half[1], half[2]],
        [half[0], half[1], half[2]],
        [-half[0], half[1], half[2]],
    ]
}

pub fn board_mesh(contours: &[BoardContour<'_>], thickness: f32) -> Result<MeshData, String> {
    board_mesh_with_cap_indices(contours, thickness).map(|(mesh, _)| mesh)
}

pub fn board_mesh_with_cap_indices(
    contours: &[BoardContour<'_>],
    thickness: f32,
) -> Result<(MeshData, u32), String> {
    let buffers = tessellate_contours(contours, FillRule::EvenOdd, "PCB outline tessellation")?;
    let cap_index_count = (buffers.indices.as_chunks::<3>().0.len() * 3) as u32;
    let mut mesh = MeshData::default();
    append_layer(&mut mesh, &buffers, thickness, [0.0, 0.0, 1.0]);
    append_layer(&mut mesh, &buffers, 0.0, [0.0, 0.0, -1.0]);
    for contour in contours.iter().filter(|contour| contour.points.len() >= 2) {
        let orientation = winding(contour.points);
        for index in 0..contour.points.len() {
            let a = contour.points[index];
            let b = contour.points[(index + 1) % contour.points.len()];
            let direction = if contour.hole { -1.0 } else { 1.0 } * orientation;
            let normal_length = (b[0] - a[0]).hypot(b[1] - a[1]).max(f32::EPSILON);
            append_quad(
                &mut mesh,
                [a[0], a[1], 0.0],
                [b[0], b[1], 0.0],
                [b[0], b[1], thickness],
                [a[0], a[1], thickness],
                [
                    (b[1] - a[1]) * direction / normal_length,
                    (a[0] - b[0]) * direction / normal_length,
                    0.0,
                ],
            );
        }
    }
    Ok((mesh, cap_index_count))
}

/// Analytic feature edges for an extruded `board_mesh`.
///
/// Matches `feature_edges_from_triangles(&board_mesh(contours, thickness))`
/// without hashing every cap and wall triangle: every non-degenerate contour
/// segment produces a 90° top and bottom cap/wall crease, and every vertex
/// whose adjacent wall normals have dot product `< 0.866` produces a vertical
/// crease seam.
pub fn board_mesh_feature_edges(
    contours: &[BoardContour<'_>],
    thickness: f32,
) -> Vec<[[f32; 3]; 2]> {
    let mut edges = Vec::new();
    collect_board_mesh_feature_edges(contours, thickness, |a, b| edges.push([a, b]));
    edges
}

/// Split-buffer variant of [`board_mesh_feature_edges`] returning `(starts, ends)`
/// directly for zero-copy GPU instancing.
pub fn board_mesh_feature_edges_split(
    contours: &[BoardContour<'_>],
    thickness: f32,
) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    collect_board_mesh_feature_edges(contours, thickness, |a, b| {
        starts.push(a);
        ends.push(b);
    });
    (starts, ends)
}

fn collect_board_mesh_feature_edges(
    contours: &[BoardContour<'_>],
    thickness: f32,
    mut emit: impl FnMut([f32; 3], [f32; 3]),
) {
    let key = |p: [f32; 3]| {
        [
            quantize_coord(p[0]),
            quantize_coord(p[1]),
            quantize_coord(p[2]),
        ]
    };
    let mut seen: std::collections::HashSet<([i32; 3], [i32; 3]), FxBuildHasher> =
        std::collections::HashSet::with_hasher(FxBuildHasher);
    let mut push = |mut a: [f32; 3], mut b: [f32; 3]| {
        let (mut ka, mut kb) = (key(a), key(b));
        if ka == kb {
            return;
        }
        if ka > kb {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut ka, &mut kb);
        }
        if seen.insert((ka, kb)) {
            emit(a, b);
        }
    };
    let has_height = thickness.abs() > 1e-6;
    for contour in contours.iter().filter(|contour| contour.points.len() >= 2) {
        let pts = contour.points;
        let n = pts.len();
        // Collect unit 2D tangents for each segment to test vertical creases.
        let mut tangents: Vec<Option<[f32; 2]>> = Vec::with_capacity(n);
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = dx.hypot(dy);
            if len > 1e-6 {
                tangents.push(Some([dx / len, dy / len]));
                push([a[0], a[1], 0.0], [b[0], b[1], 0.0]);
                if has_height {
                    push([a[0], a[1], thickness], [b[0], b[1], thickness]);
                }
            } else {
                tangents.push(None);
            }
        }
        if has_height {
            for i in 0..n {
                let prev = tangents[(i + n - 1) % n];
                let next = tangents[i];
                if let (Some(p), Some(q)) = (prev, next) {
                    let dot = p[0] * q[0] + p[1] * q[1];
                    if dot < 0.866 {
                        let v = pts[i];
                        push([v[0], v[1], 0.0], [v[0], v[1], thickness]);
                    }
                }
            }
        }
    }
}

pub fn surface_mesh(points: &[[f32; 2]], z: f32, normal: [f32; 3]) -> Result<MeshData, String> {
    surface_mesh_with(&mut FillTessellator::new(), points, z, normal)
}

pub fn surface_mesh_with(
    tessellator: &mut FillTessellator,
    points: &[[f32; 2]],
    z: f32,
    normal: [f32; 3],
) -> Result<MeshData, String> {
    surface_mesh_into(tessellator, &mut VertexBuffers::new(), points, z, normal)
}

pub(crate) fn surface_mesh_into(
    tessellator: &mut FillTessellator,
    buffers: &mut VertexBuffers<[f32; 2], u32>,
    points: &[[f32; 2]],
    z: f32,
    normal: [f32; 3],
) -> Result<MeshData, String> {
    if points.len() < 3 {
        return Ok(MeshData::default());
    }
    let contours = [BoardContour {
        points,
        hole: false,
    }];
    tessellate_contours_into(
        tessellator,
        buffers,
        &contours,
        FillRule::EvenOdd,
        "PCB surface tessellation",
    )?;
    let mut mesh = MeshData::default();
    append_layer(&mut mesh, buffers, z, normal);
    Ok(mesh)
}

pub fn stroke_mesh(
    points: &[[f32; 2]],
    width: f32,
    z: f32,
    normal: [f32; 3],
) -> Result<MeshData, String> {
    stroke_mesh_with(&mut StrokeTessellator::new(), points, width, z, normal)
}

pub fn stroke_mesh_with(
    tessellator: &mut StrokeTessellator,
    points: &[[f32; 2]],
    width: f32,
    z: f32,
    normal: [f32; 3],
) -> Result<MeshData, String> {
    stroke_mesh_into(
        tessellator,
        &mut VertexBuffers::new(),
        points,
        width,
        z,
        normal,
    )
}

pub(crate) fn stroke_mesh_into(
    tessellator: &mut StrokeTessellator,
    buffers: &mut VertexBuffers<[f32; 2], u32>,
    points: &[[f32; 2]],
    width: f32,
    z: f32,
    normal: [f32; 3],
) -> Result<MeshData, String> {
    if points.len() < 2 {
        return Ok(MeshData::default());
    }
    let mut path = Path::builder();
    path.begin(point(points[0][0], points[0][1]));
    for point2 in points.iter().skip(1) {
        path.line_to(point(point2[0], point2[1]));
    }
    path.end(false);
    let path = path.build();
    buffers.vertices.clear();
    buffers.indices.clear();
    tessellator
        .tessellate_path(
            &path,
            &StrokeOptions::default().with_line_width(width.max(0.01)),
            &mut BuffersBuilder::new(buffers, |vertex: StrokeVertex<'_, '_>| {
                [vertex.position().x, vertex.position().y]
            }),
        )
        .map_err(|error| format!("PCB stroke tessellation failed: {error}"))?;
    let mut mesh = MeshData::default();
    append_layer(&mut mesh, buffers, z, normal);
    Ok(mesh)
}

fn append_layer(
    mesh: &mut MeshData,
    buffers: &VertexBuffers<[f32; 2], u32>,
    z: f32,
    normal: [f32; 3],
) {
    let offset = mesh.positions.len() as u32;
    mesh.positions.extend(
        buffers
            .vertices
            .iter()
            .map(|position| [position[0], position[1], z]),
    );
    mesh.normals
        .extend(std::iter::repeat_n(normal, buffers.vertices.len()));
    for triangle in buffers.indices.as_chunks::<3>().0.iter() {
        let a = buffers.vertices[triangle[0] as usize];
        let b = buffers.vertices[triangle[1] as usize];
        let c = buffers.vertices[triangle[2] as usize];
        let cross_z = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        let agrees = cross_z * normal[2] > 0.0;
        mesh.indices.extend_from_slice(&[
            offset + triangle[0],
            offset + if agrees { triangle[1] } else { triangle[2] },
            offset + if agrees { triangle[2] } else { triangle[1] },
        ]);
    }
}

fn append_quad(
    mesh: &mut MeshData,
    a: [f32; 3],
    b: [f32; 3],
    c: [f32; 3],
    d: [f32; 3],
    normal: [f32; 3],
) {
    let offset = mesh.positions.len() as u32;
    mesh.positions.extend_from_slice(&[a, b, c, d]);
    mesh.normals.extend_from_slice(&[normal; 4]);
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let dot = (ab[1] * ac[2] - ab[2] * ac[1]) * normal[0]
        + (ab[2] * ac[0] - ab[0] * ac[2]) * normal[1]
        + (ab[0] * ac[1] - ab[1] * ac[0]) * normal[2];
    if dot > 0.0 {
        mesh.indices.extend_from_slice(&[
            offset,
            offset + 1,
            offset + 2,
            offset,
            offset + 2,
            offset + 3,
        ]);
    } else {
        mesh.indices.extend_from_slice(&[
            offset,
            offset + 2,
            offset + 1,
            offset,
            offset + 3,
            offset + 2,
        ]);
    }
}

fn winding(points: &[[f32; 2]]) -> f32 {
    if signed_polygon_area(points) < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// Unique boundary and crease edges, independent of flat tessellation diagonals.
#[cfg(test)]
pub fn feature_edges(mesh: &MeshData) -> Vec<[[f32; 3]; 2]> {
    let triangles = mesh.indices.as_chunks::<3>().0.iter().map(|triangle| {
        [
            mesh.positions[triangle[0] as usize],
            mesh.positions[triangle[1] as usize],
            mesh.positions[triangle[2] as usize],
        ]
    });
    feature_edges_from_triangles(triangles, mesh.indices.len() / 3)
}

/// Inline 64-bit Fx/SplitMix64 `BuildHasher` so the edge map needs zero new
/// Cargo crates. The fixed seed keeps iteration deterministic for a given mesh.
#[derive(Clone, Default)]
pub(crate) struct FxBuildHasher;

#[derive(Clone)]
pub(crate) struct FxHasher(u64);

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    fn build_hasher(&self) -> FxHasher {
        FxHasher(0x51_7c_c1_b7_27_22_0a_95)
    }
}

impl FxHasher {
    const K: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    #[inline]
    fn add_word(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl std::hash::Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.add_word(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut word = 0u64;
            for (i, &b) in rem.iter().enumerate() {
                word |= (b as u64) << (8 * i);
            }
            self.add_word(word);
        }
        self.0 ^= bytes.len() as u64;
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add_word(u64::from(i));
    }

    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.add_word(u64::from(i as u32));
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add_word(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add_word(i as u64);
    }

    fn finish(&self) -> u64 {
        let mut z = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// Quantize one coordinate to 0.1 µm. Covers ±214 m in `i32`; out-of-range
/// CAD coordinates clamp to the extremes instead of wrapping.
fn quantize_coord(value: f32) -> i32 {
    (value as f64 * 10000.0)
        .round()
        .clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

struct EdgeEntry {
    first_a: [f32; 3],
    first_b: [f32; 3],
    first_normal: [f32; 3],
    count: usize,
    crease: bool,
}

/// Unique boundary and crease edges directly from a triangle stream.
///
/// Single-pass `O(E)` hash grouping with the same boundary (`count == 1`)
/// and crease (any face normal dot the first `< 0.866`) semantics as the old
/// sorted run, without sorting 88-byte tuples over every half-edge.
pub fn feature_edges_from_triangles(
    triangles: impl Iterator<Item = [[f32; 3]; 3]>,
    tri_count_hint: usize,
) -> Vec<[[f32; 3]; 2]> {
    let key = |p: [f32; 3]| {
        [
            quantize_coord(p[0]),
            quantize_coord(p[1]),
            quantize_coord(p[2]),
        ]
    };
    let mut edges: std::collections::HashMap<([i32; 3], [i32; 3]), EdgeEntry, FxBuildHasher> =
        std::collections::HashMap::with_capacity_and_hasher(tri_count_hint * 3 / 2, FxBuildHasher);
    for p in triangles {
        let a = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let b = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let cross = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let len_sq = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
        if len_sq < 1e-12 {
            continue;
        }
        let inv_len = len_sq.sqrt().recip();
        let normal = [cross[0] * inv_len, cross[1] * inv_len, cross[2] * inv_len];
        for i in 0..3 {
            let (mut ea, mut eb) = (p[i], p[(i + 1) % 3]);
            let (mut ka, mut kb) = (key(ea), key(eb));
            if ka > kb {
                std::mem::swap(&mut ea, &mut eb);
                std::mem::swap(&mut ka, &mut kb);
            }
            match edges.entry((ka, kb)) {
                std::collections::hash_map::Entry::Occupied(mut slot) => {
                    let entry = slot.get_mut();
                    let first = entry.first_normal;
                    let dot = first[0] * normal[0] + first[1] * normal[1] + first[2] * normal[2];
                    entry.crease |= dot < 0.866;
                    entry.count += 1;
                }
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(EdgeEntry {
                        first_a: ea,
                        first_b: eb,
                        first_normal: normal,
                        count: 1,
                        crease: false,
                    });
                }
            }
        }
    }
    edges
        .into_values()
        .filter(|entry| entry.crease || entry.count == 1)
        .map(|entry| [entry.first_a, entry.first_b])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_outline_keeps_internal_drills_without_adding_solid_islands() {
        let outer = [[0., 0.], [4., 0.], [4., 4.], [0., 4.]];
        let drills = [
            vec![[1., 1.], [2., 1.], [2., 2.], [1., 2.]],
            vec![[6., 1.], [7., 1.], [7., 2.], [6., 2.]],
            vec![[3.5, 1.], [4.5, 1.], [4.5, 2.], [3.5, 2.]],
        ];
        let mut contours = vec![BoardContour {
            points: &outer,
            hole: false,
        }];
        append_retained_drills(&mut contours, &drills);
        let mesh = board_mesh(&contours, 1.6).unwrap();
        assert!(mesh.positions.iter().all(|p| (0. ..=4.).contains(&p[0])));
        let top_area: f32 = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|i| i as usize);
                if [a, b, c].iter().all(|&i| mesh.normals[i][2] == 1.) {
                    polygon_area(&[a, b, c].map(|i| [mesh.positions[i][0], mesh.positions[i][1]]))
                } else {
                    0.
                }
            })
            .sum();
        assert_eq!(top_area, 15.);
    }

    fn triangle_dot_normal(mesh: &MeshData, t: [usize; 3]) -> f32 {
        let (a, b, c) = (
            mesh.positions[t[0]],
            mesh.positions[t[1]],
            mesh.positions[t[2]],
        );
        let n = mesh.normals[t[0]];
        let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        (ab[1] * ac[2] - ab[2] * ac[1]) * n[0]
            + (ab[2] * ac[0] - ab[0] * ac[2]) * n[1]
            + (ab[0] * ac[1] - ab[1] * ac[0]) * n[2]
    }

    fn assert_triangles_face_normal(mesh: &MeshData) {
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let index = [
                triangle[0] as usize,
                triangle[1] as usize,
                triangle[2] as usize,
            ];
            assert!(triangle_dot_normal(mesh, index) > 0.0);
        }
    }

    #[test]
    fn board_caps_face_their_normals() {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        let mesh = board_mesh(
            &[BoardContour {
                points: &outline,
                hole: false,
            }],
            1.6,
        )
        .unwrap();

        assert_triangles_face_normal(&mesh);
    }

    #[test]
    fn hole_wall_normals_face_into_the_opening() {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        let hole = [[5.0, 5.0], [8.0, 5.0], [8.0, 8.0], [5.0, 8.0]];
        let mesh = board_mesh(
            &[
                BoardContour {
                    points: &outline,
                    hole: false,
                },
                BoardContour {
                    points: &hole,
                    hole: true,
                },
            ],
            1.6,
        )
        .unwrap();
        let center = [6.5, 6.5];
        let mut walls = 0;
        for (pos, normal) in mesh.positions.iter().zip(&mesh.normals) {
            if normal[2] != 0.0 {
                continue;
            }
            let on_outline = pos[0] <= 0.0 || pos[0] >= 20.0 || pos[1] <= 0.0 || pos[1] >= 20.0;
            if on_outline {
                continue;
            }
            walls += 1;
            let to_center = [center[0] - pos[0], center[1] - pos[1]];
            assert!(
                normal[0] * to_center[0] + normal[1] * to_center[1] > 0.0,
                "hole wall normal {normal:?} at {pos:?} faces away from the opening"
            );
        }
        assert!(walls > 0);
    }

    #[test]
    fn board_mesh_preserves_concave_notch_and_hole() {
        let outline = [
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 2.0],
            [2.0, 2.0],
            [2.0, 6.0],
            [0.0, 6.0],
        ];
        let hole = [[0.5, 0.5], [0.5, 1.5], [1.5, 1.5], [1.5, 0.5]];
        let mesh = board_mesh(
            &[
                BoardContour {
                    points: &outline,
                    hole: false,
                },
                BoardContour {
                    points: &hole,
                    hole: true,
                },
            ],
            1.2,
        )
        .unwrap();
        let contains_on_top = |point: [f32; 2]| {
            mesh.indices.as_chunks::<3>().0.iter().any(|triangle| {
                let vertices = [triangle[0], triangle[1], triangle[2]]
                    .map(|index| mesh.positions[index as usize]);
                if !vertices.iter().all(|vertex| (vertex[2] - 1.2).abs() < 1e-5) {
                    return false;
                }
                let cross = |a: [f32; 3], b: [f32; 3]| {
                    (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0])
                };
                let sides = [
                    cross(vertices[0], vertices[1]),
                    cross(vertices[1], vertices[2]),
                    cross(vertices[2], vertices[0]),
                ];
                sides.iter().all(|side| *side >= -1e-5) || sides.iter().all(|side| *side <= 1e-5)
            })
        };
        assert!(contains_on_top([1.0, 4.0]));
        assert!(!contains_on_top([4.0, 4.0]));
        assert!(!contains_on_top([1.0, 1.0]));
    }

    #[test]
    fn external_wall_normals_face_away_from_the_board() {
        let outline = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];
        let mesh = board_mesh(
            &[BoardContour {
                points: &outline,
                hole: false,
            }],
            1.6,
        )
        .unwrap();
        let center = [10.0, 10.0];
        let mut walls = 0;
        for (pos, normal) in mesh.positions.iter().zip(&mesh.normals) {
            if normal[2] != 0.0 {
                continue;
            }
            walls += 1;
            let outward = [pos[0] - center[0], pos[1] - center[1]];
            assert!(
                normal[0] * outward[0] + normal[1] * outward[1] > 0.0,
                "outer wall normal {normal:?} at {pos:?} faces into the board"
            );
        }
        assert!(walls > 0);
        assert_triangles_face_normal(&mesh);
    }

    #[test]
    fn back_surface_triangles_follow_the_rear_normal() {
        let polygon = [[0.0, 0.0], [5.0, 0.0], [5.0, 4.0], [0.0, 4.0]];
        let mesh = surface_mesh(&polygon, -0.001, [0.0, 0.0, -1.0]).unwrap();

        assert_triangles_face_normal(&mesh);
    }

    #[test]
    fn silkscreen_strokes_tessellate_at_the_lifted_plane() {
        let outline = [[0.0, 0.0], [10.0, 0.0], [10.0, 8.0], [0.0, 8.0]];
        let mesh = stroke_mesh(&outline, 0.2, 1.602, [0.0, 0.0, 1.0]).unwrap();

        assert!(mesh.indices.len() >= 6);
        assert!(
            mesh.positions
                .iter()
                .all(|point| (point[2] - 1.602).abs() < 1e-5)
        );
    }

    #[test]
    fn surface_triangles_are_clipped_at_notches_and_drills() {
        let notched_outline = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [6.0, 10.0],
            [6.0, 8.0],
            [4.0, 8.0],
            [4.0, 10.0],
            [0.0, 10.0],
        ];
        let mut crosses_notch = MeshData {
            positions: vec![[1.0, 9.0, 1.0], [9.0, 9.0, 1.0], [5.0, 1.0, 1.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            colors: None,
        };
        let board = [BoardContour {
            points: &notched_outline,
            hole: false,
        }];
        clip_surface_to_board(&mut crosses_notch, &board, &[]);
        assert!(!crosses_notch.indices.is_empty());
        assert!(crosses_notch.indices.as_chunks::<3>().0.iter().all(|t| {
            let p = t
                .iter()
                .map(|i| crosses_notch.positions[*i as usize])
                .fold([0., 0.], |sum, p| [sum[0] + p[0] / 3., sum[1] + p[1] / 3.]);
            polygon_contains(p, &notched_outline)
        }));

        let outline = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let drill = vec![[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0]];
        let mut crosses_drill = MeshData {
            positions: vec![[1.0, 1.0, 1.0], [8.0, 1.0, 1.0], [1.0, 8.0, 1.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            colors: None,
        };
        let board = [BoardContour {
            points: &outline,
            hole: false,
        }];
        clip_surface_to_board(&mut crosses_drill, &board, &[drill]);
        assert!(!crosses_drill.indices.is_empty());
        assert!(crosses_drill.indices.as_chunks::<3>().0.iter().all(|t| {
            let p = t
                .iter()
                .map(|i| crosses_drill.positions[*i as usize])
                .fold([0., 0.], |sum, p| [sum[0] + p[0] / 3., sum[1] + p[1] / 3.]);
            !(p[0] > 4. && p[0] < 6. && p[1] > 4. && p[1] < 6.)
        }));
    }

    #[test]
    fn whole_surface_clipping_matches_ordered_triangle_clipping() {
        let square = [[-12., -12.], [12., -12.], [12., 12.], [-12., 12.]];
        let island = [[23., 23.], [29., 23.], [29., 29.], [23., 29.]];
        let cutout = vec![[1., 1.], [2., 1.], [2., 2.], [1., 2.]];
        let a = [2.1858141, 2.4246151];
        let b = [3.8611388, 4.244195];
        let c = [5.2427573, 5.744779];
        let d = [6.5744257, 7.191112];
        let roundoff = [square[0], square[1], square[2], square[3], a, b];
        let notch = [
            [0., 0.],
            [4., 0.],
            [4., 4.],
            [3., 4.],
            [3., 1.],
            [1., 1.],
            [1., 4.],
            [0., 4.],
        ];
        // The stock f32 predicate can report a crossing between disjoint AABBs.
        assert!(b[0] < c[0] && segments_cross(a, b, c, d));

        let interior = [[-0.0, 2.], [0.5, 2.], [0.5, 3.], [0., 3.]];
        let bits = |values: &[[f32; 3]]| {
            values
                .iter()
                .map(|v| v.map(f32::to_bits))
                .collect::<Vec<_>>()
        };
        let square: &[[f32; 2]] = &square;
        let cases = [
            (interior, &[square][..], std::slice::from_ref(&cutout), true),
            (interior, &[], std::slice::from_ref(&cutout), false),
            (interior, &[&island, square], &[], true),
            (
                [[-12., 2.], [-11., 2.], [-11., 3.], [-12., 3.]],
                &[square],
                &[],
                false,
            ),
            (
                [[2., 2.], [3., 1.], [3., 2.], [2., 1.]],
                &[square],
                std::slice::from_ref(&cutout),
                false,
            ),
            (
                [[0.5, 3.], [3.5, 3.], [2., 0.5], [2., 0.7]],
                &[&notch],
                &[],
                false,
            ),
            ([c, d, [5.3, 5.8], [6.1, 6.]], &[&roundoff], &[], false),
        ];
        for (xy, outlines, holes, admits) in cases {
            let contours: Vec<_> = outlines
                .iter()
                .map(|&points| BoardContour {
                    points,
                    hole: false,
                })
                .collect();
            let clipper = SurfaceClipper::new(&contours, holes);
            let mut indices = [0, 1, 2, 3, 2, 0, 1, 1, 1].repeat(6);
            indices.extend([2, 3]);
            let mut trial = MeshData {
                positions: xy.map(|[x, y]| [x, y, -0.0]).to_vec(),
                normals: vec![[0., 0., -1.], [0., -0.0, 1.], [1., 1., 0.], [-0.0, 1., -1.]],
                indices,
                colors: Some(vec![[0.25, 0.5, 1.0]; 4]),
            };
            let mut stock = trial.clone();
            let bbox = surface_bounds(&trial.positions).unwrap();
            assert_eq!(
                clipper.surface_inside_outline(bbox, &trial) && !clipper.has_hole_overlap(bbox),
                admits
            );
            if !clipper.outlines.is_empty() {
                clipper
                    .clip_with(
                        &mut stock,
                        FillScratch {
                            tessellator: &mut FillTessellator::new(),
                            buffers: &mut VertexBuffers::new(),
                        },
                        clipper.outlines.iter(),
                        |ring| ring,
                        |ring, polygon| triangle_fully_inside(polygon, &ring.points),
                        ClipFlags {
                            surface_inside: false,
                            possible_holes: true,
                        },
                    )
                    .unwrap();
            }
            clipper.clip(&mut trial).unwrap();
            assert_eq!(trial.indices, stock.indices);
            assert_eq!(bits(&trial.positions), bits(&stock.positions));
            assert_eq!(bits(&trial.normals), bits(&stock.normals));
            assert_eq!(trial.colors, stock.colors);
        }
    }

    #[test]
    fn surface_clipping_promotes_only_after_productive_work() {
        let ring: Vec<_> = (0..MIN_INDEXED_EDGES)
            .map(|i| {
                let angle = i as f32 * std::f32::consts::TAU / MIN_INDEXED_EDGES as f32;
                [10.0 * angle.cos(), 10.0 * angle.sin()]
            })
            .collect();
        let clipper = SurfaceClipper::new(
            &[BoardContour {
                points: &ring,
                hole: false,
            }],
            &[],
        );
        let promotion = clipper.promotion.as_ref().unwrap();
        let print = |x, count| MeshData {
            positions: vec![[x, -0.0, 1.6], [x + 1.0, 0.0, 1.6], [x, 1.0, 1.6]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: [0, 1, 2].repeat(count),
            colors: None,
        };

        let mut outside = print(20.0, MIN_CLIPPED_TRIANGLES);
        clipper.clip(&mut outside).unwrap();
        assert!(outside.indices.is_empty());
        assert_eq!(promotion.clipped_triangles.get(), 0);

        let mut inside = print(0.0, MIN_CLIPPED_TRIANGLES - 1);
        clipper.clip(&mut inside).unwrap();
        assert!(promotion.indexes.get().is_none());
        let mut linear = print(0.0, 1);
        clipper.clip(&mut linear).unwrap();
        assert!(promotion.indexes.get().is_none());

        let mut whole_surface = print(0.0, MIN_SURFACE_TRIANGLES_WITH_INDEX);
        clipper.clip(&mut whole_surface).unwrap();
        assert!(promotion.indexes.get().is_none());

        let mut indexed = print(0.0, 1);
        clipper.clip(&mut indexed).unwrap();
        assert!(promotion.indexes.get().unwrap().as_ref().unwrap()[0].is_some());
        assert_eq!(linear.indices, [0, 1, 2]);
        assert_eq!(indexed.indices, linear.indices);
        assert_eq!(indexed.positions[0][1].to_bits(), (-0.0_f32).to_bits());
        assert_eq!(indexed.positions, linear.positions);
        assert_eq!(indexed.normals, linear.normals);
    }

    fn clip_surface_to_board(
        mesh: &mut MeshData,
        contours: &[BoardContour<'_>],
        holes: &[Vec<[f32; 2]>],
    ) {
        SurfaceClipper::new(contours, holes).clip(mesh).unwrap();
    }

    #[test]
    fn clips_crossing_triangles_instead_of_erasing_visible_copper() {
        let outline = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let mut mesh = surface_mesh(&[[-2., 2.], [4., 2.], [4., 8.]], 1.6, [0., 0., 1.]).unwrap();
        let board = [BoardContour {
            points: &outline,
            hole: false,
        }];
        clip_surface_to_board(&mut mesh, &board, &[]);
        assert!(!mesh.indices.is_empty());
        assert!(
            mesh.positions
                .iter()
                .all(|p| p[0] >= -0.001 && p[0] <= 10.001)
        );
    }

    #[test]
    fn disjoint_triangles_with_overlapping_hole_bounds_pass_through() {
        let outline = [[-1., -1.], [11., -1.], [11., 11.], [-1., 11.]];
        let board = [BoardContour {
            points: &outline,
            hole: false,
        }];
        for (triangle, hole) in [
            (
                [[0., 0.], [6., 0.], [0., 6.]],
                vec![[4., 4.], [5., 4.], [5., 5.], [4., 5.]],
            ),
            (
                [[3., 4.], [5., 4.], [4., 6.]],
                vec![
                    [0., 0.],
                    [8., 0.],
                    [8., 8.],
                    [6., 8.],
                    [6., 2.],
                    [2., 2.],
                    [2., 8.],
                    [0., 8.],
                ],
            ),
        ] {
            assert!(overlap(bounds(&triangle), bounds(&hole)));
            // Keep deliberately distinct normals so a needless retessellation
            // is detectable even if it produces the same cap positions.
            let mut mesh = MeshData {
                positions: triangle.map(|[x, y]| [x, y, 1.6]).to_vec(),
                normals: vec![[0., 0., 1.], [0., 1., 1.], [1., 0., 1.]],
                indices: vec![0, 1, 2],
                colors: None,
            };
            let input = mesh.clone();
            clip_surface_to_board(&mut mesh, &board, &[hole]);
            assert_eq!(mesh.positions, input.positions);
            assert_eq!(mesh.normals, input.normals);
            assert_eq!(mesh.indices, input.indices);
        }
    }

    #[test]
    fn clips_one_triangle_against_outline_and_hole() {
        let outline = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let hole = vec![[-1., 4.], [3., 4.], [3., 6.], [-1., 6.]];
        let mut mesh = surface_mesh(&[[-2., 2.], [8., 2.], [-2., 12.]], 1.6, [0., 0., 1.]).unwrap();
        let board = [BoardContour {
            points: &outline,
            hole: false,
        }];
        clip_surface_to_board(&mut mesh, &board, &[hole]);
        assert!(mesh.positions.iter().all(|p| p[0] >= -0.0001));
        assert!((mesh_area(&mesh) - 26.).abs() < 0.0001);
    }

    #[test]
    fn strictly_contained_triangle_uses_even_odd_hole_fill() {
        let outline = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let hole = [[2., 2.], [8., 2.], [8., 8.], [2., 8.]];
        let board = [BoardContour {
            points: &outline,
            hole: false,
        }];
        let source = surface_mesh(&[[3., 3.], [5., 3.], [3., 5.]], 1.6, [0., 0., 1.]).unwrap();
        let mut single = source.clone();
        clip_surface_to_board(&mut single, &board, &[hole.to_vec()]);
        assert!(single.indices.is_empty());

        let mut double = source;
        clip_surface_to_board(&mut double, &board, &[hole.repeat(2)]);
        assert!((mesh_area(&double) - 2.).abs() < 0.0001);
    }

    #[test]
    fn coplanar_triangle_diagonals_are_not_cad_edges() {
        let mesh = MeshData {
            positions: vec![[0., 0., 0.], [10., 0., 0.], [10., 10., 0.], [0., 10., 0.]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..MeshData::default()
        };
        assert_eq!(feature_edges(&mesh).len(), 4);
    }

    #[test]
    fn overlapping_holes_keep_overlap_void() {
        let outline = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let hole_a = vec![[2., 2.], [6., 2.], [6., 8.], [2., 8.]];
        let hole_b = vec![[4., 2.], [8., 2.], [8., 8.], [4., 8.]];
        let mut mesh = surface_mesh(&outline, 1.6, [0., 0., 1.]).unwrap();
        let board = [BoardContour {
            points: &outline,
            hole: false,
        }];
        clip_surface_to_board(&mut mesh, &board, &[hole_a, hole_b]);
        // Center of the overlap region [4..6, 2..8] is (5.0, 5.0); no output
        // triangle may cover it.
        let overlap_covered = mesh.indices.as_chunks::<3>().0.iter().any(|tri| {
            let poly = tri.map(|i| {
                let p = mesh.positions[i as usize];
                [p[0], p[1]]
            });
            polygon_contains([5.0, 5.0], &poly)
        });
        assert!(
            !overlap_covered,
            "overlap of two holes must remain void, not toggle back to solid"
        );
        // Total remaining area: 10*10 - (6*6) = 64.0 (union of [2..6,2..8] and [4..8,2..8] is [2..8,2..8] = 36).
        let area = mesh_area(&mesh);
        assert!(
            (area - 64.0).abs() < 0.05,
            "expected area ~64.0, got {area}"
        );
    }

    fn mesh_area(mesh: &MeshData) -> f32 {
        mesh.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| {
                let xy = tri.map(|index| {
                    let p = mesh.positions[index as usize];
                    [p[0], p[1]]
                });
                polygon_area(&xy)
            })
            .sum()
    }

    #[test]
    fn solid_box_has_twelve_feature_edges() {
        let points = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        let mesh = board_mesh(
            &[BoardContour {
                points: &points,
                hole: false,
            }],
            2.,
        )
        .unwrap();
        assert_eq!(feature_edges(&mesh).len(), 12);
    }

    /// Native clipping workload with the Split 42 surface mix and drill count.
    /// Timing excludes fixture generation, clipper setup and input cloning.
    #[test]
    #[ignore = "manual release benchmark"]
    fn split_scale_clip_bench() {
        use std::{hint::black_box, time::Instant};
        let polygon = |x: f32, y: f32, radius: f32, segments| {
            (0..segments)
                .map(|segment| {
                    let angle = segment as f32 * std::f32::consts::TAU / segments as f32;
                    [x + radius * angle.cos(), y + radius * angle.sin()]
                })
                .collect::<Vec<_>>()
        };
        let left = [[-170., -11.5], [-26., -11.5], [-26., 49.5], [-170., 49.5]];
        let right = left.map(|[x, y]| [x + 210., y]);
        let contours = [
            BoardContour {
                points: &left,
                hole: false,
            },
            BoardContour {
                points: &right,
                hole: false,
            },
        ];
        let center = |i: usize| {
            [
                left[0][0] + (i / 65) as f32 * 210. + 8. + (i % 13) as f32 * 10.,
                -5. + (i % 65 / 13) as f32 * 11.,
            ]
        };
        let holes = (0..129)
            .map(|i| {
                let [x, y] = center(i);
                polygon(x, y, 0.75 + 0.1 * (i % 5) as f32, 24)
            })
            .collect::<Vec<_>>();
        let mut meshes = Vec::new();
        for i in 0..293 {
            let [x, y] = center(i % 129);
            let offset = if i < 230 { 0.0 } else { 2.2 };
            meshes.push(surface_mesh(&polygon(x + offset, y, 1.6, 24), 1.6, [0., 0., 1.]).unwrap());
        }
        let mut stroke = StrokeTessellator::new();
        for i in 0..164 {
            let [x, y] = center(i % 129);
            let offset = if i % 4 == 0 { 0.85 } else { 2.0 };
            meshes.push(
                stroke_mesh_with(
                    &mut stroke,
                    &[
                        [x - 2.0, y + offset],
                        [x + 2.0, y + offset],
                        [x + 2.8, y + 2.0],
                    ],
                    0.18,
                    1.6,
                    [0., 0., 1.],
                )
                .unwrap(),
            );
        }
        for i in 0..76 {
            let [x, y] = center(i);
            let offset = if i % 4 == 0 { 0.95 } else { 2.2 };
            meshes.push(
                crate::text::text_mesh("R42", [x + 0.6, y + offset], 1.0, 45., false, 1.6).unwrap(),
            );
        }
        let mut samples = Vec::new();
        for i in 0..41 {
            let clipper = SurfaceClipper::new(&contours, &holes);
            let mut fill = FillTessellator::new();
            let mut buffers = VertexBuffers::new();
            let mut trial = meshes.clone();
            let start = Instant::now();
            for mesh in &mut trial {
                clipper
                    .clip_with_tessellator(mesh, &mut fill, &mut buffers)
                    .unwrap();
            }
            let elapsed = start.elapsed().as_secs_f64() * 1000.;
            if i != 0 {
                samples.push(elapsed);
            }
            black_box(&trial);
            if i == 0 {
                let area: f64 = trial
                    .iter()
                    .flat_map(|m| {
                        m.indices.as_chunks::<3>().0.iter().map(|t| {
                            let p = t.map(|j| m.positions[j as usize].map(f64::from));
                            let [a, b, c] = p;
                            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs()
                                * 0.5
                        })
                    })
                    .sum();
                println!(
                    "input triangles {}, output triangles {}, area {area:.9}",
                    meshes.iter().map(|m| m.indices.len() / 3).sum::<usize>(),
                    trial.iter().map(|m| m.indices.len() / 3).sum::<usize>()
                );
            }
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "clipper median {:.3} ms p95 {:.3} ms n={}",
            (samples[19] + samples[20]) * 0.5,
            samples[37],
            samples.len()
        );
    }

    /// Native board-body + feature-edge + surface timing harness at Split 42 and Studio 60 scale.
    #[test]
    #[ignore = "manual release benchmark"]
    fn board_build_and_edges_timing_bench() {
        use std::{hint::black_box, time::Instant};
        let polygon = |x: f32, y: f32, radius: f32, segments| {
            (0..segments)
                .map(|segment| {
                    let angle = segment as f32 * std::f32::consts::TAU / segments as f32;
                    [x + radius * angle.cos(), y + radius * angle.sin()]
                })
                .collect::<Vec<_>>()
        };
        let left = [[-170., -11.5], [-26., -11.5], [-26., 49.5], [-170., 49.5]];
        let right = left.map(|[x, y]| [x + 210., y]);
        let center = |i: usize| {
            [
                left[0][0] + (i / 65) as f32 * 210. + 8. + (i % 13) as f32 * 10.,
                -5. + (i % 65 / 13) as f32 * 11.,
            ]
        };
        for (name, hole_count) in [("Split 42 scale", 129usize), ("Studio 60 scale", 6usize)] {
            let holes = (0..hole_count)
                .map(|i| {
                    let [x, y] = center(i);
                    polygon(x, y, 0.75 + 0.1 * (i % 5) as f32, 24)
                })
                .collect::<Vec<_>>();
            let mut contours = vec![
                BoardContour {
                    points: &left,
                    hole: false,
                },
                BoardContour {
                    points: &right,
                    hole: false,
                },
            ];
            for hole in &holes {
                contours.push(BoardContour {
                    points: hole,
                    hole: true,
                });
            }
            let t0 = Instant::now();
            let mesh = board_mesh(&contours, 1.6).unwrap();
            let body_ms = t0.elapsed().as_secs_f64() * 1000.;
            let triangles: Vec<[[f32; 3]; 3]> = mesh
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| t.map(|j| mesh.positions[j as usize]))
                .collect();
            let t1 = Instant::now();
            let edges = feature_edges_from_triangles(triangles.iter().copied(), triangles.len());
            let edges_ms = t1.elapsed().as_secs_f64() * 1000.;
            black_box(&edges);
            println!(
                "{name}: board_mesh={body_ms:.3} ms ({} tris), feature_edges_from_triangles={edges_ms:.3} ms ({} edges)",
                triangles.len(),
                edges.len()
            );
        }
    }

    #[test]
    fn board_mesh_feature_edges_match_triangle_extraction() {
        let polygon = |x: f32, y: f32, radius: f32, segments| {
            (0..segments)
                .map(|segment| {
                    let angle = segment as f32 * std::f32::consts::TAU / segments as f32;
                    [x + radius * angle.cos(), y + radius * angle.sin()]
                })
                .collect::<Vec<_>>()
        };
        let outer = [[0., 0.], [40., 0.], [40., 20.], [0., 20.]];
        let hole_round = polygon(10., 10., 1.5, 24);
        let hole_slot = [[20., 8.], [26., 8.], [26., 12.], [20., 12.]];
        let contours = [
            BoardContour {
                points: &outer,
                hole: false,
            },
            BoardContour {
                points: &hole_round,
                hole: true,
            },
            BoardContour {
                points: &hole_slot,
                hole: true,
            },
        ];
        let mesh = board_mesh(&contours, 1.6).unwrap();
        let triangles: Vec<[[f32; 3]; 3]> = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| t.map(|j| mesh.positions[j as usize]))
            .collect();
        let canonical = |segs: Vec<[[f32; 3]; 2]>| {
            let mut set = std::collections::BTreeSet::new();
            for [a, b] in segs {
                let ka = [
                    quantize_coord(a[0]),
                    quantize_coord(a[1]),
                    quantize_coord(a[2]),
                ];
                let kb = [
                    quantize_coord(b[0]),
                    quantize_coord(b[1]),
                    quantize_coord(b[2]),
                ];
                set.insert(if ka <= kb { (ka, kb) } else { (kb, ka) });
            }
            set
        };
        let extracted = canonical(feature_edges_from_triangles(
            triangles.iter().copied(),
            triangles.len(),
        ));
        let analytic = canonical(board_mesh_feature_edges(&contours, 1.6));
        assert_eq!(analytic, extracted);
    }

    #[test]
    fn pad_with_drill_fast_path_matches_clip_area() {
        let polygon = |x: f32, y: f32, radius: f32, segments| {
            (0..segments)
                .map(|segment| {
                    let angle = segment as f32 * std::f32::consts::TAU / segments as f32;
                    [x + radius * angle.cos(), y + radius * angle.sin()]
                })
                .collect::<Vec<_>>()
        };
        let outer = [[0., 0.], [20., 0.], [20., 20.], [0., 20.]];
        let hole = polygon(10., 10., 0.8, 24);
        let pad = polygon(10., 10., 1.6, 24);
        let contours = [BoardContour {
            points: &outer,
            hole: false,
        }];
        let holes = [hole];
        let clipper = SurfaceClipper::new(&contours, &holes);
        let mut fill = FillTessellator::new();
        let mut buffers = VertexBuffers::new();

        let fast = clipper
            .try_tessellate_filled_with_holes(&pad, 1.6, [0., 0., 1.], &mut fill, &mut buffers)
            .unwrap()
            .expect("pad strictly inside outline containing its drill must use fast path");
        let mut slow = surface_mesh_with(&mut fill, &pad, 1.6, [0., 0., 1.]).unwrap();
        clipper
            .clip_with_tessellator(&mut slow, &mut fill, &mut buffers)
            .unwrap();

        let area = |m: &MeshData| -> f64 {
            m.indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    let [a, b, c] = t.map(|j| m.positions[j as usize].map(f64::from));
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5
                })
                .sum()
        };
        let fast_area = area(&fast);
        let slow_area = area(&slow);
        let analytic_area = f64::from(polygon_area(&pad) - polygon_area(&holes[0]));
        assert!(
            (fast_area - analytic_area).abs() < 1e-4,
            "fast_area={fast_area} analytic_area={analytic_area}"
        );
        assert!(
            (fast_area - slow_area).abs() < 0.1,
            "fast_area={fast_area} slow_area={slow_area}"
        );
    }
}
