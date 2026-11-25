//! Shell runtime subscription, appearance/theme setup, and header command wiring.
use super::command_palette;
use boardstudio_application::{DirtySlices, SelectionMode};
use boardstudio_web_layout::matrix_transform_lifecycle::{
    SelectionMembership, SelectionMembershipCache, SelectionRetention,
};
use boardstudio_web_pcb::pcb_module_footprints;
use boardstudio_web_runtime::runtime::Runtime;
use boardstudio_web_ui_model::{
    AppStore, Workspace, instance_selection,
    selection::{self, ReentrancyReset, SelectionAdapter},
    state::{
        AppearanceState, CompactPanelState, InstanceSelection, LayerVisibility, PendingNewKeyboard,
        PreferenceStorageWarning, ResolvedAppearance, SetupGuideRequest, ThemeState,
        WorkspaceState,
    },
    store::ShellSignals,
    tree::TreeContext,
};
use boardstudio_web_ui_shared::{DomEventListener, panels};
use boardstudio_web_workspaces::library;
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

pub(super) struct RuntimeBundle {
    pub(super) store: AppStore,
    pub(super) project_created: Signal<Option<SetupGuideRequest>>,
    pub(super) pending_new_keyboard: Signal<Option<PendingNewKeyboard>>,
    pub(super) new_keyboard_error: Signal<String>,
    pub(super) workspace: Signal<Workspace>,
    pub(super) project_browser: Signal<bool>,
    pub(super) return_workspace: Signal<Workspace>,
}

pub(super) fn use_workbench_runtime(
    runtime: Rc<Runtime>,
    layers: LayerVisibility,
) -> RuntimeBundle {
    let workspace = use_signal(|| Workspace::Layout);
    let return_workspace = use_signal(|| Workspace::Layout);
    let panels = CompactPanelState {
        objects_open: use_signal(|| false),
        inspector_open: use_signal(|| false),
    };
    let instance_selection = InstanceSelection(use_signal(|| {
        runtime.scope().and_then(|s| {
            s.instance_id
                .map(|explicit_id| instance_selection::Preference {
                    session_epoch: s.session_epoch,
                    document_id: s.document_id,
                    explicit_id,
                })
        })
    }));
    let store = AppStore::use_new(
        runtime.clone(),
        ShellSignals {
            workspace,
            return_workspace,
            panels,
            layers,
            instance_selection,
        },
    );
    use_context_provider(|| store);
    let project_created = use_signal(|| None::<SetupGuideRequest>);
    let pending_new_keyboard = use_signal(|| None::<PendingNewKeyboard>);
    let new_keyboard_error = use_signal(String::new);
    let active = use_hook(|| Rc::new(Cell::new(true)));
    let selected_context = use_signal(|| None);
    let anchor_scope = use_signal(|| None);
    let adapter = use_hook(move || SelectionAdapter::new(selected_context, anchor_scope));
    let retention = use_hook(|| Rc::new(RefCell::new(SelectionRetention::default())));
    let membership_cache = use_hook(|| Rc::new(RefCell::new(SelectionMembershipCache::default())));
    let reconciling = use_hook(|| Rc::new(Cell::new(false)));
    use_hook({
        let (rt, act, weak, ad, ret, mem, rec) = (
            runtime.clone(),
            active.clone(),
            Rc::downgrade(&runtime),
            adapter.clone(),
            retention.clone(),
            membership_cache.clone(),
            reconciling.clone(),
        );
        move || {
            rt.subscribe(Rc::new(move |dirty: DirtySlices| {
                if !act.get() {
                    return;
                }
                let prev_scope = store.scope.try_peek().ok().and_then(|s| s.clone());
                let prev_token = store
                    .snapshot_meta
                    .try_peek()
                    .ok()
                    .and_then(|m| (*m).map(|meta| meta.token));
                store.sync_from_runtime(dirty);
                let Some(rt) = weak.upgrade() else {
                    return;
                };
                if dirty
                    .intersects(DirtySlices::SCOPE | DirtySlices::DOCUMENT | DirtySlices::SELECTION)
                {
                    let Some(_reset) = ReentrancyReset::enter(rec.clone()) else {
                        return;
                    };
                    let (mut sc, mut anc) = (ad.selected_context, ad.anchor_scope);
                    let next_scope = rt.scope();
                    let next_token = rt.with_model(|m| m.accepted.as_ref().map(|s| s.token));
                    if prev_scope != next_scope {
                        sc.set(None);
                        anc.set(None);
                        ad.record_scope_transition(selection::ScopeTransition {
                            previous_scope: prev_scope.clone(),
                            previous_token: prev_token,
                            next_scope: next_scope.clone(),
                            next_token,
                        });
                        if let Some(cleanup) = ad.cleanup.borrow().as_ref().map(|(_, c)| c.clone())
                        {
                            cleanup();
                        }
                        if let Some(scope) = next_scope.as_ref()
                            && let Some(explicit_id) = scope.instance_id.clone()
                            && prev_scope
                                .as_ref()
                                .is_none_or(|prev| prev.document_id != scope.document_id)
                        {
                            let mut preference = store.instance_selection.0;
                            if preference.try_peek().is_ok_and(|current| current.is_none())
                                && let Ok(mut current) = preference.try_write()
                            {
                                *current = Some(instance_selection::Preference {
                                    session_epoch: scope.session_epoch,
                                    document_id: scope.document_id.clone(),
                                    explicit_id,
                                });
                            }
                        }
                    }
                    let (clear_ctx, submit_sel_ids) = rt.with_model(|model| {
                        let clear_ctx = ad.selected_context.try_peek().ok().is_some_and(|s| {
                            s.as_ref().is_some_and(|s| {
                                next_scope.as_ref() != Some(&s.scope)
                                    || !selection::context_is_current(model, &s.scope, &s.context)
                            })
                        });
                        let m = mem.borrow_mut().project(model, |m| SelectionMembership {
                            eligible: selection::eligible_live_ids(m),
                            live: selection::live_board_ids(m),
                        });
                        let key_ctx = if clear_ctx {
                            None
                        } else {
                            ad.selected_context
                                .try_peek()
                                .ok()
                                .and_then(|s| s.clone())
                                .filter(|s| matches!(&s.context, TreeContext::Key { .. }))
                        };
                        let sel_ids = ret.borrow_mut().reconcile(
                            key_ctx.as_ref(),
                            &model.selected_part_ids,
                            &m.eligible,
                            &m.live,
                        );
                        (
                            clear_ctx,
                            (sel_ids != model.selected_part_ids).then_some(sel_ids),
                        )
                    });
                    if clear_ctx {
                        sc.set(None);
                        anc.set(None);
                    }
                    if let Some(part_ids) = submit_sel_ids {
                        anc.set(None);
                        let _ = rt.select_parts(part_ids, vec![], SelectionMode::Replace);
                    }
                    if let Some(scope) = next_scope.as_ref() {
                        let clear_anchor = rt.with_model(|cur| {
                            let m = mem.borrow_mut().project(cur, |m| SelectionMembership {
                                eligible: selection::eligible_live_ids(m),
                                live: selection::live_board_ids(m),
                            });
                            ad.anchor_scope
                                .try_peek()
                                .ok()
                                .and_then(|a| a.clone())
                                .as_ref()
                                == Some(scope)
                                && cur
                                    .selection_anchor_id
                                    .as_ref()
                                    .is_none_or(|a| !m.eligible.contains(a))
                        });
                        if clear_anchor {
                            anc.set(None);
                        }
                    }
                }
            }))
        }
    });
    use_drop({
        let rt = runtime.clone();
        move || {
            active.set(false);
            rt.unsubscribe();
            rt.close();
        }
    });
    let project_browser = use_signal(|| false);
    use_context_provider(|| runtime);
    use_context_provider(|| project_created);
    use_context_provider(|| pending_new_keyboard);
    use_context_provider(|| new_keyboard_error);
    use_context_provider(|| adapter.clone());
    use_context_provider(|| WorkspaceState(workspace));
    use_context_provider(|| library::ProjectBrowserState(project_browser));
    use_context_provider(|| panels);
    use_context_provider(|| instance_selection);
    let requested_workspace_panel = use_signal(|| None::<Workspace>);
    use_context_provider(|| panels::RequestedWorkspacePanel(requested_workspace_panel));
    RuntimeBundle {
        store,
        project_created,
        pending_new_keyboard,
        new_keyboard_error,
        workspace,
        project_browser,
        return_workspace,
    }
}

pub(super) fn use_workbench_appearance() -> (Signal<bool>, LayerVisibility) {
    let hidden = use_signal(BTreeSet::new);
    let modules_hidden = use_signal(pcb_module_footprints::default_hidden_layers);
    let footprints = use_signal(|| false);
    let layers = LayerVisibility {
        hidden,
        modules_hidden,
        footprints,
    };
    use_context_provider(move || layers);
    let pref_warn = use_signal(|| false);
    use_context_provider(|| PreferenceStorageWarning(pref_warn));
    let appearance = use_signal(move || panels::read_appearance_preference(pref_warn));
    let mut sys_app = use_signal(read_system_appearance);
    use_context_provider(|| AppearanceState(appearance));
    let theme = use_signal(move || panels::read_workbench_theme_preference(pref_warn));
    use_context_provider(|| ThemeState(theme));
    let resolved = use_memo(move || {
        let p = appearance();
        if p == "system" { sys_app() } else { p }
    });
    use_context_provider(|| ResolvedAppearance(resolved));
    let _appearance_guard = use_hook(|| {
        Rc::new(
            web_sys::window()
                .and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten())
                .and_then(|q| {
                    let obs = q.clone();
                    DomEventListener::listen(&q, "change", false, move |_| {
                        sys_app.set(if obs.matches() { "dark" } else { "light" })
                    })
                }),
        )
    });
    use_effect(use_reactive((&resolved(), &theme()), move |(eff, th)| {
        if let Some(root) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.document_element())
        {
            let _ = root.set_attribute("data-appearance", eff);
            let _ = root.set_attribute("data-theme", th);
        }
    }));
    use_hook(|| {
        if let Some(d) = web_sys::window().and_then(|w| w.document()) {
            d.set_title("BoardStudio");
        }
    });
    (pref_warn, layers)
}

pub(super) struct HeaderBundle {
    pub(super) project_name: String,
    pub(super) settings_open: Signal<bool>,
    pub(super) palette: command_palette::PaletteState,
    pub(super) on_undo: EventHandler<()>,
    pub(super) on_redo: EventHandler<()>,
    pub(super) on_export: EventHandler<()>,
}

pub(super) fn use_workbench_header(
    store: AppStore,
    workspace: Signal<Workspace>,
    project_browser: Signal<bool>,
) -> HeaderBundle {
    let runtime = store.runtime();
    let (project_name, has_accepted) = match store.document.read().as_ref() {
        Some(doc) => (doc.name.clone(), true),
        None => ("Open project".into(), false),
    };
    let settings_open = use_signal(|| false);
    let palette = command_palette::use_palette_state();
    boardstudio_web_ui_shared::ui::command::use_command_registry();
    library::use_project_tools();
    let (ru, rr) = (runtime.clone(), runtime);
    let on_undo = use_callback(move |()| {
        let _ = ru.undo();
    });
    let on_redo = use_callback(move |()| {
        let _ = rr.redo();
    });
    let on_export = use_callback(move |()| {
        store.toggle_export();
    });
    command_palette::use_navigation_commands(
        workspace,
        project_browser,
        has_accepted,
        on_undo,
        on_redo,
        on_export,
    );
    HeaderBundle {
        project_name,
        settings_open,
        palette,
        on_undo,
        on_redo,
        on_export,
    }
}

fn read_system_appearance() -> &'static str {
    if web_sys::window()
        .and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten())
        .is_some_and(|q| q.matches())
    {
        "dark"
    } else {
        "light"
    }
}
