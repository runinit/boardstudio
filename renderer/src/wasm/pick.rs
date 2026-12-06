//! CPU ray picking: world-to-local rays, chunked triangle walks, and the
//! deterministic nearest-hit bookkeeping behind `Renderer::pick`.
//!
//! Everything above the `wasm32` section is pure geometry so it also builds as
//! a native test module (`lib.rs` mounts this file under `cfg(test)`).

use crate::math::{bounds_of, ray_aabb_t_min, ray_intersects_aabb};
use std::cell::OnceCell;
use three_d::{InnerSpace, Mat4, SquareMatrix, Vec3, Vec4};

/// Objects with more triangles than this walk lazily built chunk AABBs.
const CHUNKED_PICK_TRIANGLES: usize = 500;
/// Triangles per lazily built pick chunk.
const CHUNK_TRIANGLES: usize = 64;

/// One chunk of a large object's triangle soup with its local-space bounds,
/// built lazily on first pick so upload stays O(1).
pub(super) struct PickChunk {
    min: Vec3,
    max: Vec3,
    start: usize,
    end: usize,
}

/// Split `triangles` into 64-triangle chunks with precomputed AABBs.
fn build_pick_chunks(triangles: &[[Vec3; 3]]) -> Vec<PickChunk> {
    triangles
        .chunks(CHUNK_TRIANGLES)
        .enumerate()
        .map(|(index, chunk)| {
            let (min, max) = bounds_of(chunk.iter().flatten().copied());
            PickChunk {
                min,
                max,
                start: index * CHUNK_TRIANGLES,
                end: index * CHUNK_TRIANGLES + chunk.len(),
            }
        })
        .collect()
}

/// Möller–Trumbore hit distance for one triangle, or `None` when the ray
/// misses or the hit is not nearer than `nearest`.
fn pick_triangle_distance(
    origin: Vec3,
    direction: Vec3,
    triangle: &[Vec3; 3],
    nearest: f32,
) -> Option<f32> {
    let a = triangle[1] - triangle[0];
    let b = triangle[2] - triangle[0];
    let h = direction.cross(b);
    let det = a.dot(h);
    if det.abs() < 0.000001 {
        return None;
    }
    let inv_det = 1.0 / det;
    let delta = origin - triangle[0];
    let u = delta.dot(h) * inv_det;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = delta.cross(a);
    let v = direction.dot(q) * inv_det;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let distance = b.dot(q) * inv_det;
    if distance < 0.0 || distance > nearest {
        return None;
    }
    Some(distance)
}

/// Nearer hits win; equal-depth ties go to the lower scene order.
#[inline]
fn is_better_pick(distance: f32, order: usize, nearest: f32, best_order: usize) -> bool {
    distance < nearest || (distance == nearest && order < best_order)
}

/// A world pick ray expressed in one object's local frame. Because the inverse
/// transform applies to both the origin and the unnormalized direction, the same
/// ray parameter `t` identifies the hit in both frames even under scale, allowing
/// `t` to be compared directly across objects.
#[derive(Clone, Copy)]
pub(super) struct LocalRay {
    origin: Vec3,
    direction: Vec3,
    transform: Mat4,
    identity: bool,
    offset: f32,
}

impl LocalRay {
    /// Map a world ray into the frame of an object posed by `transform` and
    /// lifted by the exploded-view Z `offset`; `None` when `transform` is singular.
    pub(super) fn new(
        world_origin: Vec3,
        world_dir: Vec3,
        transform: Mat4,
        offset: f32,
    ) -> Option<Self> {
        let lifted = world_origin - Vec3::new(0., 0., offset);
        let identity = transform == Mat4::identity();
        let (origin, direction) = if identity {
            (lifted, world_dir)
        } else {
            let inverse = transform.invert()?;
            (
                (inverse * lifted.extend(1.)).truncate(),
                (inverse * world_dir.extend(0.)).truncate(),
            )
        };
        Some(Self {
            origin,
            direction,
            transform,
            identity,
            offset,
        })
    }

    /// Map a local-frame point back to world space (pose, then exploded lift).
    pub(super) fn world_point(&self, p: Vec3) -> Vec3 {
        let posed = if self.identity {
            p
        } else {
            (self.transform * p.extend(1.)).truncate()
        };
        posed + Vec3::new(0., 0., self.offset)
    }

    /// Entry distance into an optional local AABB within `[0, max_t]`; objects
    /// without bounds always qualify at `0`.
    pub(super) fn entry_t(&self, aabb: Option<(Vec3, Vec3)>, max_t: f32) -> Option<f32> {
        match aabb {
            Some((min, max)) => ray_aabb_t_min(self.origin, self.direction, min, max, max_t),
            None => Some(0.0),
        }
    }
}

/// Running nearest-hit state shared across every object one pick tests.
pub(super) struct PickHits<'s> {
    pub(super) nearest: f32,
    best_order: usize,
    section: Option<Vec4>,
    pub(super) picked: Option<&'s str>,
}

impl<'s> PickHits<'s> {
    pub(super) fn new(section: Option<Vec4>) -> Self {
        Self {
            nearest: f32::INFINITY,
            best_order: usize::MAX,
            section,
            picked: None,
        }
    }

    /// Test one triangle and record `id` when it becomes the best hit that the
    /// section plane does not clip away. Returns whether it was recorded.
    pub(super) fn test(
        &mut self,
        ray: &LocalRay,
        order: usize,
        triangle: &[Vec3; 3],
        id: &'s str,
    ) -> bool {
        let Some(distance) =
            pick_triangle_distance(ray.origin, ray.direction, triangle, self.nearest)
        else {
            return false;
        };
        if !is_better_pick(distance, order, self.nearest, self.best_order) {
            return false;
        }
        if let Some(plane) = self.section {
            let world = ray.world_point(ray.origin + ray.direction * distance);
            if world.dot(plane.truncate()) > plane.w {
                return false;
            }
        }
        self.nearest = distance;
        self.best_order = order;
        self.picked = Some(id);
        true
    }

    /// Test a triangle slice. With a `chunks` cache, slices over the chunking
    /// threshold first reject lazily built chunk AABBs against the current
    /// nearest hit so most of a large soup skips per-triangle tests.
    pub(super) fn test_slice(
        &mut self,
        ray: &LocalRay,
        order: usize,
        triangles: &[[Vec3; 3]],
        chunks: Option<&OnceCell<Vec<PickChunk>>>,
        id: &'s str,
    ) {
        match chunks {
            Some(cell) if triangles.len() > CHUNKED_PICK_TRIANGLES => {
                for chunk in cell.get_or_init(|| build_pick_chunks(triangles)) {
                    if !ray_intersects_aabb(
                        ray.origin,
                        ray.direction,
                        chunk.min,
                        chunk.max,
                        self.nearest,
                    ) {
                        continue;
                    }
                    for triangle in &triangles[chunk.start..chunk.end] {
                        self.test(ray, order, triangle, id);
                    }
                }
            }
            _ => {
                for triangle in triangles {
                    self.test(ray, order, triangle, id);
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod renderer {
    use super::{LocalRay, PickHits};
    use crate::wasm::render::{BatchMember, MeshBatch};
    use crate::wasm::{RenderObject, Renderer, exploded_view_offset};
    use three_d::Vec3;

    enum PickTarget<'a> {
        Object(&'a RenderObject),
        BatchMember(&'a MeshBatch, &'a BatchMember),
    }

    /// One object or batch member whose bounds the pick ray enters at `t_min`.
    pub(in crate::wasm) struct PickCandidate<'a> {
        pub(in crate::wasm) t_min: f32,
        pub(in crate::wasm) order: usize,
        target: PickTarget<'a>,
        ray: LocalRay,
    }

    impl<'a> PickCandidate<'a> {
        /// Walk this candidate's triangles into `hits`.
        pub(in crate::wasm) fn walk(&self, hits: &mut PickHits<'a>) {
            match self.target {
                PickTarget::Object(object) => hits.test_slice(
                    &self.ray,
                    self.order,
                    object.triangles(),
                    Some(&object.pick_chunks),
                    &object.id,
                ),
                PickTarget::BatchMember(batch, member) => hits.test_slice(
                    &self.ray,
                    self.order,
                    &batch.all_triangles[member.tri_range.clone()],
                    None,
                    &member.id,
                ),
            }
        }
    }

    impl Renderer {
        /// Visible objects and batch members whose bounds the world ray enters
        /// within `max_t`, unsorted.
        pub(in crate::wasm) fn pick_candidates(
            &self,
            origin: Vec3,
            direction: Vec3,
            max_t: f32,
        ) -> Vec<PickCandidate<'_>> {
            let (view, amount) = (&self.scene.state.view, self.scene.state.explode_amount);
            let mut candidates = Vec::new();
            for object in self.pickable_objects() {
                let offset = exploded_view_offset(view, object.explode, amount);
                let Some(ray) = LocalRay::new(origin, direction, object.world_transform(), offset)
                else {
                    continue;
                };
                if let Some(t_min) = ray.entry_t(object.local_aabb, max_t) {
                    candidates.push(PickCandidate {
                        t_min,
                        order: object.scene_order,
                        target: PickTarget::Object(object),
                        ray,
                    });
                }
            }
            for batch in self
                .scene
                .batches
                .iter()
                .filter(|b| b.render_object.visible)
            {
                let offset = exploded_view_offset(view, batch.explode, amount);
                let Some(ray) = LocalRay::new(origin, direction, batch.base_transform, offset)
                else {
                    continue;
                };
                if ray.entry_t(batch.render_object.local_aabb, max_t).is_none() {
                    continue;
                }
                for member in batch.members.iter().filter(|m| m.visible && !m.excluded) {
                    if let Some(t_min) = ray.entry_t(member.local_aabb, max_t) {
                        candidates.push(PickCandidate {
                            t_min,
                            order: member.scene_order,
                            target: PickTarget::BatchMember(batch, member),
                            ray,
                        });
                    }
                }
            }
            candidates
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use three_d::Deg;

    /// Unit right triangle in the local XY plane at height `z`.
    fn flat_triangle(z: f32) -> [Vec3; 3] {
        [
            Vec3::new(0., 0., z),
            Vec3::new(1., 0., z),
            Vec3::new(0., 1., z),
        ]
    }

    fn down_ray(transform: Mat4, offset: f32) -> LocalRay {
        LocalRay::new(
            Vec3::new(0.25, 0.25, 10.),
            Vec3::new(0., 0., -1.),
            transform,
            offset,
        )
        .unwrap()
    }

    fn assert_close(a: Vec3, b: Vec3) {
        assert!((a - b).magnitude() < 1e-4, "{a:?} != {b:?}");
    }

    #[test]
    fn local_ray_identity_only_subtracts_the_exploded_offset() {
        let ray = down_ray(Mat4::identity(), 3.);
        assert!(ray.identity);
        assert_close(ray.origin, Vec3::new(0.25, 0.25, 7.));
        assert_close(ray.direction, Vec3::new(0., 0., -1.));
        assert_close(
            ray.world_point(Vec3::new(1., 2., 0.)),
            Vec3::new(1., 2., 3.),
        );
    }

    #[test]
    fn local_ray_round_trips_through_a_posed_transform() {
        let transform = Mat4::from_translation(Vec3::new(5., -2., 1.))
            * Mat4::from_angle_z(Deg(90.))
            * Mat4::from_scale(2.);
        let world_origin = Vec3::new(1., 2., 9.);
        let world_dir = Vec3::new(0.2, -0.1, -1.);
        let ray = LocalRay::new(world_origin, world_dir, transform, 4.).unwrap();
        assert!(!ray.identity);
        // Local points along the ray map back onto the world ray.
        for t in [0., 0.5, 3.] {
            assert_close(
                ray.world_point(ray.origin + ray.direction * t),
                world_origin + world_dir * t,
            );
        }
    }

    #[test]
    fn local_ray_rejects_singular_transforms() {
        assert!(
            LocalRay::new(
                Vec3::new(0., 0., 1.),
                Vec3::new(0., 0., -1.),
                Mat4::from_nonuniform_scale(1., 0., 1.),
                0.,
            )
            .is_none()
        );
    }

    #[test]
    fn local_ray_entry_t_defaults_unbounded_objects_to_zero_and_respects_max_t() {
        let ray = down_ray(Mat4::identity(), 0.);
        let aabb = Some((Vec3::new(0., 0., 0.), Vec3::new(1., 1., 2.)));
        assert_eq!(ray.entry_t(None, 1.), Some(0.0));
        let t = ray.entry_t(aabb, f32::INFINITY).unwrap();
        assert!((t - 8.).abs() < 1e-3, "{t}");
        assert_eq!(ray.entry_t(aabb, 5.), None);
    }

    #[test]
    fn pick_hits_keeps_the_nearest_triangle_and_breaks_ties_by_order() {
        let ray = down_ray(Mat4::identity(), 0.);
        let low = flat_triangle(0.);
        let high = flat_triangle(2.);
        let mut hits = PickHits::new(None);
        assert!(hits.test(&ray, 5, &low, "low"));
        assert!(hits.test(&ray, 9, &high, "high"));
        assert!(!hits.test(&ray, 1, &low, "farther"));
        assert_eq!(hits.picked, Some("high"));
        assert!((hits.nearest - 8.).abs() < 1e-5);

        // Equal depth: the lower scene order wins regardless of test order.
        assert!(!hits.test(&ray, 12, &high, "later"));
        assert!(hits.test(&ray, 3, &high, "earlier"));
        assert_eq!(hits.picked, Some("earlier"));
    }

    #[test]
    fn pick_hits_skips_hits_clipped_by_the_world_section_plane() {
        // Keep world z <= 4: the posed/lifted triangle at world z = 5 is clipped
        // even though its local height is 0.
        let section = Some(Vec4::new(0., 0., 1., 4.));
        let lifted = down_ray(Mat4::from_translation(Vec3::new(0., 0., 3.)), 2.);
        let mut hits = PickHits::new(section);
        assert!(!hits.test(&lifted, 0, &flat_triangle(0.), "clipped"));
        assert_eq!(hits.picked, None);
        assert_eq!(hits.nearest, f32::INFINITY);

        let below = down_ray(Mat4::identity(), 0.);
        assert!(hits.test(&below, 1, &flat_triangle(1.), "kept"));
        assert_eq!(hits.picked, Some("kept"));
    }

    #[test]
    fn pick_hits_slices_chunk_only_above_the_threshold_and_match_flat_walks() {
        let soup = |count: usize| -> Vec<[Vec3; 3]> {
            (0..count)
                .map(|i| {
                    let shift = Vec3::new(i as f32 * 3., 0., 0.);
                    flat_triangle(i as f32 * 0.001).map(|v| v + shift)
                })
                .collect()
        };
        let ray = down_ray(Mat4::identity(), 0.);

        let small = soup(CHUNKED_PICK_TRIANGLES);
        let small_cell = OnceCell::new();
        let mut hits = PickHits::new(None);
        hits.test_slice(&ray, 0, &small, Some(&small_cell), "small");
        assert!(small_cell.get().is_none());
        assert_eq!(hits.picked, Some("small"));

        let mut large = soup(CHUNKED_PICK_TRIANGLES + 1);
        *large.last_mut().unwrap() = flat_triangle(3.0);
        let cell = OnceCell::new();
        let mut chunked = PickHits::new(None);
        chunked.test_slice(&ray, 0, &large, Some(&cell), "large");
        let chunks = cell.get().unwrap();
        assert_eq!(chunks.len(), large.len().div_ceil(CHUNK_TRIANGLES));
        assert_eq!(chunks.last().unwrap().end, large.len());

        let mut flat = PickHits::new(None);
        flat.test_slice(&ray, 0, &large, None, "large");
        assert_eq!(chunked.picked, Some("large"));
        assert!((chunked.nearest - 7.0).abs() < 1e-5);
        assert_eq!(chunked.nearest, flat.nearest);
    }

    #[test]
    fn pick_hits_miss_leaves_state_untouched() {
        let ray = LocalRay::new(
            Vec3::new(5., 5., 10.),
            Vec3::new(0., 0., -1.),
            Mat4::identity(),
            0.,
        )
        .unwrap();
        let mut hits = PickHits::new(None);
        hits.test_slice(&ray, 0, &[flat_triangle(0.)], None, "miss");
        assert_eq!(hits.picked, None);
        assert_eq!(hits.nearest, f32::INFINITY);
    }
}
