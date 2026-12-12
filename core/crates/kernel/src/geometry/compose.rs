use super::automatic;
use super::features::{FeatureGeometry, feature_geometry};
use crate::geometry2d::{
    FloatPath as Path, FloatShapes as Shapes, OutlineClipper, quantize_point as point, simple,
    snap_path,
};
use crate::model::{
    Board, Contour, Finding, Operation, OutlineBridge, OutlineFeature, OutlineGap, OutlineSettings,
    ProjectDoc, ResolvedMountingTab, Scope, Severity, Vec2,
};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default)]
pub struct OutlineCache {
    pub(super) layouts: Vec<crate::model::Layout>,
    pub(super) paths: BTreeMap<String, (OutlineFeature, FeatureGeometry)>,
    pub(super) shadowed: BTreeSet<String>,
}

pub struct ComposedOutline {
    pub source: Vec<Contour>,
    pub contours: Vec<Contour>,
    pub findings: Vec<Finding>,
    pub bridges: Vec<OutlineBridge>,
    pub gaps: Vec<OutlineGap>,
    pub corner_locations: Vec<Vec2>,
    pub(super) base_contours: Option<Vec<Contour>>,
    pub(super) mounting_tabs: Vec<ResolvedMountingTab>,
}

pub(super) fn compose<'a>(
    features: impl Iterator<Item = &'a OutlineFeature>,
    cache: &OutlineCache,
    settings: Option<&'a OutlineSettings>,
) -> ComposedOutline {
    let mut clipper = OutlineClipper::default();
    let mut shapes: Shapes = vec![];
    let mut findings = vec![];
    let mut finishing = settings;
    let mut target_ids = Vec::new();
    let mut bridges = vec![];
    let mut gaps = vec![];
    let mut protected = vec![];
    for feature in features {
        target_ids.push(feature.id().to_owned());
        if let OutlineFeature::PartEnvelope { settings, .. } = feature {
            finishing.get_or_insert(settings);
        }
        let Some((_, geometry)) = cache.paths.get(feature.id()) else {
            continue;
        };
        let result = match geometry {
            Ok(value) => value,
            Err(message) => {
                findings.push(Finding {
                    id: format!("outline:{}:invalid", feature.id()),
                    severity: Severity::Error,
                    scope: Scope::Outline,
                    message: message.clone(),
                    target_ids: vec![feature.id().into()],
                });
                continue;
            }
        };
        bridges.extend(result.bridges.clone());
        gaps.extend(result.gaps.clone());
        protected.extend(result.protected.iter().cloned());
        for (i, message) in result.notices.iter().enumerate() {
            findings.push(Finding {
                id: format!("outline:{}:notice:{i}", feature.id()),
                severity: Severity::Warning,
                scope: Scope::Outline,
                message: message.clone(),
                target_ids: vec![feature.id().into()],
            });
        }
        shapes = apply_feature_to_shapes(&mut clipper, shapes, feature, result, settings.is_some());
    }
    snap_and_clean_shapes(&mut shapes);
    if shapes.iter().flatten().any(|path| !simple(path)) {
        findings.push(Finding {
            id: "outline:precision:invalid".into(),
            severity: Severity::Error,
            scope: Scope::Outline,
            message: "Outline becomes invalid at 0.001 mm precision; increase narrow features"
                .into(),
            target_ids: target_ids.clone(),
        });
    }
    let source = crate::geometry2d::shapes_ref_to_contours(&shapes);
    let mut corner_locations = vec![];
    if let Some(settings) = finishing {
        match automatic::finish(shapes.clone(), settings, &protected) {
            Ok((finished, reduced, locations)) => {
                corner_locations = locations;
                shapes = finished;
                if let Some(reduction) = reduced {
                    let base_size = if settings.corners == crate::model::CornerStyle::Progressive {
                        settings
                            .progressive_tiers_sorted()
                            .last()
                            .copied()
                            .unwrap_or(0.0)
                    } else {
                        settings.size
                    };
                    findings.push(Finding {
                        id: "outline:corners:fitted".into(),
                        severity: Severity::Warning,
                        scope: Scope::Outline,
                        message: format!(
                            "Corner size reduced from {} mm to as little as {:.3} mm to {}",
                            base_size,
                            reduction.actual,
                            match (reduction.edges, reduction.bodies) {
                                (true, true) => {
                                    "fit nearby edges and keep component bodies inside the outline"
                                }
                                (false, true) => "keep component bodies inside the outline",
                                _ => "fit nearby edges",
                            }
                        ),
                        target_ids: target_ids.clone(),
                    });
                }
            }
            Err(message) => findings.push(Finding {
                id: "outline:corners:invalid".into(),
                severity: Severity::Error,
                scope: Scope::Outline,
                message,
                target_ids: target_ids.clone(),
            }),
        }
    }
    ComposedOutline {
        source,
        corner_locations,
        contours: crate::geometry2d::shapes_ref_to_contours(&shapes),
        findings,
        bridges,
        gaps,
        base_contours: None,
        mounting_tabs: vec![],
    }
}

fn apply_feature_to_shapes(
    clipper: &mut OutlineClipper,
    shapes: Shapes,
    feature: &OutlineFeature,
    result: &automatic::FeatureShape,
    has_settings: bool,
) -> Shapes {
    let rule = match feature.operation() {
        Operation::Add => OverlayRule::Union,
        Operation::Subtract => OverlayRule::Difference,
    };
    // An addition is material, never an implicit cutout. Closing a recess
    // can introduce a new enclosed ring; restore existing/authored holes.
    let addition = has_settings
        && matches!(
            feature,
            OutlineFeature::Polygon {
                operation: Operation::Add,
                ..
            }
        );
    let retained_holes: Shapes = if addition {
        shapes
            .iter()
            .chain(result.shapes.iter())
            .flat_map(|shape| shape.iter().skip(1).map(|hole| vec![hole.clone()]))
            .collect()
    } else {
        vec![]
    };
    let mut next = clipper.overlay(&shapes, &result.shapes, rule, FillRule::EvenOdd);
    if addition {
        for shape in &mut next {
            shape.truncate(1);
        }
        if !retained_holes.is_empty() {
            next = clipper.overlay(
                &next,
                &retained_holes,
                OverlayRule::Difference,
                FillRule::EvenOdd,
            );
        }
    }
    next
}

fn snap_and_clean_shapes(shapes: &mut Shapes) {
    // Float clipping may introduce sub-grid or collinear vertices along shared straight
    // edges. Resolve those at document precision before measuring corner lengths.
    for path in shapes.iter_mut().flatten() {
        snap_path(path);
        if path.len() >= 3 {
            let cleaned = automatic::clean_ring(path, 0.01);
            if cleaned.len() >= 3 {
                *path = cleaned;
            }
        }
    }
}

pub fn retained_cutout(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    board: &Board,
    hole: &Contour,
    id: String,
) -> Option<OutlineFeature> {
    let target = vec![vec![
        hole.points.iter().copied().map(point).collect::<Path>(),
    ]];
    for original in board
        .outline_ids
        .iter()
        .filter_map(|id| doc.outline.iter().find(|feature| feature.id() == id))
    {
        let OutlineFeature::Rect {
            center,
            size,
            radius,
            rotation,
            anchor_part_id,
            operation: Operation::Subtract,
            ..
        } = original
        else {
            continue;
        };
        let Ok(shape) = &cache.paths.get(original.id())?.1 else {
            continue;
        };
        let difference = shape
            .shapes
            .overlay(&target, OverlayRule::Xor, FillRule::EvenOdd);
        if !difference.is_empty() {
            continue;
        }
        let anchor = anchor_part_id
            .as_ref()
            .and_then(|id| doc.parts.iter().find(|part| &part.id == id));
        let center = anchor.map_or(*center, |part| {
            // Ticket 12: anchored islands center on the evaluated board pose.
            let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
            crate::outline_controls::world(*center, &pose, part.side.clone())
        });
        let rotation = anchor.map_or(rotation.unwrap_or_default(), |part| {
            part.pose.rotation
                + rotation.unwrap_or_default()
                    * if part.side == crate::model::Side::Back {
                        -1.0
                    } else {
                        1.0
                    }
        });
        return Some(OutlineFeature::Rect {
            id,
            anchor_part_id: None,
            center,
            size: *size,
            radius: *radius,
            rotation: Some(rotation),
            operation: Operation::Subtract,
        });
    }
    None
}

pub fn generated_source(doc: &ProjectDoc, cache: &OutlineCache, board: &Board) -> ComposedOutline {
    compose(
        board
            .outline_ids
            .iter()
            .filter_map(|id| doc.outline.iter().find(|feature| feature.id() == id)),
        cache,
        None,
    )
}

/// Source contours of an arbitrary feature set, resolving geometry the accepted cache
/// does not hold (an inactive version's current projection).
///
/// Used by settlement to compare a reviewed projection with the current one: the
/// composition is the same one the board path uses, so a reviewed shape and its later
/// recomputation are comparable without exposing the private cache.
pub fn feature_source_contours(
    doc: &ProjectDoc,
    cache: &OutlineCache,
    features: &[OutlineFeature],
) -> Vec<Contour> {
    let mut local = cache.clone();
    for feature in features {
        local.paths.insert(
            feature.id().into(),
            (feature.clone(), feature_geometry(doc, feature)),
        );
    }
    compose(features.iter(), &local, None).source
}
