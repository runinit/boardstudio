use super::header_actions::dismiss_browser;
use super::project_list::{
    KeyboardCardSource, ListStatus, Preview, SavedProjectsState, focus_element_by_selector,
    open_rename_bar, open_saved_project, preview, project_display_name,
};
use super::*;
use crate::demo_projects::{DEMO_PROJECTS, DemoProject, STRESS_DEMO_PROJECTS};
use crate::project_name::{ProjectNameRejection, project_name_resolver};
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_shared::inspector_fields::TextCommitField;
use boardstudio_web_ui_shared::project_menu::close_project_menu;
use boardstudio_web_ui_shared::ui::{
    alert_dialog::{
        AlertDialog, AlertDialogActions, AlertDialogCancel, AlertDialogDescription,
        AlertDialogTitle,
    },
    button::ButtonSize,
    callout::Callout,
    empty::{Empty, EmptyDescription, EmptyTitle},
    field::FieldError,
    icons::{Download, Pencil, Search, Trash2},
    input::InputType,
    input_group::{InputGroup, InputGroupAddon, InputGroupInput},
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use std::{cell::Cell, rc::Rc};

pub(super) fn visible_demo_projects(include_stress: bool) -> Vec<DemoProject> {
    let mut demos = DEMO_PROJECTS.to_vec();
    if include_stress {
        demos.extend(STRESS_DEMO_PROJECTS);
    }
    demos
}

#[component]
fn LibraryPreview(preview: Option<Preview>, fallback: String) -> Element {
    let empty_cls = "project-card-preview content-center gap-2 text-muted-foreground text-xs [&_svg]:!w-[28px] [&_svg]:!h-[28px] [&_svg]:justify-self-center";
    match preview {
        Some(p) if !p.keys.is_empty() => rsx! {
            div { class: "project-card-preview",
                svg { view_box: "{p.left} {p.top} {p.width} {p.height}", "aria-hidden": "true",
                    for k in &p.keys {
                        rect { key: "{k.id}", transform: "translate({k.x} {k.y}) rotate({k.angle})",
                            x: "{-k.width / 2.0}", y: "{-k.height / 2.0}", width: "{k.width}", height: "{k.height}", rx: "2" }
                    }
                }
            }
        },
        other => rsx! {
            div { class: "{empty_cls}",
                svg { class: "fill-none stroke-current stroke-[1.5] [stroke-linecap:round] [stroke-linejoin:round]", view_box: "0 0 20 20", "aria-hidden": "true",
                    path { d: "M2 5h16v11H2ZM5 8h.1M8 8h.1M11 8h.1M14 8h.1M5 11h.1M8 11h.1M11 11h.1M14 11h.1M6 14h8" }
                }
                span { if other.is_some() { "No keys placed" } else { "{fallback}" } }
            }
        },
    }
}

#[component]
fn KeyboardCard(document: KeyboardCardSource, current: bool, rename_open: Signal<bool>) -> Element {
    let doc = document.0;
    let store = boardstudio_web_ui_model::use_app_store();
    let browser = try_use_context::<ProjectBrowserState>();
    let mut pending_delete = use_context::<Signal<Option<Arc<ProjectDoc>>>>();
    let name = project_display_name(&doc);
    let p = preview(&doc);
    let action_name = format!("Open {name}");
    let detail = match &p {
        None => "Open to check this keyboard".into(),
        Some(p) if doc.boards.len() > 1 => {
            format!("{} keys · {} boards", p.keys.len(), doc.boards.len())
        }
        Some(p) => format!("{} keys · Single board", p.keys.len()),
    };
    let (open_id, del_doc, del_id, del_name) =
        (doc.id.clone(), doc.clone(), doc.id.clone(), name.clone());
    rsx! {
        article { class: "project-card", "data-current": current.then_some("true"), "data-project-id": "{doc.id}",
            Button {
                variant: ButtonVariant::Ghost, class: "project-card-main", button_type: "button",
                aria_label: "{action_name}", aria_current: current.then_some("true".to_owned()),
                onclick: move |_| open_saved_project(&store.runtime(), current, &open_id, browser),
                LibraryPreview { preview: p, fallback: "Preview unavailable".to_owned() }
                span { class: "project-card-title", "{name}" }
                span { class: "project-card-meta",
                    span { "{detail}" }
                    if current { span { class: "text-primary font-medium", "Current" } }
                }
            }
            div { class: "project-card-actions",
                if current {
                    Tooltip {
                        TooltipTrigger { r#as: move |attrs: Vec<Attribute>| rsx! { Button { attributes: attrs, variant: ButtonVariant::Ghost, size: ButtonSize::Icon, button_type: "button", aria_label: "Rename project", onclick: move |_| open_rename_bar(rename_open), Pencil { class: "size-3.5" } } } }
                        TooltipContent { "Rename project" }
                    }
                    Tooltip {
                        TooltipTrigger { r#as: move |attrs: Vec<Attribute>| rsx! { Button { attributes: attrs, variant: ButtonVariant::Ghost, size: ButtonSize::Icon, button_type: "button", aria_label: "Save project copy", onclick: move |_| store.runtime().export_project_copy(), Download { class: "size-3.5" } } } }
                        TooltipContent { "Save project copy" }
                    }
                }
                Tooltip {
                    TooltipTrigger { r#as: move |mut attrs: Vec<Attribute>| {
                        let del_doc = del_doc.clone();
                        attrs.push(Attribute::new("data-project-id", del_id.clone(), None, false));
                        rsx! {
                            Button { attributes: attrs, variant: ButtonVariant::Ghost, size: ButtonSize::Icon, button_type: "button",
                                aria_label: format!("Delete {del_name}"), aria_haspopup: "dialog", aria_controls: "library-project-delete",
                                aria_expanded: pending_delete().as_ref().is_some_and(|p| p.id == del_id),
                                onclick: move |_| pending_delete.set(Some(del_doc.clone())),
                                Trash2 { class: "size-3.5" }
                            }
                        }
                    } }
                    TooltipContent { "Delete {name}" }
                }
            }
        }
    }
}

#[component]
fn DemoCard(demo: DemoProject) -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    let browser = try_use_context::<ProjectBrowserState>();
    let doc = use_hook(|| demo.document().map(Arc::new));
    let card_preview = use_hook(|| doc.as_ref().ok().and_then(|d| preview(d)));
    rsx! {
        article { class: "library-demo-card",
            LibraryPreview { preview: card_preview.clone(), fallback: demo.name.to_owned() }
            div { class: "min-w-0",
                h3 { class: "project-card-title !mt-0", "{demo.name}" }
                p { class: "project-card-meta !mt-0.5", "{demo.summary}" }
            }
            Button { variant: ButtonVariant::Secondary, size: ButtonSize::Sm, class: "w-full mt-auto", onclick: move |_| {
                let rt = store.runtime();
                match doc.as_ref().map(|d| (**d).clone()).map_err(Clone::clone).and_then(|doc| rt.open_demo_copy(doc)) {
                    Ok(()) => { close_project_menu(); dismiss_browser(browser); }
                    Err(err) => rt.report(err),
                }
            }, "Open demo copy" }
        }
    }
}

#[component]
pub(super) fn DemoTray(mut open: Signal<bool>) -> Element {
    let include_stress = try_use_context::<StressFixturesEnabled>().is_some_and(|flag| flag.0);
    let demos = visible_demo_projects(include_stress);
    rsx! {
        div { id: "library-demo-tray", role: "region", class: "library-demo-tray", aria_label: "Demo keyboards",
            div { class: "library-demo-tray-head",
                h2 { "Try a demo keyboard" }
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, button_type: "button", onclick: move |_| open.set(false), "Hide" }
            }
            div { class: "library-demo-grid",
                for demo in demos { DemoCard { key: "{demo.name}", demo } }
            }
            div { class: "mt-2.5", Callout { "These examples demonstrate layout only. Add and verify hardware before fabrication." } }
        }
    }
}

pub(super) fn saved_projects_section(
    saved_count: usize,
    status: ListStatus,
    cards: Vec<(KeyboardCardSource, bool)>,
    mut search_query: Signal<String>,
    mut on_retry: impl FnMut() + 'static,
    rename_open: Signal<bool>,
) -> Element {
    let query = search_query();
    rsx! {
        if saved_count > 0 {
            div { class: "library-search",
                InputGroup {
                    InputGroupAddon { Search {} }
                    InputGroupInput { r#type: InputType::Search, aria_label: "Search saved keyboards", placeholder: "Search projects", value: "{query}", oninput: move |e: FormEvent| search_query.set(e.value()) }
                }
                if !query.is_empty() { Button { variant: ButtonVariant::Secondary, button_type: "button", onclick: move |_| search_query.set(String::new()), "Clear search" } }
            }
        }
        if status == ListStatus::Loading { p { role: "status", class: "flex items-center gap-2 text-sm text-muted-foreground", Spinner {} "Loading saved keyboards…" } }
        if status == ListStatus::Failed {
            Alert { variant: AlertVariant::Destructive, "Saved keyboards could not be loaded. "
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| on_retry(), "Try again" }
            }
        }
        if !cards.is_empty() {
            div { class: "project-grid", id: "projectGrid",
                for (doc, is_cur) in cards {
                    KeyboardCard { key: "{doc.0.id}", document: doc, current: is_cur, rename_open }
                }
            }
        } else if status == ListStatus::Ready && query.trim().is_empty() {
            Empty { class: "grid justify-items-center gap-4 py-[18px] px-5 text-center",
                EmptyTitle { "No keyboards yet" }
                EmptyDescription { "Start a new project, import a .boardstudio file, or open one of the demos above." }
            }
        } else if !query.trim().is_empty() {
            p { class: "my-3.5 text-muted-foreground text-[13px]", "No keyboards match your search." }
        }
    }
}

#[component]
pub(super) fn RenameProjectBar(
    project_id: String,
    current_name: String,
    mounted: Rc<Cell<bool>>,
    mut rename_open: Signal<bool>,
) -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    let mut name_failure = use_signal(|| None::<String>);
    let owner = (*store.snapshot_meta.read())
        .map(|m| boardstudio_web_ui_model::ScopedOwner::for_document(m.session_epoch, project_id));
    let mut close_rename = move || {
        rename_open.set(false);
        name_failure.set(None);
        focus_element_by_selector("[aria-label='Rename project']");
    };
    rsx! {
        div { class: "library-rename-bar",
            div { class: "min-w-[220px] flex-1",
                TextCommitField {
                    label: "Project name".to_owned(), aria_label: "Project name", value: current_name,
                    on_commit: move |val: String| {
                        let Some(owner) = &owner else { return; };
                        let runtime = store.runtime();
                        match project_name_resolver(&runtime, owner, &mounted, &val) {
                            Ok(resolver) => {
                                let err = runtime.commit("project-name", resolver).err();
                                if err.is_none() {
                                    close_rename();
                                } else {
                                    name_failure.set(err);
                                }
                            }
                            Err(ProjectNameRejection::OwnerChanged) => runtime.report("Project changed while renaming; the project name was not changed."),
                            Err(_) => {}
                        }
                    }
                }
            }
            Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, button_type: "button", onclick: move |_| close_rename(), "Done" }
            if let Some(msg) = name_failure() { div { id: "library-project-name-error", class: "w-full", FieldError { "{msg}" } } }
        }
    }
}

pub(super) fn unreadable_projects_list(
    store: AppStore,
    unreadable: &[UnreadableProject],
    mut pending_unreadable: Signal<Option<UnreadableProject>>,
) -> Element {
    rsx! {
        for rec in unreadable {
            Alert { variant: AlertVariant::Destructive, class: "mt-3 text-xs",
                strong { "Unreadable saved keyboard: {rec.label}" }
                p { "{rec.error}" }
                Button { variant: ButtonVariant::Secondary, button_type: "button", onclick: { let k = rec.key.clone(); move |_| store.runtime().download_raw_project(k.clone()) }, "Download raw saved data (JSON only)" }
                Button { variant: ButtonVariant::Destructive, button_type: "button", onclick: { let rec = rec.clone(); move |_| pending_unreadable.set(Some(rec.clone())) }, "Delete unreadable keyboard…" }
            }
        }
    }
}

fn run_delete(
    mut deleting: Signal<bool>,
    mut error: Signal<String>,
    list: SavedProjectsState,
    op: impl std::future::Future<Output = Result<(), String>> + 'static,
    on_ok: impl FnOnce() + 'static,
) {
    if deleting() {
        return;
    }
    deleting.set(true);
    error.set(String::new());
    spawn(async move {
        let res = op.await;
        if !list.mounted.get() {
            return;
        }
        match res {
            Ok(()) => {
                on_ok();
                list.reload();
                focus_element_by_selector("[type=search][aria-label='Search saved keyboards']");
            }
            Err(msg) => error.set(msg),
        }
        deleting.set(false);
    });
}

#[component]
pub(super) fn LibraryDeleteDialogs(
    list: SavedProjectsState,
    mut pending_delete: Signal<Option<Arc<ProjectDoc>>>,
    mut pending_unreadable: Signal<Option<UnreadableProject>>,
) -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    let deleting = use_signal(|| false);
    let mut delete_error = use_signal(String::new);
    let deleting_unreadable = use_signal(|| false);
    let mut unreadable_err = use_signal(String::new);
    let (del_list, unr_list) = (list.clone(), list);
    let project_title = pending_delete()
        .map(|p| format!("Delete “{}”?", project_display_name(&p)))
        .unwrap_or_else(|| "Delete keyboard?".into());

    rsx! {
        AlertDialog { id: Some("library-project-delete".to_owned()), open: pending_delete().is_some(),
            on_open_change: move |o: bool| if !o && !deleting() { pending_delete.set(None); delete_error.set(String::new()); },
            AlertDialogTitle { "{project_title}" }
            AlertDialogDescription { "This removes the keyboard saved in this browser. This cannot be undone." }
            if !delete_error().is_empty() { Alert { variant: AlertVariant::Destructive, "{delete_error()}" } }
            AlertDialogActions {
                AlertDialogCancel { attributes: vec![Attribute::new("disabled", deleting(), None, false)], "Cancel" }
                Button { variant: ButtonVariant::Destructive, button_type: "button", disabled: deleting(), onclick: move |_| {
                    if let Some(proj) = pending_delete() {
                        let (rt, list, id) = (store.runtime(), del_list.clone(), proj.id.clone());
                        run_delete(deleting, delete_error, list.clone(), async move {
                            rt.delete_saved_project(id).await.map_err(|_| "This keyboard could not be deleted. Try again.".to_owned())
                        }, move || {
                            let mut saved = list.saved;
                            saved.write().retain(|s| s.id != proj.id);
                            pending_delete.set(None);
                        });
                    }
                }, if deleting() { "Deleting…" } else { "Delete keyboard" } }
            }
        }
        AlertDialog { id: Some("library-unreadable-delete".to_owned()), open: pending_unreadable().is_some(),
            on_open_change: move |o: bool| if !o && !deleting_unreadable() { pending_unreadable.set(None); unreadable_err.set(String::new()); },
            AlertDialogTitle { "Delete unreadable keyboard?" }
            AlertDialogDescription { "Permanently delete this unreadable saved keyboard? This cannot be undone." }
            if !unreadable_err().is_empty() { Alert { variant: AlertVariant::Destructive, "{unreadable_err()}" } }
            AlertDialogActions {
                AlertDialogCancel { attributes: vec![Attribute::new("disabled", deleting_unreadable(), None, false)], "Cancel" }
                Button { variant: ButtonVariant::Destructive, button_type: "button", disabled: deleting_unreadable(), onclick: move |_| {
                    if let Some(rec) = pending_unreadable() {
                        let rt = store.runtime();
                        run_delete(deleting_unreadable, unreadable_err, unr_list.clone(), async move {
                            rt.store.delete_unreadable_by_key(&rec).await.map_err(|e| format!("The unreadable keyboard was kept: {e}"))
                        }, move || pending_unreadable.set(None));
                    }
                }, if deleting_unreadable() { "Deleting…" } else { "Delete unreadable keyboard" } }
            }
        }
    }
}
