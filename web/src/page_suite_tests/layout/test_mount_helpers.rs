//! Shared browser mounting and Editor fixtures for the page tests.
use super::*;
use boardstudio_core::model::ProjectDoc;
use boardstudio_web_runtime::test_support::project_name_test_support as support;
use boardstudio_web_ui_model::Workspace;
use futures_util::future::{AbortHandle, Abortable};
use serde_json::json;
use std::{cell::RefCell, ops::Deref};

pub(super) mod canvas;

pub(super) struct MountedRoot {
    root: web_sys::Element,
    renderer: AbortHandle,
}

impl Deref for MountedRoot {
    type Target = web_sys::Element;

    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

impl Drop for MountedRoot {
    fn drop(&mut self) {
        self.renderer.abort();
        self.root.remove();
    }
}

pub(super) fn mount(dom: VirtualDom, id: Option<&str>) -> MountedRoot {
    let document = web_sys::window().unwrap().document().unwrap();
    let root = document.create_element("div").unwrap();
    if let Some(id) = id {
        root.set_id(id);
    }
    document.body().unwrap().append_child(&root).unwrap();
    let config = dioxus_web::Config::new().rootnode(root.clone().into());
    let (renderer, registration) = AbortHandle::new_pair();
    wasm_bindgen_futures::spawn_local(async move {
        let _ = Abortable::new(dioxus_web::run(dom, config), registration).await;
    });
    MountedRoot { root, renderer }
}

pub(super) async fn open_document(document: ProjectDoc) -> Rc<Runtime> {
    let runtime = support::new_runtime();
    support::open_document(&runtime, document).await;
    runtime
}

pub(super) fn mount_editor(root_id: &str, runtime: Rc<Runtime>) -> (EditorProbe, MountedRoot) {
    let probe = EditorProbe {
        runtime: runtime.clone(),
        adapter: Rc::default(),
    };
    let dom = VirtualDom::new(editor_host);
    dom.provide_root_context(runtime);
    dom.provide_root_context(probe.clone());
    (probe, mount(dom, Some(root_id)))
}

#[derive(Clone)]
pub(super) struct EditorProbe {
    pub(super) runtime: Rc<boardstudio_web_runtime::runtime::Runtime>,
    adapter: Rc<RefCell<Option<SelectionAdapter>>>,
}

impl EditorProbe {
    pub(super) fn select(&self, context: objects::TreeContext) {
        selection::submit_context(
            &self.runtime,
            &self.adapter.borrow().clone().expect("mounted adapter"),
            selection::ContextRequest {
                scope: self.runtime.scope().expect("opened project scope"),
                context,
                mode: boardstudio_application::SelectionMode::Replace,
            },
        );
    }

    pub(super) fn revision(&self) -> u64 {
        self.runtime
            .model()
            .accepted
            .expect("accepted document")
            .document
            .revision
    }
}

fn editor_host() -> Element {
    let probe = use_context::<EditorProbe>();
    let workspace = use_signal(|| Workspace::Layout);
    let selected = use_signal(|| None);
    let anchor = use_signal(|| None);
    let adapter = SelectionAdapter::new(selected, anchor);
    *probe.adapter.borrow_mut() = Some(adapter.clone());
    let store = use_editor_context(workspace, adapter);
    use_hook({
        let runtime = probe.runtime.clone();
        move || {
            runtime.subscribe(Rc::new(move |dirty| {
                store.sync_from_runtime(dirty);
            }));
        }
    });
    rsx! { boardstudio_web_ui_shared::ui::toast::ToastProvider { Editor {} } }
}

pub(super) fn use_editor_context(
    workspace: Signal<Workspace>,
    adapter: SelectionAdapter,
) -> boardstudio_web_ui_model::AppStore {
    let runtime = use_context::<Rc<Runtime>>();
    let _ = use_layout_input();
    boardstudio_web_ui_shared::ui::command::use_command_registry();
    let requested_workspace_panel = use_signal(|| None::<Workspace>);
    use_context_provider(|| {
        boardstudio_web_ui_shared::panels::RequestedWorkspacePanel(requested_workspace_panel)
    });
    let project_browser = use_signal(|| false);
    use_context_provider(|| {
        boardstudio_web_workspaces::library::ProjectBrowserState(project_browser)
    });
    use_context_provider(|| WorkspaceState(workspace));
    use_context_provider(|| adapter);
    let created = use_signal(|| None::<SetupGuideRequest>);
    use_context_provider(|| created);
    let objects_open = use_signal(|| true);
    let inspector_open = use_signal(|| true);
    let panels = CompactPanelState {
        objects_open,
        inspector_open,
    };
    use_context_provider(|| panels);
    let warning = use_signal(|| false);
    use_context_provider(|| PreferenceStorageWarning(warning));
    let theme = use_signal(|| "light");
    use_context_provider(|| ThemeState(theme));
    use_context_provider(|| AppearanceState(theme));
    let resolved = use_memo(|| "light");
    use_context_provider(|| ResolvedAppearance(resolved));
    let hidden = use_signal(BTreeSet::new);
    let modules_hidden = use_signal(BTreeSet::new);
    let footprints = use_signal(|| false);
    let layers = LayerVisibility {
        hidden,
        modules_hidden,
        footprints,
    };
    use_context_provider(|| layers);
    let instance_selection = InstanceSelection(use_signal(|| None));
    use_context_provider(|| instance_selection);
    let store = boardstudio_web_ui_model::AppStore::use_new(
        runtime,
        boardstudio_web_ui_model::store::ShellSignals {
            workspace,
            return_workspace: workspace,
            panels,
            layers,
            instance_selection,
        },
    );
    use_context_provider(|| store);
    boardstudio_web_ui_model::state::use_test_case_generation_state();
    store
}

pub(super) fn matrix_part_definition(
    id: &str,
    kind: &str,
    courtyard: [[f64; 2]; 4],
) -> serde_json::Value {
    json!({
        "id": id, "name": id, "kind": kind,
        "courtyard": courtyard.map(|[x, y]| json!({ "x": x, "y": y })),
        "pads": [{ "id": "p0", "number": "1", "at": { "x": 0.0, "y": 0.0 },
                   "size": { "x": 2.0, "y": 2.0 }, "shape": "rect" }],
    })
}
