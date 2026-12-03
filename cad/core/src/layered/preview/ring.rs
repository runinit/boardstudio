//! 2D ring wrappers, boolean operations, and polyline sampling for layered previews.
use super::super::{
    contours,
    region::{self, RingOps},
    tessellation::chord_span,
    validation,
};
use crate::mesh::Point3;
use cavalier_contours::{polyline::*, static_aabb2d_index::StaticAABB2DIndex};
use spade::Point2;
use std::{
    cell::OnceCell,
    f64::consts::{PI, TAU},
    rc::Rc,
};

pub(super) const PREVIEW_POS_EPS: f64 = 1e-6;
const PREVIEW_DEFLECTION_MM: f64 = 0.15;
const PREVIEW_ANGULAR_RAD: f64 = 0.5;
pub(super) const JOIN_EPS: f64 = 1e-5;

pub(super) type Bounds = [f64; 4];
pub(super) type PreviewRegion = region::Region<PreviewRing>;
pub(super) type Profile = region::Profile<PreviewRing>;
pub(super) type Triangle = [Point3; 3];

#[derive(Clone)]
pub(super) struct PreviewRing(Rc<RingGeometry>);

pub(super) struct RingGeometry {
    pline: Polyline<f64>,
    bounds: Bounds,
    index: OnceCell<StaticAABB2DIndex<f64>>,
    samples: OnceCell<Option<Vec<SampledSegment>>>,
    circle_steps: Option<usize>,
}

impl PreviewRing {
    pub(super) fn new(pline: Polyline<f64>) -> Option<Self> {
        Self::with_steps(pline, None)
    }

    fn with_steps(mut pline: Polyline<f64>, circle_steps: Option<usize>) -> Option<Self> {
        if let Some(clean) = pline.remove_repeat_pos(PREVIEW_POS_EPS) {
            pline = clean;
        }
        let area = pline.area();
        if pline.vertex_count() < 2 || !area.is_finite() || area == 0. {
            return None;
        }
        if area < 0. {
            pline.invert_direction_mut();
        }
        let b = pline.extents()?;
        let bounds = [b.min_x, b.min_y, b.max_x, b.max_y];
        if !bounds.into_iter().all(validation::admissible_coordinate) {
            return None;
        }
        Some(Self(Rc::new(RingGeometry {
            pline,
            bounds,
            index: OnceCell::new(),
            samples: OnceCell::new(),
            circle_steps,
        })))
    }

    pub(super) fn polygon(points: impl IntoIterator<Item = [f64; 2]>) -> Option<Self> {
        let mut pline = Polyline::new_closed();
        for [x, y] in points {
            pline.add(x, y, 0.);
        }
        Self::new(pline)
    }

    pub(super) fn circle(center: [f64; 2], radius: f64, steps: Option<usize>) -> Option<Self> {
        if radius <= contours::POSITION_EPS {
            return None;
        }
        let [x, y] = center;
        let mut pline = Polyline::new_closed();
        pline.add(x + radius, y, 1.);
        pline.add(x - radius, y, 1.);
        Self::with_steps(pline, steps)
    }

    pub(super) fn pline(&self) -> &Polyline<f64> {
        &self.0.pline
    }

    pub(super) fn bounds(&self) -> Bounds {
        self.0.bounds
    }

    pub(super) fn ptr_key(&self) -> *const RingGeometry {
        Rc::as_ptr(&self.0)
    }

    pub(super) fn same_path(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.pline.vertex_data == other.0.pline.vertex_data
    }

    pub(super) fn is_coaxial(&self, center: [f64; 2]) -> bool {
        self.0.pline.iter_segments().all(|(a, b)| {
            if a.bulge == 0. {
                return false;
            }
            let (_, c) = seg_arc_radius_and_center(a, b);
            (c.x - center[0]).hypot(c.y - center[1]) <= PREVIEW_POS_EPS
        })
    }

    pub(super) fn samples(&self) -> Option<&[SampledSegment]> {
        self.0
            .samples
            .get_or_init(|| sample_polyline(self))
            .as_deref()
    }

    fn index(&self) -> &StaticAABB2DIndex<f64> {
        self.0
            .index
            .get_or_init(|| self.0.pline.create_approx_aabb_index())
    }
}

impl RingOps for PreviewRing {
    type Error = ();
    const SUBTRACT_VIA_DIFFERENCE: bool = true;

    fn bounds_disjoint(&self, other: &Self) -> bool {
        disjoint(self, other)
    }

    fn same_path(&self, other: &Self) -> bool {
        PreviewRing::same_path(self, other)
    }

    fn ccw(self) -> Self {
        self
    }

    fn boolean_pair(
        &self,
        other: &Self,
        op: BooleanOp,
    ) -> Result<(Vec<Self>, Vec<Self>, BooleanResultInfo), ()> {
        if disjoint(self, other) {
            return match op {
                BooleanOp::And => Ok((Vec::new(), Vec::new(), BooleanResultInfo::Disjoint)),
                BooleanOp::Not => Ok((vec![self.clone()], Vec::new(), BooleanResultInfo::Disjoint)),
                BooleanOp::Or | BooleanOp::Xor => Ok((
                    vec![self.clone(), other.clone()],
                    Vec::new(),
                    BooleanResultInfo::Disjoint,
                )),
            };
        }
        let result = pair(self, other, op).ok_or(())?;
        let info = result.result_info;
        let pos = result_rings(result.pos_plines).ok_or(())?;
        let neg = result_rings(result.neg_plines).ok_or(())?;
        Ok((pos, neg, info))
    }

    fn contains_ring(&self, inner: &Self) -> Result<bool, ()> {
        contains(self, inner).ok_or(())
    }

    fn assemble_regions(outers: Vec<Self>, holes: Vec<Self>) -> Result<Profile, ()> {
        assign_holes(outers, holes).ok_or(())
    }

    fn validate_union_exterior(&self) -> Result<(), ()> {
        Ok(())
    }

    fn error(_message: &'static str) {}

    fn on_void_island(
        _region: &PreviewRegion,
        _cutter: &Self,
        _pos: Vec<Self>,
        _neg: Vec<Self>,
    ) -> Result<Profile, ()> {
        Err(())
    }
}

pub(super) fn disjoint(a: &PreviewRing, b: &PreviewRing) -> bool {
    let [ax, ay, ax_max, ay_max] = a.0.bounds;
    let [bx, by, bx_max, by_max] = b.0.bounds;
    ax_max + PREVIEW_POS_EPS < bx
        || bx_max + PREVIEW_POS_EPS < ax
        || ay_max + PREVIEW_POS_EPS < by
        || by_max + PREVIEW_POS_EPS < ay
}

fn fits(outer: &PreviewRing, inner: &PreviewRing) -> bool {
    let [ax, ay, ax_max, ay_max] = outer.0.bounds;
    let [bx, by, bx_max, by_max] = inner.0.bounds;
    ax <= bx + PREVIEW_POS_EPS
        && ay <= by + PREVIEW_POS_EPS
        && ax_max + PREVIEW_POS_EPS >= bx_max
        && ay_max + PREVIEW_POS_EPS >= by_max
}

pub(super) fn pair(
    a: &PreviewRing,
    b: &PreviewRing,
    op: BooleanOp,
) -> Option<BooleanResult<Polyline<f64>>> {
    let result = a.0.pline.boolean_opt(
        &b.0.pline,
        op,
        &PlineBooleanOptions {
            pos_equal_eps: PREVIEW_POS_EPS,
            collapsed_area_eps: Some(1e-8),
            pline1_aabb_index: Some(a.index()),
        },
    );
    (!matches!(result.result_info, BooleanResultInfo::InvalidInput)).then_some(result)
}

pub(super) fn contains(outer: &PreviewRing, inner: &PreviewRing) -> Option<bool> {
    if !fits(outer, inner) {
        return Some(false);
    }
    let [left, bottom, right, top] = inner.0.bounds;
    if outer
        .index()
        .query_iter(
            left - PREVIEW_POS_EPS,
            bottom - PREVIEW_POS_EPS,
            right + PREVIEW_POS_EPS,
            top + PREVIEW_POS_EPS,
        )
        .next()
        .is_none()
    {
        return Some(
            outer
                .0
                .pline
                .winding_number(inner.0.pline.vertex_data.first()?.pos())
                != 0,
        );
    }
    Some(matches!(
        pair(outer, inner, BooleanOp::And)?.result_info,
        BooleanResultInfo::Pline2InsidePline1
    ))
}

fn result_rings(rings: Vec<BooleanResultPline<Polyline<f64>>>) -> Option<Vec<PreviewRing>> {
    rings
        .into_iter()
        .map(|item| PreviewRing::new(item.pline))
        .collect()
}

fn assign_holes(outers: Vec<PreviewRing>, holes: Vec<PreviewRing>) -> Option<Profile> {
    let mut regions: Profile = outers.into_iter().map(PreviewRegion::filled).collect();
    for hole in holes {
        let mut owner = None;
        for (i, region) in regions.iter().enumerate() {
            if contains(region.outer(), &hole)? {
                if owner.is_some() {
                    return None;
                }
                owner = Some(i);
            }
        }
        regions[owner?].holes_mut().push(hole);
    }
    Some(regions)
}

pub(super) fn checked_region(outer: PreviewRing, holes: Vec<PreviewRing>) -> Option<PreviewRegion> {
    for (i, hole) in holes.iter().enumerate() {
        if !contains(&outer, hole)? {
            return None;
        }
        for other in &holes[..i] {
            if !disjoint(hole, other)
                && !matches!(
                    pair(hole, other, BooleanOp::And)?.result_info,
                    BooleanResultInfo::Disjoint
                )
            {
                return None;
            }
        }
    }
    Some(PreviewRegion::from_parts(outer, holes))
}

pub(super) fn same_profile(a: &[PreviewRegion], b: &[PreviewRegion]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.holes().len() == b.holes().len()
                && a.rings().zip(b.rings()).all(|(a, b)| a.same_path(b))
        })
}

pub(super) fn same_cone(a: &PreviewRing, b: &PreviewRing) -> bool {
    let center = |ring: &PreviewRing| {
        let [x0, y0, x1, y1] = ring.0.bounds;
        [x0.midpoint(x1), y0.midpoint(y1)]
    };
    a.0.circle_steps.is_some()
        && a.0.circle_steps == b.0.circle_steps
        && center(a)
            .into_iter()
            .zip(center(b))
            .all(|(a, b)| (a - b).abs() <= PREVIEW_POS_EPS)
}

#[derive(Clone, Copy)]
pub(super) struct Arc {
    center: Point2<f64>,
    radius: f64,
    start: f64,
    sweep: f64,
}

impl Arc {
    fn fraction(self, angle: f64) -> f64 {
        let delta = (angle - self.start) * self.sweep.signum();
        delta.rem_euclid(TAU) / self.sweep.abs()
    }
}

pub(super) struct SampledSegment {
    pub(super) ends: [Point2<f64>; 2],
    pub(super) bounds: Bounds,
    arc: Option<Arc>,
    pub(super) interior: Vec<Point2<f64>>,
}

pub(super) fn circle_steps(radius: f64) -> Option<usize> {
    if !radius.is_finite() || radius <= 0. {
        return None;
    }
    let chord_span = chord_span(radius, PREVIEW_DEFLECTION_MM);
    let steps = (TAU / PREVIEW_ANGULAR_RAD.min(chord_span)).ceil() as usize;
    let steps = steps.max(12).checked_next_multiple_of(4)?;
    (i32::try_from(steps).is_ok()).then_some(steps)
}

pub(super) fn distance_squared(a: Point2<f64>, b: Point2<f64>) -> f64 {
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2)
}

fn sample_polyline(ring: &PreviewRing) -> Option<Vec<SampledSegment>> {
    ring.0
        .pline
        .iter_segments()
        .map(|(a, b)| {
            let ends = [Point2::new(a.x, a.y), Point2::new(b.x, b.y)];
            let bounds = seg_bounding_box(a, b);
            let bounds = [bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y];
            let mut segment = SampledSegment {
                ends,
                bounds,
                arc: None,
                interior: vec![],
            };
            if a.bulge != 0. {
                let (radius, c) = seg_arc_radius_and_center(a, b);
                let arc = Arc {
                    center: Point2::new(c.x, c.y),
                    radius,
                    start: (a.y - c.y).atan2(a.x - c.x),
                    sweep: 4. * a.bulge.atan(),
                };
                // The angle grid is shared by arcs on the same circle even when a
                // Boolean joins or splits the original arc at a different vertex.
                let steps = ring.0.circle_steps.or_else(|| circle_steps(radius))?;
                let step = TAU / steps as f64;
                let end = arc.start + arc.sweep;
                let first = (arc.start.min(end) / step).ceil() as i32;
                let last = (arc.start.max(end) / step).floor() as i32;
                for i in first..=last {
                    let angle = f64::from(i) * step;
                    let (sin, cos) = angle.sin_cos();
                    let point = Point2::new(c.x + radius * cos, c.y + radius * sin);
                    if ends
                        .iter()
                        .all(|&end| distance_squared(end, point) > PREVIEW_POS_EPS.powi(2))
                    {
                        segment.interior.push(point);
                    }
                }
                if segment.interior.is_empty() && arc.sweep.abs() > PI / 2. {
                    let (sin, cos) = (arc.start + arc.sweep / 2.).sin_cos();
                    segment
                        .interior
                        .push(Point2::new(c.x + radius * cos, c.y + radius * sin));
                }
                segment.arc = Some(arc);
            }
            Some(segment)
        })
        .collect()
}

impl SampledSegment {
    pub(super) fn interior_fraction(&self, point: Point2<f64>) -> Option<f64> {
        if self
            .ends
            .iter()
            .any(|&end| distance_squared(end, point) <= PREVIEW_POS_EPS.powi(2))
        {
            return None;
        }
        let [a, b] = self.ends;
        let fraction = if let Some(arc) = self.arc {
            let dx = point.x - arc.center.x;
            let dy = point.y - arc.center.y;
            if (dx.hypot(dy) - arc.radius).abs() > JOIN_EPS {
                return None;
            }
            arc.fraction(dy.atan2(dx))
        } else {
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let px = point.x - a.x;
            let py = point.y - a.y;
            if (dx * py - dy * px).abs() > JOIN_EPS * dx.hypot(dy) {
                return None;
            }
            (dx * px + dy * py) / (dx * dx + dy * dy)
        };
        (fraction > 0. && fraction < 1.).then_some(fraction)
    }
}
