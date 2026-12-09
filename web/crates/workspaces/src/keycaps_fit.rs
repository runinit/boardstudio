//! Accepted-snapshot keycap-fit request lifecycle and contextual findings presentation.
use crate::runtime::Runtime;
use boardstudio_application::{Scope, SnapshotToken};
use boardstudio_model::model::{Finding, KeycapResolution, ProjectDoc, Severity};
use boardstudio_web_ui_model::finding_navigation::{
    FindingNavigationRequest, FindingNavigationTarget, KeycapsFitSource, KeycapsFitState,
    finding_navigation_target, finding_navigation_target_with_layers, grouped_findings,
    target_board_id,
};
use boardstudio_web_ui_shared::inspector_primitives::{
    FindingCard, PanelSection, StatusBadgeTone, SummaryCard, SummaryLine,
};
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
    callout::{Callout, CalloutVariant},
    spinner::Spinner,
};
use dioxus::prelude::*;
use std::{collections::HashSet, rc::Rc, sync::Arc};

#[derive(Clone)]
pub struct KeycapsFitActions {
    pub state: Option<KeycapsFitState>,
    pub on_retry: EventHandler<()>,
}

/// Port the fit hook resolves through: the browser Runtime answers from Core plus its CAD
/// scenes, while native tests count resolutions with a deterministic fake.
pub trait KeycapsPreviewResolver {
    fn resolve_keycaps_preview(
        &self,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
    ) -> Result<KeycapResolution, String>;
}

impl KeycapsPreviewResolver for Runtime {
    fn resolve_keycaps_preview(
        &self,
        scope: Scope,
        token: SnapshotToken,
        revision: u64,
    ) -> Result<KeycapResolution, String> {
        Runtime::resolve_keycaps_preview(self, scope, token, revision)
    }
}

pub fn use_keycaps_fit<R: KeycapsPreviewResolver + 'static>(
    runtime: Rc<R>,
    source: Option<KeycapsFitSource>,
) -> KeycapsFitActions {
    let state = use_signal(|| None);
    use_keycaps_fit_with_state(runtime, source, state)
}

pub fn use_keycaps_fit_with_state<R: KeycapsPreviewResolver + 'static>(
    runtime: Rc<R>,
    source: Option<KeycapsFitSource>,
    mut state: Signal<Option<KeycapsFitState>>,
) -> KeycapsFitActions {
    let mut retry_gen = use_signal(|| 0_u64);
    use_effect(use_reactive(
        (&source, &retry_gen()),
        move |(source, retry_gen)| {
            let Some(source) = source else {
                state.set(None);
                return;
            };
            if retry_gen == 0
                && state
                    .peek()
                    .as_ref()
                    .is_some_and(|state| state.source == source && state.is_current())
            {
                return;
            }
            let res = runtime.resolve_keycaps_preview(
                source.scope.clone(),
                source.token,
                source.revision,
            );
            let mut next = KeycapsFitState::begin(source, state.peek().as_ref());
            next.finish(res);
            state.set(Some(next));
        },
    ));
    let on_retry = use_callback(move |()| retry_gen.set(retry_gen().saturating_add(1)));
    KeycapsFitActions {
        state: state.read().clone(),
        on_retry,
    }
}

fn fit_badge(
    state: Option<&KeycapsFitState>,
    count: usize,
    has_errors: bool,
    specs_count: usize,
) -> (String, StatusBadgeTone, &'static str) {
    let Some(state) = state else {
        return (
            "Waiting".to_owned(),
            StatusBadgeTone::Neutral,
            "Waiting for an accepted board snapshot.",
        );
    };
    if state.refreshing {
        (
            "Checking…".to_owned(),
            StatusBadgeTone::Neutral,
            "Evaluating full switch-travel keycap envelopes…",
        )
    } else if state.error.is_some() {
        (
            "Check failed".to_owned(),
            StatusBadgeTone::Blocked,
            "Keycap clearance assessment failed. Retry below.",
        )
    } else if !state.is_current() {
        (
            "Stale".to_owned(),
            StatusBadgeTone::Warn,
            "Showing earlier accepted clearance results while this revision updates.",
        )
    } else if has_errors {
        (
            format!("{count} {}", if count == 1 { "error" } else { "errors" }),
            StatusBadgeTone::Blocked,
            "One or more keycaps intersect adjacent geometry or case walls.",
        )
    } else if count > 0 {
        (
            format!(
                "{count} {}",
                if count == 1 { "finding" } else { "findings" }
            ),
            StatusBadgeTone::Warn,
            "Review clearance warnings below before fabrication.",
        )
    } else if specs_count == 0 {
        (
            "No profile".to_owned(),
            StatusBadgeTone::Neutral,
            "Assign a keycap profile in Style to check 3D clearance.",
        )
    } else if !state.source.case_preview_current {
        (
            "Case pending".to_owned(),
            StatusBadgeTone::Warn,
            "Switch-to-switch envelopes checked. Generate Case geometry to check walls and lid.",
        )
    } else {
        (
            "Fit verified".to_owned(),
            StatusBadgeTone::Ready,
            "No active findings for the conservative full switch-travel envelope check.",
        )
    }
}

fn fit_matrix_names<'a>(
    document: &'a ProjectDoc,
    board_id: &str,
    finding: &Finding,
) -> Vec<&'a str> {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return Vec::new();
    };
    let affected_parts: HashSet<_> = finding
        .target_ids
        .iter()
        .filter(|id| board.part_ids.contains(id))
        .collect();
    document
        .matrices
        .iter()
        .filter(|matrix| {
            matrix.board_id.as_deref().is_none_or(|id| id == board_id)
                && (matrix.part_ids.iter().any(|id| affected_parts.contains(id))
                    || (finding.target_ids.contains(&matrix.id)
                        && (matrix.board_id.as_deref() == Some(board_id)
                            || matrix.part_ids.iter().any(|id| board.part_ids.contains(id)))))
        })
        .map(|matrix| matrix.name.as_deref().unwrap_or(&matrix.id))
        .collect()
}

#[component]
pub fn KeycapsFitInspector(
    document: Arc<ProjectDoc>,
    state: Option<KeycapsFitState>,
    mechanical_layer_ids: Rc<[String]>,
    on_retry: EventHandler<()>,
    on_navigate: EventHandler<FindingNavigationRequest>,
    #[props(default)] key_count: usize,
    #[props(default)] clearance_mm: Option<f64>,
) -> Element {
    let current_case = state
        .as_ref()
        .is_some_and(|s| s.source.case_preview_current);
    let accepted = state.as_ref().and_then(|s| s.accepted.as_ref());
    let current = state.as_ref().is_some_and(KeycapsFitState::is_current);
    let findings = accepted.map_or(&[][..], |a| a.result.findings.as_slice());
    let groups = grouped_findings(findings, &document);
    let count: usize = groups.iter().map(|g| g.findings.len()).sum();
    let has_errors = findings.iter().any(|f| f.severity == Severity::Error);
    let specs_count = accepted.map_or(0, |a| a.result.specs.len());

    let (badge, badge_tone, subtitle) = fit_badge(state.as_ref(), count, has_errors, specs_count);

    rsx! {
        PanelSection { title: "Fit check".to_owned(),
            SummaryCard {
                title: "Board clearance".to_owned(),
                badge,
                badge_tone,
                subtitle: subtitle.to_owned(),
                class: "mb-0".to_owned(),
                if key_count > 0 {
                    SummaryLine {
                        label: "Keys checked".to_owned(),
                        value: format!("{specs_count} / {key_count}"),
                    }
                }
                if let Some(clearance) = clearance_mm {
                    SummaryLine {
                        label: "Clearance target".to_owned(),
                        value: format!("{clearance:.2} mm"),
                    }
                }
                SummaryLine {
                    label: "Active findings".to_owned(),
                    value: format!("{count}"),
                }
            }
            if let Some(st) = state.as_ref() {
                if st.refreshing {
                    p { class: "od-hint flex items-center gap-1.5", role: "status", Spinner {} if accepted.is_some() { "Refreshing…" } else { "Checking keycap fit…" } }
                }
                if let Some(error) = st.error.as_ref() {
                    Alert { variant: AlertVariant::Destructive, p { "{error}" }
                        Button { variant: ButtonVariant::Secondary, onclick: move |_| on_retry.call(()), "Retry assessment" }
                    }
                }
            }
            if state.is_some() && !current_case && count > 0 {
                Callout { variant: CalloutVariant::Warning, "Current Case walls and solids have not been checked. Generate or update the Case preview for this revision." }
            }
            if !current && let Some(acc) = accepted {
                Callout { variant: CalloutVariant::Info, "Earlier accepted findings · revision {acc.source.revision}" }
            }
            if let Some(accepted) = accepted && !findings.is_empty() {
                div { class: "grid min-w-0 gap-2", "aria-label": "Clearance findings details",
                    for group in groups {
                        section { class: "grid min-w-0 gap-1.5", "aria-label": "{group.label}",
                            h3 { class: "m-0 text-[0.6875rem] font-bold uppercase tracking-[0.08em] text-muted-foreground", "{group.label}" }
                            ul { class: "m-0 grid list-none gap-1.5 p-0",
                                for finding in group.findings {
                                    {
                                        let (sev, is_error) = match &finding.severity {
                                            Severity::Error => ("Clearance error", true),
                                            Severity::Warning => ("Clearance warning", false),
                                            Severity::Info => ("Fit note", false),
                                        };
                                        let src = &accepted.source;
                                        let board_id = &src.scope.board_id;
                                        let matrices = if current {
                                            fit_matrix_names(&document, board_id, &finding)
                                        } else {
                                            Vec::new()
                                        };
                                        let matrix_label = match matrices.len() {
                                            0 => None,
                                            1 => Some(format!("Matrix · {}", matrices.join(", "))),
                                            _ => Some(format!("Matrices · {}", matrices.join(", "))),
                                        };
                                        let board_location = finding_navigation_target(&finding, &document)
                                            .filter(|target| target_board_id(target) == board_id)
                                            .map(|target| FindingNavigationRequest {
                                                source: src.clone(),
                                                finding: finding.clone(),
                                                target,
                                            });
                                        let case_location = finding_navigation_target_with_layers(&finding, &document, board_id, &mechanical_layer_ids)
                                            .filter(|target| matches!(target, FindingNavigationTarget::MechanicalLayer { .. }))
                                            .map(|target| FindingNavigationRequest {
                                                source: src.clone(),
                                                finding: finding.clone(),
                                                target,
                                            });
                                        rsx! {
                                            li { class: "grid gap-1.5",
                                                FindingCard {
                                                    title: sev.to_owned(),
                                                    message: finding.message.clone(),
                                                    is_error,
                                                }
                                                if let Some(label) = matrix_label {
                                                    p { class: "od-hint", "{label}" }
                                                }
                                                if current && (board_location.is_some() || case_location.is_some()) {
                                                    div { class: "flex flex-wrap gap-1.5",
                                                        if let Some(req) = board_location {
                                                            Button { variant: ButtonVariant::Secondary, onclick: move |_| on_navigate.call(req.clone()), "Show on board" }
                                                        }
                                                        if let Some(req) = case_location {
                                                            Button { variant: ButtonVariant::Secondary, onclick: move |_| on_navigate.call(req.clone()), "Show in Case" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod lifecycle_tests {
    //! Mounted hook invariants: the production hook with a deterministic request port. Browser
    //! worker transport and scene projection are outside this test; Dioxus signal tracking and
    //! effect scheduling are real.
    use super::*;
    use boardstudio_application::SessionEpoch;
    use boardstudio_model::model::Scope as FindingScope;
    use boardstudio_web_runtime::test_support::TestDoc;
    use std::{
        cell::Cell,
        future::Future,
        rc::Rc,
        task::{Context, Waker},
    };

    #[test]
    fn fit_attributes_both_affected_matrices_on_the_accepted_board() {
        let mut document = TestDoc::new("fit-matrices")
            .board("board", &["a", "b"])
            .board("other", &["c"])
            .build();
        document.matrices = [
            ("main", Some("Main"), Some("board"), "a"),
            ("thumb", None, None, "b"),
            ("decoy", Some("Other"), Some("other"), "c"),
            ("untouched", Some("Untouched"), Some("board"), "d"),
        ]
        .into_iter()
        .map(|(id, name, board_id, part)| {
            serde_json::from_value(serde_json::json!({
                "id": id, "name": name, "boardId": board_id,
                "rows": 1, "columns": 1, "pitch": {"x": 19.0, "y": 19.0},
                "origin": {"x": 0.0, "y": 0.0}, "definitionId": "switch",
                "partIds": [part]
            }))
            .unwrap()
        })
        .collect();
        let mut finding = Finding {
            id: "keycaps/a/b".into(),
            message: "Caps touch".into(),
            scope: FindingScope::Case,
            severity: Severity::Warning,
            target_ids: vec!["a".into(), "b".into(), "c".into()],
        };
        assert_eq!(
            fit_matrix_names(&document, "board", &finding),
            ["Main", "thumb"]
        );
        finding.target_ids = vec!["board".into()];
        assert!(fit_matrix_names(&document, "board", &finding).is_empty());
    }

    #[test]
    fn fit_badge_prioritizes_assessment_state_and_findings() {
        use StatusBadgeTone::{Blocked, Neutral, Ready, Warn};

        let source = KeycapsFitSource {
            scope: Scope {
                session_epoch: SessionEpoch(1),
                scope_epoch: 0,
                document_id: "document".into(),
                board_id: "board".into(),
                instance_id: None,
            },
            token: SnapshotToken(1),
            revision: 1,
            case_preview_current: false,
        };
        let mut checking = KeycapsFitState::begin(source.clone(), None);
        checking.error = Some("assessment failed".into());
        let mut failed = checking.clone();
        failed.refreshing = false;
        let mut current = KeycapsFitState::begin(source, None);
        current.finish(Ok(KeycapResolution {
            revision: 1,
            specs: Vec::new(),
            findings: Vec::new(),
        }));
        let mut stale = current.clone();
        stale.source.revision = 2;
        let mut verified = current.clone();
        verified.source.case_preview_current = true;
        verified.accepted.as_mut().unwrap().source = verified.source.clone();

        for (state, count, errors, specs, label, tone) in [
            (None, 2, true, 1, "Waiting", Neutral),
            (Some(&checking), 2, true, 1, "Checking…", Neutral),
            (Some(&failed), 2, true, 1, "Check failed", Blocked),
            (Some(&stale), 2, true, 1, "Stale", Warn),
            (Some(&current), 2, true, 0, "2 errors", Blocked),
            (Some(&current), 1, false, 0, "1 finding", Warn),
            (Some(&current), 0, false, 0, "No profile", Neutral),
            (Some(&current), 0, false, 1, "Case pending", Warn),
            (Some(&verified), 0, false, 1, "Fit verified", Ready),
        ] {
            let (actual_label, actual_tone, _) = fit_badge(state, count, errors, specs);
            assert_eq!((actual_label.as_str(), actual_tone), (label, tone));
        }
    }

    #[derive(Default)]
    pub struct Runtime {
        pub requests: Cell<usize>,
    }

    impl KeycapsPreviewResolver for Runtime {
        fn resolve_keycaps_preview(
            &self,
            _scope: Scope,
            _token: SnapshotToken,
            revision: u64,
        ) -> Result<KeycapResolution, String> {
            self.requests.set(self.requests.get() + 1);
            Ok(KeycapResolution {
                revision,
                specs: Vec::new(),
                findings: Vec::new(),
            })
        }
    }

    #[derive(Clone)]
    struct Probe {
        runtime: Rc<Runtime>,
        source: Option<KeycapsFitSource>,
    }

    fn mounted_fit() -> Element {
        let probe = use_context::<Probe>();
        let fit = use_keycaps_fit(probe.runtime, probe.source);
        let document = Arc::new(ProjectDoc::empty("document", "Test document"));
        rsx! {
            KeycapsFitInspector {
                document,
                state: fit.state,
                mechanical_layer_ids: Rc::from([]),
                on_retry: fit.on_retry,
                on_navigate: |_| {},
            }
        }
    }

    fn assert_settles(source: Option<KeycapsFitSource>, expected_requests: usize) {
        let probe = Probe {
            runtime: Rc::default(),
            source,
        };
        let mut dom = VirtualDom::new(mounted_fit);
        dom.provide_root_context(probe.clone());
        dom.rebuild_to_vec();
        settle(&mut dom);
        assert_eq!(probe.runtime.requests.get(), expected_requests);
    }

    fn settle(dom: &mut VirtualDom) {
        for _ in 0..16 {
            dom.render_immediate_to_vec();
            dom.render_immediate_to_vec();
            let mut pending = std::pin::pin!(dom.wait_for_work());
            if pending
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
            {
                return;
            }
        }
        panic!("Keycap fit did not settle for an unchanged source");
    }

    #[test]
    fn remount_reuses_current_fit_but_retry_and_new_token_resolve() {
        #[derive(Clone, Default)]
        struct SharedFit {
            runtime: Rc<Runtime>,
            mounted: Rc<Cell<Option<Signal<bool>>>>,
            token: Rc<Cell<Option<Signal<SnapshotToken>>>>,
            retry: Rc<Cell<Option<EventHandler<()>>>>,
        }

        fn fit_root() -> Element {
            let fixture = use_context::<SharedFit>();
            let mounted = use_signal(|| true);
            fixture.mounted.set(Some(mounted));
            let token = use_signal(|| SnapshotToken(1));
            fixture.token.set(Some(token));
            let shared_state = use_signal(|| None);
            rsx! {
                if mounted() {
                    FitChild { shared_state, token: token() }
                }
            }
        }

        #[component]
        fn FitChild(
            shared_state: Signal<Option<KeycapsFitState>>,
            token: SnapshotToken,
        ) -> Element {
            let fixture = use_context::<SharedFit>();
            let source = KeycapsFitSource {
                scope: Scope {
                    session_epoch: SessionEpoch(1),
                    scope_epoch: 0,
                    document_id: "document".into(),
                    board_id: "board".into(),
                    instance_id: None,
                },
                token,
                revision: 1,
                case_preview_current: false,
            };
            let fit = use_keycaps_fit_with_state(fixture.runtime, Some(source), shared_state);
            fixture.retry.set(Some(fit.on_retry));
            rsx! {}
        }

        let fixture = SharedFit::default();
        let mut dom = VirtualDom::new(fit_root);
        dom.provide_root_context(fixture.clone());
        dom.rebuild_to_vec();
        settle(&mut dom);
        assert_eq!(fixture.runtime.requests.get(), 1);

        let mut mounted = fixture.mounted.get().unwrap();
        mounted.set(false);
        settle(&mut dom);
        mounted.set(true);
        settle(&mut dom);
        assert_eq!(fixture.runtime.requests.get(), 1);

        fixture.token.get().unwrap().set(SnapshotToken(2));
        settle(&mut dom);
        assert_eq!(fixture.runtime.requests.get(), 2);

        dom.in_runtime(|| fixture.retry.get().unwrap().call(()));
        settle(&mut dom);
        assert_eq!(fixture.runtime.requests.get(), 3);
    }

    #[test]
    fn absent_source_settles_without_requests() {
        assert_settles(None, 0);
    }

    #[test]
    fn accepted_source_settles_after_one_resolution() {
        assert_settles(
            Some(KeycapsFitSource {
                scope: Scope {
                    session_epoch: SessionEpoch(1),
                    scope_epoch: 0,
                    document_id: "document".into(),
                    board_id: "board".into(),
                    instance_id: None,
                },
                token: SnapshotToken(1),
                revision: 1,
                case_preview_current: false,
            }),
            1,
        );
    }
}
