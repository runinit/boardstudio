use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_web_ui_model::ScopedOwner;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::scope_transition::ScopeTransition;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerContext {
    ProjectGuide,
    CaseInspector,
}

/// Accepted-owner identity for physical assembly setup, backed by
/// [`ScopedOwner`]. The case/setup scope (session, `scope_epoch`, document, board
/// and optional instance) plus snapshot token and revision live in `owner`;
/// `context` selects the guide vs. inspector admission path and
/// `scope_transition` carries the accepted board reassignment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicalSetupOwner {
    pub context: OwnerContext,
    pub owner: ScopedOwner,
    pub scope_transition: Option<ScopeTransition>,
}

impl PhysicalSetupOwner {
    pub fn board_id(&self) -> &str {
        &self.owner.scope.board_id
    }

    pub fn instance_id(&self) -> Option<&str> {
        self.owner.scope.instance_id.as_deref()
    }

    /// Case-inspector setup context admission: the inspector context,
    /// the Case workspace, and a live scope on the same session, document
    /// and board (plus the same instance when `strict`).
    pub fn case_context_is_current(
        &self,
        workspace: Workspace,
        live_scope: Option<&Scope>,
        strict: bool,
    ) -> bool {
        self.context == OwnerContext::CaseInspector
            && workspace == Workspace::Case
            && live_scope.is_some_and(|scope| {
                scope.session_epoch == self.owner.scope.session_epoch
                    && scope.document_id == self.owner.scope.document_id
                    && scope.board_id == self.owner.scope.board_id
                    && (!strict || scope.instance_id == self.owner.scope.instance_id)
            })
    }
}

pub(super) fn expected_case_reassignment_owner(
    owner: &PhysicalSetupOwner,
    target_board_id: &str,
    accepted_token: SnapshotToken,
    current_scope_epoch: u64,
) -> Option<PhysicalSetupOwner> {
    if owner.context != OwnerContext::CaseInspector || target_board_id == owner.board_id() {
        return None;
    }
    let instance_id = owner.instance_id()?.to_owned();
    let previous_scope = owner.owner.scope.clone();
    let next_scope_epoch = previous_scope.scope_epoch.checked_add(1)?;
    if current_scope_epoch != next_scope_epoch {
        return None;
    }
    debug_assert_eq!(
        previous_scope.instance_id.as_deref(),
        Some(instance_id.as_str())
    );
    let next_scope = Scope {
        scope_epoch: next_scope_epoch,
        instance_id: None,
        ..previous_scope.clone()
    };
    let transition = ScopeTransition {
        previous_scope: Some(previous_scope),
        previous_token: Some(owner.owner.token),
        next_scope: Some(next_scope.clone()),
        next_token: Some(accepted_token),
    };
    Some(PhysicalSetupOwner {
        context: owner.context,
        // The reassigned owner keeps the pre-navigation snapshot token and
        // revision: it only bridges the accepted board reassignment before
        // the next render captures a fresh owner from the new snapshot.
        owner: ScopedOwner::new(next_scope, owner.owner.token, owner.owner.revision),
        scope_transition: Some(transition),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::SessionEpoch;

    fn owner() -> PhysicalSetupOwner {
        PhysicalSetupOwner {
            context: OwnerContext::CaseInspector,
            owner: ScopedOwner::new(
                Scope {
                    session_epoch: SessionEpoch(3),
                    scope_epoch: 12,
                    document_id: "project".into(),
                    board_id: "board-a".into(),
                    instance_id: Some("right-half".into()),
                },
                SnapshotToken(41),
                8,
            ),
            scope_transition: None,
        }
    }

    #[test]
    fn only_the_accepted_reassignment_scope_transition_admits_followup_navigation() {
        let owner = owner();
        let accepted_token = SnapshotToken(42);
        let normalized_owner =
            expected_case_reassignment_owner(&owner, "board-b", accepted_token, 13)
                .expect("one accepted scope normalization advances scope_epoch once");
        // The reassignment clears the instance while keeping session/document/board.
        assert_eq!(normalized_owner.instance_id(), None);
        assert_eq!(normalized_owner.board_id(), "board-a");
        assert_eq!(normalized_owner.owner.scope.scope_epoch, 13);
        let expected = normalized_owner
            .scope_transition
            .as_ref()
            .expect("reassignment identity carries its exact transition");

        assert!(expected.matches_current(Some(expected), Some(accepted_token)));

        let mut user_cleared = expected.clone();
        user_cleared.next_token = Some(owner.owner.token);
        assert!(!expected.matches_current(Some(&user_cleared), Some(accepted_token)));

        let mut user_navigated = expected.clone();
        user_navigated.next_scope = Some(Scope {
            instance_id: Some("left-half".into()),
            ..expected
                .next_scope
                .clone()
                .expect("same-board scope exists")
        });
        assert!(!expected.matches_current(Some(&user_navigated), Some(accepted_token)));
        let mut stale_epoch = expected.clone();
        stale_epoch.next_scope.as_mut().unwrap().scope_epoch = 12;
        assert!(!expected.matches_current(Some(&stale_epoch), Some(accepted_token)));
    }

    #[test]
    fn case_context_admission_requires_inspector_context_and_case_workspace() {
        let owner = owner();
        let scope = owner.owner.scope.clone();
        assert!(owner.case_context_is_current(Workspace::Case, Some(&scope), true));
        assert!(!owner.case_context_is_current(Workspace::Layout, Some(&scope), true));
        assert!(!owner.case_context_is_current(Workspace::Case, None, true));
        let mut other_board = scope.clone();
        other_board.board_id = "board-b".into();
        assert!(!owner.case_context_is_current(Workspace::Case, Some(&other_board), false));
        // Non-strict admission tolerates an instance change; strict does not.
        let mut other_instance = scope.clone();
        other_instance.instance_id = Some("left-half".into());
        assert!(owner.case_context_is_current(Workspace::Case, Some(&other_instance), false));
        assert!(!owner.case_context_is_current(Workspace::Case, Some(&other_instance), true));
    }
}
