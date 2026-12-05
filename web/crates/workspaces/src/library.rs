use super::demo_projects::{DEMO_PROJECTS, DemoProject, STRESS_DEMO_PROJECTS};
use crate::project_name::{ProjectNameRejection, project_name_resolver};
use crate::runtime::Runtime;
use boardstudio_model::model::{PartKind, ProjectDoc};
use boardstudio_web_host::project_listing::UnreadableProject;
use boardstudio_web_ui_model::state::{PendingNewKeyboard, SetupGuideRequest};
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::inspector_fields::TextCommitField;
use boardstudio_web_ui_shared::project_menu::close_project_menu;
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    alert_dialog::{
        AlertDialog, AlertDialogActions, AlertDialogCancel, AlertDialogDescription,
        AlertDialogTitle,
    },
    button::{Button, ButtonSize, ButtonVariant},
    callout::Callout,
    empty::{Empty, EmptyDescription, EmptyTitle},
    field::FieldError,
    input::{Input, InputType},
    input_group::{InputGroup, InputGroupAddon, InputGroupInput},
    spinner::Spinner,
    tooltip::{Tooltip, TooltipContent, TooltipTrigger},
};
use dioxus::prelude::*;
use std::{cell::Cell, rc::Rc, sync::Arc};

mod header_actions;
pub use header_actions::{ProjectHeaderMenu, use_project_tools};

/// Context flag enabling opt-in stress demo fixtures (`?fixtures=stress`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StressFixturesEnabled(pub bool);

/// Returns `true` when the URL query string opts into stress demo fixtures
/// (`?fixtures=stress`, or `stress` inside a comma-separated `fixtures` value).
pub fn stress_fixtures_enabled(search: &str) -> bool {
    let query = search.strip_prefix('?').unwrap_or(search);
    query.split('&').any(|pair| {
        let Some((key, value)) = pair.split_once('=') else {
            return false;
        };
        key == "fixtures"
            && value
                .split(',')
                .any(|item| item.eq_ignore_ascii_case("stress"))
    })
}

fn visible_demo_projects(include_stress: bool) -> Vec<DemoProject> {
    let mut demos = DEMO_PROJECTS.to_vec();
    if include_stress {
        demos.extend(STRESS_DEMO_PROJECTS);
    }
    demos
}

#[derive(Clone, PartialEq)]
enum ProjectTool {
    Rename(String),
    Demo,
}

#[derive(Clone, Copy)]
struct ProjectToolRequest(Signal<Option<ProjectTool>>);

/// Presentation-only browser visibility. The editor remains mounted while browsing.
#[derive(Clone, Copy)]
pub struct ProjectBrowserState(pub Signal<bool>);

/// Live saved-project list shared between `Library` and `LibrarySidePanel`.
/// The shell provides this above both so the side panel derives its Recent
/// list directly without a duplicate `list_projects()` fetch.
#[derive(Clone, Copy)]
pub struct LibrarySavedProjects(pub Signal<Vec<Arc<ProjectDoc>>>);

#[derive(Clone, Copy, PartialEq)]
enum ListStatus {
    Loading,
    Ready,
    Failed,
}

#[derive(Clone, PartialEq)]
struct PreviewKey {
    id: String,
    x: f64,
    y: f64,
    angle: f64,
    width: f64,
    height: f64,
}

#[derive(Clone, PartialEq)]
struct Preview {
    keys: Vec<PreviewKey>,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

fn project_display_name(doc: &ProjectDoc) -> String {
    if doc.name.trim().is_empty() {
        "Untitled keyboard".into()
    } else {
        doc.name.clone()
    }
}

fn matches_project_search(doc: &ProjectDoc, query: &str) -> bool {
    let q = query.trim();
    q.is_empty()
        || project_display_name(doc)
            .to_lowercase()
            .contains(&q.to_lowercase())
}

fn focus_element_by_selector(selector: &'static str) {
    spawn(async move {
        boardstudio_web_runtime::platform::sleep(0).await;
        if let Some(el) = dom::query(selector) {
            dom::focus(&el);
        }
    });
}

fn count_switch_keys(doc: &ProjectDoc) -> usize {
    doc.parts
        .iter()
        .filter(|part| {
            doc.definitions
                .iter()
                .find(|d| d.id == part.definition_id)
                .is_some_and(|d| d.kind == PartKind::Switch)
        })
        .count()
}

fn preview(doc: &ProjectDoc) -> Option<Preview> {
    let mut keys = Vec::new();
    for part in &doc.parts {
        let def = doc.definitions.iter().find(|d| d.id == part.definition_id);
        if !def.is_some_and(|d| d.kind == PartKind::Switch) {
            continue;
        }
        let (width, height) = part
            .keycap
            .or_else(|| def.and_then(|d| d.keycap))
            .map_or((18.0, 18.0), |s| (s.x, s.y));
        let k = PreviewKey {
            id: part.id.clone(),
            x: part.pose.at.x,
            y: -part.pose.at.y,
            angle: -part.pose.rotation,
            width,
            height,
        };
        if ![k.x, k.y, k.angle, k.width, k.height]
            .into_iter()
            .all(f64::is_finite)
            || k.width <= 0.0
            || k.height <= 0.0
        {
            return None;
        }
        keys.push(k);
    }
    if keys.is_empty() {
        return Some(Preview {
            keys,
            left: 0.0,
            top: 0.0,
            width: 0.0,
            height: 0.0,
        });
    }
    let (mut l, mut t, mut r, mut b) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for k in &keys {
        let a = k.angle.to_radians();
        let dx = (a.cos().abs() * k.width + a.sin().abs() * k.height) / 2.0;
        let dy = (a.sin().abs() * k.width + a.cos().abs() * k.height) / 2.0;
        (l, t, r, b) = (
            l.min(k.x - dx),
            t.min(k.y - dy),
            r.max(k.x + dx),
            b.max(k.y + dy),
        );
    }
    let (left, top, width, height) = (l - 8.0, t - 8.0, r - l + 16.0, b - t + 16.0);
    ([left, top, width, height].into_iter().all(f64::is_finite) && width > 0.0 && height > 0.0)
        .then_some(Preview {
            keys,
            left,
            top,
            width,
            height,
        })
}

fn sort_saved(docs: &mut [ProjectDoc]) {
    docs.sort_unstable_by(|l, r| {
        project_display_name(l)
            .to_lowercase()
            .cmp(&project_display_name(r).to_lowercase())
            .then_with(|| l.id.cmp(&r.id))
    });
}

#[derive(Clone)]
struct KeyboardCardSource(Arc<ProjectDoc>);
impl PartialEq for KeyboardCardSource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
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
fn KeyboardCard(
    document: KeyboardCardSource,
    current: bool,
    on_open: Callback<Arc<ProjectDoc>>,
    on_rename: Callback<Arc<ProjectDoc>>,
) -> Element {
    let doc = document.0;
    let runtime = boardstudio_web_ui_model::use_app_store().runtime();
    let mut pending_delete = use_context::<Signal<Option<Arc<ProjectDoc>>>>();
    let name = project_display_name(&doc);
    let p = preview(&doc);
    let action_name = format!("Open {name}");
    let detail = match &p {
        None => "Open to check this keyboard".into(),
        Some(p) => format!(
            "{} keys · {}",
            p.keys.len(),
            if doc.boards.len() > 1 {
                format!("{} boards", doc.boards.len())
            } else {
                "Single board".into()
            }
        ),
    };
    let (open_doc, rename_doc, del_doc, del_id, del_name) = (
        doc.clone(),
        doc.clone(),
        doc.clone(),
        doc.id.clone(),
        name.clone(),
    );
    rsx! {
        article { class: "project-card", "data-current": current.then_some("true"), "data-project-id": "{doc.id}",
            Button {
                variant: ButtonVariant::Ghost,
                class: "project-card-main",
                button_type: "button",
                aria_label: "{action_name}",
                aria_current: current.then_some("true".to_owned()),
                onclick: move |_| on_open.call(open_doc.clone()),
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
                        TooltipTrigger { r#as: move |attrs: Vec<Attribute>| {
                            let rename_doc = rename_doc.clone();
                            rsx! {
                                Button { attributes: attrs, variant: ButtonVariant::Ghost, size: ButtonSize::Icon, button_type: "button",
                                    aria_label: "Rename project",
                                    onclick: move |_| on_rename.call(rename_doc.clone()),
                                    boardstudio_web_ui_shared::ui::icons::Pencil { class: "size-3.5" }
                                }
                            }
                        } }
                        TooltipContent { "Rename project" }
                    }
                    Tooltip {
                        TooltipTrigger { r#as: move |attrs: Vec<Attribute>| {
                            let rt = runtime.clone();
                            rsx! {
                                Button { attributes: attrs, variant: ButtonVariant::Ghost, size: ButtonSize::Icon, button_type: "button",
                                    aria_label: "Save project copy",
                                    onclick: move |_| rt.export_project_copy(),
                                    boardstudio_web_ui_shared::ui::icons::Download { class: "size-3.5" }
                                }
                            }
                        } }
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
                                boardstudio_web_ui_shared::ui::icons::Trash2 { class: "size-3.5" }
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
    let runtime = boardstudio_web_ui_model::use_app_store().runtime();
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
                match doc
                    .as_ref()
                    .map(|d| (**d).clone())
                    .map_err(Clone::clone)
                    .and_then(|doc| runtime.open_demo_copy(doc))
                {
                    Ok(()) => { close_project_menu(); dismiss_browser(browser); }
                    Err(err) => runtime.report(err),
                }
            }, "Open demo copy" }
        }
    }
}

#[component]
fn DemoTray(mut open: Signal<bool>) -> Element {
    let include_stress = try_use_context::<StressFixturesEnabled>().is_some_and(|flag| flag.0);
    let demos = visible_demo_projects(include_stress);
    rsx! {
        div { id: "library-demo-tray", role: "region", class: "library-demo-tray", aria_label: "Demo keyboards",
            div { class: "library-demo-tray-head",
                h2 { "Try a demo keyboard" }
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, button_type: "button", onclick: move |_| open.set(false), "Hide" }
            }
            div { class: "library-demo-grid",
                for demo in demos {
                    DemoCard { key: "{demo.name}", demo }
                }
            }
            div { class: "mt-2.5",
                Callout { "These examples demonstrate layout only. Add and verify hardware before fabrication." }
            }
        }
    }
}

fn dismiss_browser(browser: Option<ProjectBrowserState>) {
    if let Some(mut open) = browser {
        open.0.set(false);
    }
}

fn start_new_keyboard(
    runtime: Rc<Runtime>,
    browser: Option<ProjectBrowserState>,
    mut pending_new: Signal<Option<PendingNewKeyboard>>,
    mut new_error: Signal<String>,
) {
    close_project_menu();
    dismiss_browser(browser);
    if pending_new().is_some() {
        return;
    }
    new_error.set(String::new());
    match runtime.create_new_keyboard() {
        Ok((project_id, outcome)) => pending_new.set(Some(PendingNewKeyboard {
            project_id,
            outcome,
        })),
        Err(error) => new_error.set(error),
    }
}

#[component]
pub fn Library(
    project_menu: bool,
    #[props(default)] menu_page: Option<Signal<super::ProjectMenuPage>>,
) -> Element {
    let _ = (project_menu, menu_page);
    let store = boardstudio_web_ui_model::use_app_store();
    let runtime = store.runtime();
    let browser = try_use_context::<ProjectBrowserState>();
    let mut guide_request = use_context::<Signal<Option<SetupGuideRequest>>>();
    let pending_new = use_context::<Signal<Option<PendingNewKeyboard>>>();
    let new_error = use_context::<Signal<String>>();
    let mut guide_counter = use_signal(|| 0_u64);
    let mut rename_open = use_signal(|| false);
    let mut demo_open = use_signal(|| false);
    let auto_opened_demos = use_hook(|| Rc::new(Cell::new(false)));
    let mut name_failure = use_signal(|| None::<String>);
    let shared_saved = try_use_context::<LibrarySavedProjects>();
    let saved_local = use_signal(Vec::<Arc<ProjectDoc>>::new);
    let mut saved = shared_saved.map(|s| s.0).unwrap_or(saved_local);
    let mut unreadable = use_signal(Vec::<UnreadableProject>::new);
    let mut search_query = use_signal(String::new);
    let mut pending_delete = use_signal(|| None::<Arc<ProjectDoc>>);
    let mut deleting = use_signal(|| false);
    let mut delete_error = use_signal(String::new);
    let mut pending_unreadable = use_signal(|| None::<UnreadableProject>);
    let mut deleting_unreadable = use_signal(|| false);
    let mut unreadable_err = use_signal(String::new);
    use_context_provider(|| pending_delete);
    let mut status = use_signal(|| ListStatus::Loading);
    let mut retry = use_signal(|| 0_u64);
    let retry_value = retry();
    let generation = use_hook(|| Rc::new(Cell::new(0_u64)));
    let mounted = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let m = mounted.clone();
        move || m.set(false)
    });

    let current = store.document.read().as_ref().map(|d| d.0.clone());
    let current_id = current.as_ref().map(|d| d.id.clone());
    let meta = *store.snapshot_meta.read();
    let name_owner = meta.zip(current.as_ref()).map(|(m, doc)| {
        boardstudio_web_ui_model::ScopedOwner::for_document(m.session_epoch, doc.id.clone())
    });
    let tool_request = try_use_context::<ProjectToolRequest>();
    use_effect({
        let rt = runtime.clone();
        move || {
            let Some(mut req) = tool_request else {
                return;
            };
            let Some(tool) = req.0() else {
                return;
            };
            req.0.set(None);
            match tool {
                ProjectTool::Rename(id) => {
                    let cur = store.document.peek().as_ref().map(|d| d.0.clone());
                    if let Some(cur) = cur
                        && cur.id == id
                        && rt.with_model(|m| {
                            m.accepted.as_ref().is_some_and(|s| s.document.id == id)
                        })
                    {
                        rename_open.set(true);
                        focus_element_by_selector("[aria-label='Project name']");
                    }
                }
                ProjectTool::Demo => demo_open.set(true),
            }
        }
    });
    let list_id = current_id.clone();
    let (list_rt, list_gen, list_m) = (runtime.clone(), generation.clone(), mounted.clone());
    use_effect(use_reactive!(|list_id, retry_value| {
        let _ = (&list_id, retry_value);
        let Some(g) = list_gen.get().checked_add(1) else {
            status.set(ListStatus::Failed);
            return;
        };
        list_gen.set(g);
        status.set(ListStatus::Loading);
        let (rt, m, gens, req_id, auto_demos) = (
            list_rt.clone(),
            list_m.clone(),
            list_gen.clone(),
            list_id.clone(),
            auto_opened_demos.clone(),
        );
        spawn(async move {
            let res = rt.store.list_projects().await;
            let latest = rt.with_model(|m| m.accepted.as_ref().map(|s| s.document.id.clone()));
            if !m.get() || gens.get() != g || latest != req_id {
                return;
            }
            match res {
                Ok(listing) => {
                    unreadable.set(listing.unreadable);
                    let mut docs = listing.documents;
                    sort_saved(&mut docs);
                    let empty = docs.is_empty() && req_id.is_none();
                    saved.set(docs.into_iter().map(Arc::new).collect());
                    if empty && !auto_demos.replace(true) {
                        demo_open.set(true);
                    }
                    status.set(ListStatus::Ready);
                }
                Err(_) => status.set(ListStatus::Failed),
            }
        });
    }));

    let mut cards: Vec<(Arc<ProjectDoc>, bool)> = Vec::new();
    if let Some(cur) = &current {
        cards.push((Arc::clone(cur), true));
        cards.extend(
            saved
                .read()
                .iter()
                .filter(|d| d.id != cur.id)
                .map(|d| (Arc::clone(d), false)),
        );
    } else {
        cards.extend(saved.read().iter().map(|d| (Arc::clone(d), false)));
    }
    let saved_count = cards.len();
    let show_demos = demo_open();
    let query = search_query();
    cards.retain(|(d, _)| matches_project_search(d, &query));
    let storage_readiness = store.status.read().storage_readiness.clone();
    let import_disabled = !matches!(storage_readiness, Ok(true));
    let (new_rt, import_rt, open_rt, del_rt, del_unr_rt, rename_rt) = (
        runtime.clone(),
        runtime.clone(),
        runtime.clone(),
        runtime.clone(),
        runtime.clone(),
        runtime.clone(),
    );
    let (del_m, unr_m, rename_m) = (mounted.clone(), mounted.clone(), mounted.clone());
    let (retry_gen, del_gen) = (generation.clone(), generation.clone());
    let current_id_for_open = current_id.clone();
    let on_open = use_callback(move |doc: Arc<ProjectDoc>| {
        if current_id_for_open.as_deref() != Some(doc.id.as_str()) {
            open_rt.open_saved(doc.id.clone());
        }
        dismiss_browser(browser);
    });
    let on_rename = use_callback(move |_doc: Arc<ProjectDoc>| {
        rename_open.set(true);
        focus_element_by_selector("[aria-label='Project name']");
    });
    rsx! {
        section { id: "m1-library-landing-content", "aria-label": "Your keyboards",
            if let Err(err) = &storage_readiness { p { role: "alert", class: "mb-3 text-sm text-destructive", "{err}" } }
            header { class: "library-head",
                div {
                    h1 { "Project library" }
                    p {
                        if saved_count == 1 {
                            "1 saved keyboard · stored in this browser"
                        } else {
                            "{saved_count} saved keyboards · stored in this browser"
                        }
                    }
                }
                div { class: "library-actions", role: "group", "aria-label": "Start a keyboard project",
                    Button {
                        variant: ButtonVariant::Default,
                        button_type: "button",
                        aria_label: "Create new keyboard",
                        disabled: pending_new().is_some(),
                        onclick: move |_| start_new_keyboard(new_rt.clone(), browser, pending_new, new_error),
                        boardstudio_web_ui_shared::ui::icons::Plus {}
                        "New keyboard"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        aria_label: "Import project",
                        disabled: import_disabled,
                        onclick: move |_| {
                            if let Some(input) = dom::get_element_by_id("library-import-file") { dom::click(&input); }
                        },
                        "Import…"
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        button_type: "button",
                        aria_expanded: show_demos,
                        aria_controls: "library-demo-tray",
                        onclick: move |_| demo_open.set(!demo_open()),
                        "Try a demo"
                    }
                    if let Some(pid) = current_id.clone() {
                        Button {
                            variant: ButtonVariant::Ghost,
                            button_type: "button",
                            onclick: move |_| {
                                guide_counter += 1;
                                guide_request.set(Some(SetupGuideRequest { project_id: pid.clone(), request_id: format!("{pid}-guide-{}", guide_counter()), start_at_project: false }));
                                dismiss_browser(browser);
                            },
                            "Setup guide"
                        }
                    }
                    Input { id: "library-import-file", hidden: true, class: "hidden", r#type: InputType::File, accept: ".boardstudio", disabled: import_disabled, onchange: move |e: FormEvent| {
                        if let Some(file) = e.files().into_iter().next() {
                            let rt = import_rt.clone();
                            spawn(async move {
                                match file.read_bytes().await {
                                    Ok(bytes) => rt.import_project_bytes(bytes.to_vec()),
                                    Err(error) => rt.report(format!("Import read failed: {error}")),
                                }
                            });
                            dismiss_browser(browser);
                        }
                        if let Some(input) = dom::get_element_by_id("library-import-file") { dom::clear_input_value(&input); }
                    } }
                }
            }
            if rename_open() {
                if let Some(doc) = current.as_ref() {
                    div { class: "library-rename-bar",
                        div { class: "min-w-[220px] flex-1",
                            TextCommitField {
                                label: "Project name".to_owned(), aria_label: "Project name", value: doc.name.clone(),
                                on_commit: {
                                    let (rt, owner, m) = (rename_rt.clone(), name_owner.clone(), rename_m.clone());
                                    move |val: String| {
                                        let Some(owner) = &owner else { return; };
                                        match project_name_resolver(&rt, owner, &m, &val) {
                                            Ok(resolver) => {
                                                let err = rt.commit("project-name", resolver).err();
                                                if err.is_none() {
                                                    rename_open.set(false);
                                                    focus_element_by_selector("[aria-label='Rename project']");
                                                }
                                                name_failure.set(err);
                                            }
                                            Err(ProjectNameRejection::OwnerChanged) => rt.report("Project changed while renaming; the project name was not changed."),
                                            Err(_) => {}
                                        }
                                    }
                                }
                            }
                        }
                        Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, button_type: "button", onclick: move |_| {
                            rename_open.set(false);
                            name_failure.set(None);
                            focus_element_by_selector("[aria-label='Rename project']");
                        }, "Done" }
                        if let Some(msg) = name_failure() { div { id: "library-project-name-error", class: "w-full", FieldError { "{msg}" } } }
                    }
                }
            }
            if show_demos {
                DemoTray { open: demo_open }
            }
            if saved_count > 0 {
                div { class: "library-search",
                    InputGroup {
                        InputGroupAddon { boardstudio_web_ui_shared::ui::icons::Search {} }
                        InputGroupInput { r#type: InputType::Search, aria_label: "Search saved keyboards", placeholder: "Search projects", value: "{query}", oninput: move |e: FormEvent| search_query.set(e.value()) }
                    }
                    if !query.is_empty() { Button { variant: ButtonVariant::Secondary, button_type: "button", onclick: move |_| search_query.set(String::new()), "Clear search" } }
                }
            }
            if status() == ListStatus::Loading { p { role: "status", class: "flex items-center gap-2 text-sm text-muted-foreground", Spinner {} "Loading saved keyboards…" } }
            if status() == ListStatus::Failed {
                Alert { variant: AlertVariant::Destructive, "Saved keyboards could not be loaded. "
                    Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| { if let Some(g) = retry_gen.get().checked_add(1) { retry_gen.set(g); retry += 1; } }, "Try again" }
                }
            }
            if !cards.is_empty() {
                div { class: "project-grid", id: "projectGrid",
                    for (doc, is_cur) in cards {
                        KeyboardCard {
                            key: "{doc.id}",
                            document: KeyboardCardSource(doc),
                            current: is_cur,
                            on_open,
                            on_rename,
                        }
                    }
                }
            } else if status() == ListStatus::Ready && query.trim().is_empty() {
                Empty { class: "grid justify-items-center gap-4 py-[18px] px-5 text-center",
                    EmptyTitle { "No keyboards yet" }
                    EmptyDescription { "Start a new project, import a .boardstudio file, or open one of the demos above." }
                }
            } else if !query.trim().is_empty() {
                p { class: "my-3.5 text-muted-foreground text-[13px]", "No keyboards match your search." }
            }
            for rec in unreadable() {
                Alert { variant: AlertVariant::Destructive, class: "mt-3 text-xs",
                    strong { "Unreadable saved keyboard: {rec.label}" }
                    p { "{rec.error}" }
                    Button { variant: ButtonVariant::Secondary, button_type: "button", onclick: { let (rt, k) = (runtime.clone(), rec.key.clone()); move |_| rt.download_raw_project(k.clone()) }, "Download raw saved data (JSON only)" }
                    Button { variant: ButtonVariant::Destructive, button_type: "button", onclick: move |_| { unreadable_err.set(String::new()); pending_unreadable.set(Some(rec.clone())); }, "Delete unreadable keyboard…" }
                }
            }
            p { class: "library-foot-note", "Projects are saved in this browser. Download a .boardstudio copy to move or back them up." }
            AlertDialog { id: Some("library-project-delete".to_owned()), open: pending_delete().is_some(),
                on_open_change: move |o: bool| if !o && !deleting() { pending_delete.set(None); delete_error.set(String::new()); },
                AlertDialogTitle { if let Some(p) = pending_delete() { "Delete “{project_display_name(&p)}”?" } else { "Delete keyboard?" } }
                AlertDialogDescription { "This removes the keyboard saved in this browser. This cannot be undone." }
                if !delete_error().is_empty() { Alert { variant: AlertVariant::Destructive, "{delete_error()}" } }
                AlertDialogActions {
                    AlertDialogCancel { attributes: vec![Attribute::new("disabled", deleting(), None, false)], "Cancel" }
                    Button { variant: ButtonVariant::Destructive, button_type: "button", disabled: deleting(), onclick: move |_| {
                        if deleting() { return; }
                        let Some(proj) = pending_delete() else { return; };
                        deleting.set(true); delete_error.set(String::new());
                        let (rt, m, gens) = (del_rt.clone(), del_m.clone(), del_gen.clone());
                        spawn(async move {
                            let res = rt.delete_saved_project(proj.id.clone()).await;
                            if !m.get() { return; }
                            match res {
                                Ok(()) => {
                                    let rem = saved.read().iter().filter(|s| s.id != proj.id).cloned().collect();
                                    saved.set(rem);
                                    pending_delete.set(None);
                                    if let Some(g) = gens.get().checked_add(1) { gens.set(g); retry += 1; }
                                    focus_element_by_selector("[type=search][aria-label='Search saved keyboards']");
                                }
                                Err(_) => delete_error.set("This keyboard could not be deleted. Try again.".into()),
                            }
                            deleting.set(false);
                        });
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
                    Button { variant: ButtonVariant::Destructive, disabled: deleting_unreadable(), onclick: move |_| {
                        if deleting_unreadable() { return; }
                        let Some(rec) = pending_unreadable() else { return; };
                        deleting_unreadable.set(true); unreadable_err.set(String::new());
                        let (rt, m) = (del_unr_rt.clone(), unr_m.clone());
                        spawn(async move {
                            let res = rt.store.delete_unreadable_by_key(&rec).await;
                            if !m.get() { return; }
                            match res {
                                Ok(()) => { pending_unreadable.set(None); retry += 1; focus_element_by_selector("[type=search][aria-label='Search saved keyboards']"); }
                                Err(e) => unreadable_err.set(format!("The unreadable keyboard was kept: {e}")),
                            }
                            deleting_unreadable.set(false);
                        });
                    }, if deleting_unreadable() { "Deleting…" } else { "Delete unreadable keyboard" } }
                }
            }
            if pending_new().is_some() { p { role: "status", class: "flex items-center gap-2", Spinner {} "Creating keyboard…" } }
            if !new_error().is_empty() { Alert { variant: AlertVariant::Destructive, "{new_error()}" } }
        }
    }
}

/// Compact right-hand panel shown alongside Project Library when a project is open,
/// matching OpenDesign's `libraryPanelHTML()` (Library hint + Recent projects list).
#[component]
pub fn LibrarySidePanel() -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    let runtime = store.runtime();
    let browser = try_use_context::<ProjectBrowserState>();
    let shared = try_use_context::<LibrarySavedProjects>();
    let mut recent = use_signal(Vec::<Arc<ProjectDoc>>::new);
    let mounted = use_hook(|| Rc::new(Cell::new(true)));
    use_drop({
        let m = mounted.clone();
        move || m.set(false)
    });
    let current = store.document.read().as_ref().map(|d| d.0.clone());
    let current_id = current.as_ref().map(|d| d.id.clone());
    let list_id = current_id.clone();
    let (list_rt, list_m) = (runtime.clone(), mounted.clone());
    use_effect(use_reactive!(|list_id| {
        let _ = &list_id;
        if shared.is_some() {
            return;
        }
        let (rt, m) = (list_rt.clone(), list_m.clone());
        spawn(async move {
            if let Ok(listing) = rt.store.list_projects().await
                && m.get()
            {
                let mut docs = listing.documents;
                sort_saved(&mut docs);
                recent.set(docs.into_iter().take(6).map(Arc::new).collect());
            }
        });
    }));
    let source: Vec<Arc<ProjectDoc>> = if let Some(s) = shared {
        s.0()
    } else {
        recent()
    };
    let mut items: Vec<Arc<ProjectDoc>> = Vec::new();
    if let Some(cur) = current {
        items.push(cur.clone());
        for doc in source.iter() {
            if doc.id != cur.id {
                items.push(Arc::clone(doc));
            }
        }
    } else {
        items.extend(source.iter().cloned());
    }
    rsx! {
        div { class: "od-panel-stack",
            section { class: "od-panel-section",
                p { class: "od-hint", "Choose a project card on the canvas to open it. Search there filters the grid." }
            }
            if !items.is_empty() {
                section { class: "od-panel-section",
                    h2 { class: "od-section-title", "Recent" }
                    div { class: "library-recent-list",
                        for doc in items.into_iter().take(5) {
                            {
                                let name = project_display_name(&doc);
                                let keys = count_switch_keys(&doc);
                                let is_cur = current_id.as_deref() == Some(doc.id.as_str());
                                let rt = runtime.clone();
                                let id = doc.id.clone();
                                rsx! {
                                    Button {
                                        key: "{doc.id}",
                                        class: "library-recent-row",
                                        variant: ButtonVariant::Ghost,
                                        button_type: "button",
                                        aria_current: is_cur.then_some("true".to_owned()),
                                        onclick: move |_| {
                                            if !is_cur {
                                                rt.open_saved(id.clone());
                                            }
                                            dismiss_browser(browser);
                                        },
                                        span { class: "truncate", "{name}" }
                                        span { class: "library-recent-meta", "{keys} keys" }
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
mod tests {
    use super::{stress_fixtures_enabled, visible_demo_projects};

    #[test]
    fn stress_fixtures_enabled_parses_query_string() {
        assert!(!stress_fixtures_enabled(""));
        assert!(!stress_fixtures_enabled("?"));
        assert!(!stress_fixtures_enabled("?fixtures=none"));
        assert!(!stress_fixtures_enabled("?other=stress"));
        assert!(!stress_fixtures_enabled("?fixtures=stress2"));
        assert!(stress_fixtures_enabled("?fixtures=stress"));
        assert!(stress_fixtures_enabled("fixtures=stress"));
        assert!(stress_fixtures_enabled("?foo=1&fixtures=stress&bar=2"));
        assert!(stress_fixtures_enabled("?fixtures=alpha,stress"));
    }

    #[test]
    fn visible_demo_projects_only_appends_stress_when_opted_in() {
        let default_names: Vec<&str> = visible_demo_projects(false)
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(default_names, vec!["Split 42", "Studio 60", "Macro 12"]);

        let stress_names: Vec<&str> = visible_demo_projects(true)
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(
            stress_names,
            vec![
                "Split 42",
                "Studio 60",
                "Macro 12",
                "Stress 200",
                "Stress 625"
            ]
        );
    }
}
