use super::super::TreeContext;
use super::types::{
    GLYPH_ANCHOR, GLYPH_ARROWS, GLYPH_BEND, GLYPH_FOUR, GLYPH_ROTATE, GLYPH_SPLAY,
    LayoutTransformTool as T, RailTarget, Token, context_column, focus_pt, part_courtyard_top,
};
use crate::canvas_interaction::{RailBodyDrag, RailDragKind};
use crate::matrix_transform_operation::{
    MatrixDragAnchor, PlacementParameter as PP, SceneBasis, column_angle, matrix_drag_anchor_pose,
    matrix_drag_transport,
};
use boardstudio_application::AcceptedSnapshot;
use boardstudio_core_kernel::matrix::layout::evaluated_part_pose;
use boardstudio_model::model::{Matrix, MatrixScene, MatrixSplayAffect, Vec2};
use boardstudio_web_layout_core::rail_gesture::{
    PartAxis, RailGesture, RailNudge, anchor_key_base_rotation, format_placement_value,
    part_edit_guard, placement_current,
};
use dioxus::prelude::*;

pub(in crate::objects) fn glyph(tool: T, quick: bool, deg: f64, stroke: &str) -> Element {
    let s = format!(
        "fill:none;stroke:{stroke};stroke-width:1.5px;stroke-linecap:round;stroke-linejoin:round;vector-effect:non-scaling-stroke"
    );
    match (tool, quick) {
        (T::Stagger | T::Offset, false) | (T::Spread, _) => {
            rsx! { g { transform: "rotate({deg})", path { d: "{GLYPH_ARROWS}", style: "{s}" } } }
        }
        (T::Stagger | T::Offset, true) | (T::Shift | T::Move, _) => {
            rsx! { g { transform: "scale(1.5)", path { d: "{GLYPH_FOUR}", style: "{s}" } } }
        }
        (T::Bend, _) => rsx! { path { d: "{GLYPH_BEND}", style: "{s}" } },
        (T::Splay, _) => rsx! { path { d: "{GLYPH_SPLAY}", style: "{s}" } },
        (T::Rotate, _) => rsx! { path { d: "{GLYPH_ROTATE}", style: "{s}" } },
        (T::Anchor, _) => rsx! { path { d: "{GLYPH_ANCHOR}", style: "{s}" } },
        (T::Origin, _) => rsx! {},
    }
}

/// The anchor frame a matrix drag inverse-solves through; `Err` when the matrix is anchored to
/// a key that is not laid out, so the drag never solves through a stale frame.
pub(super) fn matrix_drag_anchor(
    acc: &AcceptedSnapshot,
    m: &Matrix,
) -> Result<Option<MatrixDragAnchor>, ()> {
    let Some(a) = m.anchor.as_ref() else {
        return Ok(None);
    };
    let key_pose = matrix_drag_anchor_pose(&acc.scene.matrix_scenes, a).ok_or(())?;
    let transport = matrix_drag_transport(&acc.document, &m.id);
    Ok(Some(MatrixDragAnchor {
        key_pose,
        follow: a.follow,
        transport,
    }))
}

pub(super) fn matrix_placement(
    tool: T,
    context: &TreeContext,
    ctrl: bool,
) -> Option<(PP, &'static str, bool, Option<bool>)> {
    let column = context_column(context).unwrap_or(0);
    let (row, key) = match context {
        TreeContext::Row { row, .. } => (Some(*row), None),
        TreeContext::Key { row, column, .. } => (None, Some((*row, *column))),
        _ => (None, None),
    };
    let (p, lbl) = match (tool, row, key) {
        (T::Stagger, ..) if ctrl => (PP::ColumnOffset { column }, "Drag to offset column"),
        (T::Stagger, ..) => (PP::Stagger { column }, "Drag to stagger"),
        // Column 0 follows the pitch, so it has no Spread step to drag.
        (T::Spread, None, _) if column == 0 => return None,
        (T::Spread, ..) => (PP::ColumnSpread { column }, "Drag to spread"),
        (T::Offset, Some(row), _) => (PP::RowOffset { row }, "Drag to offset row"),
        (T::Offset, None, _) => (PP::ColumnOffset { column }, "Drag to offset column"),
        (T::Shift, Some(row), _) => (PP::RowShift { row }, "Drag to shift row"),
        (T::Shift, None, Some((row, column))) => {
            (PP::KeyShift { row, column }, "Drag to shift key")
        }
        (T::Bend, Some(row), _) => (PP::RowBend { row }, "Drag to bend row"),
        (T::Bend, None, Some((row, column))) => (PP::KeyBend { row, column }, "Drag to bend key"),
        _ => return None,
    };
    let nudge = tool != T::Stagger || (!ctrl && row.is_none());
    let guide = match tool {
        T::Stagger | T::Offset => Some(true),
        T::Spread => Some(false),
        _ => None,
    };
    Some((p, lbl, nudge, guide))
}

pub(super) fn tool_seed(
    target: &RailTarget,
    tool: T,
    aff: &MatrixSplayAffect,
    accepted: &AcceptedSnapshot,
    pt: Vec2,
    ctrl: bool,
) -> Option<(RailDragKind, bool)> {
    if let RailTarget::Part { part_id, .. } = target {
        let doc = &accepted.document;
        let part = doc.parts.iter().find(|p| p.id == *part_id)?;
        if part_edit_guard(doc, part_id, part.anchor.is_some()).is_some() {
            return None;
        }
        let ev = evaluated_part_pose(doc, part);
        let (center, start_angle, start_rotation) =
            (ev.at, (pt.y - ev.at.y).atan2(pt.x - ev.at.x), ev.rotation);
        let axis = match tool {
            T::Move => PartAxis::Offset,
            T::Rotate => PartAxis::Rotation,
            T::Spread => PartAxis::Spread,
            T::Stagger => PartAxis::Stagger,
            _ => return None,
        };
        let part_id = part_id.clone();
        let kind = match (&part.anchor, axis) {
            (None, PartAxis::Offset) => RailDragKind::Body(RailBodyDrag {
                part_id,
                start_at: center,
                last_sample: None,
            }),
            (None, _) => RailDragKind::Gesture(RailGesture::PartRotate {
                part_id,
                center,
                start_angle,
                start_rotation,
            }),
            (Some(anc), axis) => {
                let (anchor, base_rotation) = (
                    anc.clone(),
                    anchor_key_base_rotation(doc, anc).unwrap_or(0.0),
                );
                RailDragKind::Gesture(RailGesture::PartValue {
                    part_id,
                    axis,
                    anchor,
                    base_rotation,
                    center,
                    start_angle,
                })
            }
        };
        return Some((kind, false));
    }
    let RailTarget::Matrix {
        matrix: mat,
        projection: proj,
        context,
    } = target
    else {
        return None;
    };
    let (matrix, column) = ((**mat).clone(), context_column(context).unwrap_or(0));
    let g = if let Some((parameter, ..)) = matrix_placement(tool, context, ctrl) {
        RailGesture::Placement {
            matrix,
            parameter,
            basis: SceneBasis::for_parameter(proj, parameter)?,
        }
    } else if matches!(tool, T::Splay | T::Origin) {
        let b = proj.columns.iter().find(|c| c.column == column)?;
        let (origin, column_base, swing, affect) = (b.splay_origin, b.base, ctrl, aff.clone());
        let start_angle = (pt.y - origin.y).atan2(pt.x - origin.x);
        if tool == T::Origin {
            RailGesture::Origin {
                matrix,
                column,
                swing,
                column_base,
                start_origin: origin,
            }
        } else {
            RailGesture::Splay {
                matrix,
                column,
                origin,
                start_angle,
                swing,
                affect,
                column_base,
            }
        }
    } else if matches!(tool, T::Move | T::Rotate) {
        let (anchor, center) = (
            matrix_drag_anchor(accepted, &matrix).ok()?,
            focus_pt(&matrix, proj),
        );
        let start_angle = (pt.y - center.y).atan2(pt.x - center.x);
        if tool == T::Rotate {
            RailGesture::MatrixRotate {
                matrix,
                anchor,
                center,
                start_angle,
            }
        } else {
            RailGesture::MatrixMove { matrix, anchor }
        }
    } else {
        return None;
    };
    Some((RailDragKind::Gesture(g), true))
}

pub(super) fn matrix_tokens(
    tools: &[T],
    m: &Matrix,
    proj: &MatrixScene,
    ctx: &TreeContext,
    aff: &MatrixSplayAffect,
    ctrl: bool,
) -> Vec<Token> {
    let basis = proj
        .columns
        .iter()
        .find(|b| b.column == context_column(ctx).unwrap_or(0));
    let axis = basis.map_or(Vec2 { x: 0.0, y: 1.0 }, |b| b.stagger_axis);
    let deg = (-axis.y).atan2(axis.x).to_degrees();
    let mut out = Vec::new();
    for &tool in tools {
        // Column 0 follows the pitch, so it has no Spread step.
        let mut dis = false;
        let (lbl, val) = if let Some((p, l, _, _)) = matrix_placement(tool, ctx, ctrl) {
            (l, format_placement_value(placement_current(m, p)))
        } else if let (T::Splay, Some(b)) = (tool, basis) {
            let ang = column_angle(b.splay_angle, b.rotation, aff);
            ("Drag to splay", format!("{ang:.0}°"))
        } else if tool == T::Move {
            (
                "Drag to move matrix",
                format!("X {:.2} mm, Y {:.2} mm", m.origin.x, m.origin.y),
            )
        } else if tool == T::Rotate {
            dis = m.anchor.as_ref().is_some_and(|a| !a.follow.rotation);
            (
                "Drag to rotate matrix",
                format!("{:.2} degrees", m.rotation.unwrap_or(0.0)),
            )
        } else {
            continue;
        };
        out.push(Token(tool, lbl, val, deg, dis));
    }
    out
}

pub(super) fn part_tokens(
    tools: &[T],
    part_id: &str,
    accepted: &AcceptedSnapshot,
) -> (Vec<Token>, Vec2, f64) {
    let doc = &accepted.document;
    let Some(part) = doc.parts.iter().find(|p| p.id == part_id) else {
        return (Vec::new(), Vec2::default(), 0.0);
    };
    let ev = evaluated_part_pose(doc, part);
    let base = part
        .anchor
        .as_ref()
        .and_then(|a| anchor_key_base_rotation(doc, a))
        .unwrap_or(0.0);
    let (sin, cos) = base.to_radians().sin_cos();
    let (sp, st, off, rot) = part
        .anchor
        .as_ref()
        .map_or((0.0, 0.0, Vec2::default(), ev.rotation), |a| {
            (a.spread, a.stagger, a.offset, a.rotation)
        });
    let pos = if part.anchor.is_some() { off } else { ev.at };
    let (d_sp, d_st) = ((-sin).atan2(cos).to_degrees(), cos.atan2(-sin).to_degrees());
    let mut out = Vec::new();
    for &tool in tools {
        let (l, v, d) = match tool {
            T::Move => (
                "Drag to move part",
                format!("X {:.2}, Y {:.2} mm", pos.x, pos.y),
                0.0,
            ),
            T::Rotate => ("Drag to rotate part", format!("{rot:.1}°"), 0.0),
            T::Spread => ("Drag to spread", format!("{sp:.2} mm"), d_sp),
            T::Stagger => ("Drag to stagger", format!("{st:.2} mm"), d_st),
            _ => continue,
        };
        out.push(Token(tool, l, v, d, false));
    }
    (out, ev.at, part_courtyard_top(doc, &part.definition_id))
}

pub(super) fn resolve_nudge(
    acc: &AcceptedSnapshot,
    m: &Matrix,
    n: &RailNudge,
) -> Result<RailNudge, ()> {
    match n {
        RailNudge::MatrixMove { .. } => {
            matrix_drag_anchor(acc, m).map(|anchor| RailNudge::MatrixMove { anchor })
        }
        other => Ok(other.clone()),
    }
}

#[cfg(test)]
mod key_shift_tests {
    use super::super::types::LayoutTransformTool as T;
    use super::matrix_placement;
    use crate::layout_rail_tool::transform_tools;
    use crate::matrix_transform_operation::{
        PlacementParameter as PP, PlacementValue, SceneBasis, gesture_value,
    };
    use crate::objects::TreeContext;
    use boardstudio_model::model::Vec2;

    #[test]
    fn key_selection_front_handle_shifts_in_2d() {
        let key = TreeContext::Key {
            matrix_id: "m".into(),
            row: 1,
            column: 2,
        };
        let tools = transform_tools(&key, None, true, None);
        assert_eq!(tools, vec![T::Shift, T::Bend]);
        let (parameter, _, _, _) =
            matrix_placement(T::Shift, &key, false).expect("Shift maps Key to a placement");
        assert_eq!(parameter, PP::KeyShift { row: 1, column: 2 });
        let basis = SceneBasis {
            stagger_axis: Vec2 { x: 0.0, y: 1.0 },
            axis_x: Vec2 { x: 1.0, y: 0.0 },
            axis_y: Vec2 { x: 0.0, y: 1.0 },
            shift_axis_x: Vec2 { x: 1.0, y: 0.0 },
            shift_axis_y: Vec2 { x: 0.0, y: 1.0 },
            spread_axis: None,
        };
        let moved = gesture_value(
            &basis,
            parameter,
            PlacementValue::Shift(Vec2 { x: 0.0, y: 0.0 }),
            Vec2 { x: 2.0, y: 3.0 },
            None,
        );
        assert_eq!(
            moved,
            PlacementValue::Shift(Vec2 { x: 2.0, y: 3.0 }),
            "Key Shift drags both axes (XY canvas move)"
        );
    }
}
