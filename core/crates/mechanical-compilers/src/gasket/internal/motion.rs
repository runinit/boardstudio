//! Clearance of vertically swept moving bodies against finalized case material.
use crate::geometry2d::{FloatPath, polygon_path, regular_polygon};
use crate::model::*;

mod foam_clearance;
mod travel_cache;
pub(crate) mod validation;

pub use crate::geometry::BooleanOverlayRule::{self, Difference, Intersect, Union};
pub use foam_clearance::{clear_foam, clear_foam_bodies};
pub use validation::sections;
#[doc(hidden)]
pub use validation::validate_final;

use travel_cache::profile_bounds;

const Z_EPSILON: f64 = 1e-8;
/// Chord error budget for arc tessellation on both the moving and case
/// sides; `Travel::body` pads by twice this so inscribed arc polygons on
/// either side can never make clearance checks optimistic.
const ARC_CHORD_ERROR: f64 = 0.02;

#[derive(Clone, Copy)]
pub struct ZRange {
    pub low: f64,
    pub high: f64,
}

impl ZRange {
    pub fn new(low: f64, high: f64) -> Self {
        Self { low, high }
    }

    fn overlap(self, other: Self) -> Self {
        Self::new(self.low.max(other.low), self.high.min(other.high))
    }

    fn has_depth(self) -> bool {
        self.high - self.low > Z_EPSILON
    }
}

pub fn combine(a: &[FloatPath], b: &[FloatPath], rule: BooleanOverlayRule) -> Vec<FloatPath> {
    crate::geometry::overlay(&a, &b, rule)
        .into_iter()
        .flatten()
        .collect()
}

pub struct Section {
    pub z: ZRange,
    profile: Vec<FloatPath>,
    rule: BooleanOverlayRule,
    hard_stop: bool,
}

impl Section {
    fn new(low: f64, high: f64, profile: Vec<FloatPath>, rule: BooleanOverlayRule) -> Self {
        Self {
            z: ZRange::new(low, high),
            profile,
            rule,
            hard_stop: false,
        }
    }

    fn support(mut self, id: &str) -> Self {
        self.hard_stop = id.starts_with("hard-stop:") || id.starts_with("boss:hard-stop:");
        self
    }
}

fn circle(at: Vec2, radius: f64, material: bool) -> FloatPath {
    // 32-segment discs: material discs are circumscribed (radius scaled by
    // 1/cos(pi/32) so polygon edges touch the true circle and material is
    // never underestimated, independent of radius), while cut-out discs
    // stay inscribed (hole underestimated = material overestimated). Both
    // directions keep clearance checks conservative at any radius.
    let radius = if material {
        radius / (std::f64::consts::PI / 32.0).cos()
    } else {
        radius
    };
    polygon_path(&regular_polygon(at, radius, radius, 32, true))
}

fn ring_path(ring: &ExactRing) -> FloatPath {
    // Coarse arcs: `Travel::body` pads every swept footprint by
    // tolerance + 2 * ARC_CHORD_ERROR, covering this shortfall.
    polygon_path(&crate::geometry::tessellate_exact_ring(
        ring,
        ARC_CHORD_ERROR,
    ))
}

fn bands(
    sections: &[Section],
    clipper: &mut crate::geometry::OutlineClipper,
) -> Vec<(ZRange, Vec<FloatPath>)> {
    let mut levels = sections
        .iter()
        .flat_map(|s| [s.z.low, s.z.high])
        .collect::<Vec<_>>();
    levels.sort_unstable_by(f64::total_cmp);
    levels.dedup();
    let bands: Vec<ZRange> = levels
        .windows(2)
        .map(|window| ZRange::new(window[0], window[1]))
        .collect();
    let mut folder = BandFolder::new(sections, &bands);
    bands
        .iter()
        .filter_map(|&band| {
            let material = folder.next_material(clipper, |_, _| true)?;
            (!material.is_empty()).then_some((band, material))
        })
        .collect()
}

/// Merge one consecutive run of single-ring `Union` sections (each oriented
/// CCW, so every ring contributes non-negative winding) with a single
/// `FillRule::NonZero` union, then fold the merged run into the accumulated
/// profile with the existing even-odd path. Pure-CCW NonZero union is exactly
/// the geometric union (covered regions wind >= 1, never 0), while the
/// even-odd fold keeps hole semantics for profiles whose ring roles (outer vs
/// hole) are not tracked here. NEVER batch overlapping or arbitrarily
/// oriented polygons here expecting even-odd semantics.
fn flush_union_batch(
    clipper: &mut crate::geometry::OutlineClipper,
    profile: &mut Vec<FloatPath>,
    batch: &mut Vec<FloatPath>,
) {
    if batch.is_empty() {
        return;
    }
    let merged: Vec<FloatPath> = clipper
        .overlay_non_zero(&*batch, &Vec::<FloatPath>::new(), Union)
        .into_iter()
        .flatten()
        .collect();
    batch.clear();
    let next: Vec<FloatPath> = clipper
        .union(&*profile, &merged)
        .into_iter()
        .flatten()
        .collect();
    *profile = next;
}

/// Running state of the ordered section fold behind [`section_material`].
/// It is a pure function of the ordered sections pushed so far, so a clone
/// taken after a prefix resumes any other band sharing that prefix with a
/// bit-identical result (every overlay recomputes its adapter from exactly
/// its own inputs; see `OutlineClipper::overlay`).
#[derive(Clone, Default)]
struct Fold {
    profile: Vec<FloatPath>,
    union_batch: Vec<FloatPath>,
    /// The broad phase for consecutive single-ring cuts uses the material's
    /// bounds at the start of the run. Shrinking them after a cut could skip
    /// an overlay that previously rounded the already-cut profile.
    uncut_bounds: Option<(Vec2, Vec2)>,
}

impl Fold {
    fn push(&mut self, section: &Section, clipper: &mut crate::geometry::OutlineClipper) {
        let Self {
            profile,
            union_batch,
            uncut_bounds,
        } = self;
        if section.rule == BooleanOverlayRule::Union && section.profile.len() == 1 {
            *uncut_bounds = None;
            union_batch.push(crate::geometry::ensure_ccw(&section.profile[0]));
            return;
        }
        flush_union_batch(clipper, profile, union_batch);
        if section.rule == BooleanOverlayRule::Difference
            && let [ring] = section.profile.as_slice()
        {
            if profile.is_empty() {
                return;
            }
            if uncut_bounds.is_none() {
                *uncut_bounds = profile_bounds(profile);
            }
            if let (Some((lo, hi)), Some((slo, shi))) =
                (*uncut_bounds, profile_bounds(&section.profile))
                && (shi.x <= lo.x || slo.x >= hi.x || shi.y <= lo.y || slo.y >= hi.y)
            {
                return;
            }
            // Complete each cut before checkpointing the shared band prefix.
            // A pre-union pass would re-quantize cutter vertices and can turn
            // grazing foam-to-wall contact into a reported collision.
            let cutter = crate::geometry::ensure_ccw(ring);
            *profile = clipper
                .difference(&*profile, std::slice::from_ref(&cutter))
                .into_iter()
                .flatten()
                .collect();
            return;
        }
        *uncut_bounds = None;
        if profile.is_empty() && section.rule == BooleanOverlayRule::Difference {
            return;
        }
        *profile = if section.rule == BooleanOverlayRule::Difference {
            clipper.difference(&*profile, &section.profile)
        } else {
            clipper.union(&*profile, &section.profile)
        }
        .into_iter()
        .flatten()
        .collect();
    }

    fn finish(mut self, clipper: &mut crate::geometry::OutlineClipper) -> Vec<FloatPath> {
        flush_union_batch(clipper, &mut self.profile, &mut self.union_batch);
        self.profile
    }
}

/// A band covered by one single-ring union is that ring as authored.
fn lone_union(overlapping: &[&Section]) -> Option<Vec<FloatPath>> {
    match overlapping {
        [section] if section.rule == BooleanOverlayRule::Union && section.profile.len() == 1 => {
            Some(section.profile.clone())
        }
        _ => None,
    }
}

pub fn section_material<'a>(
    sections: impl Iterator<Item = &'a Section>,
    band: ZRange,
    clipper: &mut crate::geometry::OutlineClipper,
) -> Vec<FloatPath> {
    let overlapping: Vec<&Section> = sections
        .filter(|section| section.z.overlap(band).has_depth())
        .collect();
    if let Some(lone) = lone_union(&overlapping) {
        return lone;
    }
    let mut fold = Fold::default();
    for section in overlapping {
        fold.push(section, clipper);
    }
    fold.finish(clipper)
}

/// Folds [`section_material`] for a known, ordered list of Z-bands of one
/// body, resuming each band from a [`Fold`] checkpoint at its longest common
/// ordered-section prefix with the previous band. Adjacent bands mostly share
/// the slab, wall, boss and mount-cut prefix and differ only in trailing
/// feature/opening cuts, so this skips the repeated overlays without changing
/// a single output vertex.
pub struct BandFolder<'a> {
    sections: &'a [Section],
    /// Overlapping section indices of each band, in section order.
    sequences: Vec<Vec<usize>>,
    next: usize,
    /// `(prefix length, state)` checkpoints along the previously folded
    /// band's sequence, ascending by length.
    checkpoints: Vec<(usize, Fold)>,
}

fn common_prefix(a: &[usize], b: &[usize]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl<'a> BandFolder<'a> {
    pub fn new(sections: &'a [Section], bands: &[ZRange]) -> Self {
        let sequences = bands
            .iter()
            .map(|&band| {
                (0..sections.len())
                    .filter(|&index| sections[index].z.overlap(band).has_depth())
                    .collect()
            })
            .collect();
        Self {
            sections,
            sequences,
            next: 0,
            checkpoints: Vec::new(),
        }
    }

    /// Material of the next band, identical to `section_material` for it.
    ///
    /// When the band ends in a run of `Difference` sections, the fold state
    /// just before that run is a geometric superset of the final material.
    /// `may_hit` sees that superset first; returning `false` (nothing can
    /// touch even the uncut material) abandons the band's remaining cuts and
    /// yields `None`. The superset is the very state the fold would reach
    /// anyway (the union batch flushes at the first cut either way), so a
    /// completed band is unchanged.
    pub fn has_checkpoints(&self) -> bool {
        !self.checkpoints.is_empty()
    }

    pub fn next_material(
        &mut self,
        clipper: &mut crate::geometry::OutlineClipper,
        mut may_hit: impl FnMut(&[FloatPath], &mut crate::geometry::OutlineClipper) -> bool,
    ) -> Option<Vec<FloatPath>> {
        let index = self.next;
        self.next += 1;
        let sequence = self.sequences.get(index)?;
        // Checkpoints lie on the previous band's sequence; keep the ones that
        // are also a prefix of this band's.
        let shared = index.checked_sub(1).map_or(0, |previous| {
            common_prefix(&self.sequences[previous], sequence)
        });
        self.checkpoints.retain(|(length, _)| *length <= shared);
        let overlapping: Vec<&Section> = sequence
            .iter()
            .map(|&index| &self.sections[index])
            .collect();
        if let Some(lone) = lone_union(&overlapping) {
            return Some(lone);
        }
        let trailing_cuts = overlapping
            .iter()
            .rposition(|section| section.rule != BooleanOverlayRule::Difference)
            .map_or(0, |last_union| last_union + 1);
        let resume_at = self
            .sequences
            .get(index + 1)
            .map(|next| common_prefix(sequence, next));
        let (start, mut fold) = self
            .checkpoints
            .last()
            .map_or((0, Fold::default()), |(length, fold)| {
                (*length, fold.clone())
            });
        for (step, section) in overlapping.iter().enumerate().skip(start) {
            if resume_at == Some(step) && step > start {
                self.checkpoints.push((step, fold.clone()));
            }
            if step == trailing_cuts {
                // Flushing here is the same step that Fold::push performs
                // before the first cut. Screen the resulting stock first.
                flush_union_batch(clipper, &mut fold.profile, &mut fold.union_batch);
                if !may_hit(&fold.profile, clipper) {
                    return None;
                }
            }
            fold.push(section, clipper);
        }
        if resume_at == Some(overlapping.len()) && overlapping.len() > start {
            self.checkpoints.push((overlapping.len(), fold.clone()));
        }
        Some(fold.finish(clipper))
    }
}
