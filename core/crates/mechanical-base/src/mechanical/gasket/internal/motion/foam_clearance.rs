use super::super::super::shared::*;
use super::super::constants::*;
use crate::case::readers::{BodyDetails, OpFeatureKind};
use crate::geometry2d::{aabbs_overlap, contour_bounds, points_bounds};
use crate::mechanical::foam::subtract_foam_exclusions;
use crate::mechanical::types::expanded_outline;
use crate::model::*;

/// Analytic radial expansion for regular circular hard-stop discs: every
/// vertex sits on one circle (within 1%), so scaling about the centroid by
/// `(r + margin / cos(pi / n)) / r` advances edges by exactly `margin`,
/// matching the kernel miter offset vertex for vertex. Returns `None` for
/// non-circular polygons so callers fall back to `expanded_outline`.
fn circular_disc_expansion(points: &[Vec2], margin: f64) -> Option<Vec<Vec2>> {
    if points.len() < 8 {
        return None;
    }
    let count = points.len() as f64;
    let mut center = Vec2 { x: 0.0, y: 0.0 };
    for point in points {
        center.x += point.x;
        center.y += point.y;
    }
    center.x /= count;
    center.y /= count;
    let mut radius = 0.0;
    for point in points {
        radius += (point.x - center.x).hypot(point.y - center.y);
    }
    radius /= count;
    if !radius.is_finite() || radius <= 1e-9 {
        return None;
    }
    if points.iter().any(|point| {
        ((point.x - center.x).hypot(point.y - center.y) - radius).abs() > 0.01 * radius
    }) {
        return None;
    }
    // Miter-exact: convex vertices of a regular n-gon advance along the
    // bisector by `margin / cos(pi / n)`.
    let scale = (radius + margin / (std::f64::consts::PI / count).cos()) / radius;
    Some(
        points
            .iter()
            .map(|point| Vec2 {
                x: center.x + (point.x - center.x) * scale,
                y: center.y + (point.y - center.y) * scale,
            })
            .collect(),
    )
}

fn collect_case_supports(result: &MechanicalAssembly) -> Vec<(Vec<Vec2>, f64, f64)> {
    result
        .case
        .bodies
        .iter()
        .filter(|body| {
            matches!(
                body.body.role,
                BodyRole::BottomCase | BodyRole::TopCase
            )
        })
        .flat_map(|body| BodyDetails::read_features(&body.body))
        .filter_map(|detail| match &detail.kind {
            OpFeatureKind::SupportPrism {
                points, z, height, ..
            } => Some((points.clone(), *z, z + height)),
            _ => None,
        })
        .collect()
}

fn append_support_exclusion(
    points: &[Vec2],
    margin: f64,
    foam_bounds: Option<(Vec2, Vec2)>,
    revision: u64,
    exclusions: &mut Vec<Contour>,
) -> Result<(), String> {
    // Analytic prism expansion: 4-vertex rectangles expand exactly
    // along edge normals via the shared kernel helper, and regular
    // circular discs expand radially; arbitrary polygons keep the
    // existing `expanded_outline` fallback unchanged.
    let analytic = if points.len() == 4 {
        super::super::envelope::expand_rectangle(points, margin)
    } else {
        circular_disc_expansion(points, margin)
    };
    match analytic {
        Some(expanded) => {
            let overlaps = match foam_bounds {
                Some((flo, fhi)) if !expanded.is_empty() => {
                    let (lo, hi) = points_bounds(&expanded);
                    aabbs_overlap(lo, hi, flo, fhi, 0.0)
                }
                _ => true,
            };
            if overlaps {
                exclusions.push(Contour {
                    points: expanded,
                    hole: false,
                });
            }
        }
        None => {
            exclusions.extend(expanded_outline(
                &[Contour {
                    points: points.to_vec(),
                    hole: false,
                }],
                margin,
                revision,
            )?);
        }
    }
    Ok(())
}

pub fn clear_foam(
    config: &MechanicalConfiguration,
    settings: &GasketSettings,
    travel: f64,
    result: &mut MechanicalAssembly,
) -> Result<(), String> {
    let travel = travel + settings.tolerance;
    // Reserve fit clearance as well as the lateral tolerance used by validation.
    let margin =
        config.clearance.max(settings.tolerance) + settings.tolerance + OFFSET_GRID_ALLOWANCE;
    let supports = collect_case_supports(result);
    for foam in result
        .case
        .bodies
        .iter_mut()
        .filter(|body| body.body.role == BodyRole::Foam)
    {
        let low = foam.body.z.unwrap_or(0.) - travel;
        let high = foam.body.z.unwrap_or(0.) + foam.body.thickness + travel;
        // AABB of the foam body once: supports whose expanded exclusion cannot
        // touch it are skipped without an overlay.
        let foam_bounds = foam
            .contours
            .iter()
            .any(|contour| !contour.points.is_empty())
            .then(|| contour_bounds(&foam.contours));
        let mut exclusions = Vec::new();
        for (points, bottom, top) in &supports {
            if high > *bottom && low < *top {
                append_support_exclusion(
                    points,
                    margin,
                    foam_bounds,
                    result.revision,
                    &mut exclusions,
                )?;
            }
        }
        if !exclusions.is_empty() {
            foam.contours = subtract_foam_exclusions(&foam.contours, &exclusions)?;
            // Keep the BodyOp extrudes in sync with the carved contours.
            if !foam.body.ops.is_empty() {
                let contours = foam.contours.clone();
                crate::mechanical::shell_builder::ShellBuilder::rebuild_flat_extrudes(
                    foam, contours,
                )?;
            }
        }
    }
    Ok(())
}
