//! Shared synchronous inspector commit helper with stale-owner rejection and per-field feedback.
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Scope};
use boardstudio_web_ui_model::{ScopedOwner, Workspace};
use dioxus::prelude::*;
use std::rc::Rc;

/// Feedback emitted by a synchronous [`ScopedCommit`] failure or stale rejection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldFeedback {
    pub field_id: Option<String>,
    pub message: String,
}

/// Hook-owned commit helper wrapping [`Runtime::commit`] with owner liveness
/// checks and per-field error feedback.
#[derive(Clone)]
pub struct ScopedCommit {
    runtime: Rc<Runtime>,
    feedback: Signal<Option<FieldFeedback>>,
}

impl PartialEq for ScopedCommit {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.runtime, &other.runtime) && self.feedback == other.feedback
    }
}

/// Bind a [`ScopedCommit`] handle with a local feedback signal inside a Dioxus component/hook.
pub fn use_scoped_commit(runtime: Rc<Runtime>) -> ScopedCommit {
    ScopedCommit {
        runtime,
        feedback: use_signal(|| None),
    }
}

impl ScopedCommit {
    pub fn runtime(&self) -> &Rc<Runtime> {
        &self.runtime
    }

    pub fn feedback(&self) -> Option<FieldFeedback> {
        (self.feedback)()
    }

    pub fn error(&self) -> Option<String> {
        self.feedback().map(|entry| entry.message)
    }

    pub fn error_for(&self, field_id: &str) -> Option<String> {
        self.feedback()
            .filter(|entry| entry.field_id.as_deref() == Some(field_id))
            .map(|entry| entry.message)
    }

    pub fn clear_error(&self) {
        let mut feedback = self.feedback;
        feedback.set(None);
    }

    pub fn set_error(&self, field_id: Option<&str>, message: impl Into<String>) {
        let mut feedback = self.feedback;
        feedback.set(Some(FieldFeedback {
            field_id: field_id.map(str::to_owned),
            message: message.into(),
        }));
    }

    fn execute_commit(
        &self,
        label: &str,
        field_id: Option<&str>,
        resolver: EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        let result = self.runtime.commit(label, resolver);
        match &result {
            Ok(_) => self.clear_error(),
            Err(message) => self.set_error(field_id, message.clone()),
        }
        result
    }

    /// Commit `build()` only while `is_current()` holds; returns `None` silently when stale.
    pub fn commit_if(
        &self,
        label: &str,
        field_id: Option<&str>,
        is_current: impl FnOnce() -> bool,
        build: impl FnOnce() -> EditResolver,
    ) -> Option<Result<AcceptedSnapshot, String>> {
        if !is_current() {
            return None;
        }
        Some(self.execute_commit(label, field_id, build()))
    }

    /// Snapshot-exact silent-rejection commit for [`ScopedOwner::is_current`].
    #[allow(clippy::too_many_arguments)]
    pub fn commit_for_owner(
        &self,
        owner: &ScopedOwner,
        live_scope: Option<&Scope>,
        live_generation: Option<u64>,
        live_workspace: Option<Workspace>,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Option<Result<AcceptedSnapshot, String>> {
        self.commit_if(
            label,
            field_id,
            || {
                owner.is_current(
                    live_scope,
                    self.runtime.model().accepted.as_ref(),
                    live_generation,
                    live_workspace,
                )
            },
            build,
        )
    }

    /// ADR-0005 document-scoped silent-rejection commit for [`ScopedOwner::is_document_current`].
    #[allow(clippy::too_many_arguments)]
    pub fn commit_for_document_owner(
        &self,
        owner: &ScopedOwner,
        live_scope: Option<&Scope>,
        live_generation: Option<u64>,
        live_workspace: Option<Workspace>,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Option<Result<AcceptedSnapshot, String>> {
        self.commit_if(
            label,
            field_id,
            || {
                owner.is_document_current(
                    live_scope,
                    self.runtime.model().accepted.as_ref(),
                    live_generation,
                    live_workspace,
                )
            },
            build,
        )
    }

    fn commit_checked_or_report_stale(
        &self,
        is_current: bool,
        stale_message: &str,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        if !is_current {
            self.set_error(field_id, stale_message);
            return Err(stale_message.to_owned());
        }
        self.execute_commit(label, field_id, build())
    }

    /// Snapshot-exact commit that records and returns `stale_message` when `owner` is stale.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_or_report_stale(
        &self,
        owner: &ScopedOwner,
        live_scope: Option<&Scope>,
        live_generation: Option<u64>,
        live_workspace: Option<Workspace>,
        stale_message: &str,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        let current = owner.is_current(
            live_scope,
            self.runtime.model().accepted.as_ref(),
            live_generation,
            live_workspace,
        );
        self.commit_checked_or_report_stale(current, stale_message, label, field_id, build)
    }

    /// ADR-0005 document-scoped commit that records and returns `stale_message` when stale.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_document_or_report_stale(
        &self,
        owner: &ScopedOwner,
        live_scope: Option<&Scope>,
        live_generation: Option<u64>,
        live_workspace: Option<Workspace>,
        stale_message: &str,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        let current = owner.is_document_current(
            live_scope,
            self.runtime.model().accepted.as_ref(),
            live_generation,
            live_workspace,
        );
        self.commit_checked_or_report_stale(current, stale_message, label, field_id, build)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use boardstudio_application::{Event, Resolution};
    use boardstudio_model::model::ProjectDoc;
    use std::cell::RefCell;

    thread_local! {
        static HANDLE: RefCell<Option<ScopedCommit>> = const { RefCell::new(None) };
    }

    fn mount_commit(runtime: Rc<Runtime>) -> (VirtualDom, ScopedCommit) {
        fn fixture() -> Element {
            let runtime = use_context::<Rc<Runtime>>();
            HANDLE.set(Some(use_scoped_commit(runtime)));
            rsx! {}
        }
        let mut dom = VirtualDom::new(fixture);
        dom.provide_root_context(runtime);
        dom.rebuild_in_place();
        let handle = HANDLE.take().expect("fixture mounts ScopedCommit");
        (dom, handle)
    }

    fn open_project(id: &str, name: &str) -> Rc<Runtime> {
        let runtime = Runtime::new();
        runtime.submit(Event::Open {
            operation_id: runtime.operation(),
            document: ProjectDoc::empty(id, name),
        });
        runtime
    }

    #[test]
    fn commit_rejects_stale_owners_silently_and_reports_explicitly() {
        let runtime = open_project("scoped-commit-test", "Before");
        let (_dom, commit) = mount_commit(runtime.clone());
        let accepted = runtime.model().accepted.expect("open document");
        let scope = runtime.scope().expect("open scope");

        let wrong_token_owner = ScopedOwner::new(
            scope.clone(),
            boardstudio_application::SnapshotToken(accepted.token.0 + 99),
            accepted.document.revision,
        )
        .with_scope_generation(2)
        .with_workspace(Workspace::Parts);

        assert!(
            commit
                .commit_for_owner(
                    &wrong_token_owner,
                    Some(&scope),
                    Some(2),
                    Some(Workspace::Parts),
                    "rename",
                    Some("name"),
                    || EditResolver::rename_project("rename", "ShouldNotLand".into()),
                )
                .is_none()
        );
        assert_eq!(commit.feedback(), None);
        assert_eq!(
            runtime.model().accepted.expect("doc").document.name,
            "Before"
        );

        let err = commit
            .commit_or_report_stale(
                &wrong_token_owner,
                Some(&scope),
                Some(2),
                Some(Workspace::Parts),
                "Project moved on.",
                "rename",
                Some("name"),
                || EditResolver::rename_project("rename", "ShouldNotLand".into()),
            )
            .expect_err("stale owner reports error");
        assert_eq!(err, "Project moved on.");
        assert_eq!(commit.error().as_deref(), Some("Project moved on."));
        assert_eq!(
            commit.error_for("name").as_deref(),
            Some("Project moved on.")
        );
        assert_eq!(commit.error_for("other"), None);
    }

    #[test]
    fn failed_commit_sets_per_field_feedback_and_valid_commit_clears_it() {
        let runtime = open_project("scoped-commit-feedback", "Before");
        let (_dom, commit) = mount_commit(runtime.clone());
        let accepted = runtime.model().accepted.expect("open document");
        let scope = runtime.scope().expect("open scope");
        let owner = ScopedOwner::capture(&accepted, scope.clone())
            .with_scope_generation(1)
            .with_workspace(Workspace::Case);

        let retired = commit
            .commit_for_owner(
                &owner,
                Some(&scope),
                Some(1),
                Some(Workspace::Case),
                "fail",
                Some("width"),
                || {
                    EditResolver::new("fail", |_| {
                        Resolution::Retire("Width must be positive.".into())
                    })
                },
            )
            .expect("owner is current")
            .expect_err("retired edit returns Err");
        assert_eq!(retired, "Width must be positive.");
        assert_eq!(
            commit.error_for("width").as_deref(),
            Some("Width must be positive.")
        );
        assert_eq!(commit.error_for("height"), None);

        let doc_owner = ScopedOwner::capture(&accepted, scope.clone());
        let landed = commit
            .commit_for_document_owner(
                &doc_owner,
                Some(&scope),
                None,
                None,
                "rename",
                Some("width"),
                || EditResolver::rename_project("rename", "After".into()),
            )
            .expect("owner is current")
            .expect("rename succeeds");
        assert_eq!(landed.document.name, "After");
        assert_eq!(landed.document.revision, 1);
        assert_eq!(commit.feedback(), None);

        // ADR-0005 document owner remains valid after revision 0 -> 1.
        let second = commit
            .commit_for_document_owner(&doc_owner, Some(&scope), None, None, "rename", None, || {
                EditResolver::rename_project("rename", "After Two".into())
            })
            .expect("document owner stays valid across revisions")
            .expect("second rename succeeds");
        assert_eq!(second.document.name, "After Two");
        assert_eq!(second.document.revision, 2);
    }
}
