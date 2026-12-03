//! Foam layer geometry: fallback contours, clearances and exclusion subtraction.

use super::profiles::transform_part_points;
use super::types::expanded_outline;
use crate::geometry::{self, BooleanOverlayRule};
use crate::geometry2d::{FloatPath, FloatShapes};
use crate::model::*;
use std::cell::RefCell;
use std::collections::VecDeque;

pub(super) fn fallback_foam_geometry(
    part: &Part,
    definition: &PartDefinition,
) -> Option<(Vec<Vec2>, CourtyardSource)> {
    let effective = definition.effective_courtyard(part.keycap);
    (effective.source != CourtyardSource::Missing)
        .then(|| (effective.points.into_owned(), effective.source))
}

pub(super) fn expanded_clearance(
    points: &[Vec2],
    amount: f64,
    revision: u64,
) -> Result<Vec<Vec2>, String> {
    if points.len() < 3
        || points
            .iter()
            .any(|point| !point.x.is_finite() || !point.y.is_finite())
    {
        return Err("Foam clearance needs a finite closed polygon".into());
    }
    if amount == 0.0 {
        return Ok(points.to_vec());
    }
    let expanded = expanded_outline(
        &[Contour {
            hole: false,
            points: points.to_vec(),
        }],
        amount,
        revision,
    )?;
    expanded
        .into_iter()
        .find(|contour| !contour.hole)
        .map(|contour| contour.points)
        .ok_or_else(|| "Foam clearance collapsed while applying its margin".into())
}

// Compare the exact ordered contour data, including signed zero, without
// allocating or hashing a serialized key on lookup.
fn same_contour_bits(left: &[Contour], right: &[Contour]) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.hole == right.hole
                && left.points.len() == right.points.len()
                && left.points.iter().zip(&right.points).all(|(left, right)| {
                    left.x.to_bits() == right.x.to_bits() && left.y.to_bits() == right.y.to_bits()
                })
        })
}

type FoamSubtractionCacheValue = Result<Vec<Contour>, String>;

const FOAM_SUBTRACTION_CACHE_CAPACITY: usize = 8;

struct FoamSubtractionEntry {
    base: Vec<Contour>,
    exclusions: Vec<Contour>,
    result: FoamSubtractionCacheValue,
}

thread_local! {
    static FOAM_SUBTRACTION_CACHE: RefCell<VecDeque<FoamSubtractionEntry>> =
        const { RefCell::new(VecDeque::new()) };

    #[cfg(test)]
    static FOAM_OVERLAY_EXECUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn foam_subtraction_cache_lookup(
    base: &[Contour],
    exclusions: &[Contour],
) -> Option<FoamSubtractionCacheValue> {
    FOAM_SUBTRACTION_CACHE.with_borrow_mut(|entries| {
        let position = entries.iter().rposition(|entry| {
            same_contour_bits(exclusions, &entry.exclusions) && same_contour_bits(base, &entry.base)
        })?;
        let entry = entries.remove(position)?;
        let value = entry.result.clone();
        entries.push_back(entry);
        Some(value)
    })
}

type FoamClearanceKey = (u64, Vec<[u64; 2]>);
type FoamClearanceEntry = Result<Vec<Vec2>, String>;

/// Memoized foam-clearance expansions. The key includes the margin so a cache shared
/// across clearances can never return an expansion computed for another margin.
#[derive(Default)]
pub(super) struct FoamClearanceCache {
    entries: std::collections::HashMap<FoamClearanceKey, FoamClearanceEntry>,
}

pub(super) fn add_foam_clearance(
    target: &mut Vec<Contour>,
    part: &Part,
    points: &[Vec2],
    margin: f64,
    revision: u64,
    cache: &mut FoamClearanceCache,
) -> Result<(), String> {
    let key: FoamClearanceKey = (
        margin.to_bits(),
        points
            .iter()
            .map(|p| [p.x.to_bits(), p.y.to_bits()])
            .collect(),
    );
    let expanded = cache
        .entries
        .entry(key)
        .or_insert_with(|| expanded_clearance(points, margin, revision));
    let expanded = expanded.as_ref().map_err(Clone::clone)?;
    target.push(Contour {
        hole: true,
        points: transform_part_points(part, expanded),
    });
    Ok(())
}

pub(super) fn subtract_foam_exclusions(
    base: &[Contour],
    exclusions: &[Contour],
) -> Result<Vec<Contour>, String> {
    // Only validated inputs that reached the overlay are cached. With no
    // cuts, validate and return the original outer rings.
    if (!exclusions.is_empty() || base.iter().any(|contour| contour.hole))
        && let Some(cached) = foam_subtraction_cache_lookup(base, exclusions)
    {
        return cached;
    }

    let path = |contour: &Contour| -> Result<FloatPath, String> {
        if contour.points.len() < 3
            || contour.points.iter().any(|point| {
                !point.x.is_finite()
                    || !point.y.is_finite()
                    || point.x.abs() > boardstudio_contracts::MAX_COORDINATE_MM
                    || point.y.abs() > boardstudio_contracts::MAX_COORDINATE_MM
            })
        {
            return Err("Foam contours must contain finite, in-range polygons".into());
        }
        Ok(contour
            .points
            .iter()
            .map(|point| [point.x, point.y])
            .collect())
    };
    // Every solid and cut below is a simple ring: oriented counter-clockwise,
    // each shape contributes winding in `{0, 1}`, so one `NonZero` difference
    // subtracts the union of all cuts exactly (duplicates and nested cuts
    // stay subtracted instead of XORing into islands). NEVER batch
    // overlapping polygons here under `FillRule::EvenOdd`.
    let mut solid_polys = Vec::new();
    for contour in base {
        if !contour.hole {
            solid_polys.push(path(contour)?);
        }
    }
    if solid_polys.is_empty() {
        return Err("Foam geometry requires at least one outer contour".into());
    }
    let mut cut_polys = Vec::new();
    for contour in base.iter().filter(|contour| contour.hole).chain(exclusions) {
        cut_polys.push(path(contour)?);
    }
    if cut_polys.is_empty() {
        return Ok(base.to_vec());
    }
    // Base holes and exclusion cuts are all subtracted as clip shapes, so
    // orient every ring counter-clockwise: CCW clip winding ({1}) removes
    // each covered region exactly once under `FillRule::NonZero`.
    let solids: FloatShapes = solid_polys
        .into_iter()
        .map(|poly| vec![geometry::ensure_ccw(&poly)])
        .collect();
    let cuts: FloatShapes = cut_polys
        .into_iter()
        .map(|poly| vec![geometry::ensure_ccw(&poly)])
        .collect();
    #[cfg(test)]
    FOAM_OVERLAY_EXECUTIONS.with(|count| count.set(count.get() + 1));
    let output = geometry::overlay_non_zero(&solids, &cuts, BooleanOverlayRule::Difference);
    let result: FoamSubtractionCacheValue = if output.is_empty() {
        Err("Foam clearances remove the complete sheet".into())
    } else {
        Ok(output
            .into_iter()
            .flat_map(|shape| {
                shape
                    .into_iter()
                    .enumerate()
                    .map(|(index, points)| Contour {
                        hole: index > 0,
                        points: points
                            .into_iter()
                            .map(|point| Vec2 {
                                x: point[0],
                                y: point[1],
                            })
                            .collect(),
                    })
            })
            .collect())
    };
    FOAM_SUBTRACTION_CACHE.with_borrow_mut(|entries| {
        if entries.len() >= FOAM_SUBTRACTION_CACHE_CAPACITY {
            entries.pop_front();
        }
        entries.push_back(FoamSubtractionEntry {
            base: base.to_vec(),
            exclusions: exclusions.to_vec(),
            result: result.clone(),
        });
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contour(points: &[[f64; 2]], hole: bool) -> Contour {
        Contour {
            hole,
            points: points.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
        }
    }

    fn contour_bits(contours: &[Contour]) -> Vec<(bool, Vec<[u64; 2]>)> {
        contours
            .iter()
            .map(|contour| {
                let points = contour
                    .points
                    .iter()
                    .map(|point| [point.x.to_bits(), point.y.to_bits()])
                    .collect();
                (contour.hole, points)
            })
            .collect()
    }

    #[test]
    fn foam_subtraction_caches_exact_inputs_and_evicts_the_least_recent_hit() {
        let base = [contour(
            &[[0., 0.], [32., 0.], [32., 32.], [0., 32.]],
            false,
        )];
        let subtract = |index: usize| {
            let x = index as f64 + 1.;
            let cut = contour(&[[x, 1.], [x + 1., 1.], [x + 1., 2.], [x, 2.]], true);
            subtract_foam_exclusions(&base, &[cut]).unwrap()
        };

        let first = contour_bits(&subtract(0));
        assert_eq!(contour_bits(&subtract(0)), first);
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 1);

        let second = contour_bits(&subtract(1));
        assert_ne!(first, second);
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 2);
        for index in 2..FOAM_SUBTRACTION_CACHE_CAPACITY {
            subtract(index);
        }
        assert_eq!(contour_bits(&subtract(0)), first);
        subtract(FOAM_SUBTRACTION_CACHE_CAPACITY);
        assert_eq!(contour_bits(&subtract(0)), first);
        assert_eq!(
            FOAM_OVERLAY_EXECUTIONS.get(),
            FOAM_SUBTRACTION_CACHE_CAPACITY + 1
        );
        assert_eq!(contour_bits(&subtract(1)), second);
        assert_eq!(
            FOAM_OVERLAY_EXECUTIONS.get(),
            FOAM_SUBTRACTION_CACHE_CAPACITY + 2
        );
    }

    #[test]
    fn foam_cache_distinguishes_coordinate_bits_and_hole_flags() {
        let mut base = [contour(&[[0., 0.], [8., 0.], [8., 8.], [0., 8.]], false)];
        let mut exclusions = [contour(&[[2., 2.], [4., 2.], [4., 4.], [2., 4.]], true)];

        subtract_foam_exclusions(&base, &exclusions).unwrap();
        base[0].points[0].x = -0.;
        subtract_foam_exclusions(&base, &exclusions).unwrap();
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 2);

        exclusions[0].hole = false;
        let cold = subtract_foam_exclusions(&base, &exclusions).unwrap();
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 3);
        let warm = subtract_foam_exclusions(&base, &exclusions).unwrap();
        assert_eq!(contour_bits(&warm), contour_bits(&cold));
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 3);
    }

    #[test]
    fn foam_subtraction_preserves_no_cut_bypass_and_diagnostic_order() {
        let base = [contour(&[[8., 8.], [8., 0.], [-0., 0.], [0., 8.]], false)];
        let invalid_outer = [contour(&[[0., 0.], [8., 0.], [f64::INFINITY, 8.]], false)];
        let invalid_hole = contour(&[[0., 0.], [1., 1.]], true);
        let cover = contour(&[[-1., -1.], [9., -1.], [9., 9.], [-1., 9.]], true);
        let error = |base: &[Contour], exclusions: &[Contour]| {
            subtract_foam_exclusions(base, exclusions).unwrap_err()
        };

        let untouched = subtract_foam_exclusions(&base, &[]).unwrap();
        assert_eq!(contour_bits(&untouched), contour_bits(&base));
        assert!(error(&invalid_outer, &[]).contains("finite, in-range"));
        assert!(error(&[], std::slice::from_ref(&invalid_hole)).contains("at least one outer"));
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 0);

        let covered = error(&base, std::slice::from_ref(&cover));
        assert!(covered.contains("remove the complete sheet"));
        assert_eq!(error(&base, std::slice::from_ref(&cover)), covered);
        assert!(error(&base, &[cover, invalid_hole]).contains("finite, in-range"));
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 1);
    }

    #[test]
    fn bridging_cut_merges_previously_disjoint_groups() {
        let base = vec![contour(
            &[[0., 0.], [20., 0.], [20., 20.], [0., 20.]],
            false,
        )];
        let exclusions = vec![
            contour(&[[1., 1.], [4., 1.], [4., 4.], [1., 4.]], true),
            contour(&[[6., 1.], [9., 1.], [9., 4.], [6., 4.]], true),
            contour(&[[3., 2.], [7., 2.], [7., 3.], [3., 3.]], true),
        ];
        let out = subtract_foam_exclusions(&base, &exclusions).unwrap();
        assert_eq!(out.iter().filter(|c| !c.hole).count(), 1);
        let holes: Vec<_> = out.iter().filter(|c| c.hole).collect();
        assert_eq!(
            holes.len(),
            1,
            "bridge must merge the two cuts into one hole"
        );
        let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in &holes[0].points {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
        }
        assert!((min_x - 1.).abs() < 1e-6 && (max_x - 9.).abs() < 1e-6);
    }

    #[test]
    fn mixed_disjoint_chained_and_duplicate_cuts_union_cleanly() {
        let base = vec![contour(
            &[[0., 0.], [100., 0.], [100., 40.], [0., 40.]],
            false,
        )];
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            contour(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]], true)
        };
        let mut exclusions = vec![
            // Disjoint singletons
            rect(2., 2., 6., 6.),
            rect(80., 25., 90., 35.),
            // Identical + nested cuts (must not XOR into islands under EvenOdd)
            rect(10., 25., 20., 35.),
            rect(10., 25., 20., 35.),
            rect(12., 27., 18., 33.),
        ];
        // Overlapping chain of 12 rectangles spanning x = [10, 62], y = [5, 15]
        for i in 0..12 {
            let x = 10. + (i as f64) * 4.;
            exclusions.push(rect(x, 5., x + 8., 15.));
        }
        let out = subtract_foam_exclusions(&base, &exclusions).unwrap();
        let warm = subtract_foam_exclusions(&base, &exclusions).unwrap();
        assert_eq!(contour_bits(&warm), contour_bits(&out));
        assert_eq!(FOAM_OVERLAY_EXECUTIONS.get(), 1);
        assert_eq!(out.iter().filter(|c| !c.hole).count(), 1);
        let holes: Vec<_> = out.iter().filter(|c| c.hole).collect();
        assert_eq!(
            holes.len(),
            4,
            "expected 2 singletons + 1 collapsed nested group + 1 merged chain"
        );
        let total_hole_area: f64 = holes
            .iter()
            .map(|h| crate::model::polygon_signed_area(&h.points).abs())
            .sum();
        let expected_area = 16. + 100. + 100. + (52. * 10.);
        assert!(
            (total_hole_area - expected_area).abs() < 1e-3,
            "hole area {total_hole_area} != expected {expected_area}"
        );
    }
}
