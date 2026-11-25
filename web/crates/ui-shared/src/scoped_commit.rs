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

/// Whether an owner liveness check requires the exact snapshot token and
/// revision or only session + document + scope lineage (ADR-0005).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerCheck {
    Snapshot,
    Document,
}

/// Live UI context passed to [`ScopedCommit::commit_for`] and
/// [`ScopedCommit::commit_or_report`].
#[derive(Clone, Copy, Debug)]
pub struct LiveOwner<'a> {
    pub scope: Option<&'a Scope>,
    pub generation: Option<u64>,
    pub workspace: Option<Workspace>,
    pub check: OwnerCheck,
}

impl<'a> LiveOwner<'a> {
    pub fn snapshot(scope: Option<&'a Scope>) -> Self {
        Self {
            scope,
            generation: None,
            workspace: None,
            check: OwnerCheck::Snapshot,
        }
    }

    pub fn document(scope: Option<&'a Scope>) -> Self {
        Self {
            scope,
            generation: None,
            workspace: None,
            check: OwnerCheck::Document,
        }
    }

    pub fn with_generation(mut self, generation: u64) -> Self {
        self.generation = Some(generation);
        self
    }

    pub fn with_workspace(mut self, workspace: Workspace) -> Self {
        self.workspace = Some(workspace);
        self
    }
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

    fn feedback(&self) -> Option<FieldFeedback> {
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
        if self.feedback.peek().is_some() {
            let mut feedback = self.feedback;
            feedback.set(None);
        }
    }

    pub fn set_error(&self, field_id: Option<&str>, message: impl Into<String>) {
        let mut feedback = self.feedback;
        feedback.set(Some(FieldFeedback {
            field_id: field_id.map(str::to_owned),
            message: message.into(),
        }));
    }

    fn matches_owner(&self, owner: &ScopedOwner, live: LiveOwner<'_>) -> bool {
        let accepted = self.runtime.model().accepted;
        match live.check {
            OwnerCheck::Snapshot => owner.is_current(
                live.scope,
                accepted.as_ref(),
                live.generation,
                live.workspace,
            ),
            OwnerCheck::Document => owner.is_document_current(
                live.scope,
                accepted.as_ref(),
                live.generation,
                live.workspace,
            ),
        }
    }

    /// Commit `build()` unconditionally and update `field_id` error feedback.
    pub fn commit(
        &self,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        let result = self.runtime.commit(label, build());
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
        Some(self.commit(label, field_id, build))
    }

    /// Silent-rejection commit gated by [`LiveOwner`] (`Snapshot` or `Document`).
    pub fn commit_for(
        &self,
        owner: &ScopedOwner,
        live: LiveOwner<'_>,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Option<Result<AcceptedSnapshot, String>> {
        self.commit_if(label, field_id, || self.matches_owner(owner, live), build)
    }

    /// Commit gated by [`LiveOwner`] that records and returns `stale_message` when stale.
    pub fn commit_or_report(
        &self,
        owner: &ScopedOwner,
        live: LiveOwner<'_>,
        stale_message: &str,
        label: &str,
        field_id: Option<&str>,
        build: impl FnOnce() -> EditResolver,
    ) -> Result<AcceptedSnapshot, String> {
        if !self.matches_owner(owner, live) {
            self.set_error(field_id, stale_message);
            return Err(stale_message.to_owned());
        }
        self.commit(label, field_id, build)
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

        let live = LiveOwner::snapshot(Some(&scope))
            .with_generation(2)
            .with_workspace(Workspace::Parts);

        assert!(
            commit
                .commit_for(&wrong_token_owner, live, "rename", Some("name"), || {
                    EditResolver::rename_project("rename", "ShouldNotLand".into())
                },)
                .is_none()
        );
        assert_eq!(commit.feedback(), None);
        assert_eq!(
            runtime.model().accepted.expect("doc").document.name,
            "Before"
        );

        let err = commit
            .commit_or_report(
                &wrong_token_owner,
                live,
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
            .commit_for(
                &owner,
                LiveOwner::snapshot(Some(&scope))
                    .with_generation(1)
                    .with_workspace(Workspace::Case),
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

        let doc_owner = ScopedOwner::lineage(scope.clone());
        let doc_live = LiveOwner::document(Some(&scope));
        let landed = commit
            .commit_for(&doc_owner, doc_live, "rename", Some("width"), || {
                EditResolver::rename_project("rename", "After".into())
            })
            .expect("owner is current")
            .expect("rename succeeds");
        assert_eq!(landed.document.name, "After");
        assert_eq!(landed.document.revision, 1);
        assert_eq!(commit.feedback(), None);

        // `clear_error` is a no-op once feedback is already empty.
        commit.clear_error();
        assert_eq!(commit.feedback(), None);

        // ADR-0005 document owner remains valid after revision 0 -> 1.
        let second = commit
            .commit_for(&doc_owner, doc_live, "rename", None, || {
                EditResolver::rename_project("rename", "After Two".into())
            })
            .expect("document owner stays valid across revisions")
            .expect("second rename succeeds");
        assert_eq!(second.document.name, "After Two");
        assert_eq!(second.document.revision, 2);

        // Document `commit_or_report` succeeds across another revision advance and clears.
        let third = commit
            .commit_or_report(
                &doc_owner,
                doc_live,
                "Moved on",
                "rename",
                Some("width"),
                || EditResolver::rename_project("rename", "After Three".into()),
            )
            .expect("document commit_or_report succeeds across revisions");
        assert_eq!(third.document.name, "After Three");
        assert_eq!(third.document.revision, 3);

        // Direct unconditional `commit` updates and clears feedback cleanly.
        let direct_err = commit
            .commit("fail-direct", Some("name"), || {
                EditResolver::new("fail-direct", |_| {
                    Resolution::Retire("Direct failure.".into())
                })
            })
            .expect_err("direct commit returns Retire error");
        assert_eq!(direct_err, "Direct failure.");
        assert_eq!(commit.error_for("name").as_deref(), Some("Direct failure."));
        commit
            .commit("rename-direct", Some("name"), || {
                EditResolver::rename_project("rename-direct", "After Four".into())
            })
            .expect("direct commit succeeds");
        assert_eq!(commit.feedback(), None);
    }
}
