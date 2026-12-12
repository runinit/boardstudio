use super::{FrameGeometry, positive_finite, wall_frame};
use crate::compilers::shared::{CompileContext, CompiledEnclosure, push_issue};
use crate::mechanical::profiles::plate_case_ir;
use crate::model::{AttachmentSide, BodyRole, Contour, Pose3, Severity, Vec2, Vec3};

pub(super) fn compile_side_panels(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
) {
    let enclosure_top = ctx.datums.enclosure_top_for_config(ctx.config);
    for spec in &ctx.config.attachments.side_panels {
        if spec.id.trim().is_empty()
            || !positive_finite(spec.thickness)
            || !spec.inset.is_finite()
            || spec.inset < 0.0
        {
            super::warn_invalid_spec(out, "side-panel-invalid", "Side panel", &spec.id);
            continue;
        }
        // Panels are built in body-local `[0..length] x [0..height]` space and
        // posed onto the housing side.
        let (length, height, origin, x_axis, y_axis, z_axis) =
            if let Some(wall) = wall_frame(spec.side, frame, ctx.datums.bottom_z, enclosure_top) {
                (
                    wall.length - 2.0 * spec.inset,
                    wall.height - 2.0 * spec.inset,
                    Vec3 {
                        x: wall.corner.x + wall.x_axis.x * spec.inset,
                        y: wall.corner.y + wall.x_axis.y * spec.inset,
                        z: wall.corner.z + spec.inset,
                    },
                    wall.x_axis,
                    wall.y_axis,
                    wall.z_axis,
                )
            } else {
                (
                    frame.hi.x - frame.lo.x - 2.0 * spec.inset,
                    frame.hi.y - frame.lo.y - 2.0 * spec.inset,
                    Vec3 {
                        x: frame.lo.x + spec.inset,
                        y: frame.lo.y + spec.inset,
                        z: if spec.side == AttachmentSide::Top {
                            enclosure_top
                        } else {
                            ctx.datums.bottom_z - spec.thickness
                        },
                    },
                    Vec3 {
                        x: 1.0,
                        y: 0.0,
                        z: 0.0,
                    },
                    Vec3 {
                        x: 0.0,
                        y: 1.0,
                        z: 0.0,
                    },
                    Vec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 1.0,
                    },
                )
            };
        if ![length, height].iter().all(|v| positive_finite(*v)) {
            push_issue(
                out,
                "side-panel-extent",
                Severity::Warning,
                &format!(
                    "Side panel {} does not fit the enclosure extent; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let pose = Pose3 {
            origin,
            x_axis,
            y_axis,
            z_axis,
        };
        if pose.validate().is_err() {
            push_issue(
                out,
                "side-panel-pose",
                Severity::Warning,
                &format!(
                    "Side panel {} has a degenerate placement; it was skipped.",
                    spec.id
                ),
                vec![],
            );
            continue;
        }
        let body_id = format!("side-panel:{}", spec.id);
        let mut body = plate_case_ir(
            ctx.document.revision,
            body_id.clone(),
            spec.name.clone(),
            ctx.config.board_id.clone(),
            Some(0.0),
            spec.thickness,
            vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: length, y: 0.0 },
                    Vec2 {
                        x: length,
                        y: height,
                    },
                    Vec2 { x: 0.0, y: height },
                ],
                hole: false,
            }],
        );
        body.body.role = Some(BodyRole::SidePanel);
        body.body.pose = pose;
        if let Err(message) =
            boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder::rebuild_flat_extrudes(
                &mut body,
                vec![Contour {
                    points: vec![
                        Vec2 { x: 0.0, y: 0.0 },
                        Vec2 { x: length, y: 0.0 },
                        Vec2 {
                            x: length,
                            y: height,
                        },
                        Vec2 { x: 0.0, y: height },
                    ],
                    hole: false,
                }],
            )
        {
            push_issue(
                out,
                "side-panel-shell",
                Severity::Error,
                &message,
                vec![body_id.clone()],
            );
        }
        out.bodies.push(body);
    }
}
