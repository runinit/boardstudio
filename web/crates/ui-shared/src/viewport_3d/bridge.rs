//! Workspace-scoped bridge between the active main-stage `<Viewport3D />` and
//! stage controls (zoom/fit, camera presets, and pure-Rust projected 3D stage
//! overlays), factored out of [`super::host`]. Re-exported through `host` so
//! existing `viewport_3d::…` paths keep resolving.
use boardstudio_web_host::renderer_host::ProjectedPoint;
use dioxus::prelude::*;
use std::{cell::RefCell, rc::Rc};
/// Standard 3D camera orientation presets exposed to stage toolbars.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraViewPreset {
    Top,
    Bottom,
    Isometric,
    Front,
    Side,
}

impl CameraViewPreset {
    /// All presets in reference-design menu order.
    pub const ALL: [Self; 5] = [
        Self::Isometric,
        Self::Top,
        Self::Bottom,
        Self::Front,
        Self::Side,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Bottom => "bottom",
            Self::Isometric => "isometric",
            Self::Front => "front",
            Self::Side => "side",
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Isometric => "Isometric",
            Self::Front => "Front",
            Self::Side => "Side",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CameraViewPreset;

    #[test]
    fn camera_view_presets_have_unique_str_and_label() {
        let cases = [
            (CameraViewPreset::Top, "top", "Top"),
            (CameraViewPreset::Bottom, "bottom", "Bottom"),
            (CameraViewPreset::Isometric, "isometric", "Isometric"),
            (CameraViewPreset::Front, "front", "Front"),
            (CameraViewPreset::Side, "side", "Side"),
        ];
        assert_eq!(
            CameraViewPreset::ALL,
            [
                CameraViewPreset::Isometric,
                CameraViewPreset::Top,
                CameraViewPreset::Bottom,
                CameraViewPreset::Front,
                CameraViewPreset::Side,
            ]
        );
        for (preset, expected_str, expected_label) in cases {
            assert_eq!(preset.as_str(), expected_str);
            assert_eq!(preset.label(), expected_label);
        }
        let mut strs: Vec<&str> = CameraViewPreset::ALL.iter().map(|p| p.as_str()).collect();
        strs.sort_unstable();
        strs.dedup();
        assert_eq!(strs.len(), CameraViewPreset::ALL.len());
    }
}

/// Camera commands dispatched from `CanvasBottomDock` or the 42px stage toolbar
/// to the currently mounted 3D viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Viewport3dCommand {
    Fit,
    ZoomIn,
    ZoomOut,
    OrbitLeft,
    OrbitRight,
    View(CameraViewPreset),
    SetPose([f32; 7]),
    /// Renderer quality toggle, not a camera move: while true the renderer
    /// skips the 2x2 supersample pass (parametric slider scrubs), returning
    /// to crisp frames when cleared.
    SetInteractive(bool),
}

pub type Viewport3dDispatch = Rc<dyn Fn(Viewport3dCommand)>;
pub type Viewport3dProjectPoints = Rc<dyn Fn(&[[f32; 3]]) -> Vec<ProjectedPoint>>;
pub type Viewport3dCanvasCssSize = Rc<dyn Fn() -> (f64, f64)>;
pub type Viewport3dPickAtClient = Rc<dyn Fn(f64, f64) -> Option<String>>;
pub type Viewport3dPointOnPlaneAtClient = Rc<dyn Fn(f64, f64, f32) -> Option<[f32; 3]>>;
pub type Viewport3dCameraPose = Rc<dyn Fn() -> Option<[f32; 7]>>;

/// Pure-Rust command and projection/pick query hooks registered by a mounted `<Viewport3D />`.
#[derive(Clone)]
pub struct Viewport3dQueries {
    pub dispatch: Viewport3dDispatch,
    pub project_points: Viewport3dProjectPoints,
    pub canvas_css_size: Viewport3dCanvasCssSize,
    pub pick_at_client: Viewport3dPickAtClient,
    pub point_on_plane_at_client: Viewport3dPointOnPlaneAtClient,
    pub camera_pose: Viewport3dCameraPose,
}

#[derive(Default)]
struct Viewport3dBridgeSlot {
    next_token: u64,
    camera_revision: u64,
    entries: Vec<(u64, Viewport3dQueries)>,
}

/// Workspace-scoped bridge between the active main-stage `<Viewport3D />` and
/// stage controls (`CanvasBottomDock` zoom/fit, Case's 42px camera presets, and
/// pure-Dioxus projected 3D stage overlays).
#[derive(Clone, Default)]
pub struct Viewport3dControlBridge {
    slot: Rc<RefCell<Viewport3dBridgeSlot>>,
    active: Option<Signal<bool>>,
    camera_revision: Option<Signal<u64>>,
}

impl PartialEq for Viewport3dControlBridge {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.slot, &other.slot)
    }
}

impl Viewport3dControlBridge {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register the live 3D camera command dispatcher; returns an ownership token
    /// used by [`Self::unregister`] so overlapping or stale unmounts restore any
    /// remaining live registrant cleanly.
    pub fn register(&self, dispatcher: Viewport3dDispatch) -> u64 {
        self.register_viewport(Viewport3dQueries {
            dispatch: dispatcher,
            project_points: Rc::new(|points| {
                vec![
                    ProjectedPoint {
                        x: 0.0,
                        y: 0.0,
                        visible: false,
                    };
                    points.len()
                ]
            }),
            canvas_css_size: Rc::new(|| (0.0, 0.0)),
            pick_at_client: Rc::new(|_, _| None),
            point_on_plane_at_client: Rc::new(|_, _, _| None),
            camera_pose: Rc::new(|| None),
        })
    }

    /// Register a live 3D viewport with camera commands plus pure-Rust projection,
    /// canvas CSS size, pick, and Z-plane query hooks.
    pub fn register_viewport(&self, queries: Viewport3dQueries) -> u64 {
        let token = {
            let mut slot = self.slot.borrow_mut();
            slot.next_token = slot.next_token.wrapping_add(1).max(1);
            let token = slot.next_token;
            slot.entries.push((token, queries));
            token
        };
        if let Some(mut active) = self.active
            && active.try_peek().is_ok_and(|cur| !*cur)
        {
            let _ = active.try_write().map(|mut cur| *cur = true);
        }
        token
    }

    /// Unregister the dispatcher matching `token`, preserving any remaining live
    /// registrant on the stack.
    pub fn unregister(&self, token: u64) {
        let (now_empty, top_changed) = {
            let mut slot = self.slot.borrow_mut();
            let prev_top = slot.entries.last().map(|(entry_token, _)| *entry_token);
            slot.entries
                .retain(|(entry_token, _)| *entry_token != token);
            let next_top = slot.entries.last().map(|(entry_token, _)| *entry_token);
            (slot.entries.is_empty(), prev_top != next_top)
        };
        if now_empty
            && let Some(mut active) = self.active
            && active.try_peek().is_ok_and(|cur| *cur)
        {
            let _ = active.try_write().map(|mut cur| *cur = false);
        }
        if top_changed {
            self.bump_camera_revision();
        }
    }

    /// Whether a mounted 3D viewport is currently registered.
    #[must_use]
    pub fn is_active(&self) -> bool {
        if let Some(active) = self.active {
            active()
        } else {
            !self.slot.borrow().entries.is_empty()
        }
    }

    /// Monotonic camera/canvas-size revision. Subscribes reactively in Dioxus
    /// scopes when allocated via [`use_viewport_3d_bridge`], bumping on mount,
    /// scene update, orbit, zoom, fit, view preset, focus, resize, and unmount.
    #[must_use]
    pub fn camera_revision(&self) -> u64 {
        if let Some(camera_revision) = self.camera_revision {
            camera_revision()
        } else {
            self.slot.borrow().camera_revision
        }
    }

    /// Increment the camera revision counter and notify reactive subscribers.
    pub fn bump_camera_revision(&self) {
        let next = {
            let mut slot = self.slot.borrow_mut();
            slot.camera_revision = slot.camera_revision.wrapping_add(1);
            slot.camera_revision
        };
        if let Some(mut camera_revision) = self.camera_revision {
            let _ = camera_revision.try_write().map(|mut cur| *cur = next);
        }
    }

    fn top_queries(&self) -> Option<Viewport3dQueries> {
        self.slot
            .borrow()
            .entries
            .last()
            .map(|(_, entry)| entry.clone())
    }

    /// Project world-mm points into canvas-local CSS pixels. Returns `visible: false`
    /// points when no 3D viewport is mounted.
    #[must_use]
    pub fn project_points(&self, points: &[[f32; 3]]) -> Vec<ProjectedPoint> {
        if let Some(queries) = self.top_queries() {
            (queries.project_points)(points)
        } else {
            vec![
                ProjectedPoint {
                    x: 0.0,
                    y: 0.0,
                    visible: false,
                };
                points.len()
            ]
        }
    }

    /// Current canvas size in CSS pixels, or `(0.0, 0.0)` when unmounted.
    #[must_use]
    pub fn canvas_css_size(&self) -> (f64, f64) {
        self.top_queries()
            .map_or((0.0, 0.0), |queries| (queries.canvas_css_size)())
    }

    /// Hit-test the 3D scene at client CSS coordinates `(client_x, client_y)`.
    #[must_use]
    pub fn pick_at_client(&self, client_x: f64, client_y: f64) -> Option<String> {
        self.top_queries()
            .and_then(|queries| (queries.pick_at_client)(client_x, client_y))
    }

    /// Intersect the camera ray at client CSS coordinates `(client_x, client_y)`
    /// with the horizontal plane `Z = z` in world mm.
    #[must_use]
    pub fn point_on_plane_at_client(
        &self,
        client_x: f64,
        client_y: f64,
        z: f32,
    ) -> Option<[f32; 3]> {
        self.top_queries()
            .and_then(|queries| (queries.point_on_plane_at_client)(client_x, client_y, z))
    }

    /// Dispatch a camera command to the active 3D viewport; returns `false` when unmounted.
    pub fn dispatch(&self, command: Viewport3dCommand) -> bool {
        let Some(queries) = self.top_queries() else {
            return false;
        };
        (queries.dispatch)(command);
        true
    }

    pub fn fit(&self) -> bool {
        self.dispatch(Viewport3dCommand::Fit)
    }

    pub fn zoom_in(&self) -> bool {
        self.dispatch(Viewport3dCommand::ZoomIn)
    }

    pub fn zoom_out(&self) -> bool {
        self.dispatch(Viewport3dCommand::ZoomOut)
    }

    pub fn view(&self, preset: CameraViewPreset) -> bool {
        self.dispatch(Viewport3dCommand::View(preset))
    }

    /// Toggle the renderer's interactive-quality mode (no supersample pass
    /// while true). Returns `false` when no viewport is mounted.
    pub fn set_interactive(&self, interactive: bool) -> bool {
        self.dispatch(Viewport3dCommand::SetInteractive(interactive))
    }

    /// Snapshot the active 3D viewport's live camera pose `[tx, ty, tz, yaw, pitch, distance, fov]`,
    /// or `None` when unmounted or inactive.
    #[must_use]
    pub fn snapshot_camera_pose(&self) -> Option<[f32; 7]> {
        self.top_queries()
            .and_then(|queries| (queries.camera_pose)())
    }

    /// Restore a snapshotted camera pose on the active 3D viewport without mutating
    /// persisted `CaseDisplay` settings. Returns `false` if unmounted or invalid.
    pub fn restore_camera_pose(&self, pose: [f32; 7]) -> bool {
        if boardstudio_web_host::renderer_host::format_camera_pose_command(&pose).is_err() {
            return false;
        }
        self.dispatch(Viewport3dCommand::SetPose(pose))
    }
}

/// Allocate a reactive [`Viewport3dControlBridge`] scoped to the calling component.
pub fn use_viewport_3d_bridge() -> Viewport3dControlBridge {
    let active = use_signal(|| false);
    let camera_revision = use_signal(|| 0_u64);
    let slot = use_hook(|| Rc::new(RefCell::new(Viewport3dBridgeSlot::default())));
    Viewport3dControlBridge {
        slot,
        active: Some(active),
        camera_revision: Some(camera_revision),
    }
}
