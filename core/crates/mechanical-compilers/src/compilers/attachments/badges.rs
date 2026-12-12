use super::{FrameGeometry, body_index_by_role, finite_offset, positive_finite, wall_frame};
use crate::compilers::shared::{CompileContext, CompiledEnclosure, push_issue};
use crate::geometry2d::{add, centered_rect};
use crate::mechanical::datums::body_z_span;
use crate::mechanical::types::push_subtract_prism;
use crate::model::{
    AttachmentSide, BadgeSpec, BodyRole, Contour, ExactRing, FeatureSemantic, Pose3, Severity,
    Vec2, Vec3,
};
use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;

pub(super) fn compile_badges(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
) {
    for spec in &ctx.config.attachments.badges {
        if ![spec.width, spec.height, spec.thickness]
            .iter()
            .all(|v| positive_finite(*v))
            || !finite_offset(spec.offset)
        {
            super::warn_invalid_spec(out, "badge-invalid", "Badge", &spec.id);
            continue;
        }
        let body_id = format!("badge:{}", spec.id);
        match spec.side {
            AttachmentSide::Top | AttachmentSide::Bottom => {
                compile_flat_badge(ctx, out, frame, spec, &body_id);
            }
            side => compile_wall_badge(ctx, out, frame, spec, &body_id, side),
        }
    }
}

/// Badges recessed into the top or bottom exterior face in world XY.
fn compile_flat_badge(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
    spec: &BadgeSpec,
    body_id: &str,
) {
    let center = add(frame.centroid, spec.offset);
    let host_role = if spec.side == AttachmentSide::Top {
        BodyRole::TopCase
    } else {
        BodyRole::BottomCase
    };
    // Recess the badge so its outer face sits flush with the host exterior
    // face: just under the top face for top badges, flush with the bottom
    // face for bottom badges (like an exposed weight). Without a host (a top
    // badge on a single-shell case) the badge sits proud of the enclosure
    // top instead of hiding inside the plate.
    let host = body_index_by_role(&out.bodies, host_role)
        .filter(|index| body_z_span(&out.bodies[*index]).is_some());
    let z = match host
        .and_then(|index| body_z_span(&out.bodies[index]).map(|(lo, top)| (index, lo, top)))
    {
        Some((_, lo, _)) if spec.side == AttachmentSide::Bottom => lo,
        Some((_, _, top)) => top - spec.thickness,
        None => ctx.datums.enclosure_top_for_config(ctx.config),
    };
    if host.is_none() {
        push_issue(
            out,
            "badge-no-host",
            Severity::Warning,
            &format!(
                "Badge {} has no host body; it sits on the enclosure surface without a pocket.",
                spec.id
            ),
            vec![body_id.to_owned()],
        );
    }
    let points: Vec<Vec2> = centered_rect(Vec2 {
        x: spec.width,
        y: spec.height,
    })
    .into_iter()
    .map(|p| add(center, p))
    .collect();
    let body = match ShellBuilder::flat_plate(
        ctx.document.revision,
        body_id.to_owned(),
        spec.name.clone(),
        ctx.config.board_id.clone(),
        BodyRole::Badge,
        z,
        spec.thickness,
        vec![Contour {
            points: points.clone(),
            hole: false,
        }],
    ) {
        Ok(shell) => shell.build(),
        Err(error) => {
            push_issue(
                out,
                "badge-geometry",
                Severity::Warning,
                &format!(
                    "Badge {} has invalid geometry ({error}); it was skipped.",
                    spec.id
                ),
                vec![body_id.to_owned()],
            );
            return;
        }
    };
    out.bodies.push(body);
    if let Some(host) = host {
        // `FeatureSemantic` has no badge-pocket variant (contracts are owned by
        // another lane), so the recess reuses the generic milled-relief tag.
        push_subtract_prism(
            &mut out.bodies[host].body,
            &format!("badge:{}", spec.id),
            ExactRing::from_polygon(&points),
            z,
            z + spec.thickness,
            Some(FeatureSemantic::ReliefSlot),
        );
    }
}

/// Badges mounted flush against a vertical outer wall in a local frame.
///
/// The local rect is centered on the wall-face anchor with local `+Z` along the
/// outward wall normal, so the badge occupies `[face - thickness, face]`.
fn compile_wall_badge(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
    spec: &BadgeSpec,
    body_id: &str,
    side: AttachmentSide,
) {
    let enclosure_top = ctx.datums.enclosure_top_for_config(ctx.config);
    let Some(wall) = wall_frame(side, frame, ctx.datums.bottom_z, enclosure_top) else {
        return;
    };
    let face = Vec3 {
        x: wall.center.x + wall.x_axis.x.abs() * spec.offset.x,
        y: wall.center.y + wall.x_axis.y.abs() * spec.offset.x,
        z: wall.center.z + spec.offset.y,
    };
    let pose = Pose3 {
        origin: Vec3 {
            x: face.x - wall.z_axis.x * spec.thickness,
            y: face.y - wall.z_axis.y * spec.thickness,
            z: face.z - wall.z_axis.z * spec.thickness,
        },
        x_axis: wall.x_axis,
        y_axis: wall.y_axis,
        z_axis: wall.z_axis,
    };
    if pose.validate().is_err() {
        push_issue(
            out,
            "badge-pose",
            Severity::Warning,
            &format!(
                "Badge {} has a degenerate wall placement; it was skipped.",
                spec.id
            ),
            vec![body_id.to_owned()],
        );
        return;
    }
    // CAD builds posed bodies in local space (`z` is the local base) and then
    // applies the pose, so the rect stays centered on the local origin.
    let body = match ShellBuilder::flat_plate(
        ctx.document.revision,
        body_id.to_owned(),
        spec.name.clone(),
        ctx.config.board_id.clone(),
        BodyRole::Badge,
        0.0,
        spec.thickness,
        vec![Contour {
            points: centered_rect(Vec2 {
                x: spec.width,
                y: spec.height,
            })
            .to_vec(),
            hole: false,
        }],
    ) {
        Ok(shell) => shell.with_pose(pose).build(),
        Err(error) => {
            push_issue(
                out,
                "badge-geometry",
                Severity::Warning,
                &format!(
                    "Badge {} has invalid geometry ({error}); it was skipped.",
                    spec.id
                ),
                vec![body_id.to_owned()],
            );
            return;
        }
    };
    out.bodies.push(body);
}
