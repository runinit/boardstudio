use crate::companion_placement::companion_placement_projection;
use crate::component_inspector::layout_component_edits::{self as edits, ComponentPositionAxis};
use crate::component_inspector::mirrored_half_projection;
use crate::inspector::{self, LayoutComponentInspectorAction};
use crate::objects::{self, ComponentInspectorDrafts};
use crate::runtime::Runtime;
use crate::selection::{self, SelectionAdapter};
use boardstudio_application::ReadModel;
use boardstudio_model::model::{CompanionPlacementTarget, PartAnchorValueChange};
use boardstudio_web_ui_model::{ScopedOwner, Workspace, state::CompactPanelState};
use boardstudio_web_ui_shared::panels::{PanelSide, select_panel};
use dioxus::prelude::*;
use std::rc::Rc;

pub fn layout_component_inspector_owner_key(
    model: &ReadModel,
    workspace: Workspace,
    selected: Option<&objects::ScopedTreeContext>,
) -> Option<inspector::LayoutComponentInspectorOwnerKey> {
    if workspace != Workspace::Layout {
        return None;
    }
    let selected = selected?;
    let objects::TreeContext::Component {
        part_id: Some(part_id),
        matrix_id,
        assembly_id,
        ..
    } = &selected.context
    else {
        return None;
    };
    let snapshot = model.accepted.as_ref()?;
    if matrix_id.is_some()
        && assembly_id.is_some()
        && mirrored_half_projection(&snapshot.document, part_id).is_none()
    {
        return None;
    }
    Some(inspector::LayoutComponentInspectorOwnerKey {
        scope: Some(selected.scope.clone()),
        workspace,
        part_id: Some(part_id.clone()),
        selected_part_ids: model.selected_part_ids.clone(),
    })
}

fn layout_component_inspector_owner_is_current(
    runtime: &Runtime,
    model: &ReadModel,
    workspace: Signal<Workspace>,
    adapter: &SelectionAdapter,
    lifetime: &inspector::LayoutComponentInspectorLifetime,
    owner: &inspector::LayoutComponentInspectorOwner,
) -> bool {
    if owner.context_generation != lifetime.current_generation() {
        return false;
    }
    let scoped = ScopedOwner::new(owner.scope.clone(), owner.snapshot_token, owner.revision)
        .with_workspace(Workspace::Layout);
    if !scoped.matches_model(model, runtime.scope().as_ref(), Some(workspace())) {
        return false;
    }
    let selected = adapter.selected_context.read();
    let Some(selected) = selected.as_ref() else {
        return false;
    };
    selected.scope == owner.scope
        && matches!(&selected.context, objects::TreeContext::Component { part_id: Some(pid), .. } if pid == &owner.part_id)
        && selection::context_is_current(model, &owner.scope, &selected.context)
        && model.selected_part_ids == owner.selected_part_ids
        && model.selected_part_ids.first() == Some(&owner.part_id)
}

pub fn companion_placement_owner_is_current(
    runtime: &Runtime,
    workspace: Signal<Workspace>,
    adapter: &SelectionAdapter,
    owner: &inspector::CompanionPlacementOwner,
    pair_id: &str,
    submitted_targets: &[CompanionPlacementTarget],
) -> bool {
    let model = runtime.model();
    let scoped = ScopedOwner::new(
        owner.context.scope.clone(),
        owner.snapshot_token,
        owner.revision,
    )
    .with_workspace(Workspace::Layout);
    if !scoped.matches_model(&model, runtime.scope().as_ref(), Some(workspace())) {
        return false;
    }
    let Some(selected) = adapter.selected_context.read().clone() else {
        return false;
    };
    if selected != owner.context
        || model.selected_part_ids != owner.selected_part_ids
        || !selection::context_is_current(&model, &owner.context.scope, &owner.context.context)
    {
        return false;
    }
    let Some(proj) =
        companion_placement_projection(&model, Some(&selected), owner.context_generation)
    else {
        return false;
    };
    if proj.pair_id != pair_id {
        return false;
    }
    let mut expected = proj.targets;
    if submitted_targets
        .iter()
        .any(|t| matches!(t, CompanionPlacementTarget::Pair))
    {
        expected.push(CompanionPlacementTarget::Pair);
    }
    sort_companion_targets(&mut expected);
    let mut submitted = submitted_targets.to_vec();
    sort_companion_targets(&mut submitted);
    expected == submitted
}

pub fn sort_companion_targets(targets: &mut Vec<CompanionPlacementTarget>) {
    targets.sort_unstable_by_key(|t| serde_json::to_string(t).unwrap_or_default());
    targets.dedup();
}

pub fn dispatch_companion_placement_action(
    runtime: &Rc<Runtime>,
    workspace: Signal<Workspace>,
    adapter: &SelectionAdapter,
    mut companion_placement_error: Signal<Option<String>>,
    action: inspector::CompanionPlacementAction,
) {
    if !companion_placement_owner_is_current(
        runtime,
        workspace,
        adapter,
        &action.owner,
        &action.pair_id,
        &action.targets,
    ) {
        companion_placement_error.set(Some(
            "The selection changed before this edit ran; placement was not changed.".into(),
        ));
        return;
    }
    let result = runtime.commit(
        "layout-companion-placement",
        edits::companion_placement_resolver(
            action.pair_id,
            action.targets,
            action.mode,
            action.tweak,
        ),
    );
    companion_placement_error.set(result.err());
}

pub fn dispatch_layout_component_inspector_action(
    runtime: &Rc<Runtime>,
    adapter: &SelectionAdapter,
    lifetime: &inspector::LayoutComponentInspectorLifetime,
    (mut workspace, panels): (Signal<Workspace>, CompactPanelState),
    drafts: ComponentInspectorDrafts,
    action: LayoutComponentInspectorAction,
) {
    use LayoutComponentInspectorAction as A;
    let action_owner = action.owner();
    let current = runtime.model();
    if !layout_component_inspector_owner_is_current(
        runtime,
        &current,
        workspace,
        adapter,
        lifetime,
        action_owner,
    ) {
        return;
    }
    let Some(snapshot) = current.accepted.as_ref() else {
        return;
    };
    let Some(board) = snapshot
        .document
        .boards
        .iter()
        .find(|b| b.id == action_owner.scope.board_id)
    else {
        return;
    };
    if action_owner.selected_part_ids.iter().any(|id| {
        !board.part_ids.contains(id) || !snapshot.document.parts.iter().any(|p| p.id == *id)
    }) {
        return;
    }
    let mut view = None;
    let (label, resolver) = match action {
        A::SetPosition {
            owner, axis, value, ..
        } if value.is_finite() => {
            let (label, draft, failure) = match axis {
                ComponentPositionAxis::X => ("layout-inspector-x", drafts.x, drafts.x_failure),
                ComponentPositionAxis::Y => ("layout-inspector-y", drafts.y, drafts.y_failure),
            };
            view = Some((draft, failure));
            (
                label,
                edits::position_resolver(
                    owner.part_id,
                    owner.selected_part_ids,
                    owner.scope.board_id,
                    axis,
                    value,
                ),
            )
        }
        A::AssignLayout { owner, layout_id } => {
            let known = layout_id.as_ref().is_none_or(|lid| {
                snapshot
                    .document
                    .layouts
                    .iter()
                    .any(|l| l.id == *lid && l.board_id == board.id)
            });
            let cur = snapshot
                .document
                .layouts
                .iter()
                .find(|l| l.board_id == board.id && l.part_ids.contains(&owner.part_id));
            if !known || cur.map(|l| l.id.as_str()) == layout_id.as_deref() {
                return;
            }
            (
                "layout-inspector-layout",
                edits::assign_layout_resolver(owner.part_id, owner.scope.board_id, layout_id),
            )
        }
        A::SetOutline { owner, outline, .. } => {
            view = Some((drafts.margin, drafts.margin_failure));
            (
                "layout-inspector-outline",
                edits::outline_resolver(owner.part_id, outline),
            )
        }
        A::SetConstraint {
            owner,
            source_part_id,
            values,
        } if source_part_id != owner.part_id && board.part_ids.contains(&source_part_id) => (
            "layout-inspector-constraint",
            edits::constraint_resolver(
                owner.part_id,
                owner.scope.board_id,
                source_part_id,
                values,
                runtime.operation().0,
            ),
        ),
        A::ConvertOffsetAxes {
            owner,
            constraint_id,
            to,
        } => (
            "layout-inspector-constraint",
            edits::offset_axes_resolver(owner.part_id, constraint_id, to),
        ),
        A::RemoveConstraint {
            owner,
            constraint_id,
        } => (
            "layout-inspector-remove-constraint",
            edits::remove_constraint_resolver(owner.part_id, constraint_id),
        ),
        A::NavigateElectrical { .. } => {
            workspace.set(Workspace::Pcb);
            select_panel(panels, Some(PanelSide::Inspector));
            return;
        }
        A::SetMirroredHalfState {
            pair_id,
            mirror_id,
            state,
            ..
        } => (
            "layout-mirrored-half-state",
            edits::mirrored_half_state_resolver(pair_id, mirror_id, state),
        ),
        A::SetPartAnchorValue { owner, change } if part_anchor_value_finite(&change) => (
            "layout-part-anchor-value",
            edits::part_anchor_value_resolver(owner.part_id, change),
        ),
        A::SetPartAnchorFollow { owner, follow } => (
            "layout-part-anchor-follow",
            edits::part_anchor_follow_resolver(owner.part_id, follow),
        ),
        A::SetPartAnchor {
            owner,
            matrix_id,
            row,
            column,
            follow,
        } => (
            "layout-part-anchor-pick",
            edits::part_anchor_pick_resolver(owner.part_id, matrix_id, row, column, follow),
        ),
        A::DetachPartAnchor { owner } => (
            "layout-part-anchor-detach",
            edits::part_anchor_detach_resolver(owner.part_id),
        ),
        _ => return,
    };
    let result = runtime.commit(label, resolver);
    let mut error = drafts.error;
    if let Some((mut draft, mut failure)) = view {
        // Clearing the owner-tagged entry falls back to the freshly
        // committed accepted value with zero render-time writes.
        draft.set(None);
        failure.set(result.err());
        error.set(None);
    } else {
        error.set(result.err());
    }
}

pub fn part_anchor_value_finite(change: &PartAnchorValueChange) -> bool {
    use PartAnchorValueChange as C;
    match change {
        C::Spread(v) | C::Stagger(v) | C::Splay(v) | C::Rotation(v) => v.is_finite(),
        C::Offset(o) => o.x.is_finite() && o.y.is_finite(),
    }
}
