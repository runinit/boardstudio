//! Read-only mechanical details shared by legacy and BodyOp case consumers.

use crate::geometry::tessellate_exact_ring;
use crate::geometry2d::same_ring_points;
use crate::model::*;
use boardstudio_contracts::polygon_contains;
use std::borrow::Cow;

const Z_EPSILON: f64 = 1e-7;

#[derive(Clone, Copy)]
pub struct ZSpan {
    pub low: f64,
    pub high: f64,
}

impl ZSpan {
    fn new(low: f64, high: f64) -> Self {
        Self { low, high }
    }

    pub fn contains(self, z: f64) -> bool {
        self.low < z && z < self.high
    }
}

pub struct Cavity<'a> {
    pub points: Cow<'a, [Vec2]>,
    pub span: ZSpan,
    pub corner_radius: Option<f64>,
}

#[derive(Clone, Copy)]
pub struct RoundSection {
    pub diameter: f64,
    pub span: ZSpan,
}

pub struct MountDetail<'a> {
    pub id: &'a str,
    pub at: Vec2,
    pub bore: Option<RoundSection>,
    pub boss: Option<RoundSection>,
}

pub enum OpFeatureKind<'a> {
    RoundSeat {
        at: Vec2,
        z: f64,
        height: f64,
        diameter: f64,
    },
    ConicalSeat {
        at: Vec2,
        z: f64,
        height: f64,
        diameter: f64,
        end_diameter: f64,
    },
    SupportPrism {
        points: Vec<Vec2>,
        z: f64,
        height: f64,
    },
    PrismPocket {
        ring: &'a ExactRing,
        z: f64,
        height: f64,
    },
}

pub struct OpFeatureDetail<'a> {
    pub id: &'a str,
    pub kind: OpFeatureKind<'a>,
    pub semantic: Option<FeatureSemantic>,
}

pub struct OpeningDetail<'a> {
    pub opening: Cow<'a, CaseOpening>,
    pub semantic: Option<FeatureSemantic>,
}

pub struct RegionDetails<'a> {
    pub outer: Cow<'a, [Vec2]>,
    pub holes: Cow<'a, [Vec<Vec2>]>,
    pub cavities: Vec<Cavity<'a>>,
    pub mounts: Vec<MountDetail<'a>>,
}

/// A through-drill for a mount, read from a `hole:` [`BodyOp::SubtractCylinder`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MountDrill<'a> {
    /// Mount id without the `hole:` op prefix.
    pub id: &'a str,
    pub at: Vec2,
    pub diameter: f64,
}

/// Mount drills a body cuts, in op order. Seats that share the `hole:` prefix
/// but carry an insert or tapping semantic are features, not drills.
pub fn body_mount_drills(body: &CaseBody) -> Vec<MountDrill<'_>> {
    body.ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::SubtractCylinder {
                id,
                at,
                radius,
                semantic,
                ..
            } => mount_bore_id(id, *semantic).map(|id| MountDrill {
                id,
                at: *at,
                diameter: radius * 2.0,
            }),
            _ => None,
        })
        .collect()
}

pub struct BodyDetails<'a> {
    pub stock: ZSpan,
    pub regions: Vec<RegionDetails<'a>>,
    pub features: Vec<OpFeatureDetail<'a>>,
    pub openings: Vec<OpeningDetail<'a>>,
    pub gasket_groove_depth: Option<f64>,
}

/// BodyOp bodies span exactly the extrusions that build them; `pcb_source`
/// bodies span their plate thickness and wall height.
fn body_stock(body: &CaseBody) -> ZSpan {
    body.ops
        .iter()
        .filter_map(|op| match op {
            BodyOp::Extrude { z_min, z_max, .. } => Some(ZSpan::new(*z_min, *z_max)),
            _ => None,
        })
        .reduce(|a, b| ZSpan::new(a.low.min(b.low), a.high.max(b.high)))
        .unwrap_or_else(|| {
            let base = body.z.unwrap_or(0.0);
            ZSpan::new(
                base,
                base + body.thickness + body.wall_height.unwrap_or(0.0),
            )
        })
}

/// The stock face a body opens away from: the top of a top case and the
/// bottom of every other body. Extrusions on it carry the footprint and its
/// through cuts; holes in extrusions above or below it are cavities.
#[derive(Clone, Copy)]
struct ExteriorFace {
    z: f64,
    top: bool,
}

impl ExteriorFace {
    fn new(body: &CaseBody, stock: ZSpan) -> Self {
        let top = body.effective_role() == BodyRole::TopCase;
        Self {
            z: if top { stock.high } else { stock.low },
            top,
        }
    }

    fn touches(self, z_min: f64, z_max: f64) -> bool {
        let z = if self.top { z_max } else { z_min };
        (z - self.z).abs() < Z_EPSILON
    }
}

impl<'a> BodyDetails<'a> {
    /// Read supports and seats independently of the body's planar regions.
    pub fn read_features(body: &'a CaseBody) -> impl Iterator<Item = OpFeatureDetail<'a>> {
        body.ops.iter().enumerate().filter_map(|(index, op)| {
            let (kind, semantic) = match op {
                BodyOp::SubtractCylinder {
                    id,
                    at,
                    radius,
                    z_min,
                    z_max,
                    semantic,
                } if mount_bore_id(id, *semantic).is_none() => (
                    OpFeatureKind::RoundSeat {
                        at: *at,
                        z: *z_min,
                        height: z_max - z_min,
                        diameter: radius * 2.0,
                    },
                    *semantic,
                ),
                BodyOp::SubtractCone {
                    at,
                    r_bottom,
                    r_top,
                    z_min,
                    z_max,
                    semantic,
                    ..
                } => (
                    OpFeatureKind::ConicalSeat {
                        at: *at,
                        z: *z_min,
                        height: z_max - z_min,
                        diameter: r_bottom * 2.0,
                        end_diameter: r_top * 2.0,
                    },
                    *semantic,
                ),
                BodyOp::UnionPrism {
                    ring,
                    z_min,
                    z_max,
                    semantic,
                    allow_exterior: false,
                    ..
                } => (
                    OpFeatureKind::SupportPrism {
                        points: sample(ring),
                        z: *z_min,
                        height: z_max - z_min,
                    },
                    *semantic,
                ),
                BodyOp::SubtractPrism {
                    ring,
                    z_min,
                    z_max,
                    semantic:
                        semantic @ Some(FeatureSemantic::MagnetRail | FeatureSemantic::MagnetPocket),
                    ..
                } => (
                    OpFeatureKind::PrismPocket {
                        ring,
                        z: *z_min,
                        height: z_max - z_min,
                    },
                    *semantic,
                ),
                _ => return None,
            };
            Some(OpFeatureDetail {
                id: feature_id(op.id(), index),
                kind,
                semantic,
            })
        })
    }

    /// Project construction details onto the case footprints for planar checks.
    /// CAD still consumes the original op sequence.
    pub fn new(part: &'a PreparedCaseIR) -> Self {
        let body = &part.body;
        let stock = body_stock(body);
        let face = ExteriorFace::new(body, stock);
        let mut details = Self {
            stock,
            regions: part
                .regions
                .iter()
                .map(|region| RegionDetails {
                    outer: Cow::Borrowed(&region.outer),
                    holes: Cow::Borrowed(&region.holes),
                    cavities: Vec::new(),
                    mounts: Vec::new(),
                })
                .collect(),
            features: Self::read_features(body).collect(),
            openings: Vec::new(),
            gasket_groove_depth: None,
        };
        details.infer_slab_regions(body, face);
        details.read_lowered_ops(body, face);
        details.attach_blind_bores();
        details
    }

    /// Self-contained ops bodies omit source contours. The slab extrusions
    /// at the exterior face supply their footprint and through cuts.
    fn infer_slab_regions(&mut self, body: &CaseBody, face: ExteriorFace) {
        if !self.regions.is_empty() {
            return;
        }
        self.regions.extend(body.ops.iter().filter_map(|op| {
            let BodyOp::Extrude {
                outer,
                holes,
                z_min,
                z_max,
                ..
            } = op
            else {
                return None;
            };
            face.touches(*z_min, *z_max).then(|| RegionDetails {
                outer: Cow::Owned(sample(outer)),
                holes: Cow::Owned(holes.iter().map(sample).collect()),
                cavities: Vec::new(),
                mounts: Vec::new(),
            })
        }));
    }

    /// Attach cavities, gasket grooves, openings and mounts from lowered ops.
    fn read_lowered_ops(&mut self, body: &'a CaseBody, face: ExteriorFace) {
        for op in &body.ops {
            match op {
                BodyOp::SubtractPrism {
                    id,
                    ring,
                    z_min,
                    z_max,
                    semantic,
                } => {
                    let span = ZSpan::new(*z_min, *z_max);
                    if id.starts_with("cavity:")
                        || *semantic == Some(FeatureSemantic::AcousticCavity)
                    {
                        self.add_cavity(ring, span);
                    } else if id.starts_with("gasket-groove:") {
                        let depth = z_max - z_min;
                        self.gasket_groove_depth = Some(
                            self.gasket_groove_depth
                                .map_or(depth, |other| depth.max(other)),
                        );
                    } else if id.starts_with("opening:")
                        || matches!(
                            semantic,
                            Some(
                                FeatureSemantic::BatteryPocket
                                    | FeatureSemantic::PortCutout
                                    | FeatureSemantic::WeightPocket
                                    | FeatureSemantic::ReliefSlot
                            )
                        )
                    {
                        self.add_opening(sample(ring), span, *semantic);
                    }
                }
                BodyOp::Extrude {
                    holes,
                    z_min,
                    z_max,
                    ..
                } if !face.touches(*z_min, *z_max) => {
                    for hole in holes {
                        self.add_cavity(hole, ZSpan::new(*z_min, *z_max));
                    }
                }
                BodyOp::SubtractSlopedPocket {
                    id,
                    ring,
                    z_max,
                    floor_origin,
                    floor_normal,
                    semantic,
                } if id.starts_with("opening:")
                    || *semantic == Some(FeatureSemantic::BatteryPocket) =>
                {
                    let points = sample(ring);
                    let min_floor_z = if floor_normal.z.is_finite()
                        && floor_normal.z.abs() > 1e-9
                        && floor_normal.x.is_finite()
                        && floor_normal.y.is_finite()
                    {
                        points
                            .iter()
                            .copied()
                            .map(|p| {
                                floor_origin.z
                                    - ((p.x - floor_origin.x) * floor_normal.x
                                        + (p.y - floor_origin.y) * floor_normal.y)
                                        / floor_normal.z
                            })
                            .reduce(f64::min)
                            .unwrap_or(floor_origin.z)
                    } else {
                        floor_origin.z
                    };
                    self.add_opening(points, ZSpan::new(min_floor_z, *z_max), *semantic);
                }
                BodyOp::UnionCylinder {
                    id,
                    at,
                    radius,
                    z_min,
                    z_max,
                    ..
                } => {
                    if let Some(id) = id.strip_prefix("boss:") {
                        self.add_mount(id, *at, round_section(*radius, *z_min, *z_max), true);
                    }
                }
                BodyOp::SubtractCylinder {
                    id,
                    at,
                    radius,
                    z_min,
                    z_max,
                    semantic,
                } => {
                    if let Some(id) = mount_bore_id(id, *semantic) {
                        self.add_mount(id, *at, round_section(*radius, *z_min, *z_max), false);
                    }
                }
                _ => {}
            }
        }
    }

    /// Lowering omits the through-drill for blind receivers. Keep the seat
    /// as a feature and use its bounded bore for the boss checks as well.
    fn attach_blind_bores(&mut self) {
        for mount in self
            .regions
            .iter_mut()
            .flat_map(|region| &mut region.mounts)
        {
            if mount.boss.is_some() && mount.bore.is_none() {
                mount.bore = self
                    .features
                    .iter()
                    .filter_map(|feature| blind_bore(feature, mount.at))
                    .min_by_key(|(lead, _)| *lead)
                    .map(|(_, section)| section);
            }
        }
    }

    fn add_opening(&mut self, points: Vec<Vec2>, span: ZSpan, semantic: Option<FeatureSemantic>) {
        self.openings.push(OpeningDetail {
            opening: Cow::Owned(CaseOpening {
                points,
                z: span.low,
                height: (span.high - span.low).max(0.0),
            }),
            semantic,
        });
    }

    fn add_cavity(&mut self, ring: &ExactRing, span: ZSpan) {
        if let Some(region) = self
            .regions
            .iter_mut()
            .find(|region| polygon_contains(&region.outer, ring.start))
        {
            let points = sample(ring);
            if region
                .holes
                .iter()
                .any(|hole| same_ring_points(hole, &points))
            {
                return;
            }
            // The corner fillets are fitted per corner: tight outline bends
            // (battery dips, narrow necks) clamp below the requested radius
            // while intact corners keep it. Report the largest fitted arc so
            // tooling follows the designed radius instead of a clamped remnant.
            let corner_radius = ring
                .segments
                .iter()
                .filter_map(|segment| match segment {
                    RingSegment::Arc { end, center, .. } => {
                        Some((end.x - center.x).hypot(end.y - center.y))
                    }
                    RingSegment::Line { .. } => None,
                })
                .max_by(f64::total_cmp);
            region.cavities.push(Cavity {
                points: Cow::Owned(points),
                span,
                corner_radius,
            });
        }
    }

    fn add_mount(&mut self, id: &'a str, at: Vec2, section: RoundSection, boss: bool) {
        for region in self
            .regions
            .iter_mut()
            .filter(|region| polygon_contains(&region.outer, at))
        {
            if let Some(mount) = region
                .mounts
                .iter_mut()
                .find(|mount| mount.id == id && mount.at == at)
            {
                if boss {
                    mount.boss = Some(section);
                } else {
                    mount.bore = Some(section);
                }
            } else {
                region.mounts.push(MountDetail {
                    id,
                    at,
                    bore: (!boss).then_some(section),
                    boss: boss.then_some(section),
                });
            }
        }
    }
}

fn blind_bore(detail: &OpFeatureDetail<'_>, center: Vec2) -> Option<(bool, RoundSection)> {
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

fn round_section(radius: f64, z_min: f64, z_max: f64) -> RoundSection {
    RoundSection {
        diameter: radius * 2.0,
        span: ZSpan::new(z_min, z_max),
    }
}

fn sample(ring: &ExactRing) -> Vec<Vec2> {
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

fn mount_bore_id(id: &str, semantic: Option<FeatureSemantic>) -> Option<&str> {
    id.strip_prefix("hole:")
        .filter(|_| matches!(semantic, None | Some(FeatureSemantic::AccessHole)))
}

fn feature_id(op_id: &str, index: usize) -> &str {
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
    if part.body.ops.is_empty() {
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
