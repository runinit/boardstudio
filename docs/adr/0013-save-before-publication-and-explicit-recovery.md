---
status: accepted
---

# Save before publication and require explicit recovery

A computed Core document is not the **accepted document** until the host reports successful completion of its project-and-asset storage transaction. If saving fails, Session retains that exact result, blocks dependent edits, and retries persistence only; it must not replay the edit. Retries remain subject to storage's atomic asset and conflict checks, not authority to overwrite a newer saved document. If the Core executor fails with an unknown outcome, there is no result safe to retry, so require an explicit reopen/recovery choice. Once Session has emitted a save, a panel unmount may retire its observation but must not cancel the save.

The removed ownership ADR records the trade-off: persist-first requires an engine/history transaction redesign; publish-before-save can diverge the presented state from storage; immediately reopening the prior saved document loses Undo. Fail-stop with save-only retry was the recorded choice. Retrying preserves in-memory Undo only while the same Core remains alive; executor failure or reopen carries no Undo-survival promise. The original was recorded as user-approved on 2026-10-01; this reconstruction and its fail-stop policy were confirmed by the user on 2026-10-19.

**Evidence**

- Session transitions (`application/src/session/mod.rs`, `application/src/session/persistence.rs`) and their retry tests (`application/tests/session_edits.rs`: `rename_refusal_save_retry_and_history`, `commits_publish_while_saving_and_only_save_the_latest_waiting_revision`, `open_after_save_failure_stale_resolver_refusal_and_generation_cancel`, `open_commit_supersedes_pending_retry_save_operation`) cover delayed publication and retry without Core replay. The mounted `commits_publish_before_the_latest_revision_is_durable` (`web/src/page_suite_tests/document_core_tests.rs`) covers it through the real Runtime and browser store. The earlier unknown-outcome tests (`application/tests/durable_session.rs`) were retired with the async-settlement ceremony; no live test currently drives the executor-failure recovery path (`TerminalOutcome::ExecutorFailed` in `application/src/session/mod.rs`).
- Browser persistence (`web/crates/host/src/host/storage.rs`) and completion/abort/stale-tab conflict tests (`web/src/page_suite_tests/storage_lifetime_tests.rs`, mounted in real IndexedDB) cover transaction commit, rollback, and conflict protection.
- Runtime unsubscribe (`web/crates/runtime/src/runtime.rs`) only removes the observer; its effect driver continues the owned save. No dedicated unmount-during-save test was found.
- Historical rationale: removed ownership ADR, `323967ff3a67b9b62db4f201b477396d62b55ccd:docs/adr/0003-rust-application-ownership.md`, §§2 and 6; headless Session implementation provenance: `f2494e5714deb726b2e92a392a86bce27de1695a`.
