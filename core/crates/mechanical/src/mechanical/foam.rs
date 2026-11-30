//! Foam layer geometry: fallback contours, clearances and exclusion subtraction.

use super::{FloatPath, FloatShapes, expanded_outline, transform_part_points};
use crate::geometry::{self, BooleanOverlayRule};
use crate::model::*;

pub(super) fn fallback_foam_geometry(
    part: &Part,
    definition: &PartDefinition,
) -> Option<(Vec<Vec2>, &'static str)> {
    let effective = definition.effective_courtyard(part.keycap);
    let source = match effective.source {
        CourtyardSource::Authored => "footprint courtyard",
        CourtyardSource::Inferred => "inferred footprint bounds",
        CourtyardSource::Missing => return None,
    };
    Some((effective.points.into_owned(), source))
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
    let path_bounds = |poly: &FloatPath| -> [f64; 4] {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &[x, y] in poly {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
        [min_x, min_y, max_x, max_y]
    };
    // `geometry::overlay` uses `FillRule::EvenOdd`, where every single-path shape is solid
    // and each binary `Union` of two internally non-overlapping shape sets stays exact.
    // Partition polygons into AABB-overlapping connected components via X sweep-and-prune
    // (O(N log N)), skipping `i_overlay` completely for disjoint singletons and merging
    // multi-polygon components via balanced binary reduction (O(M log M)) instead of an
    // O(N^2) sequential fold over all accumulated shapes.
    let union_all = |polys: Vec<FloatPath>| -> FloatShapes {
        let count = polys.len();
        if count <= 1 {
            return polys.into_iter().map(|poly| vec![poly]).collect();
        }
        let bounds: Vec<[f64; 4]> = polys.iter().map(path_bounds).collect();
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|&a, &b| bounds[a][0].total_cmp(&bounds[b][0]));

        let mut parent: Vec<usize> = (0..count).collect();
        let find = |parent: &mut [usize], mut x: usize| -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        };
        for pos in 0..count {
            let i = order[pos];
            let bi = bounds[i];
            for &j in &order[(pos + 1)..] {
                let bj = bounds[j];
                if bj[0] > bi[2] {
                    break;
                }
                if !(bi[3] < bj[1] || bj[3] < bi[1]) {
                    let ri = find(&mut parent, i);
                    let rj = find(&mut parent, j);
                    if ri != rj {
                        parent[rj] = ri;
                    }
                }
            }
        }

        let mut components: Vec<Vec<FloatPath>> = vec![Vec::new(); count];
        for (index, poly) in polys.into_iter().enumerate() {
            let root = find(&mut parent, index);
            components[root].push(poly);
        }

        let mut shapes: FloatShapes = Vec::with_capacity(count);
        for component in components {
            match component.len() {
                0 => {}
                1 => {
                    if let Some(poly) = component.into_iter().next() {
                        shapes.push(vec![poly]);
                    }
                }
                _ => {
                    let mut work: Vec<FloatShapes> =
                        component.into_iter().map(|poly| vec![vec![poly]]).collect();
                    while work.len() > 1 {
                        let mut next = Vec::with_capacity(work.len().div_ceil(2));
                        let mut iter = work.into_iter();
                        while let Some(left) = iter.next() {
                            if let Some(right) = iter.next() {
                                next.push(geometry::overlay(
                                    &left,
                                    &right,
                                    BooleanOverlayRule::Union,
                                ));
                            } else {
                                next.push(left);
                            }
                        }
                        work = next;
                    }
                    if let Some(merged) = work.pop() {
                        shapes.extend(merged);
                    }
                }
            }
        }
        shapes
    };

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
    let solids = union_all(solid_polys);
    let cuts = union_all(cut_polys);
    let output = geometry::overlay(&solids, &cuts, BooleanOverlayRule::Difference);
    if output.is_empty() {
        return Err("Foam clearances remove the complete sheet".into());
    }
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
