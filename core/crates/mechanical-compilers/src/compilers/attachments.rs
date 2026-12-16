//! Modular attachment compiler (underside weights, badges, daughterboard bays,
//! interchangeable port inserts, and local-frame side panels).
//!
//! Runs after Stage 2 architecture compilation: architecture bodies already exist
//! in `out.bodies`, so attachments resolve pockets, joints, and port corridors
//! against the real enclosure. Daughterboard USB-C corridors feed Stage 3 via
//! `out.extra_ports`; port-insert shells stay empty until Stage 3 settles them.
use super::shared::{CompileContext, CompiledEnclosure, push_issue};
use crate::geometry2d::contour_bounds;
use crate::model::{AttachmentSide, BodyRole, CaseIR, Contour, Pose3, Severity, Vec2, Vec3};

mod badges;
mod daughterboard;
mod port_inserts;
mod side_panels;
mod weights;

use badges::compile_badges;
use daughterboard::compile_daughterboard;
use port_inserts::compile_port_inserts;
use side_panels::compile_side_panels;
use weights::compile_weights;

const FASTENER_HOLE_DIAMETER: f64 = 2.2;
const FASTENER_CORNERS: [(f64, f64); 4] = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];

pub fn compile_attachments(ctx: &CompileContext<'_>, out: &mut CompiledEnclosure) {
    if ctx.config.attachments.is_empty() || out.generation_blocked {
        return;
    }
    // Derive the enclosure envelope from the actual built outer shell contours
    // (respecting wide TwoPiece bezels and CNC corner relief), falling back to
    // `ctx.frame_contours` when no outer shell exists yet (H5).
    let shell_contours = body_index_by_role(&out.bodies, BodyRole::BottomCase)
        .or_else(|| body_index_by_role(&out.bodies, BodyRole::TopCase))
        .map(|index| out.bodies[index].contours.as_slice())
        .filter(|contours| !contours.is_empty())
        .unwrap_or(ctx.frame_contours);
    let Some(frame) = FrameGeometry::of(shell_contours) else {
        push_issue(
            out,
            "attachments-no-outline",
            Severity::Warning,
            "Modular attachments were skipped: the enclosure has no usable outline.",
            vec![],
        );
        return;
    };
    compile_weights(ctx, out, &frame);
    compile_badges(ctx, out, &frame);
    // Daughterboard bays run before port inserts so an insert can reference the
    // freshly pushed USB-C corridor via `out.extra_ports`.
    compile_daughterboard(ctx, out, &frame);
    compile_port_inserts(ctx, out);
    compile_side_panels(ctx, out, &frame);
}

/// Enclosure XY bounding box and centroid derived from the frame contours.
struct FrameGeometry {
    lo: Vec2,
    hi: Vec2,
    centroid: Vec2,
}

impl FrameGeometry {
    fn of(contours: &[Contour]) -> Option<Self> {
        let outer: Vec<Contour> = contours
            .iter()
            .filter(|contour| !contour.hole && contour.points.len() >= 3)
            .cloned()
            .collect();
        if outer.is_empty() {
            return None;
        }
        let (lo, hi) = contour_bounds(&outer);
        if ![lo.x, lo.y, hi.x, hi.y].iter().all(|v| v.is_finite()) || hi.x <= lo.x || hi.y <= lo.y {
            return None;
        }
        Some(Self {
            lo,
            hi,
            centroid: Vec2 {
                x: (lo.x + hi.x) / 2.0,
                y: (lo.y + hi.y) / 2.0,
            },
        })
    }
}

fn warn_invalid_spec(out: &mut CompiledEnclosure, code: &str, label: &str, id: &str) {
    push_issue(
        out,
        code,
        Severity::Warning,
        &format!("{label} {id} has invalid dimensions; it was skipped."),
        vec![],
    );
}

fn positive_finite(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

fn valid_dimensions(dimensions: [f64; 3], offset: Vec2) -> bool {
    dimensions.into_iter().all(positive_finite) && offset.x.is_finite() && offset.y.is_finite()
}

// Invalid optional attachments warn and skip their dependent cuts and joints.
fn push_attachment(
    out: &mut CompiledEnclosure,
    body: Result<CaseIR, String>,
    pose: Option<Pose3>,
    code: &str,
    label: &str,
    id: &str,
    body_id: &str,
) -> bool {
    match body {
        Ok(mut shell) => {
            if let Some(pose) = pose {
                shell.body.pose = pose;
            }
            out.bodies.push(shell);
            true
        }
        Err(error) => {
            push_issue(
                out,
                code,
                Severity::Warning,
                &format!("{label} {id} has invalid geometry ({error}); it was skipped."),
                vec![body_id.into()],
            );
            false
        }
    }
}

fn body_index_by_role(bodies: &[CaseIR], role: BodyRole) -> Option<usize> {
    bodies.iter().position(|body| body.body.role == role)
}

struct WallFrame {
    length: f64,
    height: f64,
    corner: Vec3,
    center: Vec3,
    x_axis: Vec3,
    y_axis: Vec3,
    z_axis: Vec3,
}

/// Right-handed (`x × y = z`) local frame on a vertical enclosure wall with
/// `+Z` pointing outward and `+Y` pointing upward (`+Z` in world space).
fn wall_frame(
    side: AttachmentSide,
    frame: &FrameGeometry,
    bottom_z: f64,
    enclosure_top: f64,
) -> Option<WallFrame> {
    let height = enclosure_top - bottom_z;
    let wall_mid_z = (bottom_z + enclosure_top) / 2.0;
    let span_x = frame.hi.x - frame.lo.x;
    let span_y = frame.hi.y - frame.lo.y;
    let (length, corner, center, x_axis, z_axis) = match side {
        AttachmentSide::Rear => (
            span_x,
            (frame.hi.x, frame.hi.y),
            (frame.centroid.x, frame.hi.y),
            (-1.0, 0.0),
            (0.0, 1.0),
        ),
        AttachmentSide::Front => (
            span_x,
            (frame.lo.x, frame.lo.y),
            (frame.centroid.x, frame.lo.y),
            (1.0, 0.0),
            (0.0, -1.0),
        ),
        AttachmentSide::Right => (
            span_y,
            (frame.hi.x, frame.lo.y),
            (frame.hi.x, frame.centroid.y),
            (0.0, 1.0),
            (1.0, 0.0),
        ),
        AttachmentSide::Left => (
            span_y,
            (frame.lo.x, frame.hi.y),
            (frame.lo.x, frame.centroid.y),
            (0.0, -1.0),
            (-1.0, 0.0),
        ),
        AttachmentSide::Top | AttachmentSide::Bottom => return None,
    };
    let at_z = |(x, y), z| Vec3 { x, y, z };
    Some(WallFrame {
        length,
        height,
        corner: at_z(corner, bottom_z),
        center: at_z(center, wall_mid_z),
        x_axis: at_z(x_axis, 0.0),
        y_axis: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 1.0,
        },
        z_axis: at_z(z_axis, 0.0),
    })
}

#[cfg(test)]
use crate::mechanical::{joints::JointKind, ports::AutoPort, profiles::plate_case_ir};
#[cfg(test)]
use crate::model::*;

#[cfg(test)]
mod tests;
