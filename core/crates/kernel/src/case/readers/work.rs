use super::*;

pub(super) fn blind_bore(
    detail: &OpFeatureDetail<'_>,
    center: Vec2,
) -> Option<(bool, RoundSection)> {
    let lead = match detail.semantic? {
        FeatureSemantic::HeatSetInsert | FeatureSemantic::TappedHole => false,
        FeatureSemantic::HeatSetInsertLead => true,
        _ => return None,
    };
    let (at, diameter, z, height) = match &detail.kind {
        OpFeatureKind::RoundSeat {
            at,
            diameter,
            z,
            height,
        } => (*at, *diameter, *z, *height),
        OpFeatureKind::ConicalSeat {
            at,
            diameter,
            end_diameter,
            z,
            height,
        } => (*at, diameter.max(*end_diameter), *z, *height),
        OpFeatureKind::SupportPrism { .. } | OpFeatureKind::PrismPocket { .. } => return None,
    };
    ((at.x - center.x).abs() < 1e-9 && (at.y - center.y).abs() < 1e-9).then_some((
        lead,
        RoundSection {
            diameter,
            span: ZSpan::new(z, z + height),
        },
    ))
}

pub(super) fn round_section(radius: f64, z_min: f64, z_max: f64) -> RoundSection {
    RoundSection {
        diameter: radius * 2.0,
        span: ZSpan::new(z_min, z_max),
    }
}

pub(super) fn sample(ring: &ExactRing) -> Vec<Vec2> {
    // A single closed arc is a full circle. Give the chord sampler an opposite
    // vertex so each half has a nonzero sweep.
    if let [RingSegment::Arc { center, ccw, .. }] = ring.segments.as_slice() {
        return tessellate_exact_ring(
            &ExactRing {
                start: ring.start,
                segments: vec![
                    RingSegment::Arc {
                        end: Vec2 {
                            x: 2.0 * center.x - ring.start.x,
                            y: 2.0 * center.y - ring.start.y,
                        },
                        center: *center,
                        ccw: *ccw,
                    },
                    RingSegment::Arc {
                        end: ring.start,
                        center: *center,
                        ccw: *ccw,
                    },
                ],
            },
            0.005,
        );
    }
    tessellate_exact_ring(ring, 0.005)
}

pub(super) fn mount_bore_id(id: &str, semantic: Option<FeatureSemantic>) -> Option<&str> {
    id.strip_prefix("hole:")
        .filter(|_| matches!(semantic, None | Some(FeatureSemantic::AccessHole)))
}

pub(super) fn feature_id(op_id: &str, index: usize) -> &str {
    // Legacy feature lowering appends the insertion index.
    op_id
        .rsplit_once(':')
        .filter(|(_, suffix)| suffix.parse() == Ok(index))
        .map_or(op_id, |(id, _)| id)
}

/// Ring segments and modeling operations used for worker scheduling.
/// Prepared region footprints on ops bodies describe the same stock.
pub fn body_work(part: &PreparedCaseIR) -> (usize, usize) {
    use BodyOp::*;
    let mut segments = 0usize;
    let mut operations = 0usize;
    let mut add = |edges: usize, count: usize| {
        segments = segments.saturating_add(edges);
        operations = operations.saturating_add(count);
    };
    if part.body.pcb_source.is_some() {
        for region in &part.regions {
            add(region.outer.len(), 1);
            for ring in region.holes.iter() {
                add(ring.len(), 1);
            }
        }
    } else {
        for op in &part.body.ops {
            match op {
                Extrude { outer, holes, .. } => {
                    add(outer.segments.len(), 1);
                    for hole in holes {
                        add(hole.segments.len(), 1);
                    }
                }
                UnionPrism { ring, .. }
                | SubtractPrism { ring, .. }
                | StepRabbet { ring, .. }
                | SubtractSlopedPocket { ring, .. } => add(ring.segments.len(), 1),
                UnionCylinder { .. }
                | SubtractCylinder { .. }
                | SubtractCone { .. }
                | CrossBore { .. } => add(4, 1),
                ClipPlane { .. } => add(2, 1),
                PerimeterChamfer { .. } => add(8, 1),
            }
        }
    }
    (segments, operations)
}
