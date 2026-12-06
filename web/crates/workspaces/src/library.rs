use crate::runtime::Runtime;
use boardstudio_model::model::ProjectDoc;
use boardstudio_web_host::project_listing::UnreadableProject;
use boardstudio_web_ui_model::state::PendingNewKeyboard;
use boardstudio_web_ui_shared::ui::{
    alert::{Alert, AlertVariant},
    button::{Button, ButtonVariant},
    spinner::Spinner,
};
use dioxus::prelude::*;
use std::sync::Arc;

mod header_actions;
mod project_list;
mod sections;

use header_actions::LibraryHeader;
pub use header_actions::{ProjectHeaderMenu, use_project_tools};
use project_list::{
    count_switch_keys, focus_element_by_selector, matches_project_search, open_saved_project,
    ordered_projects, project_display_name, sort_saved, use_mounted, use_project_tool_effect,
    use_saved_projects,
};
use sections::{
    DemoTray, LibraryDeleteDialogs, RenameProjectBar, saved_projects_section,
    unreadable_projects_list,
};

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

#[component]
pub fn Library(
    project_menu: bool,
    #[props(default)] menu_page: Option<Signal<super::ProjectMenuPage>>,
) -> Element {
    let _ = (project_menu, menu_page);
    let store = boardstudio_web_ui_model::use_app_store();
    let pending_new = use_context::<Signal<Option<PendingNewKeyboard>>>();
    let new_error = use_context::<Signal<String>>();
    let mut rename_open = use_signal(|| false);
    let demo_open = use_signal(|| false);
    let search_query = use_signal(String::new);
    let pending_delete = use_signal(|| None::<Arc<ProjectDoc>>);
    let pending_unreadable = use_signal(|| None::<UnreadableProject>);
    use_context_provider(|| pending_delete);

    let current = store.document.read().as_ref().map(|d| d.0.clone());
    let current_id = current.as_ref().map(|d| d.id.clone());

    use_project_tool_effect(store, rename_open, demo_open);
    let list = use_saved_projects(store, current_id.clone(), demo_open);
    let retry_list = list.clone();

    let mut cards = ordered_projects(current.as_ref(), &list.saved.read());
    let saved_count = cards.len();
    let query = search_query();
    cards.retain(|(d, _)| matches_project_search(&d.0, &query));
    let storage_readiness = store.status.read().storage_readiness.clone();

    rsx! {
        section { id: "m1-library-landing-content", "aria-label": "Your keyboards",
            if let Err(err) = &storage_readiness { p { role: "alert", class: "mb-3 text-sm text-destructive", "{err}" } }
            LibraryHeader { saved_count, current_id, import_disabled: !matches!(storage_readiness, Ok(true)), demo_open }
            if rename_open() && let Some(doc) = current.as_ref() {
                RenameProjectBar {
                    project_id: doc.id.clone(),
                    current_name: doc.name.clone(),
                    mounted: list.mounted.clone(),
                    on_close: move |_| {
                        rename_open.set(false);
                        focus_element_by_selector("[aria-label='Rename project']");
                    },
                }
            }
            if demo_open() { DemoTray { open: demo_open } }
            {saved_projects_section(saved_count, (list.status)(), cards, search_query, move || retry_list.reload(), rename_open)}
            {unreadable_projects_list(store, &(list.unreadable)(), pending_unreadable)}
            p { class: "library-foot-note", "Projects are saved in this browser. Download a .boardstudio copy to move or back them up." }
            LibraryDeleteDialogs { list, pending_delete, pending_unreadable }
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
    let browser = try_use_context::<ProjectBrowserState>();
    let shared = try_use_context::<LibrarySavedProjects>();
    let mut recent = use_signal(Vec::<Arc<ProjectDoc>>::new);
    let mounted = use_mounted();
    let current = store.document.read().as_ref().map(|d| d.0.clone());
    let list_id = current.as_ref().map(|d| d.id.clone());
    use_effect(use_reactive!(|list_id| {
        let _ = &list_id;
        if shared.is_some() {
            return;
        }
        let m = mounted.clone();
        spawn(async move {
            if let Ok(mut listing) = store.runtime().store.list_projects().await
                && m.get()
            {
                sort_saved(&mut listing.documents);
                recent.set(
                    listing
                        .documents
                        .into_iter()
                        .take(6)
                        .map(Arc::new)
                        .collect(),
                );
            }
        });
    }));
    let source = shared.map(|s| s.0).unwrap_or(recent);
    let items = ordered_projects(current.as_ref(), &source.read());
    rsx! {
        div { class: "od-panel-stack",
            section { class: "od-panel-section",
                p { class: "od-hint", "Choose a project card on the canvas to open it. Search there filters the grid." }
            }
            if !items.is_empty() {
                section { class: "od-panel-section",
                    h2 { class: "od-section-title", "Recent" }
                    div { class: "library-recent-list",
                        for (doc, is_cur) in items.into_iter().take(5) {
                            Button {
                                key: "{doc.0.id}", class: "library-recent-row", variant: ButtonVariant::Ghost, button_type: "button",
                                aria_current: is_cur.then_some("true".to_owned()),
                                onclick: {
                                    let id = doc.0.id.clone();
                                    move |_| open_saved_project(&store.runtime(), is_cur, &id, browser)
                                },
                                span { class: "truncate", "{project_display_name(&doc.0)}" }
                                span { class: "library-recent-meta", "{count_switch_keys(&doc.0)} keys" }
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
    use super::project_list::{count_switch_keys, preview};
    use super::sections::visible_demo_projects;
    use super::stress_fixtures_enabled;
    use crate::demo_projects::DEMO_PROJECTS;
    use boardstudio_model::model::PartKind;

    #[test]
    fn duplicate_definition_id_uses_first_matching_definition() {
        let mut doc = DEMO_PROJECTS[2].document().expect("Macro 12 demo");
        let switch_def = doc
            .definitions
            .iter()
            .find(|d| d.kind == PartKind::Switch)
            .expect("switch definition")
            .clone();
        let mut non_switch_shadow = switch_def.clone();
        non_switch_shadow.kind = PartKind::Passive;
        doc.definitions.insert(0, non_switch_shadow);

        assert_eq!(count_switch_keys(&doc), 0);
        assert!(preview(&doc).expect("preview").keys.is_empty());
    }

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
