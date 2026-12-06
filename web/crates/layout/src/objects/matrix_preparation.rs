//! Shared admission and definition preparation for matrix creation.
use crate::matrix_setup_operation::{MatrixSetupRequest, PreparedMatrix, prepare_matrix};
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Lifecycle, ReadModel, Scope};
use boardstudio_web_ui_model::Workspace;
use dioxus::prelude::*;
#[cfg(test)]
use std::cell::RefCell;

#[cfg(test)]
thread_local! {
    static TEMPLATE_REPLY: RefCell<Option<Result<Vec<boardstudio_model::model::PartDefinition>, String>>> =
        const { RefCell::new(None) };
}

/// Stage the next template reply for native lifecycle tests. Until a reply is staged,
/// preparation stays pending across detached polls so tests can interleave editor unmounts
/// and accepted-revision changes while normalization is in flight.
#[cfg(test)]
pub(super) fn stage_test_templates(
    reply: Result<Vec<boardstudio_model::model::PartDefinition>, String>,
) {
    TEMPLATE_REPLY.with_borrow_mut(|slot| *slot = Some(reply));
}

/// Drop any staged template reply without completing preparation.
#[cfg(test)]
pub(super) fn clear_test_templates() {
    TEMPLATE_REPLY.with_borrow_mut(|slot| *slot = None);
}

#[cfg(not(test))]
async fn normalize_prepared_definition(
    definition: boardstudio_model::model::PartDefinition,
) -> Result<boardstudio_model::model::PartDefinition, String> {
    boardstudio_web_catalogue::bundled::normalize_matrix_definition(definition).await
}

/// Native lifecycle tests exercise controller admission and settlement, not generator
/// normalization, so prepared definitions pass through unstamped like the retired browser
/// harness's port.
#[cfg(test)]
async fn normalize_prepared_definition(
    definition: boardstudio_model::model::PartDefinition,
) -> Result<boardstudio_model::model::PartDefinition, String> {
    Ok(definition)
}

pub(super) async fn prepare_matrix_definitions(
    matrix_id: String,
    board_id: String,
    request: MatrixSetupRequest,
    reversible: bool,
    owner_is_current: impl Fn() -> bool,
) -> Result<Option<PreparedMatrix>, String> {
    #[cfg(not(test))]
    let templates = boardstudio_web_catalogue::bundled::load_matrix_templates(reversible).await?;
    #[cfg(test)]
    let templates = {
        std::future::poll_fn(|_| {
            TEMPLATE_REPLY.with_borrow_mut(|reply| {
                reply
                    .take()
                    .map_or(std::task::Poll::Pending, std::task::Poll::Ready)
            })
        })
        .await?
    };
    if !owner_is_current() {
        return Ok(None);
    }
    let mut prepared = prepare_matrix(matrix_id, board_id, request, reversible, &templates)?;
    for definition in &mut prepared.definitions {
        if !owner_is_current() {
            return Ok(None);
        }
        *definition = normalize_prepared_definition(definition.clone()).await?;
        if !owner_is_current() {
            return Ok(None);
        }
    }
    Ok(Some(prepared))
}

pub(super) fn use_creation_source() {
    let store = boardstudio_web_ui_model::try_use_app_store();
    let durability_ready = crate::part_placement::use_placement_durability_ready(store);
    if let Some(store) = store {
        let _ = store.scope.read();
        let _ = store.snapshot_meta.read();
        let _ = store.document.read();
        let _ = store.lifecycle.read();
        let _ = durability_ready();
        let _ = (store.has_gesture)();
        let _ = (store.is_previewing)();
    }
}

pub(super) fn matrix_source<'a>(
    runtime: &Runtime,
    model: &'a ReadModel,
    scope: Option<&Scope>,
    workspace: Workspace,
) -> Option<(&'a AcceptedSnapshot, Scope, String)> {
    if workspace != Workspace::Layout {
        return None;
    }
    let scope = scope?.clone();
    if runtime.scope().as_ref() != Some(&scope) {
        return None;
    }
    let snapshot = model.accepted.as_ref()?;
    let durability_ready = crate::part_placement::placement_durability_ready(
        &model.durability,
        Some(snapshot.document.revision),
    );
    if snapshot.session_epoch != scope.session_epoch
        || snapshot.document.id != scope.document_id
        || model.active_board_id != scope.board_id
        || model.active_instance_id != scope.instance_id
        || scope.instance_id.as_ref().is_some_and(|instance_id| {
            !snapshot.document.hardware.as_ref().is_some_and(|hardware| {
                hardware.instances.iter().any(|instance| {
                    &instance.id == instance_id && instance.board_id == scope.board_id
                })
            })
        })
        || model.lifecycle != Lifecycle::Ready
        || !durability_ready
        || model.display_preview.is_some()
        || model.gesture.is_some()
        || !snapshot
            .document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
    {
        return None;
    }
    Some((snapshot, scope.clone(), scope.board_id))
}

/// Shared creation budget: positive rows/columns with at most this many cells.
pub(super) const MAX_MATRIX_CELLS: u32 = 4096;

/// Whether the requested dimensions fit the creation budget.
pub(super) fn matrix_dimensions_valid(rows: u32, columns: u32) -> bool {
    rows != 0
        && columns != 0
        && rows
            .checked_mul(columns)
            .is_some_and(|cells| cells <= MAX_MATRIX_CELLS)
}

/// The `reversibleLayout` creation parameter (param-only).
pub(super) fn reversible_layout_param(document: &boardstudio_model::model::ProjectDoc) -> bool {
    document
        .parameters
        .get("reversibleLayout")
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

/// Whether the accepted snapshot still names the owner's board source.
pub(super) fn owner_source_matches(
    owner_scope: &Scope,
    owner_token: boardstudio_application::SnapshotToken,
    owner_revision: u64,
    scope: &Scope,
    snapshot: &AcceptedSnapshot,
) -> bool {
    scope == owner_scope
        && snapshot.token == owner_token
        && snapshot.document.revision == owner_revision
}

/// Whether the live session still names the owner's scope.
pub(super) fn session_scope_matches(runtime: &Runtime, scope: &Scope) -> bool {
    runtime.scope().as_ref() == Some(scope)
        && runtime.model().accepted.as_ref().is_some_and(|snapshot| {
            snapshot.document.id == scope.document_id
                && snapshot.session_epoch == scope.session_epoch
        })
}

/// Whether the runtime still holds the owner's live session on its accepted source.
pub(super) fn owner_session_current(
    runtime: &Runtime,
    scope: &Scope,
    board_id: &str,
    snapshot_token: boardstudio_application::SnapshotToken,
    revision: u64,
) -> bool {
    let model = runtime.model();
    runtime.scope().as_ref() == Some(scope)
        && model.accepted.as_ref().is_some_and(|snapshot| {
            snapshot.document.id == scope.document_id
                && snapshot.session_epoch == scope.session_epoch
        })
        && model.lifecycle == Lifecycle::Ready
        && crate::part_placement::placement_durability_ready(&model.durability, Some(revision))
        && model.active_board_id == board_id
        && model.accepted.as_ref().is_some_and(|snapshot| {
            snapshot.token == snapshot_token && snapshot.document.revision == revision
        })
}

/// A creation failure: clear the preparing owner and publish the message.
pub(super) fn fail_creation<Owner: 'static>(
    preparing: &mut Signal<Option<Owner>>,
    error: &mut Signal<Option<String>>,
    status: &mut Signal<Option<String>>,
    message: String,
) {
    preparing.set(None);
    error.set(Some(message));
    status.set(None);
}

/// The prepared set is usable when the matrix names this board.
pub(super) fn prepared_definitions_error(
    current: &AcceptedSnapshot,
    board_id: &str,
    matrix_board_id: Option<&str>,
    definitions: &[boardstudio_model::model::PartDefinition],
) -> Option<String> {
    if matrix_board_id != Some(board_id)
        || definitions.iter().any(|definition| {
            definition.generator.is_none()
                || definition.id.is_empty()
                || current
                    .document
                    .definitions
                    .iter()
                    .any(|existing| existing.id == definition.id)
        })
    {
        Some(
            "The prepared matrix definition set is incomplete or conflicts with the accepted document."
                .into(),
        )
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::open_board_document as open_document;
    use super::*;

    #[test]
    fn configured_board_instance_can_open_matrix_setup() {
        let runtime = Runtime::new().unwrap();
        open_document(&runtime, "A", 10, true);
        let _ = runtime.navigate("board".into(), Some("primary".into()));
        let model = runtime.model();
        assert!(
            matrix_source(
                &runtime,
                &model,
                runtime.scope().as_ref(),
                Workspace::Layout
            )
            .is_some(),
            "a current configured physical instance must admit logical board creation"
        );
    }

    #[test]
    fn nonexistent_physical_instance_cannot_open_matrix_setup() {
        let runtime = Runtime::new().unwrap();
        open_document(&runtime, "A", 10, true);
        // Session rejects navigation to an unknown instance, so a scope naming one can only
        // arise from a stale owner. Admission must still refuse it.
        let mut scope = runtime.scope().expect("open session has a scope");
        scope.instance_id = Some("missing".into());
        let model = runtime.model();
        assert!(
            matrix_source(&runtime, &model, Some(&scope), Workspace::Layout).is_none(),
            "a nonexistent physical instance must not admit logical board creation"
        );
    }

    #[test]
    fn matrix_creation_budget_rejects_empty_and_oversized_dimensions() {
        assert!(!matrix_dimensions_valid(0, 4));
        assert!(!matrix_dimensions_valid(4, 0));
        assert!(matrix_dimensions_valid(1, 1));
        assert!(matrix_dimensions_valid(64, 64));
        assert!(!matrix_dimensions_valid(65, 64));
        assert!(!matrix_dimensions_valid(u32::MAX, 2));
    }

    #[test]
    fn scoped_board_missing_from_accepted_document_cannot_open_matrix_setup() {
        let runtime = Runtime::new().unwrap();
        open_document(&runtime, "A", 10, false);
        let scope = runtime.scope().expect("open session has a scope");
        let mut model = runtime.model();
        assert!(matrix_source(&runtime, &model, Some(&scope), Workspace::Layout).is_some());

        // Keep the scope current so the accepted-board guard, not the stale-scope
        // guard, has to reject the missing board.
        let accepted = model
            .accepted
            .as_mut()
            .expect("open session has an accepted document");
        std::sync::Arc::make_mut(&mut accepted.document)
            .boards
            .retain(|board| board.id != scope.board_id);
        assert!(matrix_source(&runtime, &model, Some(&scope), Workspace::Layout).is_none());
    }
}
