use super::{
    FASTENER_CORNERS, FASTENER_HOLE_DIAMETER, FrameGeometry, body_index_by_role, finite_offset,
    positive_finite,
};
use crate::compilers::shared::{CompileContext, CompiledEnclosure, push_issue};
use crate::geometry2d::{add, centered_rect, inside_outline};
use crate::mechanical::joints::{JointKind, JointSpec};
use crate::mechanical::types::push_subtract_prism;
use crate::model::{
    BodyRole, Contour, ExactRing, FeatureSemantic, Finding, MechanicalStackLayer, Scope, Severity,
    Vec2, Vec3,
};
use boardstudio_core_mechanical_base::mechanical::shell_builder::ShellBuilder;

const WEIGHT_FASTENER_INSET: f64 = 4.0;

pub(super) fn compile_weights(
    ctx: &CompileContext<'_>,
    out: &mut CompiledEnclosure,
    frame: &FrameGeometry,
) {
    let bottom = body_index_by_role(&out.bodies, BodyRole::BottomCase);
    for spec in &ctx.config.attachments.weights {
        if ![spec.width, spec.depth, spec.thickness]
            .iter()
            .all(|v| positive_finite(*v))
            || !finite_offset(spec.offset)
        {
            super::warn_invalid_spec(out, "weight-invalid", "Weight bay", &spec.id);
            continue;
        }
        let center = add(frame.centroid, spec.offset);
        let (cx, cy) = (center.x, center.y);
        // Preserve a minimum 0.8 mm structural roof/floor behind weight pockets so
        // exposed weights never punch a through-hole and recessed weights sit in
        // real bottom material rather than floating in empty cavity air (H2).
        let max_pocket_depth = (ctx.datums.bottom_thickness - 0.8).max(0.4);
        let pocket_depth = spec.thickness.min(max_pocket_depth);
        if spec.thickness > max_pocket_depth + 1e-6 {
            push_issue(
                out,
                "weight-thickness",
                Severity::Warning,
                &format!(
                    "Weight bay {} thickness ({:.2} mm) leaves less than 0.8 mm of bottom floor; pocket depth was clamped to {:.2} mm.",
                    spec.id, spec.thickness, pocket_depth
                ),
                vec![format!("weight:{}", spec.id)],
            );
        }
        let z = if spec.exposed {
            ctx.datums.bottom_z
        } else {
            ctx.datums.floor_z - pocket_depth
        };
        let body_id = format!("weight:{}", spec.id);
        let points: Vec<Vec2> = centered_rect(Vec2 {
            x: spec.width,
            y: spec.depth,
        })
        .into_iter()
        .map(|p| add(center, p))
        .collect();
        let body = match ShellBuilder::flat_plate(
            ctx.document.revision,
            body_id.clone(),
            spec.name.clone(),
            ctx.config.board_id.clone(),
            BodyRole::Weight,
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
                    "weight-geometry",
                    Severity::Warning,
                    &format!(
                        "Weight bay {} has invalid geometry ({error}); it was skipped.",
                        spec.id
                    ),
                    vec![body_id.clone()],
                );
                continue;
            }
        };
        out.bodies.push(body);
        out.stack.push(MechanicalStackLayer {
            id: body_id.clone(),
            z,
            thickness: spec.thickness,
        });
        if let Some(bottom) = bottom {
            if !points
                .iter()
                .all(|point| inside_outline(*point, &out.bodies[bottom].contours))
            {
                push_issue(
                    out,
                    "weight-footprint",
                    Severity::Warning,
                    &format!("Weight bay {} exceeds the bottom footprint.", spec.id),
                    vec![body_id.clone()],
                );
            }
            // A horizontal pocket for an exposed weight would be buried by the
            // typing-wedge clip, so skip it: the sculpting pass seats the
            // weight flush on the sloped underside surface instead.
            if spec.exposed && ctx.has_underside_tilt() {
                out.diagnostics.push(Finding {
                    id: "mechanical:typing-wedge-exposed-weight".into(),
                    severity: Severity::Warning,
                    scope: Scope::Case,
                    message: "Skipped the horizontal exposed-weight pocket under the typing wedge; the weight is seated flush on the sloped underside surface."
                        .into(),
                    target_ids: vec![out.bodies[bottom].body.id.clone()],
                });
            } else {
                push_subtract_prism(
                    &mut out.bodies[bottom].body,
                    &format!("weight-pocket:{}", spec.id),
                    ExactRing::from_polygon(&points),
                    z,
                    z + pocket_depth,
                    Some(FeatureSemantic::WeightPocket),
                );
            }
        }
        let receiver = bottom
            .map(|index| out.bodies[index].body.id.clone())
            .unwrap_or_default();
        // Fastener seats anchor in the remaining structural roof/floor behind the pocket:
        // upward from the pocket roof into `floor_z` for exposed weights, downward from
        // the pocket floor into `bottom_z` for recessed weights.
        let (axis_z, z_from, z_to) = if spec.exposed {
            (1.0, z + pocket_depth, ctx.datums.floor_z)
        } else {
            (-1.0, z, ctx.datums.bottom_z)
        };
        let remaining_stock = (z_to - z_from).abs();
        if !spec.exposed && remaining_stock <= 1.50 + 1e-6 {
            push_issue(
                out,
                "weight-fastener-adhesive",
                Severity::Warning,
                &format!(
                    "Remaining bottom floor ({remaining_stock:.2} mm) under recessed weight '{}' cannot host a blind receiver with 1.50 mm roof; omit bottom screws and retain with adhesive or thicken the floor.",
                    spec.id
                ),
                vec![body_id],
            );
            continue;
        }
        let inset_x = WEIGHT_FASTENER_INSET.min(spec.width / 4.0);
        let inset_y = WEIGHT_FASTENER_INSET.min(spec.depth / 4.0);
        for (corner, (sx, sy)) in FASTENER_CORNERS.into_iter().enumerate() {
            let at = Vec2 {
                x: cx + sx * (spec.width / 2.0 - inset_x),
                y: cy + sy * (spec.depth / 2.0 - inset_y),
            };
            // Fasteners outside the bottom shell would fail `case::prepare`,
            // so an oversized weight keeps its warning but drops those joints.
            if let Some(bottom) = bottom
                && !inside_outline(at, &out.bodies[bottom].contours)
            {
                continue;
            }
            out.joints.push(JointSpec {
                id: format!("weight-fastener:{}:{corner}", spec.id),
                kind: JointKind::WeightFastener,
                at,
                axis: Vec3 {
                    x: 0.0,
                    y: 0.0,
                    z: axis_z,
                },
                z_from,
                z_to,
                hole_diameter: FASTENER_HOLE_DIAMETER,
                boss_diameter: None,
                receiver_body_id: receiver.clone(),
                pass_through_body_ids: vec![body_id.clone()],
                needs_pcb_hole: false,
                pcb_keepout_diameter: None,
                hardware: None,
            });
        }
    }
}
