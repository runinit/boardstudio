//! Native inert backend for [`crate::renderer_host`]: same item names, no renderer.
//!
//! Mounting always fails (there is no WebGL without a browser); the query
//! methods return inert defaults so natively compiled viewport code links.
use super::{CanvasAttributes, CaseCanvasScene, ProjectedPoint, SceneMeshBuffers, Status};

/// Inert renderer module handle; [`renderer_module`] always fails natively.
pub struct RendererModule;

/// No renderer module without a browser; always `None`.
pub fn cached_renderer_module() -> Option<RendererModule> {
    None
}

/// No renderer module without a browser; always `Err`.
pub async fn renderer_module() -> Result<RendererModule, String> {
    Err("3D renderer is unavailable in this build".into())
}

/// Preloading the renderer module is a no-op without a browser.
pub async fn prewarm_renderer_module() {}

/// No parked scratch canvas without a browser.
pub fn has_parked_scratch_canvas() -> bool {
    false
}

/// No mounted Case canvas without a browser.
pub fn has_mounted_case_canvas() -> bool {
    false
}

/// Prewarming a scratch canvas is a no-op without a browser.
pub async fn prewarm_scratch_canvas() {}

/// Inert renderer host. Only [`RendererPageHost::mount`] exists to fail;
/// the remaining methods are unreachable natively (mount never succeeds)
/// but must link for natively compiled viewport code.
pub struct RendererPageHost;

impl RendererPageHost {
    pub fn mount(
        _module: &RendererModule,
        _element: crate::dom::Element,
        _input: serde_json::Value,
        _sequence: u64,
        _status: Status,
    ) -> Result<Self, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn acquire_pooled_with_meshes(
        _module: &RendererModule,
        _container: crate::dom::Element,
        _attrs: CanvasAttributes<'_>,
        _request: super::PooledSceneRequest<'_>,
        _status: Status,
    ) -> Result<Self, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn submit_scene(&self, _input: serde_json::Value, _sequence: u64) -> Result<bool, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn set_canvas_attributes(&self, _attrs: CanvasAttributes<'_>) -> Result<(), String> {
        Ok(())
    }

    pub fn reused_initial_scene(&self) -> bool {
        false
    }

    pub fn scene_key(&self) -> Option<String> {
        None
    }

    pub fn submit_scene_with_meshes_keyed(
        &self,
        _input: serde_json::Value,
        _meshes: Option<&SceneMeshBuffers>,
        _sequence: u64,
        _scene_key: Option<String>,
        _case_scene: Option<CaseCanvasScene<'_>>,
    ) -> Result<bool, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn display_matches(&self, _state: &serde_json::Value) -> bool {
        false
    }

    pub fn set_display_state(&self, _state: serde_json::Value) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn set_handles(&self, _handles: serde_json::Value) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn set_live_preview(
        &self,
        _preview: Option<&super::LivePreviewBuffers>,
    ) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn set_interactive(&self, _interactive: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn orbit(&self, _x: f64, _y: f64) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn pan(&self, _dx_css: f64, _dy_css: f64) -> Result<(), String> {
        Ok(())
    }

    pub fn space_pan_listeners(
        _held: std::rc::Rc<std::cell::Cell<bool>>,
    ) -> [Option<crate::dom::DomEventListener>; 3] {
        [None, None, None]
    }

    pub fn zoom(&self, _factor: f64) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn view(&self, _preset: &str) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn fit(&self) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn camera_pose(&self) -> Option<[f32; 7]> {
        None
    }

    pub fn snapshot_camera_pose(&self) -> Option<[f32; 7]> {
        None
    }

    pub fn set_camera_pose(&self, _pose: [f32; 7]) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn restore_camera_pose(&self, _pose: [f32; 7]) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn focus_objects(&self, _ids: &[String]) -> Result<bool, String> {
        Ok(false)
    }

    pub fn pick_at_client(&self, _x: f64, _y: f64) -> Result<Option<String>, String> {
        Ok(None)
    }

    pub fn point_on_plane_at_client(
        &self,
        _x: f64,
        _y: f64,
        _z: f32,
    ) -> Result<Option<[f32; 3]>, String> {
        Ok(None)
    }

    pub fn project_points(&self, points: &[[f32; 3]]) -> Result<Vec<ProjectedPoint>, String> {
        Ok(vec![
            ProjectedPoint {
                x: 0.0,
                y: 0.0,
                visible: false,
            };
            points.len()
        ])
    }

    pub fn canvas_css_size(&self) -> (f64, f64) {
        (0.0, 0.0)
    }

    pub fn park(&self) -> Result<(), String> {
        Ok(())
    }

    pub fn dispose(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Dispose any parked warm WebGL2 renderer host (no-op natively).
pub fn clear_warm_pool() {}

pub fn has_parked_scene(_key: &str) -> bool {
    false
}

pub fn has_parked_case_scene(_case_scene: CaseCanvasScene<'_>) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_host::{
        HighlightSeverity, LiveHighlight, LivePreviewBuffers, LiveProxy, SceneMeshEntry,
    };
    use std::rc::Rc;

    #[test]
    fn inert_host_rejects_live_frames_with_highlights_and_proxies() {
        let host = RendererPageHost;
        let frame = LivePreviewBuffers {
            ids: vec!["live-proxy:mount:m1".into()],
            matrices: vec![1.0; 16],
            board_outline: None,
            highlights: vec![LiveHighlight {
                id: "left/sw".into(),
                severity: HighlightSeverity::Red,
            }],
            proxies: vec![LiveProxy {
                id: "live-proxy:mount:m1".into(),
                mesh: SceneMeshEntry {
                    id: "live-proxy:mount:m1".into(),
                    name: None,
                    color: None,
                    explosion_group: None,
                    positions: Rc::from([0.0_f32; 9].as_slice()),
                    normals: Rc::from([0.0_f32; 9].as_slice()),
                    colors: None,
                    lines: None,
                    edge_starts: None,
                    edge_ends: None,
                },
            }],
        };
        assert_eq!(
            host.set_live_preview(Some(&frame)),
            Err("3D renderer is unavailable in this build".into())
        );
        assert_eq!(
            host.set_live_preview(None),
            Err("3D renderer is unavailable in this build".into())
        );
        assert_eq!(host.scene_key(), None);
        assert_eq!(host.camera_pose(), None);
    }

    #[test]
    fn inert_backend_reports_no_parked_scenes() {
        use boardstudio_model::scope::{Scope, SessionEpoch};
        assert!(!has_parked_scene("warm:1"));
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "project".into(),
            board_id: "board-1".into(),
            instance_id: None,
        };
        assert!(!has_parked_case_scene(CaseCanvasScene {
            scope: &scope,
            pcb_ready: true
        }));
        assert!(!has_parked_scratch_canvas());
        // Native tests exercise the exact-first (unmounted) branch.
        assert!(!has_mounted_case_canvas());
    }
}
