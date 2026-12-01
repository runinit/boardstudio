//! Foam layer geometry: fallback contours, clearances and exclusion subtraction.

use super::{FloatPath, FloatShapes, expanded_outline, transform_part_points};
use crate::geometry::{self, BooleanOverlayRule};
use crate::model::*;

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

/// FNV-1a over the exact contour bytes. The cache stores the full key
/// bytes alongside the hash and only hits on exact byte equality, so two
/// different inputs can never alias to a stale result.
fn foam_contour_fingerprint(base: &[Contour], exclusions: &[Contour]) -> (u64, Vec<u8>) {
    fn mix(hash: &mut u64, bytes: &[u8], key: &mut Vec<u8>) {
        key.extend_from_slice(bytes);
        for byte in bytes {
            *hash ^= u64::from(*byte);
            *hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    fn push_contours(hash: &mut u64, key: &mut Vec<u8>, contours: &[Contour]) {
        mix(hash, &(contours.len() as u64).to_le_bytes(), key);
        for contour in contours {
            mix(hash, &[u8::from(contour.hole)], key);
            mix(hash, &(contour.points.len() as u64).to_le_bytes(), key);
            for point in &contour.points {
                mix(hash, &point.x.to_bits().to_le_bytes(), key);
                mix(hash, &point.y.to_bits().to_le_bytes(), key);
            }
        }
    }
    let mut hash = 0xcbf29ce484222325u64;
    let mut key = Vec::new();
    push_contours(&mut hash, &mut key, base);
    push_contours(&mut hash, &mut key, exclusions);
    (hash, key)
}

type FoamSubtractionCacheValue = Result<Vec<Contour>, String>;

fn foam_subtraction_cache_lookup(
    fingerprint: u64,
    key: &[u8],
) -> Option<FoamSubtractionCacheValue> {
    thread_local! {
        static ENTRIES: std::cell::RefCell<
            std::collections::VecDeque<(u64, Vec<u8>, FoamSubtractionCacheValue)>,
        > = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        let position = entries
            .iter()
            .position(|(cached_fingerprint, cached_key, _)| {
                *cached_fingerprint == fingerprint && cached_key == key
            })?;
        let entry = entries.remove(position)?;
        let value = entry.2.clone();
        entries.push_back(entry);
        Some(value)
    })
}

fn foam_subtraction_cache_store(fingerprint: u64, key: Vec<u8>, value: &FoamSubtractionCacheValue) {
    thread_local! {
        static ENTRIES: std::cell::RefCell<
            std::collections::VecDeque<(u64, Vec<u8>, FoamSubtractionCacheValue)>,
        > = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        if entries.len() >= 8 {
            entries.pop_front();
        }
        entries.push_back((fingerprint, key, value.clone()));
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
    let (fingerprint, cache_key) = foam_contour_fingerprint(base, exclusions);
    if let Some(cached) = foam_subtraction_cache_lookup(fingerprint, &cache_key) {
        return cached;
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
    let output = geometry::overlay_non_zero(&solids, &cuts, BooleanOverlayRule::Difference);
    if output.is_empty() {
        let result: FoamSubtractionCacheValue =
            Err("Foam clearances remove the complete sheet".into());
        foam_subtraction_cache_store(fingerprint, cache_key, &result);
        return result;
    }
    let result: FoamSubtractionCacheValue = Ok(output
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
        .collect());
    foam_subtraction_cache_store(fingerprint, cache_key, &result);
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
