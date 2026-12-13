use super::*;

#[component]
fn AutomaticGenerationObserver(
    automatic_generation: Signal<AutomaticCaseGeneration>,
    renders: PtrRc<Cell<usize>>,
) -> Element {
    let _enabled = automatic_generation.read().enabled();
    renders.0.set(renders.0.get() + 1);
    rsx! {}
}

#[component]
fn ObserveGuardHost(
    busy_cell: PtrRc<Cell<Option<Signal<bool>>>>,
    observer_renders: PtrRc<Cell<usize>>,
) -> Element {
    use_panel_host_contexts();
    let runtime = use_context::<Rc<Runtime>>();
    let snapshot = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    let owner = CaseGenerationOwner {
        scope,
        token: snapshot.token,
        revision: snapshot.document.revision,
    };
    // Live preview off: the automatic-generation effect must early-return
    // so toggling `busy` exercises only the no-op observe path.
    let automatic_generation = use_signal(|| {
        let mut generation = AutomaticCaseGeneration::new();
        generation.set_enabled(false);
        generation
    });
    let busy = use_signal(|| false);
    busy_cell.0.set(Some(busy));
    let actions = use_test_case_actions(automatic_generation, Some(owner), true, busy());
    rsx! {
        AutomaticGenerationObserver {
            automatic_generation,
            renders: observer_renders,
        }
        CasePanelBody {
            actions: CasePanelBodyActions(actions),
            show_inline_controls: false,
        }
    }
}

#[test]
fn noop_automatic_generation_observe_does_not_dirty_subscribers() {
    let runtime = new_native_runtime();
    let document = TestDoc::new("case-auto-guard")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();

    let busy_cell = PtrRc(Rc::new(Cell::new(None)));
    let observer_renders = PtrRc(Rc::new(Cell::new(0)));
    let mut dom = VirtualDom::new_with_props(
        ObserveGuardHost,
        ObserveGuardHostProps {
            busy_cell: busy_cell.clone(),
            observer_renders: observer_renders.clone(),
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    assert_eq!(observer_renders.0.get(), 1);

    let mut busy = busy_cell.0.get().expect("host initialized busy signal");
    busy.set(true);
    dom.render_immediate_to_vec();
    dom.render_immediate_to_vec();
    busy.set(false);
    dom.render_immediate_to_vec();
    dom.render_immediate_to_vec();
    assert_eq!(
        observer_renders.0.get(),
        1,
        "no-op automatic_generation observations must not dirty subscribers"
    );
}

#[component]
fn AutomaticGenerationHost(
    slices: PtrRc<Cell<Option<PreviewSlices>>>,
    owner: CaseGenerationOwner,
) -> Element {
    slices.0.set(Some(use_panel_host_contexts().previews));
    let automatic_generation = use_signal(AutomaticCaseGeneration::new);
    let actions = use_test_case_actions(automatic_generation, Some(owner), true, false);
    rsx! {
        CasePanelBody {
            actions: CasePanelBodyActions(actions),
            show_inline_controls: false,
        }
    }
}

#[test]
fn automatic_generation_waits_for_the_pending_board_preview() {
    let runtime = new_native_runtime();
    let document = TestDoc::new("case-auto-waits-for-preview")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let owner = CaseGenerationOwner {
        scope: runtime.scope().unwrap(),
        token: snapshot.token,
        revision: snapshot.document.revision,
    };
    let slices = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        AutomaticGenerationHost,
        AutomaticGenerationHostProps {
            slices: slices.clone(),
            owner,
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    runtime.unsubscribe();
    let mut slices = slices.0.get().unwrap();
    // Run queued effects and spawned tasks, as the browser's event loop would.
    let run_tasks = |dom: &mut VirtualDom| {
        for _ in 0..4 {
            dom.render_immediate_to_vec();
            let mut work = std::pin::pin!(dom.wait_for_work());
            let _ = std::future::Future::poll(
                work.as_mut(),
                &mut std::task::Context::from_waker(std::task::Waker::noop()),
            );
        }
    };

    // While the board preview is prepared, CAD must not start, or the exact
    // scene lands mid canvas init as a second scene submission.
    slices.native_case_preview.set(NativeCasePreviewSlice {
        pending: true,
        ..Default::default()
    });
    run_tasks(&mut dom);
    assert_eq!(runtime.model().generation, GenerationStatus::Idle);

    // A published or failed preview settles the gate and generation starts.
    slices
        .native_case_preview
        .set(NativeCasePreviewSlice::default());
    run_tasks(&mut dom);
    assert_ne!(runtime.model().generation, GenerationStatus::Idle);
}

#[test]
fn exact_first_skips_settle_only_on_fresh_unmounted_entry() {
    // Fresh Case entry with no canvas mounted yet: skip the settle delay
    // so exact CAD can win the race to first upload.
    assert!(should_skip_paint_settle(false, false));
    // A mounted canvas keeps the delay so exact delivery never collides
    // with initial paint (case-cold-generation Phase 6 precedent).
    assert!(!should_skip_paint_settle(false, true));
    // A prior exact scene always takes the debounce path, mounted or not.
    assert!(!should_skip_paint_settle(true, false));
    assert!(!should_skip_paint_settle(true, true));
    // The debounce branch and the skip branch are disjoint: a zero
    // debounce is exactly the no-prior-scene case the skip covers.
    assert_eq!(
        AutomaticCaseGeneration::debounce_delay_ms(false),
        0,
        "fresh entry must reach the exact-first branch"
    );
    assert_ne!(
        AutomaticCaseGeneration::debounce_delay_ms(true),
        0,
        "prior scene must keep the debounce branch"
    );
}

#[test]
fn automatic_generation_with_prior_scene_keeps_the_debounce_branch() {
    use boardstudio_model::model::PreparedCaseAssemblyIR;

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-auto-debounce-branch")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    let revision = snapshot.document.revision;
    let owner = CaseGenerationOwner {
        scope: scope.clone(),
        token: snapshot.token,
        revision,
    };
    // A retained exact scene for this scope routes the effect through the
    // debounce branch (`delay_ms != 0`), never the exact-first skip. Its
    // prepared IR is stale (previous revision), so the scene counts as a
    // prior scene without being reusable for the current owner.
    runtime.set_cad_scene_test(Some(Rc::new(CadScene {
        scope: scope.clone(),
        token: snapshot.token,
        snapshot,
        result: boardstudio_web_host::cad_jobs::CadResult {
            revision,
            ..Default::default()
        },
        prepared: Rc::new(PreparedCaseAssemblyIR {
            revision: revision + 1,
            bodies: vec![],
        }),
        physical_fingerprint: None,
        mechanical: None,
        fidelity: CaseSceneFidelity::Exact,
        contours: vec![].into(),
    })));
    let slices = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        AutomaticGenerationHost,
        AutomaticGenerationHostProps {
            slices: slices.clone(),
            owner,
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();
    runtime.unsubscribe();
    let mut slices = slices.0.get().unwrap();
    // The debounce branch sleeps (a native self-waking yield) before the
    // mesh gate, so it needs more scheduler rounds than the skip branch.
    let run_tasks = |dom: &mut VirtualDom| {
        for _ in 0..10 {
            dom.render_immediate_to_vec();
            let mut work = std::pin::pin!(dom.wait_for_work());
            let _ = std::future::Future::poll(
                work.as_mut(),
                &mut std::task::Context::from_waker(std::task::Waker::noop()),
            );
        }
    };

    // While the board preview is prepared, CAD must not start on either branch.
    slices.native_case_preview.set(NativeCasePreviewSlice {
        pending: true,
        ..Default::default()
    });
    run_tasks(&mut dom);
    assert_eq!(runtime.model().generation, GenerationStatus::Idle);

    // Once the preview settles, the debounce branch still starts
    // generation (native `sleep` yields immediately; on wasm the 40 ms
    // debounce plus the kept settle delay protect initial paint).
    slices
        .native_case_preview
        .set(NativeCasePreviewSlice::default());
    run_tasks(&mut dom);
    assert_ne!(runtime.model().generation, GenerationStatus::Idle);
}

#[component]
fn GenerationNarrowingHost(
    renders: PtrRc<Cell<usize>>,
    generation: PtrRc<Cell<Option<Signal<GenerationStatus>>>>,
) -> Element {
    renders.0.set(renders.0.get() + 1);
    let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
    use_context_provider(|| store.instance_selection);
    use_test_case_generation_state();
    generation.0.set(Some(store.generation));
    let _ = compute_case_actions(true);
    rsx! {}
}

#[test]
fn generation_progress_rerenders_the_workspace_only_when_busy_flips() {
    use boardstudio_application::JobId;

    let runtime = new_native_runtime();
    let document = TestDoc::new("case-generation-narrowing")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
        .build();
    runtime.open_project(document).unwrap();
    let renders = PtrRc(Rc::new(Cell::new(0)));
    let generation = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        GenerationNarrowingHost,
        GenerationNarrowingHostProps {
            renders: renders.clone(),
            generation: generation.clone(),
        },
    );
    dom.provide_root_context(runtime);
    dom.rebuild_to_vec();
    let mut status = generation.0.get().expect("host exposed the store signal");
    let job_id = JobId(1);

    let idle = renders.0.get();
    status.set(GenerationStatus::Preparing { job_id });
    dom.render_immediate_to_vec();
    assert_eq!(renders.0.get(), idle + 1, "Idle -> Preparing flips busy");

    status.set(GenerationStatus::Running { job_id });
    dom.render_immediate_to_vec();
    assert_eq!(
        renders.0.get(),
        idle + 1,
        "Preparing -> Running keeps busy and must not re-render the workspace"
    );

    status.set(GenerationStatus::Ready {
        job_id,
        exact: true,
    });
    dom.render_immediate_to_vec();
    assert_eq!(renders.0.get(), idle + 2, "Running -> Ready clears busy");
}

type DebounceActions = (Signal<AutomaticCaseGeneration>, Callback<()>);

#[component]
fn DebounceActionsHost(actions: PtrRc<Cell<Option<DebounceActions>>>) -> Element {
    let store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
    use_context_provider(|| store.instance_selection);
    use_test_case_generation_state();
    let case = compute_case_actions(true).unwrap();
    actions
        .0
        .set(Some((case.automatic_generation, case.on_generate)));
    rsx! {}
}

#[test]
fn rapid_edits_dispatch_only_the_final_preview_and_manual_update_runs_immediately() {
    use boardstudio_application::Resolution;
    use boardstudio_model::{
        mechanical::change::{
            MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
        },
        model::{EditCommand, EditOperation, EditPhase},
    };

    for manual in [false, true] {
        let runtime = new_native_runtime();
        let document = TestDoc::new("case-debounce")
            .board("board", &[])
            .rect_outline("board", Vec2::default(), Vec2 { x: 20., y: 16. })
            .build();
        runtime.open_project(document).unwrap();
        let scope = runtime.scope().unwrap();
        let actions = PtrRc(Rc::new(Cell::new(None)));
        let mut dom = VirtualDom::new_with_props(
            DebounceActionsHost,
            DebounceActionsHostProps {
                actions: actions.clone(),
            },
        );
        dom.provide_root_context(runtime.clone());
        dom.rebuild_to_vec();
        let (automatic, manual_update) = actions.0.get().unwrap();
        let nudge = |value| {
            let accepted = runtime
                .commit_with("Wall thickness", |snapshot| {
                    Resolution::Submit(EditCommand {
                        base_revision: snapshot.document.revision,
                        transaction_id: format!("wall-{value}"),
                        phase: EditPhase::Commit,
                        target_ids: vec![scope.board_id.clone()],
                        operation: EditOperation::ApplyMechanicalEdit {
                            edit: Box::new(MechanicalEdit {
                                target: MechanicalTarget::Board {
                                    board_id: scope.board_id.clone(),
                                },
                                change: MechanicalChange::SetDimension {
                                    field: MechanicalDimension::WallThickness,
                                    value,
                                },
                                mounting_hole: None,
                            }),
                        },
                    })
                })
                .unwrap();
            CaseGenerationOwner {
                scope: scope.clone(),
                token: accepted.token,
                revision: accepted.document.revision,
            }
        };
        dom.in_runtime(|| {
            let first = nudge(2.5);
            let first_timer = automatic.peek().supersede_pending();
            let latest = nudge(3.0);
            let obsolete_timer = automatic.peek().supersede_pending();
            let final_timer = automatic.peek().supersede_pending();
            start_automatic_generation(&runtime, automatic, first, first_timer);
            start_automatic_generation(&runtime, automatic, latest.clone(), obsolete_timer);
            assert_eq!(runtime.model().generation, GenerationStatus::Idle);
            if manual {
                manual_update.call(());
            } else {
                start_automatic_generation(&runtime, automatic, latest.clone(), final_timer);
            }
            let terminal = runtime.model().generation;
            assert!(matches!(terminal, GenerationStatus::Failed { .. }));
            start_automatic_generation(&runtime, automatic, latest, final_timer);
            assert_eq!(runtime.model().generation, terminal);
        });
    }
}

#[test]
fn mounted_case_keeps_saving_geometry_and_reacts_to_terminal_generation() {
    use boardstudio_application::{JobId, Resolution};
    use boardstudio_model::{
        mechanical::change::{
            MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
        },
        model::{EditCommand, EditOperation, EditPhase},
    };

    let runtime = new_native_runtime();
    let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
    config.closure_mounts = Some(vec![]);
    let document = TestDoc::new("case-scene-reactivity")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 40., y: 30. })
        .with(|doc| doc.mechanical = Some(config))
        .build();
    boardstudio_web_runtime::test_support::block_on(
        boardstudio_web_runtime::test_support::project_name_test_support::open_document(
            &runtime, document,
        ),
    );
    let scope = runtime.scope().unwrap();
    let snapshot = runtime.model().accepted.unwrap();
    let (
        mut dom,
        MountedCaseState {
            mut store,
            mut automatic,
            ..
        },
    ) = mount_workspace(&runtime);

    runtime.set_cad_scene_test(Some(exact_test_scene(snapshot, scope.clone())));
    flush_case(&mut dom);
    assert_eq!(preview_mode(&dom), "exact");
    runtime
        .commit_with("Wall thickness", |snapshot| {
            Resolution::Submit(EditCommand {
                base_revision: snapshot.document.revision,
                transaction_id: "case-scene-wall".into(),
                phase: EditPhase::Commit,
                target_ids: vec![scope.board_id.clone()],
                operation: EditOperation::ApplyMechanicalEdit {
                    edit: Box::new(MechanicalEdit {
                        target: MechanicalTarget::Board {
                            board_id: scope.board_id.clone(),
                        },
                        change: MechanicalChange::SetDimension {
                            field: MechanicalDimension::WallThickness,
                            value: 2.5,
                        },
                        mounting_hole: None,
                    }),
                },
            })
        })
        .unwrap();
    assert!(matches!(
        runtime.model().durability,
        Durability::Saving { .. }
    ));
    automatic.write().set_enabled(true);
    // Render the accepted edit while persistence is still in flight.
    flush_case(&mut dom);
    assert_eq!(preview_mode(&dom), "stale");

    let job_id = JobId(1);
    for status in [
        GenerationStatus::Blocked {
            job_id,
            reason: "blocked geometry".into(),
        },
        GenerationStatus::Failed {
            job_id,
            reason: "failed generation".into(),
        },
        GenerationStatus::Cancelled { job_id },
    ] {
        store.generation.set(status);
        flush_case(&mut dom);
        assert_eq!(preview_mode(&dom), "fast-2.5d");
        store.generation.set(GenerationStatus::Idle);
        flush_case(&mut dom);
        assert_eq!(preview_mode(&dom), "stale");
    }
    let snapshot = runtime.model().accepted.unwrap();
    runtime.set_cad_scene_test(Some(exact_test_scene(snapshot, scope)));
    flush_case(&mut dom);
    assert_eq!(preview_mode(&dom), "exact");
}

#[component]
fn SavingStaleRetentionHost(
    settled_blocked: PtrRc<
        Cell<
            Option<(
                bool,
                CaseGenerationOwner,
                crate::mechanical_settings::MechanicalSettingsState,
            )>,
        >,
    >,
) -> Element {
    let mut store = use_app_store_test_provider(use_context::<Rc<Runtime>>());
    use_hook(move || store.workspace.set(Workspace::Case));
    use_context_provider(|| store.instance_selection);
    let case_state = crate::workspace::use_case_workspace_state();
    let on_finding = use_callback(|_: String| {});
    let state = crate::mechanical_settings::use_mechanical_settings(case_state, on_finding);
    let runtime = use_context::<Rc<Runtime>>();
    let snapshot = runtime.model().accepted.unwrap();
    let scope = runtime.scope().unwrap();
    let owner = CaseGenerationOwner {
        scope,
        token: snapshot.token,
        revision: snapshot.document.revision,
    };
    let allow = should_allow_draft_over_stale(false, Some(&owner), blocked_settings_owner(&state));
    settled_blocked.0.set(Some((allow, owner, state)));
    rsx! {}
}

#[test]
fn saving_edit_keeps_holding_retained_scene_while_blocked_edit_allows_draft() {
    use boardstudio_application::Resolution;
    use boardstudio_model::{
        mechanical::change::{
            MechanicalChange, MechanicalDimension, MechanicalEdit, MechanicalTarget,
        },
        model::{EditCommand, EditOperation, EditPhase},
    };

    let runtime = new_native_runtime();
    let mut config = boardstudio_web_runtime::test_support::default_mech_config("board");
    config.closure_mounts = Some(vec![]);
    let document = TestDoc::new("saving-stale-retention")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 40., y: 30. })
        .with(|doc| {
            doc.mechanical = Some(config);
        })
        .build();
    boardstudio_web_runtime::test_support::block_on(
        boardstudio_web_runtime::test_support::project_name_test_support::open_document(
            &runtime, document,
        ),
    );

    let captured = PtrRc(Rc::new(Cell::new(None)));
    let mut dom = VirtualDom::new_with_props(
        SavingStaleRetentionHost,
        SavingStaleRetentionHostProps {
            settled_blocked: captured.clone(),
        },
    );
    dom.provide_root_context(runtime.clone());
    dom.rebuild_to_vec();

    let scope = runtime.scope().unwrap();
    runtime
        .commit_with("Wall thickness", |snapshot| {
            Resolution::Submit(EditCommand {
                base_revision: snapshot.document.revision,
                transaction_id: "wall-saving".into(),
                phase: EditPhase::Commit,
                target_ids: vec![scope.board_id.clone()],
                operation: EditOperation::ApplyMechanicalEdit {
                    edit: Box::new(MechanicalEdit {
                        target: MechanicalTarget::Board {
                            board_id: scope.board_id.clone(),
                        },
                        change: MechanicalChange::SetDimension {
                            field: MechanicalDimension::WallThickness,
                            value: 2.5,
                        },
                        mounting_hole: None,
                    }),
                },
            })
        })
        .unwrap();
    assert!(matches!(
        runtime.model().durability,
        Durability::Saving { .. }
    ));
    dom.render_immediate_to_vec();
    let (allow_while_saving, owner_saving, state_saving) = captured.0.take().unwrap();
    assert!(state_saving.resolution_settled());
    assert!(state_saving.generation_ready);
    assert!(
        !allow_while_saving,
        "in-flight persistence must keep holding retained same-scope scene instead of falling back to draft"
    );

    // Blocking state once settled for the current owner must allow draft fallback.
    let mut blocked_config = boardstudio_web_runtime::test_support::default_mech_config("board");
    blocked_config.closure_mounts = Some(vec![]);
    blocked_config.opening_allowance = Some(2.0);
    let blocked_doc = TestDoc::new("saving-stale-retention")
        .board("board", &[])
        .rect_outline("board", Vec2::default(), Vec2 { x: 40., y: 30. })
        .with(|doc| {
            doc.mechanical = Some(blocked_config);
        })
        .build();
    boardstudio_web_runtime::test_support::block_on(
        boardstudio_web_runtime::test_support::project_name_test_support::open_document(
            &runtime,
            blocked_doc,
        ),
    );
    dom.render_immediate_to_vec();
    let (allow_when_blocked, owner_blocked, state_blocked) = captured.0.take().unwrap();
    assert!(state_blocked.resolution_settled());
    assert!(!state_blocked.generation_ready);
    assert!(allow_when_blocked);
    // Mismatched owner from the prior revision must not drop the new revision's retained scene.
    assert!(!should_allow_draft_over_stale(
        false,
        Some(&owner_saving),
        blocked_settings_owner(&state_blocked),
    ));
    assert!(should_allow_draft_over_stale(
        true,
        Some(&owner_blocked),
        blocked_settings_owner(&state_saving),
    ));
}
