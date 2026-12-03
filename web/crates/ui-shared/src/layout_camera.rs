use boardstudio_model::model::{Contour, PartKind, Pose2, ProjectDoc, SceneDelta, Vec2};
pub use boardstudio_web_ui_model::Bounds2;
use boardstudio_web_ui_model::finding_navigation::{
    CameraBasis, include_board_contours, matrix_keycap_size,
};
use std::collections::{BTreeMap, BTreeSet};

/// Bounds of the visible key rectangles and board contours in a 2D design view.
pub fn key_and_contour_bounds(
    keys: impl IntoIterator<Item = (Pose2, Vec2)>,
    contours: &[Contour],
) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = Bounds2::new();
    for (pose, size) in keys {
        bounds.include_rotated_rect(pose, size);
    }
    bounds.include_contours(contours);
    bounds.into_tuple()
}

pub fn layout_canvas_bounds(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
) -> Option<(f64, f64, f64, f64)> {
    let board = doc.boards.iter().find(|b| b.id == board_id)?;
    let mut bounds = Bounds2::new();
    include_board_contours(doc, scene, board_id, &mut bounds);
    let visible: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let parts: BTreeMap<_, _> = doc.parts.iter().map(|p| (p.id.as_str(), p)).collect();
    let defs: BTreeMap<_, _> = doc.definitions.iter().map(|d| (d.id.as_str(), d)).collect();
    let xforms: BTreeMap<_, _> = scene
        .transforms
        .iter()
        .map(|t| (t.id.as_str(), t.pose))
        .collect();
    let matrices: Vec<_> = doc
        .matrices
        .iter()
        .filter(|m| {
            m.board_id.as_deref().is_none_or(|o| o == board_id)
                || m.part_ids.iter().any(|id| visible.contains(id.as_str()))
        })
        .collect();
    let mut matrix_caps = BTreeMap::new();
    for m in &matrices {
        let Some(proj) = scene.matrix_scenes.iter().find(|p| p.matrix_id == m.id) else {
            continue;
        };
        for c in proj.cells.iter().filter(|c| c.enabled) {
            if let Some(mid) = c.member_id.as_deref().filter(|id| visible.contains(id)) {
                let part = parts.get(mid).copied();
                let def = part
                    .and_then(|p| defs.get(p.definition_id.as_str()).copied())
                    .or_else(|| defs.get(m.definition_id.as_str()).copied());
                matrix_caps.insert(mid, matrix_keycap_size(m, part, def));
            } else {
                bounds.include_rotated_rect(c.pose, m.pitch);
            }
        }
    }
    for p in doc.parts.iter().filter(|p| visible.contains(p.id.as_str())) {
        let pose = xforms.get(p.id.as_str()).copied().unwrap_or(p.pose);
        bounds.include_point(pose.at);
        let def = defs.get(p.definition_id.as_str()).copied();
        let cap = def
            .is_some_and(|d| matches!(d.kind, PartKind::Switch))
            .then(|| {
                matrix_caps
                    .get(p.id.as_str())
                    .copied()
                    .or(p.keycap)
                    .or_else(|| def.and_then(|d| d.keycap))
            })
            .flatten();
        if let Some(size) = cap {
            bounds.include_rotated_rect(pose, size);
        } else if let Some(d) = def {
            for pt in &d.courtyard {
                bounds.include_local_point(pose, false, *pt);
            }
        }
    }
    Some(bounds.pad_or((-35.0, 35.0, -25.0, 25.0), 12.0))
}

pub fn aspect_bounds(bounds: (f64, f64, f64, f64), surface: (f64, f64)) -> (f64, f64, f64, f64) {
    Bounds2::aspect(bounds, surface)
}

pub fn layout_camera_basis(
    doc: &ProjectDoc,
    scene: &SceneDelta,
    board_id: &str,
    surface: (f64, f64),
) -> Option<CameraBasis> {
    Some(CameraBasis {
        bounds: aspect_bounds(layout_canvas_bounds(doc, scene, board_id)?, surface),
        surface,
    })
}

/// 2D canvas zoom limits shared by wheel and Zoom buttons. These are the pinned
/// TypeScript Workbench limits (`Math.min(4, Math.max(0.25, ...))`).
pub const MIN_ZOOM: f64 = 0.25;
pub const MAX_ZOOM: f64 = 4.0;

/// Wheel zoom: `basis_ratio` converts the stored camera zoom into the displayed
/// (reference) scale, which is the scale the limits apply to.
pub fn wheel_zoom(current: f64, basis_ratio: f64, delta_y: f64) -> f64 {
    (current * basis_ratio * (-delta_y * 0.001).exp()).clamp(MIN_ZOOM, MAX_ZOOM) / basis_ratio
}

/// One Zoom button step on the displayed scale; `direction < 0` zooms out.
pub fn step_zoom(effective: f64, direction: f64) -> f64 {
    if direction < 0.0 {
        (effective / 1.2).max(MIN_ZOOM)
    } else {
        (effective * 1.2).min(MAX_ZOOM)
    }
}

/// Cursor anchor for a wheel-zoom tick: the pointer location the zoom keeps
/// fixed. Plain data (no web-sys) so burst coalescing stays unit-testable on
/// every target; the page shell converts to/from `PointerLocation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelAnchor {
    pub world: Vec2,
    pub x_fraction: f64,
    pub y_fraction: f64,
}

/// One coalesced wheel-zoom burst: the summed deltas plus the latest cursor
/// anchor. Applied once via `wheel_zoom` + `zoom_center_for_anchor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WheelZoomBatch {
    pub total_delta_y: f64,
    pub anchor: WheelAnchor,
    pub samples: u32,
}

/// Accumulates the wheel ticks of one frame into a single zoom application.
/// The wheel handler pushes every tick and schedules one rAF flush while
/// `push` reports one is already pending; the flush replays the stored ticks
/// through `wheel_zoom` and applies the final zoom once, so a burst of N
/// ticks costs one `Runtime::submit`. The replay (not the summed delta)
/// defines the final zoom: per-tick clamping is history-dependent, so a
/// burst that hits a limit mid-burst then backs off ends exactly where
/// sequential application ends, where clamping the sum once would not.
#[derive(Debug, Default)]
pub struct WheelZoomCoalescer {
    pending_delta_y: f64,
    deltas: Vec<f64>,
    samples: u32,
    anchor: Option<WheelAnchor>,
    flush_scheduled: bool,
}

impl WheelZoomCoalescer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one tick. Returns true when the caller must schedule a flush;
    /// false means a flush is already pending (or the delta carried nothing).
    /// Non-finite deltas never poison the sum; the anchor still tracks the
    /// latest cursor position.
    pub fn push(&mut self, delta_y: f64, anchor: WheelAnchor) -> bool {
        self.anchor = Some(anchor);
        if delta_y.is_finite() {
            self.pending_delta_y += delta_y;
            self.deltas.push(delta_y);
            self.samples += 1;
        }
        if self.samples == 0 || self.flush_scheduled {
            return false;
        }
        self.flush_scheduled = true;
        true
    }

    /// Take the pending burst for a single zoom application. `None` means no
    /// flush was needed. Always clears the scheduled flag, even when empty.
    pub fn take_batch(&mut self) -> Option<WheelZoomBatch> {
        self.flush_scheduled = false;
        if self.samples == 0 {
            return None;
        }
        let batch = WheelZoomBatch {
            total_delta_y: self.pending_delta_y,
            anchor: self.anchor?,
            samples: self.samples,
        };
        self.pending_delta_y = 0.0;
        self.deltas.clear();
        self.samples = 0;
        self.anchor = None;
        Some(batch)
    }

    /// Replay the burst's ticks through `wheel_zoom` from `start_zoom`, so
    /// the coalesced final zoom equals sequential per-tick application,
    /// including mid-burst clamps. `None` means no flush is pending.
    pub fn coalesced_zoom(&self, start_zoom: f64, basis_ratio: f64) -> Option<f64> {
        if self.samples == 0 {
            return None;
        }
        let mut zoom = start_zoom;
        for delta in &self.deltas {
            zoom = wheel_zoom(zoom, basis_ratio, *delta);
        }
        Some(zoom)
    }

    pub fn pending_samples(&self) -> u32 {
        self.samples
    }

    pub fn is_flush_scheduled(&self) -> bool {
        self.flush_scheduled
    }
}

/// Cursor-anchored zoom center for `zoom`. Same math as the TypeScript
/// Workbench anchor; `CanvasNavigationState::zoom_center_at` delegates here
/// so there is exactly one copy of the formula.
pub fn zoom_center_for_anchor(
    (min_x, max_x, min_y, max_y): (f64, f64, f64, f64),
    anchor: WheelAnchor,
    zoom: f64,
) -> Vec2 {
    let base_width = (max_x - min_x).max(50.0);
    let base_height = (max_y - min_y).max(50.0);
    Vec2 {
        x: anchor.world.x
            - (min_x + max_x - base_width / zoom) * 0.5
            - anchor.x_fraction * base_width / zoom,
        y: anchor.world.y - (min_y + max_y + base_height / zoom) * 0.5
            + anchor.y_fraction * base_height / zoom,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitCamera {
    pub center: Vec2,
    pub zoom: f64,
}

/// Shared 2D canvas Fit-board / Fit-selection camera solve used across
/// Layout, PCB, Keymap, and Keycaps.
pub fn fit_camera(
    canvas_bounds: (f64, f64, f64, f64),
    target_bounds: (f64, f64, f64, f64),
    surface: (f64, f64),
    toolbar_height: f64,
) -> Option<FitCamera> {
    let vals = [
        canvas_bounds.0,
        canvas_bounds.1,
        canvas_bounds.2,
        canvas_bounds.3,
        target_bounds.0,
        target_bounds.1,
        target_bounds.2,
        target_bounds.3,
        surface.0,
        surface.1,
        toolbar_height,
    ];
    if vals.iter().any(|v| !v.is_finite()) || surface.0 <= 0.0 || surface.1 <= 0.0 {
        return None;
    }
    let (cw, ch) = (
        (canvas_bounds.1 - canvas_bounds.0 + 40.0).max(50.0),
        (canvas_bounds.3 - canvas_bounds.2 + 40.0).max(50.0),
    );
    let (tw, th) = (
        (target_bounds.1 - target_bounds.0 + 24.0).max(1.0),
        (target_bounds.3 - target_bounds.2 + 24.0).max(1.0),
    );
    let aspect = surface.0.max(1.0) / surface.1.max(1.0);
    let (vw, vh) = (cw.max(ch * aspect), ch.max(cw / aspect));
    let (top, bottom) = (toolbar_height + 24.0, 24.0);
    let zoom = (vw / tw * (surface.0 - 32.0).max(1.0) / surface.0)
        .min(vh / th * (surface.1 - top - bottom).max(1.0) / surface.1)
        .max(0.01);
    Some(FitCamera {
        center: Vec2 {
            x: (target_bounds.0 + target_bounds.1 - canvas_bounds.0 - canvas_bounds.1) * 0.5,
            y: (target_bounds.2 + target_bounds.3 - canvas_bounds.2 - canvas_bounds.3) * 0.5
                + (top - bottom) / 2.0 * vh / zoom / surface.1,
        },
        zoom,
    })
}

pub fn bridge_camera_offset(viewport_bounds: (f64, f64, f64, f64), target: Vec2) -> Vec2 {
    // The Layout view box is already centered on the visible-part bounds; camera.center is
    // a pan delta from that origin, not an absolute world-space target.
    let viewport_center = Vec2 {
        x: (viewport_bounds.0 + viewport_bounds.1) * 0.5,
        y: (viewport_bounds.2 + viewport_bounds.3) * 0.5,
    };
    Vec2 {
        x: target.x - viewport_center.x,
        y: target.y - viewport_center.y,
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ZOOM, MIN_ZOOM, aspect_bounds, bridge_camera_offset, step_zoom, wheel_zoom};
    use boardstudio_model::model::Vec2;

    #[test]
    fn aspect_bounds_expands_without_cropping() {
        let b = aspect_bounds((0.0, 100.0, 0.0, 50.0), (100.0, 100.0));
        assert_eq!(b, (0.0, 100.0, -25.0, 75.0));
    }

    #[test]
    fn wheel_zoom_is_clamped_and_does_not_move_past_a_limit() {
        // In range: exp(-deltaY / 1000) scaling.
        let zoomed = wheel_zoom(1.0, 1.0, -400.0);
        assert!((zoomed - (0.4f64).exp()).abs() < 1e-12);
        // Far beyond either limit clamps to it.
        assert_eq!(wheel_zoom(1.0, 1.0, -100_000.0), 4.0);
        assert_eq!(wheel_zoom(1.0, 1.0, 100_000.0), 0.25);
        // Already at a limit: further wheel in that direction leaves zoom unchanged.
        assert_eq!(wheel_zoom(MAX_ZOOM, 1.0, -400.0), MAX_ZOOM);
        assert_eq!(wheel_zoom(MIN_ZOOM, 1.0, 400.0), MIN_ZOOM);
        // The opposite direction still moves off the limit.
        assert!(wheel_zoom(MAX_ZOOM, 1.0, 400.0) < MAX_ZOOM);
        assert!(wheel_zoom(MIN_ZOOM, 1.0, -400.0) > MIN_ZOOM);
        // A non-unit basis ratio limits the displayed scale, not the stored zoom.
        let ratio = 2.0;
        assert_eq!(wheel_zoom(1.5, ratio, -100_000.0) * ratio, MAX_ZOOM);
        assert_eq!(wheel_zoom(0.1, ratio, 100_000.0) * ratio, MIN_ZOOM);
    }

    #[test]
    fn zoom_buttons_stop_at_the_same_limits() {
        assert_eq!(step_zoom(MAX_ZOOM, 1.0), MAX_ZOOM);
        assert_eq!(step_zoom(MIN_ZOOM, -1.0), MIN_ZOOM);
        assert_eq!(step_zoom(3.9, 1.0), MAX_ZOOM);
        assert_eq!(step_zoom(0.26, -1.0), MIN_ZOOM);
        assert!((step_zoom(1.0, 1.0) - 1.2).abs() < 1e-12);
        assert!((step_zoom(1.0, -1.0) - 1.0 / 1.2).abs() < 1e-12);
    }

    #[test]
    fn selected_bridge_camera_uses_a_viewport_relative_pan_delta() {
        let viewport_bounds = (0.0, 280.0, -80.0, 0.0);
        let bridge_center = Vec2 { x: 270.0, y: -30.0 };

        let camera_offset = bridge_camera_offset(viewport_bounds, bridge_center);

        assert!((camera_offset.x - 130.0).abs() < 1e-9);
        assert!((camera_offset.y - 10.0).abs() < 1e-9);
    }
}

/// Native regression tests for Issue 2 (laggy wheel zoom): a burst of wheel
/// ticks inside one frame must coalesce into a single zoom application whose
/// final zoom matches sequential application within float tolerance.
#[cfg(test)]
mod wheel_coalescing_tests {
    use super::{WheelAnchor, WheelZoomCoalescer, wheel_zoom, zoom_center_for_anchor};
    use boardstudio_model::model::Vec2;

    const BOUNDS: (f64, f64, f64, f64) = (-100.0, 100.0, -80.0, 80.0);
    const RATIO: f64 = 1.0;
    const OLD_ZOOM: f64 = 1.0;

    fn anchor_at(x: f64, y: f64) -> WheelAnchor {
        WheelAnchor {
            world: Vec2 { x, y },
            x_fraction: 0.5,
            y_fraction: 0.5,
        }
    }

    fn sequential_zoom(deltas: &[f64]) -> f64 {
        let mut zoom = OLD_ZOOM;
        for delta in deltas {
            zoom = wheel_zoom(zoom, RATIO, *delta);
        }
        zoom
    }

    #[test]
    fn burst_coalesces_into_one_flush_matching_sequential_zoom() {
        let deltas = [-120.0, -80.0, 45.0, -30.0, 15.0];
        let mut burst = WheelZoomCoalescer::new();
        // Only the first push schedules a flush; non-finite ticks are ignored.
        assert!(burst.push(deltas[0], anchor_at(1.0, 2.0)));
        assert!(!burst.push(f64::NAN, anchor_at(0.0, 0.0)));
        for delta in &deltas[1..] {
            assert!(!burst.push(*delta, anchor_at(10.0, -5.0)));
        }
        assert!(burst.is_flush_scheduled());
        assert_eq!(burst.pending_samples(), deltas.len() as u32);

        let batch = burst.take_batch().expect("burst holds one pending batch");
        assert_eq!(batch.samples as usize, deltas.len());
        assert_eq!(
            batch.anchor,
            anchor_at(10.0, -5.0),
            "the latest anchor wins"
        );
        assert!(burst.take_batch().is_none(), "one flush consumes the burst");
        assert!(!burst.is_flush_scheduled());
        assert!(
            burst.push(45.0, anchor_at(0.0, 0.0)),
            "a new burst reschedules"
        );

        let expected = sequential_zoom(&deltas);
        let coalesced = wheel_zoom(OLD_ZOOM, RATIO, batch.total_delta_y);
        assert!(
            (coalesced - expected).abs() < 1e-9,
            "coalesced {coalesced} != sequential {expected}"
        );
        let expected_center = zoom_center_for_anchor(BOUNDS, anchor_at(10.0, -5.0), expected);
        let coalesced_center = zoom_center_for_anchor(BOUNDS, batch.anchor, coalesced);
        assert!((coalesced_center.x - expected_center.x).abs() < 1e-9);
        assert!((coalesced_center.y - expected_center.y).abs() < 1e-9);
    }

    #[test]
    fn coalesced_burst_keeps_the_zoom_clamp_even_when_crossing_it_mid_burst() {
        let mut burst = WheelZoomCoalescer::new();
        for _ in 0..32 {
            burst.push(-400.0, anchor_at(0.0, 0.0));
        }
        let batch = burst.take_batch().expect("burst holds one pending batch");
        assert_eq!(
            wheel_zoom(OLD_ZOOM, RATIO, batch.total_delta_y),
            super::MAX_ZOOM
        );
        assert_eq!(sequential_zoom(&[-400.0; 32]), super::MAX_ZOOM);

        // Start at max: a huge zoom-out slams into the min clamp, then a small
        // zoom-in steps back off it. Summing then clamping once must match
        // sequential application.
        let start = super::MAX_ZOOM;
        let deltas = [100_000.0, -50.0];
        let mut crossing = WheelZoomCoalescer::new();
        for delta in deltas {
            crossing.push(delta, anchor_at(10.0, -5.0));
        }
        let expected = deltas
            .iter()
            .fold(start, |zoom, delta| wheel_zoom(zoom, RATIO, *delta));
        let coalesced = crossing
            .coalesced_zoom(start, RATIO)
            .expect("burst holds pending ticks");
        assert!(
            (coalesced - expected).abs() < 1e-9,
            "coalesced {coalesced} != sequential {expected}"
        );
    }
}

#[cfg(test)]
mod behavior_tests;
