use dioxus::prelude::{ReadSignal, Signal};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraDragTool {
    #[default]
    Orbit,
    Pan,
}

/// The workbench stage and its dock share the selected drag gesture.
#[derive(Clone, Copy)]
pub struct StageCameraDragTool {
    pub tool: Signal<CameraDragTool>,
    pub in_dock: ReadSignal<bool>,
}

pub(super) fn wheel_zoom(delta: f64) -> f64 {
    (delta.signum() * (delta.abs() * 0.001).min(1.0)).exp()
}

pub(super) fn crossed_drag_threshold(start: (f64, f64), point: (f64, f64)) -> bool {
    (point.0 - start.0).abs() + (point.1 - start.1).abs() > 4.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_zoom_is_reversible_and_caps_large_deltas() {
        assert_eq!(wheel_zoom(0.0), 1.0);
        assert_eq!(wheel_zoom(1000.0), wheel_zoom(5000.0));
        assert!((wheel_zoom(250.0) * wheel_zoom(-250.0) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn click_tolerance_is_measured_from_pointer_down_in_css_pixels() {
        assert!(!crossed_drag_threshold((12.0, 20.0), (14.0, 18.0)));
        assert!(crossed_drag_threshold((12.0, 20.0), (14.0, 17.9)));
    }
}

/// A Case draft and its provisional CAD lease expire together.
pub struct Drag<D, P> {
    pub draft: Option<D>,
    pub preview: Option<P>,
}

impl<D, P> Default for Drag<D, P> {
    fn default() -> Self {
        Self {
            draft: None,
            preview: None,
        }
    }
}

impl<D, P> Drag<D, P> {
    pub fn retire(&mut self) -> (Option<D>, Option<P>) {
        (self.draft.take(), self.preview.take())
    }
}

pub fn current_exact_case(
    owner: &boardstudio_web_runtime::case_generation_lifecycle::CaseGenerationOwner,
    scope: &boardstudio_application::Scope,
    token: boardstudio_application::SnapshotToken,
    revision: u64,
    prepared_revision: u64,
    exact: bool,
) -> bool {
    exact
        && scope == &owner.scope
        && token == owner.token
        && revision == owner.revision
        && prepared_revision == owner.revision
}

#[cfg(test)]
#[test]
fn exact_result_reuse_and_export_require_the_current_owner() {
    use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
    use boardstudio_web_runtime::case_generation_lifecycle::CaseGenerationOwner;

    let mut scope = Scope {
        session_epoch: SessionEpoch(1),
        scope_epoch: 0,
        document_id: "keyboard".into(),
        board_id: "left".into(),
        instance_id: Some("primary".into()),
    };
    let owner = CaseGenerationOwner {
        scope: scope.clone(),
        token: SnapshotToken(3),
        revision: 8,
    };
    assert!(current_exact_case(&owner, &scope, owner.token, 8, 8, true));
    assert!(!current_exact_case(&owner, &scope, owner.token, 8, 7, true));
    assert!(!current_exact_case(
        &owner,
        &scope,
        owner.token,
        8,
        8,
        false
    ));
    assert!(!current_exact_case(
        &owner,
        &scope,
        SnapshotToken(2),
        8,
        8,
        true
    ));
    scope.instance_id = Some("flipped".into());
    assert!(!current_exact_case(&owner, &scope, owner.token, 8, 8, true));
}

#[derive(Clone, PartialEq)]
pub(super) struct ProjectionInputs {
    pub source: usize,
    pub preview: usize,
    pub keycaps: Option<u64>,
    pub models: Vec<(String, usize, Option<[f64; 16]>)>,
    pub theme: String,
    pub board_style: &'static str,
}

impl ProjectionInputs {
    /// A provisional CAD replacement can carry a captured handle only when the other inputs agree.
    pub fn continues_drag_in(&self, next: &Self) -> bool {
        self.source != next.source
            && self.preview == next.preview
            && self.keycaps == next.keycaps
            && self.models == next.models
            && self.theme == next.theme
            && self.board_style == next.board_style
    }
}

#[cfg(test)]
#[test]
fn only_a_provisional_geometry_change_can_carry_a_drag() {
    let before = ProjectionInputs {
        source: 1,
        preview: 2,
        keycaps: Some(3),
        models: vec![("module-model/a/0".into(), 4, None)],
        theme: "dark".into(),
        board_style: "pcb",
    };
    let next = ProjectionInputs {
        source: 5,
        ..before.clone()
    };
    assert!(before.continues_drag_in(&next));
    assert!(!before.continues_drag_in(&before));
    assert!(!before.continues_drag_in(&ProjectionInputs {
        keycaps: Some(6),
        ..next.clone()
    }));
    assert!(!before.continues_drag_in(&ProjectionInputs {
        preview: 6,
        ..next.clone()
    }));
    assert!(!before.continues_drag_in(&ProjectionInputs {
        models: vec![],
        ..next.clone()
    }));
    assert!(!before.continues_drag_in(&ProjectionInputs {
        theme: "light".into(),
        ..next
    }));
}

pub const MORPH_FOV_START_DEGREES: f32 = 10.0;
pub const MORPH_FOV_END_DEGREES: f32 = 30.0;
/// Front-only tilt target: matches 2D top-down yaw (`-PI/2`) so the board
/// pitches down toward the viewer from the front without sideways yaw spin.
pub const MORPH_ISO_YAW_RAD: f32 = -std::f32::consts::FRAC_PI_2;
pub const MORPH_ISO_PITCH_RAD: f32 = 0.80;
pub const ENTRY_MORPH_DURATION_MS: f64 = 340.0;
pub const EXIT_MORPH_DURATION_MS: f64 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphCameraPose {
    pub target: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub fov_y_degrees: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraMorphTween {
    pub id: u64,
    pub from: Option<MorphCameraPose>,
    pub to: MorphCameraPose,
    pub duration_ms: f64,
}

impl MorphCameraPose {
    /// Decode the renderer's live `cameraPose()` values, ordered like
    /// [`encode_renderer_pose_command`]: `[tx, ty, tz, yaw, pitch, distance, fov]`.
    #[must_use]
    pub fn from_renderer_pose([tx, ty, tz, yaw, pitch, distance, fov_y_degrees]: [f32; 7]) -> Self {
        Self {
            target: [tx, ty, tz],
            yaw,
            pitch,
            distance,
            fov_y_degrees,
        }
    }

    /// Apparent vertical world span (in mm) at the camera target plane.
    #[must_use]
    pub fn apparent_height_mm(self) -> f32 {
        let half_fov = (self.fov_y_degrees.clamp(1.0, 120.0) * 0.5).to_radians();
        2.0 * self.distance.max(0.1) * half_fov.tan()
    }
}

/// Map a 2D SVG `viewBox` `(vx, vy, vw, vh)` and viewport CSS size `(w_px, h_px)`
/// to an aligned top-down 3D camera pose matching `preserveAspectRatio="xMidYMid meet"`
/// and `<g transform="scale(1,-1)">`.
#[must_use]
pub fn top_down_pose_from_view_rect(
    view_rect: (f64, f64, f64, f64),
    viewport_css: (f64, f64),
    target_z: f32,
    fov_y_degrees: f32,
) -> MorphCameraPose {
    let (vx, vy, vw, vh) = view_rect;
    let vw = vw.max(1.0);
    let vh = vh.max(1.0);
    let aspect = if viewport_css.0.is_finite()
        && viewport_css.1.is_finite()
        && viewport_css.0 > 1.0
        && viewport_css.1 > 1.0
    {
        viewport_css.0 / viewport_css.1
    } else {
        vw / vh
    };
    let visible_height = vh.max(vw / aspect.max(0.01));
    let fov = fov_y_degrees.clamp(1.0, 120.0);
    let half_fov = f64::from(fov).to_radians() * 0.5;
    let distance = (visible_height / (2.0 * half_fov.tan())).max(1.0) as f32;
    MorphCameraPose {
        target: [(vx + vw * 0.5) as f32, -(vy + vh * 0.5) as f32, target_z],
        yaw: -std::f32::consts::FRAC_PI_2,
        pitch: std::f32::consts::FRAC_PI_2 - 0.0005,
        distance,
        fov_y_degrees: fov,
    }
}

/// Compute the front-angled 3D target pose corresponding to a top-down 2D pose
/// (pure front pitch tilt, preserving straight-on yaw and board framing).
#[must_use]
pub fn iso_morph_target_from_top_down(
    top_down: MorphCameraPose,
    target_fov_y_degrees: f32,
) -> MorphCameraPose {
    let fov = target_fov_y_degrees.clamp(1.0, 120.0);
    let half_fov = (fov * 0.5).to_radians();
    let visible_height = top_down.apparent_height_mm() * 1.04;
    let distance = (visible_height / (2.0 * half_fov.tan())).max(1.0);
    MorphCameraPose {
        target: top_down.target,
        yaw: MORPH_ISO_YAW_RAD,
        pitch: MORPH_ISO_PITCH_RAD,
        distance,
        fov_y_degrees: fov,
    }
}

/// Shortest signed angular delta in `[-PI, PI]`.
#[must_use]
pub fn shortest_angle_delta(from: f32, to: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let pi = std::f32::consts::PI;
    (to - from + pi).rem_euclid(tau) - pi
}

/// Cubic ease-out dolly-zoom pose interpolation keeping apparent board scale linear.
#[must_use]
pub fn interpolate_camera_pose(
    from: MorphCameraPose,
    to: MorphCameraPose,
    t: f32,
) -> MorphCameraPose {
    let t = t.clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t).powi(3);
    let lerp = |a: f32, b: f32| a + (b - a) * e;
    let fov_y_degrees = lerp(from.fov_y_degrees, to.fov_y_degrees).clamp(1.0, 120.0);
    let apparent_height = lerp(from.apparent_height_mm(), to.apparent_height_mm());
    let distance = (apparent_height / (2.0 * (fov_y_degrees * 0.5).to_radians().tan())).max(0.1);
    MorphCameraPose {
        target: [
            lerp(from.target[0], to.target[0]),
            lerp(from.target[1], to.target[1]),
            lerp(from.target[2], to.target[2]),
        ],
        yaw: from.yaw + shortest_angle_delta(from.yaw, to.yaw) * e,
        pitch: lerp(from.pitch, to.pitch),
        distance,
        fov_y_degrees,
    }
}

#[must_use]
pub fn encode_renderer_pose_command(pose: MorphCameraPose) -> String {
    format!(
        "pose:{:.4},{:.4},{:.4},{:.6},{:.6},{:.4},{:.3}",
        pose.target[0],
        pose.target[1],
        pose.target[2],
        pose.yaw,
        pose.pitch,
        pose.distance,
        pose.fov_y_degrees,
    )
}

#[cfg(test)]
mod morph_camera_tests {
    use super::*;

    #[test]
    fn top_down_pose_maps_svg_viewbox_center_and_meet_aspect() {
        let wide =
            top_down_pose_from_view_rect((-100.0, -50.0, 200.0, 100.0), (1200.0, 400.0), 1.6, 8.0);
        // SVG center (0, 0) maps to world (0, 0) via scale(1,-1).
        assert_eq!(wide.target, [0.0, 0.0, 1.6]);
        assert!((wide.yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((wide.apparent_height_mm() - 100.0).abs() < 1e-2);

        // Tall viewport fits width, so visible height scales up by vw / aspect.
        let tall =
            top_down_pose_from_view_rect((-100.0, -50.0, 200.0, 100.0), (400.0, 400.0), 1.6, 8.0);
        assert!((tall.apparent_height_mm() - 200.0).abs() < 1e-2);
    }

    #[test]
    fn dolly_zoom_interpolation_keeps_apparent_scale_monotonic_and_wraps_yaw_shortest_arc() {
        let from = MorphCameraPose {
            target: [10.0, -20.0, 1.6],
            yaw: 3.0,
            pitch: 0.55,
            distance: 200.0,
            fov_y_degrees: 34.0,
        };
        let to = MorphCameraPose {
            target: [10.0, -20.0, 1.6],
            yaw: -3.0,
            pitch: 1.57,
            distance: 850.0,
            fov_y_degrees: 8.0,
        };
        let mid = interpolate_camera_pose(from, to, 0.5);
        // Shortest path from +3.0 to -3.0 crosses +-PI (~+3.14 -> -3.0), delta ~ +0.283.
        assert!(mid.yaw > 3.0 && mid.yaw < 3.3);
        let h_from = from.apparent_height_mm();
        let h_to = to.apparent_height_mm();
        let h_mid = mid.apparent_height_mm();
        assert!(h_mid >= h_from.min(h_to) && h_mid <= h_from.max(h_to));
        assert!(encode_renderer_pose_command(mid).starts_with("pose:"));
    }

    #[test]
    fn live_renderer_pose_decodes_in_pose_command_order() {
        let pose = MorphCameraPose::from_renderer_pose([1.5, -2.0, 0.8, -1.25, 0.5, 240.0, 34.0]);
        assert_eq!(
            encode_renderer_pose_command(pose),
            "pose:1.5000,-2.0000,0.8000,-1.250000,0.500000,240.0000,34.000"
        );
    }
}

#[cfg(test)]
mod behavior_tests;
