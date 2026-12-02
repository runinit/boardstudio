//! Shared 2D planar region representation and boolean algebra parameterized over ring types.
//!
//! `contours::Ring` uses `Result<_, String>` with exact segment lineage, while
//! `preview::PreviewRing` uses `Result<_, ()>` to defer to the exact kernel with zero lineage cost.
use cavalier_contours::polyline::{
    BooleanOp, BooleanResultInfo, CoincidentSegmentBehavior, PlineOffsetOptions, PlineSource,
    Polyline, TouchingLoopBehavior,
};

/// Planar region bounded by a CCW outer ring and pairwise-disjoint interior holes.
#[derive(Clone)]
pub(super) struct Region<R> {
    outer: R,
    holes: Vec<R>,
}

pub(super) type Profile<R> = Vec<Region<R>>;

impl<R> Region<R> {
    pub(super) fn filled(outer: R) -> Self {
        Self {
            outer,
            holes: Vec::new(),
        }
    }

    pub(super) fn from_parts(outer: R, holes: Vec<R>) -> Self {
        Self { outer, holes }
    }

    /// Read-only access keeps the strict-containment and pairwise-disjoint hole invariants intact.
    pub(super) fn outer(&self) -> &R {
        &self.outer
    }

    pub(super) fn holes(&self) -> &[R] {
        &self.holes
    }

    pub(super) fn holes_mut(&mut self) -> &mut Vec<R> {
        &mut self.holes
    }

    pub(super) fn into_parts(self) -> (R, Vec<R>) {
        (self.outer, self.holes)
    }

    pub(super) fn rings(&self) -> impl Iterator<Item = &R> {
        std::iter::once(&self.outer).chain(&self.holes)
    }
}

/// Ring-level operations required by the shared 2D region boolean algebra.
pub(super) trait RingOps: Clone + Sized {
    type Error;

    /// Fast preview path uses `difference_region(ar, &cut.outer)` so holes
    /// disjoint from the cutter skip Cavalier `Not` booleans.
    const SUBTRACT_VIA_DIFFERENCE: bool = false;

    fn bounds_disjoint(&self, other: &Self) -> bool;
    fn same_path(&self, other: &Self) -> bool;
    fn ccw(self) -> Self;
    fn boolean_pair(
        &self,
        other: &Self,
        op: BooleanOp,
    ) -> Result<(Vec<Self>, Vec<Self>, BooleanResultInfo), Self::Error>;
    fn contains_ring(&self, inner: &Self) -> Result<bool, Self::Error>;
    fn assemble_regions(outers: Vec<Self>, holes: Vec<Self>) -> Result<Profile<Self>, Self::Error>;
    fn validate_union_exterior(&self) -> Result<(), Self::Error>;
    fn error(message: &'static str) -> Self::Error;
    fn on_void_island(
        region: &Region<Self>,
        cutter: &Self,
        pos: Vec<Self>,
        neg: Vec<Self>,
    ) -> Result<Profile<Self>, Self::Error>;
}

/// Direct union of two material regions whose exteriors may overlap.
///
/// Overlapping exteriors merge pairwise, voids survive only where neither material fills them, and
/// disjoint or island-nested exteriors stay separate (`Ok(None)`).
pub(super) fn merge_regions<R: RingOps>(
    a: &Region<R>,
    b: &Region<R>,
) -> Result<Option<Region<R>>, R::Error> {
    if a.outer.bounds_disjoint(&b.outer) {
        return Ok(None);
    }
    // A material island fully inside the other side's void is not a merge.
    for (region, added) in [(a, b), (b, a)] {
        for hole in &region.holes {
            if hole.contains_ring(&added.outer)? {
                return Ok(None);
            }
        }
    }
    let (pos, neg, info) = a.outer.boolean_pair(&b.outer, BooleanOp::Or)?;
    if matches!(info, BooleanResultInfo::Disjoint) {
        return Ok(None);
    }
    let outer = match info {
        BooleanResultInfo::Pline2InsidePline1 | BooleanResultInfo::Overlapping => a.outer.clone(),
        BooleanResultInfo::Pline1InsidePline2 => b.outer.clone(),
        _ => {
            let [ring] = pos
                .try_into()
                .map_err(|_| R::error("2D union produced no single exterior"))?;
            ring
        }
    };
    let mut holes = neg;
    for (region, added) in [(a, b), (b, a)] {
        for hole in &region.holes {
            if hole.bounds_disjoint(&added.outer) {
                holes.push(hole.clone());
                continue;
            }
            let (kept, filled, _) = hole.boolean_pair(&added.outer, BooleanOp::Not)?;
            if !filled.is_empty() {
                return Err(R::error("unsupported void union in 2D merge"));
            }
            holes.extend(kept);
        }
    }
    for a_hole in &a.holes {
        for b_hole in &b.holes {
            if !a_hole.bounds_disjoint(b_hole) {
                let (overlap, _, _) = a_hole.boolean_pair(b_hole, BooleanOp::And)?;
                holes.extend(overlap);
            }
        }
    }
    // A clipped void can share edges with the intersection of two voids.
    // Consolidate only when both inputs had holes.
    if !a.holes.is_empty() && !b.holes.is_empty() {
        let mut voids = Vec::new();
        for hole in holes {
            union_region_into(&mut voids, Region::filled(hole))?;
        }
        if voids.iter().any(|region| !region.holes.is_empty()) {
            return Err(R::error("unsupported void union in 2D merge"));
        }
        holes = voids.into_iter().map(|region| region.outer).collect();
    }
    Ok(Some(Region { outer, holes }))
}

/// Folds one region into a disjoint profile, merging every exterior it touches.
/// The grown region restarts the scan because it may now reach an earlier island.
pub(super) fn union_region_into<R: RingOps>(
    out: &mut Profile<R>,
    mut added: Region<R>,
) -> Result<(), R::Error> {
    added.outer.validate_union_exterior()?;
    let mut i = 0;
    while i < out.len() {
        match merge_regions(&out[i], &added)? {
            Some(merged) => {
                added = merged;
                out.remove(i);
                i = 0;
            }
            None => i += 1,
        }
    }
    out.push(added);
    Ok(())
}

pub(super) fn union_ring<R: RingOps>(
    profile: &[Region<R>],
    add: &R,
) -> Result<Profile<R>, R::Error> {
    let mut out = profile.to_vec();
    union_region_into(&mut out, Region::filled(add.clone().ccw()))?;
    Ok(out)
}

pub(super) fn union_profile<R: RingOps>(
    a: &[Region<R>],
    b: &[Region<R>],
) -> Result<Profile<R>, R::Error> {
    let mut out = a.to_vec();
    for region in b {
        union_region_into(&mut out, region.clone())?;
    }
    Ok(out)
}

pub(super) fn difference_region<R: RingOps>(
    region: &Region<R>,
    cutter: &R,
) -> Result<Profile<R>, R::Error> {
    if region.outer.bounds_disjoint(cutter) {
        return Ok(vec![region.clone()]);
    }
    if region.outer.same_path(cutter) {
        return Ok(Vec::new());
    }
    let mut pending = cutter.clone().ccw();
    let mut holes = region.holes.clone();
    let mut i = 0;
    while i < holes.len() {
        if pending.bounds_disjoint(&holes[i]) {
            i += 1;
            continue;
        }
        let (pos, neg, info) = pending.boolean_pair(&holes[i], BooleanOp::Or)?;
        if !neg.is_empty() {
            // Drop the absorbed hole before recursing so the hole count strictly decreases.
            holes.remove(i);
            let reduced = Region::from_parts(region.outer.clone(), holes);
            return R::on_void_island(&reduced, cutter, pos, neg);
        }
        if matches!(info, BooleanResultInfo::Disjoint) {
            i += 1;
            continue;
        }
        if matches!(info, BooleanResultInfo::Pline1InsidePline2) || pending.same_path(&holes[i]) {
            return Ok(vec![region.clone()]);
        }
        let [merged] = pos
            .try_into()
            .map_err(|_| R::error("unsupported touching void union"))?;
        pending = merged;
        holes.swap_remove(i);
        i = 0;
    }
    let (pos, neg, info) = region.outer.boolean_pair(&pending, BooleanOp::Not)?;
    if pos.is_empty() {
        return Ok(Vec::new());
    }
    match info {
        BooleanResultInfo::Disjoint => Ok(vec![Region {
            outer: region.outer.clone(),
            holes,
        }]),
        BooleanResultInfo::Pline2InsidePline1 if pos.len() == 1 => {
            holes.extend(neg);
            let [outer] = pos
                .try_into()
                .map_err(|_| R::error("expected single outer ring"))?;
            Ok(vec![Region { outer, holes }])
        }
        _ => {
            holes.extend(neg);
            R::assemble_regions(pos, holes)
        }
    }
}

pub(super) fn difference_profile<R: RingOps>(
    profile: &[Region<R>],
    cutter: &R,
) -> Result<Profile<R>, R::Error> {
    let mut result = Vec::with_capacity(profile.len());
    for region in profile {
        result.extend(difference_region(region, cutter)?);
    }
    Ok(result)
}

pub(super) fn intersect_region<R: RingOps>(
    region: &Region<R>,
    ring: &R,
) -> Result<Profile<R>, R::Error> {
    if region.outer.bounds_disjoint(ring) {
        return Ok(Vec::new());
    }
    let (pos, neg, _) = region.outer.boolean_pair(ring, BooleanOp::And)?;
    let mut material = R::assemble_regions(pos, neg)?;
    for hole in &region.holes {
        if !ring.bounds_disjoint(hole) {
            material = difference_profile(&material, hole)?;
        }
    }
    Ok(material)
}

pub(super) fn subtract_profile<R: RingOps>(
    a: &[Region<R>],
    b: &[Region<R>],
) -> Result<Profile<R>, R::Error> {
    let mut remaining = a.to_vec();
    for cut in b {
        let previous = remaining;
        remaining = Vec::new();
        for ar in &previous {
            if ar.outer.bounds_disjoint(&cut.outer) {
                remaining.push(ar.clone());
                continue;
            }
            if R::SUBTRACT_VIA_DIFFERENCE {
                remaining.extend(difference_region(ar, &cut.outer)?);
            } else {
                let (pos, neg, _) = ar.outer.boolean_pair(&cut.outer, BooleanOp::Not)?;
                let mut next = R::assemble_regions(pos, neg)?;
                for h in &ar.holes {
                    next = difference_profile(&next, h)?;
                }
                remaining.extend(next);
            }
        }
        for island in &cut.holes {
            for ar in &previous {
                remaining.extend(intersect_region(ar, island)?);
            }
        }
    }
    Ok(remaining)
}

/// Offsets a CCW polyline by `signed_distance` (negative = inward) via Cavalier
/// `parallel_offset_opt`, partitioning converted loops by signed area into outer
/// boundaries and trapped voids.
pub(super) fn offset_loops<R: RingOps>(
    ring: &R,
    pline: &Polyline<f64>,
    signed_distance: f64,
    mut convert: impl FnMut(usize, Polyline<f64>) -> Result<Option<(R, bool)>, R::Error>,
) -> Result<Profile<R>, R::Error> {
    if signed_distance == 0.0 {
        return R::assemble_regions(vec![ring.clone().ccw()], Vec::new());
    }
    // For a CCW polyline, Cavalier positive offset moves left (inward),
    // so negate standard signed distance (negative = inward).
    let opts = PlineOffsetOptions {
        handle_self_intersects: false,
        touching_loop_behavior: TouchingLoopBehavior::Separate,
        coincident_segment_behavior: CoincidentSegmentBehavior::Discard,
        ..Default::default()
    };
    let offset_plines = pline.parallel_offset_opt(-signed_distance, &opts);
    let mut outers = Vec::new();
    let mut holes = Vec::new();
    for (loop_idx, loop_pline) in offset_plines.into_iter().enumerate() {
        if let Some((loop_ring, positive)) = convert(loop_idx, loop_pline)? {
            if positive {
                outers.push(loop_ring);
            } else {
                holes.push(loop_ring);
            }
        }
    }
    if outers.is_empty() && holes.is_empty() {
        return Ok(Vec::new());
    }
    R::assemble_regions(outers, holes)
}
