//! Mounts the actual standalone Objects Add entry; the Editor covers its shell sibling.
#[cfg(target_arch = "wasm32")]
use dioxus::prelude::*;

#[cfg(target_arch = "wasm32")]
fn fixture() -> Element {
    use boardstudio_model::model::{Board, ProjectDoc};
    use boardstudio_web_test_runtime::project_name_test_support as support;
    use std::rc::Rc;
    use boardstudio_web_ui_model::{
        AppStore, Workspace,
        selection::SelectionAdapter,
        state::{CompactPanelState, InstanceSelection, LayerVisibility, WorkspaceState},
        store::ShellSignals,
    };

    let runtime = use_hook(support::new_runtime);
    use_context_provider(|| runtime.clone());
    let workspace = use_signal(|| Workspace::Layout);
    use_context_provider(|| WorkspaceState(workspace));
    let store = AppStore::use_new(
        runtime.clone(),
        ShellSignals {
            workspace,
            return_workspace: workspace,
            panels: CompactPanelState {
                objects_open: use_signal(|| true),
                inspector_open: use_signal(|| true),
            },
            layers: LayerVisibility {
                hidden: use_signal(std::collections::BTreeSet::new),
                modules_hidden: use_signal(std::collections::BTreeSet::new),
                footprints: use_signal(|| false),
            },
            instance_selection: InstanceSelection(use_signal(|| None)),
        },
    );
    use_context_provider(|| store);
    use_hook({
        let runtime = runtime.clone();
        move || {
            runtime.subscribe(Rc::new(move |dirty| {
                store.sync_from_runtime(dirty);
            }))
        }
    });
    let selected = use_signal(|| None);
    let anchor = use_signal(|| None);
    let generation = use_signal(|| 1_u64);
    use_context_provider(|| SelectionAdapter::new(selected, anchor, generation));
    let layout_target = use_signal(|| None);
    let parts_query = use_signal(String::new);
    let parts_generation = use_signal(|| 0_u64);
    use_context_provider(|| {
        boardstudio_web_parts::parts::PartsSelectionGeneration(parts_generation)
    });
    let mut ready = use_signal(|| false);
    use_future(move || {
        let runtime = runtime.clone();
        async move {
            let mut document = ProjectDoc::empty("standalone-add-016", "Standalone Add");
            document.boards.push(Board {
                id: "board".into(),
                name: "Main board".into(),
                outline_ids: vec![],
                part_ids: vec![],
                net_ids: vec![],
                thickness: 1.6,
                traces: vec![],
                vias: vec![],
            });
            support::open_document(&runtime, document).await;
            ready.set(true);
        }
    });
    rsx! {
        if ready() {
            boardstudio_web_layout::objects::Objects {
                selected_context: selected,
                on_select: |_| {}, on_navigate: |_| {}, on_nudge: |_| {},
                on_place_component: Some(EventHandler::default()),
                layout_target: Some(layout_target), parts_query: Some(parts_query),
                on_browse_parts: Some(EventHandler::default()),
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    dioxus::launch(fixture);
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {}
