//! Exterior housing sculpting compiler: typing-angle wedges, flush angled
//! underside weights, exterior top/bottom chamfers, front cherry lips, and
//! horizontal side-panel fastener cross-bores (Wave 6B).
use super::super::plate_case_ir;
use super::CompileContext;
use super::two_piece::lower_legacy_features_to_ops;
use crate::case::{offset_polygon, prepare};
use crate::mechanical::joints::{blind_seat_points, near_blind_seat};
use crate::model::*;

mod chamfers;
mod cross_bores;
#[cfg(test)]
mod tests;
mod wedge;

use chamfers::{apply_cherry_lip, apply_exterior_chamfers};
use cross_bores::apply_side_panel_cross_bores;
use wedge::apply_typing_wedge;

pub(in crate::mechanical) fn compile_sculpting(
    ctx: &CompileContext<'_>,
    bodies: &mut [CaseIR],
    diagnostics: &mut Vec<Finding>,
) {
    let profile = &ctx.config.exterior_profile;
    if profile.is_default() && ctx.config.attachments.side_panels.is_empty() {
        return;
    }
    let wedge = apply_typing_wedge(ctx, bodies, diagnostics);
    apply_exterior_chamfers(ctx, bodies, wedge.as_ref(), diagnostics);
    if let Some(lip) = &ctx.config.exterior_profile.cherry_lip {
        apply_cherry_lip(ctx, bodies, lip, diagnostics);
    }
    if !ctx.config.attachments.side_panels.is_empty() {
        apply_side_panel_cross_bores(ctx, bodies, diagnostics);
    }
}

/// Sloped underside plane left by the typing wedge:
/// `z = z_front - (y - y_front) * tan`.
struct SlopedBottom {
    z_front: f64,
    y_front: f64,
    tan: f64,
    sin: f64,
    cos: f64,
}

impl SlopedBottom {
    fn height_at(&self, y: f64) -> f64 {
        self.z_front - (y - self.y_front) * self.tan
    }
}

fn push_warning(diagnostics: &mut Vec<Finding>, code: &str, message: String, targets: Vec<String>) {
    diagnostics.push(Finding {
        id: format!("mechanical:{code}"),
        severity: Severity::Warning,
        scope: Scope::Case,
        message,
        target_ids: targets,
    });
}

fn push_lower_warning(shell: &CaseIR, diagnostics: &mut Vec<Finding>) {
    push_warning(
        diagnostics,
        "sculpting-lower",
        format!(
            "Case body '{}' keeps its legacy shell; the requested exterior sculpting was skipped.",
            shell.body.id
        ),
        vec![shell.body.id.clone()],
    );
}

fn shell_index(bodies: &[CaseIR], role: BodyRole) -> Option<usize> {
    bodies
        .iter()
        .position(|shell| shell.body.effective_role() == role)
}

fn op_id(op: &BodyOp) -> &str {
    match op {
        BodyOp::Extrude { id, .. }
        | BodyOp::UnionPrism { id, .. }
        | BodyOp::SubtractPrism { id, .. }
        | BodyOp::UnionCylinder { id, .. }
        | BodyOp::SubtractCylinder { id, .. }
        | BodyOp::SubtractCone { id, .. }
        | BodyOp::StepRabbet { id, .. }
        | BodyOp::ClipPlane { id, .. }
        | BodyOp::CrossBore { id, .. } => id,
    }
}

fn unique_op_id(body: &CaseBody, base: &str) -> String {
    if !body.ops.iter().any(|op| op_id(op) == base) {
        return base.to_string();
    }
    let mut counter = 2;
    loop {
        let candidate = format!("{base}:{counter}");
        if !body.ops.iter().any(|op| op_id(op) == candidate) {
            return candidate;
        }
        counter += 1;
    }
}

/// Returns `(slab_z_min, slab_z_max, wall_z_min, wall_z_max)` for a legacy shell.
/// Matches `cad/core/src/layered.rs`: `Tray` puts the floor slab below its walls,
/// `Lid` puts its walls below the roof slab, and `Plate` has only the slab.
fn shell_stock_bands(body: &CaseBody) -> Option<(f64, f64, f64, f64)> {
    let thickness = body.thickness;
    let base = body.z.unwrap_or(0.0);
    if !thickness.is_finite() || thickness <= 0.0 || !base.is_finite() {
        return None;
    }
    let raw_wall = match body.kind {
        CaseKind::Plate => 0.0,
        _ => body.wall_height.unwrap_or(0.0),
    };
    let wall_height = if raw_wall.is_finite() && raw_wall > 0.0 {
        raw_wall
    } else {
        0.0
    };
    Some(match body.kind {
        CaseKind::Lid => {
            let wall_top = base + wall_height;
            (wall_top, wall_top + thickness, base, wall_top)
        }
        CaseKind::Tray | CaseKind::Plate => {
            let floor_top = base + thickness;
            (base, floor_top, floor_top, floor_top + wall_height)
        }
    })
}

/// Lower a legacy housing shell (`BottomCase` / `TopCase`) into self-consistent
/// `BodyOp`s so sculpting clips and bores compose without mixing legacy
/// `mounts` / `features` / `openings` (rejected by `case::prepare`).
/// `shell.contours` and the scalar `z` / `thickness` / wall fields stay intact
/// so preparation still populates `regions` for DFM and module occupancy.
fn ensure_ops_shell(shell: &mut CaseIR) -> Result<(), String> {
    if !shell.body.ops.is_empty() {
        return Ok(());
    }
    if shell.body.gasket.is_some() || shell.body.pcb_source.is_some() {
        return Err(format!(
            "Case body '{}' keeps its legacy shell while sculpting is active.",
            shell.body.id
        ));
    }
    let Some((slab_z_min, slab_z_max, wall_z_min, wall_z_max)) = shell_stock_bands(&shell.body)
    else {
        return Err(format!(
            "Case body '{}' has no finite positive shell stock to sculpt.",
            shell.body.id
        ));
    };
    let base = slab_z_min.min(wall_z_min);
    let total_top = slab_z_max.max(wall_z_max);
    let is_lid = shell.body.kind == CaseKind::Lid;
    let mut ops = stock_extrusions(shell, slab_z_min, slab_z_max, wall_z_min, wall_z_max)?;
    // Blind receivers terminate in bounded seat bores; skip their mount drills
    // so bores never punch through the far exterior face. Boss unions stay.
    let blind_seats = blind_seat_points(
        shell.body.features.as_deref().unwrap_or(&[]),
        &shell.body.feature_semantics,
    );
    let mounts = shell
        .body
        .mounts
        .take()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    for mount in &mounts {
        let mut hole_low = base;
        let mut hole_high = total_top;
        if let (Some(diameter), Some(height)) = (mount.boss_diameter, mount.height) {
            let boss_z = if is_lid {
                wall_z_max - height
            } else {
                slab_z_max
            };
            hole_low = hole_low.min(boss_z);
            hole_high = hole_high.max(boss_z + height);
            ops.push(BodyOp::UnionCylinder {
                id: format!("boss:{}", mount.id),
                at: mount.at,
                radius: diameter / 2.0,
                z_min: boss_z,
                z_max: boss_z + height,
                semantic: None,
            });
        }
        if near_blind_seat(mount.at, &blind_seats) {
            continue;
        }
        ops.push(BodyOp::SubtractCylinder {
            id: format!("hole:{}", mount.id),
            at: mount.at,
            radius: mount.hole_diameter / 2.0,
            z_min: hole_low,
            z_max: hole_high,
            semantic: None,
        });
    }
    let features = shell
        .body
        .features
        .take()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let saved_semantics = shell.body.feature_semantics.clone();
    if let Err(message) =
        lower_legacy_features_to_ops(&features, &mut shell.body.feature_semantics, &mut ops)
    {
        // Callers keep the legacy shell on error, so restore it intact.
        shell.body.mounts = Some(mounts);
        shell.body.features = Some(features);
        shell.body.feature_semantics = saved_semantics;
        return Err(message);
    }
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
    shell.body.allow_multi_shell = shell
        .contours
        .iter()
        .filter(|ring| !ring.hole)
        .nth(1)
        .is_some();
    shell.body.ops = ops;
    Ok(())
}

/// Slab + wall-band stock for a legacy shell, grouped into prepared
/// regions so multi-outline housings lower to one `Extrude` per region.
/// Preserves `CaseKind::Lid` wall-below-roof orientation and CNC `cavity_corner_radius`.
fn stock_extrusions(
    shell: &CaseIR,
    slab_z_min: f64,
    slab_z_max: f64,
    wall_z_min: f64,
    wall_z_max: f64,
) -> Result<Vec<BodyOp>, String> {
    let template = plate_case_ir(
        shell.revision,
        format!("{}-stock", shell.body.id),
        format!("{} stock", shell.body.id),
        shell.body.board_id.clone(),
        Some(slab_z_min),
        slab_z_max - slab_z_min,
        shell.contours.clone(),
    );
    let prepared = prepare(&CaseAssemblyIR {
        revision: shell.revision,
        bodies: vec![template],
    })?;
    let mut ops = Vec::new();
    for (i, region) in prepared
        .bodies
        .into_iter()
        .flat_map(|body| body.regions)
        .enumerate()
    {
        ops.push(BodyOp::Extrude {
            id: format!("sculpt:slab:{i}"),
            outer: ExactRing::from_polygon(&region.outer),
            holes: region
                .holes
                .iter()
                .map(|hole| ExactRing::from_polygon(hole))
                .collect(),
            z_min: slab_z_min,
            z_max: slab_z_max,
            semantic: None,
        });
        if wall_z_max > wall_z_min {
            let wall = shell.body.wall_thickness.unwrap_or(0.0);
            if !wall.is_finite() || wall <= 0.0 {
                return Err(format!(
                    "Case body '{}' has no wall thickness for its sculpted wall band.",
                    shell.body.id
                ));
            }
            let raw_inner = offset_polygon(&region.outer, -wall, &shell.body.id)?;
            let inner_polys = if let Some(radius) = shell.body.cavity_corner_radius {
                crate::case::fillet_profile(&region.outer, &raw_inner, &region.outer, radius, false)
                    .map(|(_, holes)| holes)
                    .unwrap_or(raw_inner)
            } else {
                raw_inner
            };
            let mut inner: Vec<ExactRing> = inner_polys
                .iter()
                .map(|ring| ExactRing::from_polygon(ring))
                .collect();
            inner.extend(
                region
                    .holes
                    .iter()
                    .map(|hole| ExactRing::from_polygon(hole)),
            );
            ops.push(BodyOp::Extrude {
                id: format!("sculpt:wall:{i}"),
                outer: ExactRing::from_polygon(&region.outer),
                holes: inner,
                z_min: wall_z_min,
                z_max: wall_z_max,
                semantic: None,
            });
        }
    }
    Ok(ops)
}
