//! Native inert backend for [`crate::renderer_host`]: same item names, no renderer.
//!
//! Mounting always fails (there is no WebGL without a browser); the query
//! methods return inert defaults so natively compiled viewport code links.
use super::{CanvasAttributes, ProjectedPoint, SceneMeshBuffers, Status};

/// Inert renderer module handle; [`renderer_module`] always fails natively.
pub struct RendererModule;

/// No renderer module without a browser; always `Err`.
pub async fn renderer_module() -> Result<RendererModule, String> {
    Err("3D renderer is unavailable in this build".into())
}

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

    pub fn mount_with_meshes(
        _module: &RendererModule,
        _element: crate::dom::Element,
        _input: serde_json::Value,
        _meshes: Option<&SceneMeshBuffers>,
        _sequence: u64,
        _status: Status,
    ) -> Result<Self, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn acquire_pooled_with_meshes(
        _module: &RendererModule,
        _container: crate::dom::Element,
        _attrs: CanvasAttributes<'_>,
        _input: serde_json::Value,
        _meshes: Option<&SceneMeshBuffers>,
        _sequence: u64,
        _scene_key: Option<String>,
        _initial_pose: Option<&str>,
        _status: Status,
    ) -> Result<Self, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn submit_scene(&self, _input: serde_json::Value, _sequence: u64) -> Result<bool, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn submit_scene_with_meshes(
        &self,
        _input: serde_json::Value,
        _meshes: Option<&SceneMeshBuffers>,
        _sequence: u64,
    ) -> Result<bool, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn submit_scene_with_meshes_keyed(
        &self,
        _input: serde_json::Value,
        _meshes: Option<&SceneMeshBuffers>,
        _sequence: u64,
        _scene_key: Option<String>,
    ) -> Result<bool, String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn set_display_state(&self, _state: serde_json::Value) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn set_handles(&self, _handles: serde_json::Value) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
    }

    pub fn orbit(&self, _x: f64, _y: f64) -> Result<(), String> {
        Err("3D renderer is unavailable in this build".into())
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
