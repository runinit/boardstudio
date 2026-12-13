use cavalier_contours::{polyline::*, static_aabb2d_index::StaticAABB2DIndex};
use std::{cell::OnceCell, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
pub(in crate::layered) struct CircleSource {
    pub(in crate::layered) id: Rc<str>,
    pub(in crate::layered) center: [f64; 2],
    pub(in crate::layered) radius: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::layered) enum Source {
    Line([f64; 2], [f64; 2]),
    Circle(CircleSource),
}

// Native Cavalier geometry plus segment lineage; no second curve representation.
//
// The polyline, lineage, cached bounds, and segment index share one `Rc` so
// cloning a `Ring` (profiles clone rings freely) never copies vertices, and
// every mutation goes through `inner_mut`, which drops the derived caches.
// `validated` memoizes a successful `validate`, so a Boolean result that is an
// unchanged input ring (shared backing) skips the self-intersection rescan.
#[derive(Clone)]
pub(in crate::layered) struct Ring {
    inner: Rc<RingInner>,
}

struct RingInner {
    pline: Polyline<f64>,
    sources: Vec<Option<Source>>,
    bounds: OnceCell<Option<[f64; 4]>>,
    index: OnceCell<StaticAABB2DIndex<f64>>,
    validated: OnceCell<()>,
}

/// Manual `Clone`: a clone only ever happens inside `Rc::make_mut` on the
/// mutation path, where derived caches are dropped anyway — never copy a
/// built segment index just to reset it.
impl Clone for RingInner {
    fn clone(&self) -> Self {
        Self {
            pline: self.pline.clone(),
            sources: self.sources.clone(),
            bounds: OnceCell::new(),
            index: OnceCell::new(),
            validated: OnceCell::new(),
        }
    }
}

impl std::ops::Deref for Ring {
    type Target = Polyline<f64>;
    fn deref(&self) -> &Self::Target {
        &self.inner.pline
    }
}

impl Ring {
    pub(in crate::layered) fn pline(&self) -> &Polyline<f64> {
        &self.inner.pline
    }

    pub(in crate::layered) fn sources(&self) -> &[Option<Source>] {
        &self.inner.sources
    }

    pub(in crate::layered) fn from_parts(
        pline: Polyline<f64>,
        sources: Vec<Option<Source>>,
    ) -> Self {
        Self {
            inner: Rc::new(RingInner {
                pline,
                sources,
                bounds: OnceCell::new(),
                index: OnceCell::new(),
                validated: OnceCell::new(),
            }),
        }
    }

    /// Cached [`Polyline::extents`]: computed once per mutation generation.
    pub(in crate::layered) fn cached_bounds(&self) -> Option<[f64; 4]> {
        *self.inner.bounds.get_or_init(|| {
            self.inner
                .pline
                .extents()
                .map(|b| [b.min_x, b.min_y, b.max_x, b.max_y])
        })
    }

    /// Cached segment index passed as `pline1_aabb_index` to every Boolean.
    pub(in crate::layered) fn aabb_index(&self) -> &StaticAABB2DIndex<f64> {
        self.inner
            .index
            .get_or_init(|| self.inner.pline.create_approx_aabb_index())
    }

    /// Structural equality: shared backing or identical vertices and lineage.
    pub(in crate::layered) fn same_path(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
            || (self.inner.pline.vertex_data == other.inner.pline.vertex_data
                && self.inner.sources == other.inner.sources)
    }

    fn inner_mut(&mut self) -> &mut RingInner {
        // `RingInner: Clone` (including the lazily built segment index), so a
        // shared backing store is cloned here and the derived caches are reset.
        let inner = Rc::make_mut(&mut self.inner);
        inner.bounds = OnceCell::new();
        inner.index = OnceCell::new();
        inner.validated = OnceCell::new();
        inner
    }

    pub(in crate::layered) fn set_sources(&mut self, sources: Vec<Option<Source>>) {
        self.inner_mut().sources = sources;
    }

    pub(in crate::layered) fn fill_sources(&mut self, source: Option<Source>) {
        let inner = self.inner_mut();
        let count = inner.pline.vertex_count();
        inner.sources = vec![source; count];
    }

    pub(in crate::layered) fn remove_vertex(&mut self, index: usize) {
        let inner = self.inner_mut();
        inner.pline.remove(index);
        inner.sources.remove(index);
    }

    pub(in crate::layered) fn set_vertex(&mut self, index: usize, vertex: PlineVertex<f64>) {
        self.inner_mut().pline.set_vertex(index, vertex);
    }

    pub(in crate::layered) fn new_closed() -> Self {
        Self::from_parts(Polyline::new_closed(), vec![])
    }

    pub(in crate::layered) fn add(&mut self, x: f64, y: f64, bulge: f64) {
        let inner = self.inner_mut();
        inner.pline.add(x, y, bulge);
        inner.sources.push(None);
    }

    pub(in crate::layered) fn add_sourced(&mut self, vertex: PlineVertex<f64>, source: Source) {
        let inner = self.inner_mut();
        inner.pline.add_vertex(vertex);
        inner.sources.push(Some(source));
    }

    pub(in crate::layered) fn invert_direction_mut(&mut self) {
        let inner = self.inner_mut();
        inner.pline.invert_direction_mut();
        inner.sources.reverse();
        if !inner.sources.is_empty() {
            inner.sources.rotate_left(1);
        }
    }
}

pub(in crate::layered) const POSITION_EPS: f64 = 1e-10;
/// AABB separation that proves Cavalier disjointness despite `f64` rounding and the
/// `POSITION_EPS` vertex budget. Pairs closer than this fall through to exact checks.
pub(in crate::layered) const AABB_DISJOINT_EPS: f64 = POSITION_EPS * 100.0;

pub(in crate::layered) fn aabb_disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    a[2] + AABB_DISJOINT_EPS < b[0]
        || b[2] + AABB_DISJOINT_EPS < a[0]
        || a[3] + AABB_DISJOINT_EPS < b[1]
        || b[3] + AABB_DISJOINT_EPS < a[1]
}

pub(in crate::layered) fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

pub(in crate::layered) fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub(in crate::layered) fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub(in crate::layered) fn along(a: [f64; 2], u: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + t * u[0], a[1] + t * u[1]]
}

// A trim of at most a semicircle has sagitta at most half its chord.
pub(in crate::layered) fn collapse_micro_segments(ring: &mut Ring) {
    while let Some((index, _)) = ring
        .iter_segments()
        .enumerate()
        .find(|(_, (a, b))| (a.x - b.x).hypot(a.y - b.y) <= POSITION_EPS)
    {
        ring.remove_vertex(index);
    }
}

pub(in crate::layered) fn validate(r: &Ring) -> Result<(), String> {
    // Validation is a pure function of the immutable backing store; only
    // success is memoized, so failures still report on every call.
    if r.inner.validated.get().is_some() {
        return Ok(());
    }
    if r.sources().len() != r.vertex_count() {
        return Err("contour is missing structural segment sources".into());
    }
    for (vertex, source) in r.iter_vertexes().zip(r.sources()) {
        match (vertex.bulge == 0., source) {
            (true, Some(Source::Line(_, _))) => (),
            (false, Some(Source::Circle(circle)))
                if circle.radius.is_finite()
                    && circle.radius > 0.
                    && circle.center.into_iter().all(f64::is_finite) => {}
            _ => {
                return Err(
                    "contour segment has no matching structural line or circular source".into(),
                );
            }
        }
    }
    if !r.is_closed()
        || r.vertex_count() < 2
        || r.iter_vertexes().any(|p| {
            !p.x.is_finite() || !p.y.is_finite() || !p.bulge.is_finite() || p.bulge.abs() > 1.
        })
        || r.area() == 0.
        || r.scan_for_self_intersect_opt(&PlineSelfIntersectOptions {
            pos_equal_eps: POSITION_EPS,
            ..Default::default()
        })
    {
        return Err(format!(
            "invalid or self-touching line/arc contour at {:?}",
            r.cached_bounds()
        ));
    }
    let _ = r.inner.validated.set(());
    Ok(())
}

/// Test-only straight-segment ring builder (the exact path builds rings through
/// `parse::exact_ring_to_ring`, which preserves arc lineage).
#[cfg(test)]
pub(in crate::layered) fn line_ring(
    points: impl IntoIterator<Item = [f64; 2]>,
) -> Result<Ring, String> {
    let mut r = Ring::new_closed();
    for [x, y] in points {
        r.add(x, y, 0.);
    }
    collapse_micro_segments(&mut r);
    if r.vertex_count() < 3 {
        return Err("invalid or self-touching line/arc contour".into());
    }
    r.set_sources(
        r.iter_segments()
            .map(|(a, b)| Some(Source::Line([a.x, a.y], [b.x, b.y])))
            .collect(),
    );
    validate(&r)?;
    Ok(ccw(r))
}

pub(in crate::layered) fn ccw(mut r: Ring) -> Ring {
    if r.area() < 0. {
        r.invert_direction_mut();
    }
    r
}
