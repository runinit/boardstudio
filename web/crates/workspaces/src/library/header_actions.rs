//! Header presentation of Library operations.
use super::*;
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_model::state::SetupGuideRequest;
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::project_menu::close_project_menu;
use boardstudio_web_ui_shared::ui::{
    dropdown_menu::{
        DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator,
        DropdownMenuTrigger,
    },
    icons::{ChevronDown, Plus},
    input::{Input, InputType},
};

pub(super) fn dismiss_browser(browser: Option<ProjectBrowserState>) {
    if let Some(mut open) = browser {
        open.0.set(false);
    }
}

#[derive(Clone, Copy)]
struct ProjectActions {
    store: AppStore,
    browser: Option<ProjectBrowserState>,
    pending_new: Signal<Option<PendingNewKeyboard>>,
    new_error: Signal<String>,
    guide: Signal<Option<SetupGuideRequest>>,
    guide_counter: Signal<u64>,
}

fn use_project_actions(browser: Option<ProjectBrowserState>) -> ProjectActions {
    ProjectActions {
        store: boardstudio_web_ui_model::use_app_store(),
        browser,
        pending_new: use_context::<Signal<Option<PendingNewKeyboard>>>(),
        new_error: use_context::<Signal<String>>(),
        guide: use_context::<Signal<Option<SetupGuideRequest>>>(),
        guide_counter: use_signal(|| 0_u64),
    }
}

impl ProjectActions {
    fn start_new(mut self) {
        close_project_menu();
        dismiss_browser(self.browser);
        if (self.pending_new)().is_some() {
            return;
        }
        self.new_error.set(String::new());
        match self.store.runtime().create_new_keyboard() {
            Ok((project_id, outcome)) => self.pending_new.set(Some(PendingNewKeyboard {
                project_id,
                outcome,
            })),
            Err(error) => self.new_error.set(error),
        }
    }

    fn import_file(self, e: FormEvent, input: Option<dom::Element>) {
        if let Some(file) = e.files().into_iter().next() {
            let rt = self.store.runtime();
            spawn(async move {
                match file.read_bytes().await {
                    Ok(bytes) => rt.import_project_bytes(bytes.to_vec()),
                    Err(error) => rt.report(format!("Import read failed: {error}")),
                }
            });
            dismiss_browser(self.browser);
        }
        if let Some(input) = input {
            dom::clear_input_value(&input);
        }
    }

    fn open_setup_guide(mut self, project_id: String) {
        self.guide_counter += 1;
        let request_id = format!("{project_id}-guide-{}", (self.guide_counter)());
        self.guide.set(Some(SetupGuideRequest {
            project_id,
            request_id,
            start_at_project: false,
        }));
        dismiss_browser(self.browser);
    }
}

/// Shell wiring only. Library remains the sole owner of tool presentation.
pub fn use_project_tools() {
    let tool = use_signal(|| None);
    use_context_provider(|| ProjectToolRequest(tool));
}

#[component]
pub fn ProjectHeaderMenu(
    project_name: String,
    on_undo: EventHandler<()>,
    on_redo: EventHandler<()>,
    on_export: EventHandler<()>,
    on_settings: EventHandler<()>,
) -> Element {
    let mut browser = use_context::<ProjectBrowserState>().0;
    let actions = use_project_actions(Some(ProjectBrowserState(browser)));
    let store = actions.store;
    let mut file_input = use_signal(|| None::<dom::Element>);
    let has_current = store.document.read().is_some();
    let tool_request = try_use_context::<ProjectToolRequest>();
    let new_project = use_callback(move |()| actions.start_new());
    let open_project = use_callback(move |()| {
        if let Some(input) = file_input() {
            dom::click(&input);
        }
    });
    let save_copy = use_callback(move |()| store.runtime().export_project_copy());
    let setup = use_callback(move |()| {
        if let Some(id) = store.document.peek().as_ref().map(|d| d.id.clone()) {
            actions.open_setup_guide(id);
        }
    });
    // Former palette commands, now menu items: the Library still consumes
    // `ProjectToolRequest` to open rename/demo UI.
    let rename_project = use_callback(move |()| {
        if let Some(mut req) = tool_request
            && let Some(id) = store.document.peek().as_ref().map(|d| d.id.clone())
            && store
                .runtime()
                .with_model(|m| m.accepted.as_ref().is_some_and(|s| s.document.id == id))
        {
            req.0.set(Some(ProjectTool::Rename(id)));
            browser.set(true);
        }
    });
    let open_demo = use_callback(move |()| {
        if let Some(mut req) = tool_request {
            req.0.set(Some(ProjectTool::Demo));
            browser.set(true);
        }
    });
    rsx! {
        DropdownMenu {
            DropdownMenuTrigger { class: "header-project-trigger", aria_label: "Project",
                span { class: "header-project-name", title: "{project_name}", "{project_name}" }
                ChevronDown {}
            }
            DropdownMenuContent { aria_label: "Project",
                DropdownMenuItem::<()> { value: (), index: 0usize, disabled: (actions.pending_new)().is_some(), on_select: move |_| new_project.call(()), "New project" }
                DropdownMenuItem::<()> { value: (), index: 1usize, on_select: move |_| open_project.call(()), "Open project…" }
                DropdownMenuItem::<()> { value: (), index: 2usize, disabled: !has_current, aria_label: "Save project copy…", on_select: move |_| save_copy.call(()), "Save project copy…" }
                DropdownMenuItem::<()> { value: (), index: 3usize, on_select: move |_| browser.set(true), "Browse projects" }
                if browser() && has_current {
                    DropdownMenuItem::<()> { value: (), index: 4usize, on_select: move |_| browser.set(false), "Return to editor" }
                }
                DropdownMenuItem::<()> { value: (), index: 5usize, disabled: !has_current, on_select: move |_| setup.call(()), "Setup guide" }
                DropdownMenuSeparator {}
                DropdownMenuItem::<()> { value: (), index: 6usize, disabled: !has_current, on_select: move |_| on_undo.call(()), "Undo" }
                DropdownMenuItem::<()> { value: (), index: 7usize, disabled: !has_current, on_select: move |_| on_redo.call(()), "Redo" }
                DropdownMenuItem::<()> { value: (), index: 8usize, on_select: move |_| on_export.call(()), "Export" }
                DropdownMenuItem::<()> { value: (), index: 9usize, on_select: move |_| on_settings.call(()), "Workspace settings" }
                if tool_request.is_some() {
                    DropdownMenuItem::<()> { value: (), index: 10usize, disabled: !has_current, on_select: move |_| rename_project.call(()), "Rename project" }
                    DropdownMenuItem::<()> { value: (), index: 11usize, on_select: move |_| open_demo.call(()), "Open demo" }
                }
            }
        }
        input { id: "header-open-project", r#type: "file", hidden: true, accept: ".boardstudio",
            onmounted: move |e: MountedEvent| file_input.set(dom::mounted_element(&e.data())),
            onchange: move |e: FormEvent| actions.import_file(e, file_input()),
        }
    }
}

#[component]
pub(super) fn LibraryHeader(
    saved_count: usize,
    current_id: Option<String>,
    import_disabled: bool,
    mut demo_open: Signal<bool>,
) -> Element {
    let actions = use_project_actions(try_use_context::<ProjectBrowserState>());
    let show_demos = demo_open();
    rsx! {
        header { class: "library-head",
            div {
                h1 { "Project library" }
                p { if saved_count == 1 { "1 saved keyboard · stored in this browser" } else { "{saved_count} saved keyboards · stored in this browser" } }
            }
            div { class: "library-actions", role: "group", "aria-label": "Start a keyboard project",
                Button { variant: ButtonVariant::Default, button_type: "button", aria_label: "Create new keyboard", disabled: (actions.pending_new)().is_some(), onclick: move |_| actions.start_new(), Plus {} "New keyboard" }
                Button { variant: ButtonVariant::Secondary, button_type: "button", aria_label: "Import project", disabled: import_disabled, onclick: move |_| { if let Some(input) = dom::get_element_by_id("library-import-file") { dom::click(&input); } }, "Import…" }
                Button { variant: ButtonVariant::Secondary, button_type: "button", aria_expanded: show_demos, aria_controls: "library-demo-tray", onclick: move |_| demo_open.set(!demo_open()), "Try a demo" }
                if let Some(pid) = current_id {
                    Button { variant: ButtonVariant::Ghost, button_type: "button", onclick: move |_| actions.open_setup_guide(pid.clone()), "Setup guide" }
                }
                Input { id: "library-import-file", hidden: true, class: "hidden", r#type: InputType::File, accept: ".boardstudio", disabled: import_disabled, onchange: move |e: FormEvent| actions.import_file(e, dom::get_element_by_id("library-import-file")) }
            }
        }
    }
}
