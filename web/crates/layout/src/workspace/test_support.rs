//! Canvas scene fixtures & render counters for unit tests and the page WASM test binary.

pub use crate::workspace::canvas::{
    LayoutCanvasScene, MatrixPointerDown, PartPointerDown, SceneHighlights, SceneLayers,
    SceneSource, SceneViewport, SpacingGhost, part_content_render_count, render_count,
    reset_render_count, snap_origins,
};
pub use crate::workspace::types::MatrixRelationshipEscape;
pub use SceneSource as CanvasSource;
pub use SpacingGhost as GhostPreview;

use boardstudio_model::model::{Matrix, ProjectDoc, SceneDelta};
use serde_json::{Value, json};
use std::sync::Arc;

pub fn switch_document(id: &str, title: &str, part_ids: &[&str]) -> ProjectDoc {
    let mut document = ProjectDoc::empty(id, title);
    document.parts = part_ids
        .iter()
        .map(|id| {
            serde_json::from_value(json!({
                "id": id, "definitionId": "switch", "reference": "SW1",
                "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
                "keycap": {"x": 18.0, "y": 18.0}
            }))
            .unwrap()
        })
        .collect();
    document.definitions.push(
        serde_json::from_value(json!({
            "id": "switch", "name": "Switch", "kind": "switch", "courtyard": [], "pads": []
        }))
        .unwrap(),
    );
    document.boards.push(
        serde_json::from_value(json!({
            "id": "board", "name": "Board", "partIds": part_ids,
            "outlineIds": [], "netIds": [], "thickness": 1.6
        }))
        .unwrap(),
    );
    document
}

pub fn one_key_matrix(id: &str, part_id: &str, x: f64) -> Matrix {
    serde_json::from_value(json!({
        "id": id, "rows": 1, "columns": 1,
        "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": x, "y": 0.0},
        "definitionId": "switch", "partIds": [part_id], "boardId": "board",
        "cells": [{"row": 0, "column": 0, "enabled": true, "definitionId": "switch", "assemblies": []}]
    }))
    .unwrap()
}

pub fn one_key_scene(matrix_id: &str, x: f64, y: f64, columns: &[Value]) -> Value {
    let frame = json!({
        "origin": {"x": 0.0, "y": 0.0}, "rotation": 0.0,
        "axisX": {"x": 1.0, "y": 0.0}, "axisY": {"x": 0.0, "y": 1.0}
    });
    json!({
        "matrixId": matrix_id,
        "cells": [{
            "row": 0, "column": 0, "enabled": true,
            "memberId": format!("matrix/{matrix_id}/r0c0"),
            "pose": {"at": {"x": x, "y": y}, "rotation": 0.0},
            "shiftFrame": frame, "offsetFrame": frame
        }],
        "columns": columns
    })
}

pub fn column_at_origin() -> Value {
    json!({
        "column": 0, "base": {"x": 0.0, "y": 0.0}, "rotation": 0.0,
        "relativeOrigin": {"x": 0.0, "y": 0.0},
        "splayOrigin": {"x": 0.0, "y": 0.0}, "splayAngle": 0.0, "customOrigin": false,
        "axisX": {"x": 1.0, "y": 0.0}, "axisY": {"x": 0.0, "y": 1.0},
        "staggerAxis": {"x": 0.0, "y": 1.0}
    })
}

pub fn scene(matrix_scenes: &[Value]) -> Arc<SceneDelta> {
    Arc::new(
        serde_json::from_value(json!({
            "revision": 0, "transactionId": "fixture", "changedIds": [], "transforms": [],
            "matrixScenes": matrix_scenes,
            "contours": [], "boardContours": [], "boardReadiness": [], "findings": [],
            "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
        }))
        .unwrap(),
    )
}

#[cfg(test)]
pub(crate) mod chrome {
    // Shared `VirtualDom` host for Layout workspace chrome tests. Mounts
    // `LayoutWorkspace` with the toast provider, the store test provider, and the
    // stage contexts the chrome needs. Tests provide the runtime plus an
    // `(in_3d, projector_attached)` stage tuple at the root, with an optional
    // `InspectorSelection` override and `FixtureHandles` capture.
    use boardstudio_application::Scope;
    use boardstudio_web_ui_model::selection::SelectionAdapter;
    use boardstudio_web_ui_model::state::{Assembly3dMode, ResolvedAppearance};
    use boardstudio_web_ui_model::store::{AppStore, use_app_store_test_provider};
    use dioxus::prelude::*;
    use std::rc::Rc;

    use crate::objects::{ScopedTreeContext, TreeContext};
    use crate::workspace::input::{LayoutInput, use_layout_input};
    use crate::workspace::runtime_providers::use_layout_runtime_providers;
    use crate::workspace::scene::{Layout3dViewerInput, ProjectedStagePoint, Stage3dBridge};
    use crate::workspace::view::LayoutWorkspace;

    #[derive(Clone)]
    pub struct InspectorSelection(pub Option<TreeContext>);

    #[derive(Clone, Copy)]
    pub struct FixtureHandleState {
        pub store: AppStore,
        pub mode: Signal<bool>,
        pub layout_input: LayoutInput,
    }

    #[derive(Clone, Default)]
    pub struct FixtureHandles(pub Rc<std::cell::RefCell<Option<FixtureHandleState>>>);

    pub fn layout_dom(runtime: Rc<crate::runtime::Runtime>, stage: (bool, bool)) -> VirtualDom {
        let dom = VirtualDom::new(layout_host);
        dom.provide_root_context(runtime);
        dom.provide_root_context(stage);
        dom
    }

    fn layout_host() -> Element {
        use boardstudio_web_ui_shared::ui::toast::ToastProvider;
        rsx! { ToastProvider { ChromeFixture {} } }
    }

    #[component]
    fn ChromeFixture() -> Element {
        let (in_3d, projector_attached) = use_context::<(bool, bool)>();
        let mode = use_signal(|| in_3d);
        use_context_provider(|| Assembly3dMode(mode));
        let runtime = use_context::<Rc<crate::runtime::Runtime>>();
        let store = use_app_store_test_provider(runtime.clone());
        let layout_input = use_layout_input();
        if let Some(handles) = try_use_context::<FixtureHandles>() {
            *handles.0.borrow_mut() = Some(FixtureHandleState {
                store,
                mode,
                layout_input,
            });
        }
        use_context_provider(|| store.panels);
        use_context_provider(|| store.layers);
        use_context_provider(|| boardstudio_web_ui_model::state::WorkspaceState(store.workspace));
        let camera_revision = use_signal(|| 0_u64);
        let canvas_css_size = use_callback(|()| Some((500.0, 300.0)));
        let render_viewer = use_callback(|viewer: Layout3dViewerInput| {
            rsx! {
                div { class: "viewport-3d-canvas-wrap",
                    canvas {}
                    {viewer.overlay}
                }
            }
        });
        use_hook(|| {
            if projector_attached {
                provide_context(Rc::new(Stage3dBridge {
                    project_points: Rc::new(|points| {
                        vec![
                            ProjectedStagePoint {
                                x: 120.0,
                                y: 160.0,
                                visible: true
                            };
                            points.len()
                        ]
                    }),
                    canvas_css_size,
                    camera_revision: Rc::new(move || *camera_revision.read()),
                    part_top_z: Rc::new(|_| Some(2.0)),
                    board_plane_z: 0.0,
                    point_on_plane_at_client: Rc::new(|x, y, z| Some([x as f32, y as f32, z])),
                    pick_at_client: Rc::new(|_, _| Some("part".into())),
                    render_viewer,
                }));
            }
        });
        let appearance = use_memo(|| "light");
        use_context_provider(|| ResolvedAppearance(appearance));
        boardstudio_web_ui_shared::layer_dock::use_layer_dock_provider();
        boardstudio_web_ui_model::parts_state::use_assembly_action_provider();
        let test_selection = try_use_context::<InspectorSelection>().unwrap_or_else(|| {
            InspectorSelection(Some(TreeContext::Component {
                part_id: Some("part".into()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            }))
        });
        let context = use_signal(|| {
            runtime
                .scope()
                .zip(test_selection.0)
                .map(|(scope, context)| ScopedTreeContext { scope, context })
        });
        let anchor = use_signal(|| None::<Scope>);
        use_context_provider(|| SelectionAdapter::new(context, anchor));
        use_layout_runtime_providers();
        let on_browse_parts = use_callback(|()| {});
        rsx! { LayoutWorkspace { on_browse_parts: Some(on_browse_parts) } }
    }
}
