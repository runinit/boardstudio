//! Exact-shell lowering shared by housing, sculpting, and joint compilers.
use crate::case::{fillet_profile_with_arcs, gasket_profiles, offset_polygon, validate_gasket};
use crate::mechanical::datums::shell_stock_bands;
use crate::model::*;
use std::collections::BTreeMap;

/// Compiler-local replacements for filleted operations. Mechanical validation
/// runs against the original chord samples before these are published to CAD.
#[derive(Default)]
pub struct FilletOps(BTreeMap<String, Vec<BodyOp>>);

impl FilletOps {
    pub fn push(&mut self, body_id: &str, op: BodyOp) {
        self.0.entry(body_id.into()).or_default().push(op);
    }

    pub fn apply(&self, body: &mut CaseBody) {
        if let Some(replacements) = self.0.get(&body.id) {
            for replacement in replacements {
                if let Some(op) = body.ops.iter_mut().find(|op| op.id() == replacement.id()) {
                    match (op, replacement) {
                        (
                            BodyOp::Extrude { outer, holes, .. },
                            BodyOp::Extrude {
                                outer: exact_outer,
                                holes: exact_holes,
                                ..
                            },
                        ) => {
                            *outer = exact_outer.clone();
                            *holes = exact_holes.clone();
                        }
                        (
                            BodyOp::UnionPrism { ring, .. },
                            BodyOp::UnionPrism {
                                ring: exact_ring, ..
                            },
                        )
                        | (
                            BodyOp::SubtractPrism { ring, .. },
                            BodyOp::SubtractPrism {
                                ring: exact_ring, ..
                            },
                        ) => {
                            *ring = exact_ring.clone();
                        }
                        (op, replacement) => *op = replacement.clone(),
                    }
                }
            }
        }
    }
}

pub fn has_arcs(ring: &ExactRing) -> bool {
    ring.segments
        .iter()
        .any(|segment| matches!(segment, RingSegment::Arc { .. }))
}

/// Seat semantics whose bores terminate blind inside the receiver stock.
pub fn is_blind_receiver_semantic(semantic: FeatureSemantic) -> bool {
    matches!(
        semantic,
        FeatureSemantic::HeatSetInsert
            | FeatureSemantic::HeatSetInsertLead
            | FeatureSemantic::TappedHole
    )
}

/// XY centers of blind-receiver seat features, used to suppress the matching
/// full-height mount drills during exact-shell and layered lowering.
pub fn blind_seat_points(
    features: &[CaseFeature],
    semantics: &BTreeMap<String, FeatureSemantic>,
) -> Vec<Vec2> {
    features
        .iter()
        .filter_map(|feature| {
            let (id, at) = match feature {
                CaseFeature::RoundSeat { id, at, .. } | CaseFeature::ConicalSeat { id, at, .. } => {
                    (id, at)
                }
                CaseFeature::SupportPrism { .. } | CaseFeature::PrismPocket { .. } => return None,
            };
            semantics
                .get(id)
                .copied()
                .filter(|semantic| is_blind_receiver_semantic(*semantic))
                .map(|_| *at)
        })
        .collect()
}

pub fn near_blind_seat(at: Vec2, seats: &[Vec2]) -> bool {
    seats
        .iter()
        .any(|seat| (seat.x - at.x).abs() < 1e-9 && (seat.y - at.y).abs() < 1e-9)
}

pub fn extrude_op(
    id: String,
    outer: &[Vec2],
    holes: &[Vec<Vec2>],
    z_min: f64,
    z_max: f64,
) -> BodyOp {
    BodyOp::Extrude {
        id,
        outer: ExactRing::from_polygon(outer),
        holes: holes
            .iter()
            .map(|hole| ExactRing::from_polygon(hole))
            .collect(),
        z_min,
        z_max,
        semantic: None,
    }
}

pub fn profile_extrusions(
    contours: &[Contour],
    id: &str,
    z_min: f64,
    z_max: f64,
) -> Result<Vec<BodyOp>, String> {
    if z_max <= z_min {
        return Ok(Vec::new());
    }
    // Contours here are already-booleaned outlines, so cleaned grouping
    // replaces the dummy-body `case::prepare` re-validation.
    Ok(crate::case::group_outer_and_holes(contours, id)?
        .into_iter()
        .enumerate()
        .map(|(i, (outer, holes))| extrude_op(format!("{id}:{i}"), &outer, &holes, z_min, z_max))
        .collect())
}

/// Shell Z-band parameters needed to place mount bosses and through-drills.
#[derive(Clone, Copy)]
pub struct MountShellSpan {
    pub is_lid: bool,
    pub base: f64,
    pub thickness: f64,
    pub wall_height: f64,
}

impl MountShellSpan {
    pub fn from_body(body: &CaseBody) -> Self {
        let wall_height = match body.kind {
            CaseKind::Plate => 0.0,
            CaseKind::Tray | CaseKind::Lid => body
                .wall_height
                .filter(|h| h.is_finite() && *h > 0.0)
                .unwrap_or(0.0),
        };
        Self {
            is_lid: body.kind == CaseKind::Lid,
            base: body.z.unwrap_or(0.0),
            thickness: body.thickness,
            wall_height,
        }
    }
}

pub fn unique_op_id_in_ops(ops: &[BodyOp], base: &str) -> String {
    if !ops.iter().any(|op| op.id() == base) {
        return base.to_string();
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}:{counter}");
        if !ops.iter().any(|op| op.id() == candidate) {
            return candidate;
        }
        counter += 1;
    }
}

/// Lower resolved mounts (`UnionCylinder` bosses + `SubtractCylinder` through-drills)
/// onto `ops`, suppressing full-height drills at blind-receiver seat centers.
///
/// Lid bosses hang from the roof slab underside (`base + wall_height - height`),
/// matching the slab orientation; tray/plate bosses rise from the floor slab.
/// Emits unique op IDs (`boss:{id}` / `hole:{id}`, appending `:{n}` on collision).
pub fn lower_mounts_to_ops(
    span: MountShellSpan,
    mounts: &[Mount],
    features: &[CaseFeature],
    semantics: &BTreeMap<String, FeatureSemantic>,
    ops: &mut Vec<BodyOp>,
) {
    let default_top = span.base + span.thickness + span.wall_height;
    // Blind receivers terminate in bounded seat bores; skip their mount drills
    // so bores never punch through the far exterior face. Boss unions stay.
    let blind_seats = blind_seat_points(features, semantics);
    for mount in mounts {
        let mut hole_low = span.base;
        let mut hole_high = default_top;
        if mount.kind == MountKind::Boss
            && let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height)
        {
            let boss_base = if span.is_lid {
                span.base + span.wall_height - height
            } else {
                span.base + span.thickness
            };
            hole_low = hole_low.min(boss_base);
            hole_high = hole_high.max(boss_base + height);
            let id = unique_op_id_in_ops(ops, &format!("boss:{}", mount.id));
            ops.push(BodyOp::UnionCylinder {
                id,
                at: mount.at,
                radius: diameter / 2.0,
                z_min: boss_base,
                z_max: boss_base + height,
                semantic: None,
            });
        }
        if near_blind_seat(mount.at, &blind_seats) {
            continue;
        }
        let id = unique_op_id_in_ops(ops, &format!("hole:{}", mount.id));
        ops.push(BodyOp::SubtractCylinder {
            id,
            at: mount.at,
            radius: mount.hole_diameter / 2.0,
            z_min: hole_low,
            z_max: hole_high,
            semantic: None,
        });
    }
}

/// Lower legacy [`CaseFeature`]s to exact-shell [`BodyOp`]s.
///
/// Shared by `two_piece::lower_pending_exact_shells` and `ensure_ops_shell` so
/// `SupportPrism`, `RoundSeat`, and `ConicalSeat` lower identically everywhere.
/// Returns an explicit error naming the first feature that cannot lower instead
/// of silently dropping it. Equal-diameter conical seats lower to cylinders.
pub fn lower_legacy_features_to_ops(
    features: &[CaseFeature],
    semantics: &mut BTreeMap<String, FeatureSemantic>,
    ops: &mut Vec<BodyOp>,
) -> Result<(), String> {
    // As in legacy CAD and motion checks, build every support before drilling
    // the seats so a later support cannot fill a bore where the two overlap.
    let (supports, seats) = features
        .iter()
        .partition::<Vec<_>, _>(|feature| matches!(feature, CaseFeature::SupportPrism { .. }));
    for feature in supports.into_iter().chain(seats) {
        match feature {
            CaseFeature::RoundSeat {
                id,
                at,
                z,
                height,
                diameter,
            } => {
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (round-seat) has an invalid Z span ({z} + {height})."
                    ));
                }
                if !diameter.is_finite() || *diameter <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (round-seat) has an invalid diameter ({diameter})."
                    ));
                }
                ops.push(BodyOp::SubtractCylinder {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    at: *at,
                    radius: diameter / 2.0,
                    z_min: *z,
                    z_max: z + height,
                });
            }
            CaseFeature::ConicalSeat {
                id,
                at,
                z,
                height,
                diameter,
                end_diameter,
            } => {
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (conical-seat) has an invalid Z span ({z} + {height})."
                    ));
                }
                if !diameter.is_finite()
                    || !end_diameter.is_finite()
                    || *diameter <= 0.0
                    || *end_diameter <= 0.0
                {
                    return Err(format!(
                        "Feature '{id}' (conical-seat) has invalid diameters \
                         ({diameter} -> {end_diameter})."
                    ));
                }
                // `diameter` is the bore at `z`, `end_diameter` at `z + height`.
                let semantic = semantics.remove(id);
                let op_id = format!("{id}:{}", ops.len());
                if diameter == end_diameter {
                    ops.push(BodyOp::SubtractCylinder {
                        id: op_id,
                        at: *at,
                        radius: diameter / 2.0,
                        z_min: *z,
                        z_max: z + height,
                        semantic,
                    });
                } else {
                    ops.push(BodyOp::SubtractCone {
                        id: op_id,
                        at: *at,
                        r_bottom: diameter / 2.0,
                        r_top: end_diameter / 2.0,
                        z_min: *z,
                        z_max: z + height,
                        semantic,
                    });
                }
            }
            CaseFeature::SupportPrism {
                id,
                points,
                z,
                height,
            } => {
                if points.len() < 3 {
                    return Err(format!(
                        "Feature '{id}' (support-prism) needs at least 3 ring points."
                    ));
                }
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (support-prism) has an invalid Z span ({z} + {height})."
                    ));
                }
                ops.push(BodyOp::UnionPrism {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    ring: ExactRing::from_polygon(points),
                    z_min: *z,
                    z_max: z + height,
                    allow_exterior: false,
                });
            }
            CaseFeature::PrismPocket {
                id,
                ring,
                z,
                height,
            } => {
                ring.validate()
                    .map_err(|err| format!("Feature '{id}' (prism-pocket) {err}."))?;
                if !z.is_finite() || !height.is_finite() || *height <= 0.0 {
                    return Err(format!(
                        "Feature '{id}' (prism-pocket) has an invalid Z span ({z} + {height})."
                    ));
                }
                ops.push(BodyOp::SubtractPrism {
                    semantic: semantics.remove(id),
                    id: format!("{id}:{}", ops.len()),
                    ring: ring.clone(),
                    z_min: *z,
                    z_max: z + height,
                });
            }
        }
    }
    Ok(())
}

/// Lower a legacy housing to stock and detail ops. Retain its contours and
/// scalar stock dimensions for preparation, DFM, and module occupancy.
pub fn ensure_ops_shell(shell: &mut CaseIR, fillet_ops: &mut FilletOps) -> Result<(), String> {
    if !shell.body.ops.is_empty() {
        return Ok(());
    }
    if shell.body.pcb_source.is_some() {
        return Err(format!(
            "Case body '{}' requires legacy PCB geometry.",
            shell.body.id
        ));
    }
    let Some((slab_z_min, slab_z_max, wall_z_min, wall_z_max)) = shell_stock_bands(&shell.body)
    else {
        return Err(format!(
            "Case body '{}' has no finite positive shell stock.",
            shell.body.id
        ));
    };
    let (mut ops, exact) = stock_extrusions(shell, slab_z_min, slab_z_max, wall_z_min, wall_z_max)?;
    let span = MountShellSpan::from_body(&shell.body);
    let features = shell.body.features.as_deref().unwrap_or_default();
    let mut semantics = shell.body.feature_semantics.clone();
    lower_mounts_to_ops(
        span,
        shell.body.mounts.as_deref().unwrap_or_default(),
        features,
        &semantics,
        &mut ops,
    );
    lower_legacy_features_to_ops(features, &mut semantics, &mut ops)?;
    shell.body.mounts = None;
    shell.body.features = None;
    shell.body.gasket = None;
    shell.body.feature_semantics = semantics;
    for (index, opening) in shell.body.openings.take().into_iter().flatten().enumerate() {
        let key = format!("opening:{index}");
        ops.push(BodyOp::SubtractPrism {
            semantic: shell.body.feature_semantics.remove(&key),
            id: format!("{key}:{}", ops.len()),
            ring: ExactRing::from_polygon(&opening.points),
            z_min: opening.z,
            z_max: opening.z + opening.height,
        });
    }
    shell.body.allow_multi_shell |= shell
        .contours
        .iter()
        .filter(|ring| !ring.hole)
        .nth(1)
        .is_some();
    shell.body.ops = ops;
    for op in exact {
        fillet_ops.push(&shell.body.id, op);
    }
    Ok(())
}

/// Extrude stock with its through holes, then cut cavities over the wall band.
/// Separate cuts allow a cavity and a through hole to overlap in XY.
fn stock_extrusions(
    shell: &CaseIR,
    slab_z_min: f64,
    slab_z_max: f64,
    wall_z_min: f64,
    wall_z_max: f64,
) -> Result<(Vec<BodyOp>, Vec<BodyOp>), String> {
    // Shell contours are already-booleaned outlines, so cleaned grouping
    // replaces the dummy-body `prepare` re-validation.
    let mut ops = Vec::new();
    let mut replacements = Vec::new();
    for (i, (outer, holes)) in crate::case::group_outer_and_holes(&shell.contours, &shell.body.id)?
        .into_iter()
        .enumerate()
    {
        ops.push(extrude_op(
            format!("shell-stock:{i}"),
            &outer,
            &holes,
            slab_z_min.min(wall_z_min),
            slab_z_max.max(wall_z_max),
        ));
        if wall_z_max <= wall_z_min {
            continue;
        }

        let wall = shell.body.wall_thickness.unwrap_or(0.0);
        if !wall.is_finite() || wall <= 0.0 {
            return Err(format!(
                "Case body '{}' has no wall thickness for its wall band.",
                shell.body.id
            ));
        }
        lower_gasket_grooves(
            &shell.body,
            i,
            &outer,
            &holes,
            (wall_z_min, wall_z_max),
            &mut ops,
            &mut replacements,
        )?;
        let raw_inner = offset_polygon(&outer, -wall, &shell.body.id)?;
        let filleted = shell
            .body
            .cavity_corner_radius
            .and_then(|radius| fillet_profile_with_arcs(&outer, &raw_inner, &outer, radius, false));
        let (inner, exact) = filleted
            .map_or((raw_inner, Vec::new()), |((_, sampled), (_, exact))| {
                (sampled, exact)
            });
        for (j, points) in inner.iter().enumerate() {
            let cavity = |ring| BodyOp::SubtractPrism {
                id: format!("cavity:{i}:{j}"),
                ring,
                z_min: wall_z_min,
                z_max: wall_z_max,
                semantic: None,
            };
            ops.push(cavity(ExactRing::from_polygon(points)));
            if let Some(ring) = exact.get(j).filter(|ring| has_arcs(ring)) {
                replacements.push(cavity(ring.clone()));
            }
        }
    }
    Ok((ops, replacements))
}

fn lower_gasket_grooves(
    body: &CaseBody,
    region: usize,
    exterior: &[Vec2],
    through_holes: &[Vec<Vec2>],
    (wall_z_min, wall_z_max): (f64, f64),
    ops: &mut Vec<BodyOp>,
    replacements: &mut Vec<BodyOp>,
) -> Result<(), String> {
    let Some(gasket) = &body.gasket else {
        return Ok(());
    };
    validate_gasket(
        &body.id,
        gasket,
        body.wall_thickness.unwrap_or_default(),
        body.wall_height.unwrap_or_default(),
    )?;
    let (z_min, z_max) = if body.kind == CaseKind::Lid {
        (wall_z_min, wall_z_min + gasket.depth)
    } else {
        (wall_z_max - gasket.depth, wall_z_max)
    };
    let radius = body
        .cavity_corner_radius
        .filter(|radius| gasket.width > 2.0 * radius);
    let grooves = gasket_profiles(exterior, gasket, &body.id)?;
    let mut restored_stock = false;
    for (index, (outer, holes)) in grooves.into_iter().enumerate() {
        let filleted = radius
            .and_then(|radius| fillet_profile_with_arcs(&outer, &holes, exterior, radius, true));
        let ((outer, holes), exact) = match filleted {
            Some((sampled, exact)) => (sampled, Some(exact)),
            None => ((outer, holes), None),
        };
        let cut = |ring| BodyOp::SubtractPrism {
            id: format!("gasket-groove:{region}:{index}"),
            ring,
            z_min,
            z_max,
            semantic: None,
        };
        ops.push(cut(ExactRing::from_polygon(&outer)));
        if let Some((outer, _)) = &exact
            && has_arcs(outer)
        {
            replacements.push(cut(outer.clone()));
        }
        for (inner, points) in holes.iter().enumerate() {
            let restore = |outer| BodyOp::Extrude {
                id: format!("gasket-groove-inner:{region}:{index}:{inner}"),
                outer,
                holes: Vec::new(),
                z_min,
                z_max,
                semantic: None,
            };
            ops.push(restore(ExactRing::from_polygon(points)));
            restored_stock = true;
            if let Some(ring) = exact.as_ref().and_then(|(_, holes)| holes.get(inner))
                && has_arcs(ring)
            {
                replacements.push(restore(ring.clone()));
            }
        }
    }
    // The inner extrusions can refill slab holes. Re-cut those holes in this
    // band, then let the caller cut the cavity through the restored stock.
    if restored_stock {
        ops.extend(
            through_holes
                .iter()
                .enumerate()
                .map(|(index, points)| BodyOp::SubtractPrism {
                    id: format!("gasket-stock-hole:{region}:{index}"),
                    ring: ExactRing::from_polygon(points),
                    z_min,
                    z_max,
                    semantic: None,
                }),
        );
    }
    Ok(())
}
