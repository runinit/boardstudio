//! Search and navigation only; commands remain owned by their mounted controls.
use boardstudio_application::{ReadModel, Scope, SelectionMode};
use boardstudio_web_ui_model::{
    Workspace,
    tree::{self, OutlineVersionActivation, TreeContext, TreeSelectRequest},
};
use boardstudio_web_ui_shared::DomEventListener;
use boardstudio_web_ui_shared::ui::{
    button::{Button, ButtonVariant},
    combobox::{Combobox, ComboboxEmpty, ComboboxOption},
    command::{Command, CommandRegistry, use_commands},
    dialog::{Dialog, DialogDescription, DialogTitle},
    kbd::Kbd,
};
use boardstudio_web_workspaces::library::ProjectBrowserState;
use dioxus::prelude::*;
use std::rc::Rc;
use wasm_bindgen::JsCast;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaletteState {
    pub open: Signal<bool>,
    query: Signal<String>,
    opener: Signal<Option<web_sys::HtmlElement>>,
    pending: Signal<Option<Command>>,
}

pub(super) fn use_palette_state() -> PaletteState {
    PaletteState {
        open: use_signal(|| false),
        query: use_signal(String::new),
        opener: use_signal(|| None),
        pending: use_signal(|| None),
    }
}

impl PaletteState {
    pub fn show(mut self) {
        if (self.open)() {
            return;
        }
        let active = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.active_element())
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
        self.opener.set(active.clone());
        self.pending.set(None);
        if !self.query.peek().is_empty() {
            self.query.set(String::new());
        }
        if let Some(el) = active
            && matches!(el.tag_name().as_str(), "INPUT" | "TEXTAREA" | "SELECT")
        {
            let _ = el.blur();
        }
        self.open.set(true);
    }

    fn close(mut self, command: Option<Command>) {
        if !*self.open.peek() {
            return;
        }
        self.pending.set(command);
        self.open.set(false);
        if !self.query.peek().is_empty() {
            self.query.set(String::new());
        }
        let opener = (self.opener)();
        spawn(async move {
            gloo_timers::future::TimeoutFuture::new(0).await;
            if *self.open.peek() {
                return;
            }
            if let Some(target) = opener.filter(|e| e.is_connected()) {
                let _ = target.focus();
            }
            if let Some(cmd) = self.pending.write().take() {
                cmd.on_select.call(());
            }
        });
    }
}

#[component]
pub(super) fn CommandPalette(state: PaletteState) -> Element {
    let registry = use_context::<CommandRegistry>();
    let browser = use_context::<ProjectBrowserState>().0;
    let mut query = state.query;
    let open = (state.open)();
    let _palette_guard = use_hook(move || {
        Rc::new(
            web_sys::window()
                .and_then(|w| w.document())
                .and_then(|doc| {
                    DomEventListener::listen(&doc, "keydown", true, move |e: web_sys::Event| {
                        let e: web_sys::KeyboardEvent = e.unchecked_into();
                        if super::shortcuts::is_palette_shortcut(&e) {
                            e.prevent_default();
                            e.stop_immediate_propagation();
                            state.show();
                        } else if *state.open.peek() && e.key() == "Escape" {
                            e.prevent_default();
                            e.stop_immediate_propagation();
                            state.close(None);
                        }
                    })
                }),
        )
    });

    let commands: Vec<_> = if open {
        registry
            .commands()
            .into_iter()
            .filter(|c| !browser() || matches!(c.group, "Go to" | "Project" | "Edit"))
            .collect()
    } else {
        vec![]
    };
    let needle = query().to_lowercase();
    let groups = [
        "Go to",
        "Project",
        "Edit",
        "View",
        "Current Workspace",
        "Objects",
    ];
    let grouped: Vec<(&str, Vec<Command>)> = groups
        .into_iter()
        .map(|group| {
            let matching: Vec<_> = commands
                .iter()
                .filter(|c| {
                    c.group == group
                        && format!("{} {}", c.group, c.label)
                            .to_lowercase()
                            .contains(&needle)
                })
                .cloned()
                .collect();
            (group, matching)
        })
        .collect();
    let ordered: Vec<Command> = grouped
        .iter()
        .flat_map(|(_, matching)| matching.iter().cloned())
        .collect();
    rsx! {
        Dialog { open: Some(open), on_open_change: move |next: bool| if !next { state.close(None); },
            class: "command-palette",
            DialogTitle { id: "command-palette-title", "Command palette" }
            DialogDescription { id: "command-palette-description", "Search existing actions and objects. Unavailable actions explain why." }
            Combobox {
                open: Some(true), query: Some(query()),
                aria_label: "Search commands and objects", list_aria_label: "Commands and objects",
                placeholder: "Search commands and objects…",
                on_query_change: move |next| query.set(next),
                on_value_change: move |key: Option<String>| {
                    let Some(cmd) = key
                        .and_then(|key| key.parse::<usize>().ok())
                        .and_then(|index| ordered.get(index).cloned()) else { return; };
                    if !browser() || matches!(cmd.group, "Go to" | "Project" | "Edit") { state.close(Some(cmd)); }
                },
                filter: move |_: (String, String)| true,
                {
                    let mut idx = 0usize;
                    rsx! {
                        for (group, matching) in grouped {
                            {
                                rsx! {
                                    if !matching.is_empty() {
                                        div { role: "group", aria_label: group,
                                            div { class: "px-2 py-1 text-xs text-muted-foreground", "{group}" }
                                            for cmd in matching {
                                                {
                                                    let i = idx; idx += 1;
                                                    rsx! {
                                                        ComboboxOption { key: "{i}", index: i, value: i.to_string(), text_value: cmd.label.clone(), aria_label: cmd.label.clone(), disabled: cmd.reason.is_some(),
                                                            div { class: "flex flex-col text-left",
                                                                span { "{cmd.label}" }
                                                                if let Some(reason) = &cmd.reason { small { "{reason}" } }
                                                            }
                                                            if let Some(hint) = cmd.hint { Kbd { "{hint}" } }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        ComboboxEmpty { "No matching commands or objects." }
                    }
                }
            }
            Button { variant: ButtonVariant::Ghost, aria_label: "Close command palette", onclick: move |_| state.close(None), "Close" Kbd { "Esc" } }
        }
    }
}

pub(super) fn use_navigation_commands(
    mut workspace: Signal<Workspace>,
    mut browser: Signal<bool>,
    has_project: bool,
    on_undo: EventHandler<()>,
    on_redo: EventHandler<()>,
    on_export: EventHandler<()>,
) {
    let no_proj = (!has_project).then(|| "Open a project first.".to_owned());
    let mut cmds: Vec<_> = Workspace::TABS
        .into_iter()
        .map(|name| Command {
            group: "Go to",
            label: name.as_str().into(),
            reason: no_proj.clone(),
            hint: None,
            on_select: EventHandler::new(move |()| {
                browser.set(false);
                workspace.set(name);
            }),
        })
        .collect();
    cmds.push(Command {
        group: "Go to",
        label: Workspace::Export.as_str().into(),
        reason: no_proj.clone(),
        hint: None,
        on_select: EventHandler::new(move |()| {
            browser.set(false);
            on_export.call(());
        }),
    });
    cmds.push(Command {
        group: "Go to",
        label: "Browse projects".into(),
        reason: None,
        hint: None,
        on_select: EventHandler::new(move |()| browser.set(true)),
    });
    cmds.push(Command {
        group: "Edit",
        label: "Undo".into(),
        reason: no_proj.clone(),
        hint: Some("Ctrl/Cmd Z"),
        on_select: on_undo,
    });
    cmds.push(Command {
        group: "Edit",
        label: "Redo".into(),
        reason: no_proj,
        hint: Some("Ctrl/Cmd Shift Z / Ctrl Y"),
        on_select: on_redo,
    });
    use_commands(cmds);
}

pub(super) fn editor_commands(
    model: &ReadModel,
    resolved_document: Option<std::sync::Arc<boardstudio_core::model::ProjectDoc>>,
    has_editor_commands: bool,
    scope: &Scope,
    on_select: EventHandler<TreeSelectRequest>,
) -> Vec<Command> {
    if !has_editor_commands {
        return vec![];
    }
    let Some(snapshot) = &model.accepted else {
        return vec![];
    };
    let resolved_owned;
    let doc: &boardstudio_core::model::ProjectDoc = match resolved_document.as_deref() {
        Some(doc) => doc,
        None => {
            resolved_owned = boardstudio_application::resolved_document(&snapshot.document);
            resolved_owned.as_ref()
        }
    };
    let Some(board) = doc.boards.iter().find(|b| b.id == scope.board_id) else {
        return vec![];
    };
    let board_parts: std::collections::HashSet<&str> =
        board.part_ids.iter().map(String::as_str).collect();
    let parts_by_id: std::collections::HashMap<&str, &boardstudio_core::model::Part> = doc
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let matrix_scenes: std::collections::HashMap<&str, &boardstudio_core::model::MatrixScene> =
        snapshot
            .scene
            .matrix_scenes
            .iter()
            .map(|scene| (scene.matrix_id.as_str(), scene))
            .collect();
    let visible_matrices = tree::visible_matrices(doc, &scope.board_id, &board_parts);
    let mut matrix_owned: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut matrix_eligible: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut targets = Vec::new();
    for m in &visible_matrices {
        let lbl = tree::matrix_display_name(doc, m);
        targets.push((
            format!("Matrix {lbl}"),
            TreeContext::Matrix {
                matrix_id: m.id.clone(),
            },
        ));
        let m_parts: std::collections::HashSet<&str> =
            m.part_ids.iter().map(String::as_str).collect();
        matrix_owned.extend(m_parts.iter().copied());
        let Some(scene) = matrix_scenes.get(m.id.as_str()).copied() else {
            continue;
        };
        let configs: std::collections::HashMap<(u32, u32), &boardstudio_core::model::MatrixCell> =
            m.cells
                .iter()
                .map(|cfg| ((cfg.row, cfg.column), cfg))
                .collect();
        let cells: std::collections::HashMap<(u32, u32), _> = scene
            .cells
            .iter()
            .map(|cell| ((cell.row, cell.column), cell))
            .collect();
        for cell in scene.cells.iter().filter(|cell| cell.enabled) {
            let Some(primary) = cell.member_id.as_deref() else {
                continue;
            };
            if m_parts.contains(primary) {
                matrix_eligible.insert(primary.to_owned());
            }
            if let Some(cfg) = configs.get(&(cell.row, cell.column)) {
                for assembly in &cfg.assemblies {
                    let companion = format!("{primary}/{}", assembly.id);
                    if m_parts.contains(companion.as_str()) {
                        matrix_eligible.insert(companion);
                    }
                }
            }
        }
        for r in 0..m.rows {
            for c in 0..m.columns {
                if let Some(cell) = cells.get(&(r, c)) {
                    let member = cell.enabled.then_some(cell.member_id.as_deref()).flatten();
                    let lbl = member
                        .and_then(|id| parts_by_id.get(id).map(|p| p.reference.clone()))
                        .unwrap_or_else(|| format!("Empty slot · Key {}.{}", c + 1, r + 1));
                    targets.push((
                        format!("Key {lbl}"),
                        TreeContext::Key {
                            matrix_id: m.id.clone(),
                            row: r,
                            column: c,
                        },
                    ));
                }
            }
        }
    }
    for id in &board.part_ids {
        if let Some(p) = parts_by_id.get(id.as_str())
            && (!matrix_owned.contains(id.as_str()) || matrix_eligible.contains(id.as_str()))
        {
            targets.push((
                format!("Part {}", p.reference),
                TreeContext::Component {
                    part_id: Some(id.clone()),
                    matrix_id: None,
                    row: None,
                    column: None,
                    assembly_id: None,
                },
            ));
        }
    }
    targets.push((
        format!("{} Outline", board.name),
        TreeContext::Outline {
            board_id: board.id.clone(),
        },
    ));
    if let Some(o) = doc.board_outlines.iter().find(|o| o.board_id == board.id) {
        for v in &o.versions {
            targets.push((
                v.name.clone(),
                TreeContext::OutlineVersion {
                    board_id: board.id.clone(),
                    version_id: Some(v.id.clone()),
                },
            ));
        }
    }
    targets
        .into_iter()
        .map(|(label, context)| {
            let activate_outline = matches!(context, TreeContext::OutlineVersion { .. }).then_some(
                OutlineVersionActivation {
                    token: snapshot.token,
                    revision: snapshot.document.revision,
                },
            );
            let sc = scope.clone();
            Command {
                group: "Objects",
                label,
                reason: None,
                hint: None,
                on_select: EventHandler::new(move |()| {
                    on_select.call(TreeSelectRequest {
                        scope: sc.clone(),
                        context: context.clone(),
                        mode: SelectionMode::Replace,
                        activate_outline,
                    })
                }),
            }
        })
        .collect()
}
