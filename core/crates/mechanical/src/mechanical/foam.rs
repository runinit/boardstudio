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
    let bounds_overlap = |a: [f64; 4], b: [f64; 4]| -> bool {
        !(a[2] < b[0] || b[2] < a[0] || a[3] < b[1] || b[3] < a[1])
    };
    // `geometry::overlay` uses `FillRule::EvenOdd`, under which every single-path shape
    // is solid. A bounds-disjoint polygon therefore unions by appending it as its own
    // shape; only overlapping bounds need the full overlay.
    let union_all = |polys: Vec<FloatPath>| -> FloatShapes {
        let mut shapes: FloatShapes = Vec::with_capacity(polys.len());
        let mut shape_bounds: Vec<[f64; 4]> = Vec::with_capacity(polys.len());
        for poly in polys {
            let pb = path_bounds(&poly);
            let overlaps = shape_bounds.iter().any(|&sb| bounds_overlap(sb, pb));
            if !overlaps {
                shapes.push(vec![poly]);
                shape_bounds.push(pb);
            } else {
                let next = vec![vec![poly]];
                shapes = geometry::overlay(&shapes, &next, BooleanOverlayRule::Union);
                shape_bounds = shapes
                    .iter()
                    .map(|shape| {
                        shape.first().map_or(
                            [
                                f64::INFINITY,
                                f64::INFINITY,
                                f64::NEG_INFINITY,
                                f64::NEG_INFINITY,
                            ],
                            path_bounds,
                        )
                    })
                    .collect();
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
}
