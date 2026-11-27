//! Shared 2D <-> 3D in-place stage morph controller and unified stage shell
//! used by Layout, PCB, Keymap, and Keycaps workspaces.
use crate::canvas_surface::{CanvasEventHandlers, camera_view_rect};
use crate::viewport_3d::{
    camera::{
        CameraMorphTween, ENTRY_MORPH_DURATION_MS, EXIT_MORPH_DURATION_MS, MORPH_FOV_END_DEGREES,
        MORPH_FOV_START_DEGREES, iso_morph_target_from_top_down, top_down_pose_from_view_rect,
    },
    sources::prewarm_renderer_module,
};
use boardstudio_application::CameraState;
use boardstudio_model::model::ProjectDoc;
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// Grace period past a morph's duration before the stage stops waiting for the
/// canvas to report it settled (renderer failure, lost context, unmount).
const MORPH_WATCHDOG_SLACK_MS: f64 = 250.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StageMorphPhase {
    Settled2D,
    Entering3D {
        id: u64,
        tween: CameraMorphTween,
        first_frame_ready: bool,
    },
    Settled3D,
    Exiting3D {
        id: u64,
        tween: CameraMorphTween,
    },
}

impl StageMorphPhase {
    #[must_use]
    pub const fn from_assembly_3d(assembly_3d: bool) -> Self {
        if assembly_3d {
            Self::Settled3D
        } else {
            Self::Settled2D
        }
    }

    #[must_use]
    pub const fn keeps_3d_mounted(self) -> bool {
        !matches!(self, Self::Settled2D)
    }

    #[must_use]
    pub const fn active_tween(self) -> Option<CameraMorphTween> {
        match self {
            Self::Entering3D { tween, .. } | Self::Exiting3D { tween, .. } => Some(tween),
            Self::Settled2D | Self::Settled3D => None,
        }
    }

    /// The phase after morph `settled_id` finishes, or `None` when that morph is
    /// no longer the active one (a newer toggle superseded it).
    #[must_use]
    pub const fn settled(self, settled_id: u64) -> Option<Self> {
        match self {
            Self::Entering3D { id, .. } if id == settled_id => Some(Self::Settled3D),
            Self::Exiting3D { id, .. } if id == settled_id => Some(Self::Settled2D),
            _ => None,
        }
    }
}

/// Which stage nodes a morph phase mounts. `#stage-2d` (live SVG and status pills)
/// exists only in `Settled2D` — the `run-drag-browser.py` contract — while morphs
/// keep an inert `#stage-2d-morph` backdrop under the `#stage-3d` WebGL host, which
/// stays mounted from `Entering3D` through `Exiting3D`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageNodes {
    pub settled_2d: bool,
    pub morph_backdrop: bool,
    pub stage_3d: Option<Stage3dPresentation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stage3dPresentation {
    /// Hide only the `<canvas>` until its first morph frame; status and error
    /// chrome inside `#stage-3d` stay visible.
    pub canvas_hidden: bool,
    /// Fade the whole 3D stage out over the 2D backdrop.
    pub exiting: bool,
    /// Ignore pointer/wheel input while the canvas is invisible or leaving.
    pub inert: bool,
}

#[must_use]
pub const fn stage_nodes(phase: StageMorphPhase) -> StageNodes {
    let stage_3d = match phase {
        StageMorphPhase::Settled2D => None,
        StageMorphPhase::Settled3D
        | StageMorphPhase::Entering3D {
            first_frame_ready: true,
            ..
        } => Some(Stage3dPresentation {
            canvas_hidden: false,
            exiting: false,
            inert: false,
        }),
        StageMorphPhase::Entering3D {
            first_frame_ready: false,
            ..
        } => Some(Stage3dPresentation {
            canvas_hidden: true,
            exiting: false,
            inert: true,
        }),
        StageMorphPhase::Exiting3D { .. } => Some(Stage3dPresentation {
            canvas_hidden: false,
            exiting: true,
            inert: true,
        }),
    };
    StageNodes {
        settled_2d: matches!(phase, StageMorphPhase::Settled2D),
        morph_backdrop: matches!(
            phase,
            StageMorphPhase::Entering3D { .. } | StageMorphPhase::Exiting3D { .. }
        ),
        stage_3d,
    }
}

/// Handlers for the `#stage-2d-morph` backdrop: it must never take the live SVG
/// ref (`onmounted`) or pointer/wheel input from the real 2D stage.
#[must_use]
pub fn inert_canvas_handlers() -> CanvasEventHandlers {
    CanvasEventHandlers {
        mount: EventHandler::new(|_| {}),
        start_pan: EventHandler::new(|_| {}),
        move_pointer: EventHandler::new(|_| {}),
        end_pointer: EventHandler::new(|_| {}),
        cancel_pointer: EventHandler::new(|_| {}),
        lost_capture: EventHandler::new(|_| {}),
        keyboard: EventHandler::new(|_| {}),
        key_up: EventHandler::new(|_| {}),
        wheel: EventHandler::new(|_| {}),
    }
}

/// Half the active board's PCB thickness in mm, used as the morph's Z focus plane.
#[must_use]
pub fn board_midplane_z(document: &ProjectDoc, board_id: &str) -> f32 {
    document
        .boards
        .iter()
        .find(|board| board.id == board_id)
        .map_or(1.6_f32, |board| board.thickness as f32)
        * 0.5
}

fn stage_3d_css_size() -> Option<(f64, f64)> {
    let stage = crate::dom::get_element_by_id("stage-3d")?;
    let (_, _, width, height) = crate::dom::client_rect(&stage)?;
    (width.is_finite() && height.is_finite() && width > 1.0 && height > 1.0)
        .then_some((width, height))
}

#[derive(Clone)]
pub struct StageMorphHandle {
    pub phase: StageMorphPhase,
    pub nodes: StageNodes,
    pub tween: Option<CameraMorphTween>,
    pub on_settled: EventHandler<u64>,
    pub on_first_frame: EventHandler<u64>,
    pub inert_handlers: CanvasEventHandlers,
}

/// Drive smooth in-place 2D <-> 3D camera morph transitions with a cancellable
/// per-morph watchdog and background renderer module prewarming.
pub fn use_stage_morph(
    assembly_3d: bool,
    enabled: bool,
    store_camera: Signal<CameraState>,
    bounds: (f64, f64, f64, f64),
    surface_size: Signal<(f64, f64)>,
    target_z: f32,
) -> StageMorphHandle {
    use_hook(prewarm_renderer_module);
    let mut morph_phase = use_signal(|| StageMorphPhase::from_assembly_3d(assembly_3d));
    let next_morph_id = use_hook(|| Rc::new(Cell::new(0_u64)));
    let prev_assembly_3d = use_hook(|| Rc::new(Cell::new(assembly_3d)));
    let live_bounds = use_hook(|| Rc::new(Cell::new(bounds)));
    live_bounds.set(bounds);
    let live_target_z = use_hook(|| Rc::new(Cell::new(target_z)));
    live_target_z.set(target_z);
    let live_enabled = use_hook(|| Rc::new(Cell::new(enabled)));
    live_enabled.set(enabled);
    let inert_handlers = use_hook(inert_canvas_handlers);

    use_effect(use_reactive((&assembly_3d,), move |(assembly_3d,)| {
        if prev_assembly_3d.get() == assembly_3d {
            return;
        }
        prev_assembly_3d.set(assembly_3d);
        if !live_enabled.get() || crate::dom::prefers_reduced_motion() {
            morph_phase.set(StageMorphPhase::from_assembly_3d(assembly_3d));
            return;
        }
        let view_rect = camera_view_rect(live_bounds.get(), &store_camera.peek());
        let viewport_css = if assembly_3d {
            *surface_size.peek()
        } else {
            // The 2D surface size goes stale while 3D is shown (entered directly in
            // `Settled3D`, or resized in 3D); the exit pose frames the live 3D stage.
            stage_3d_css_size().unwrap_or(*surface_size.peek())
        };
        let top_down = top_down_pose_from_view_rect(
            view_rect,
            viewport_css,
            live_target_z.get(),
            MORPH_FOV_START_DEGREES,
        );
        let iso = iso_morph_target_from_top_down(top_down, MORPH_FOV_END_DEGREES);
        let id = next_morph_id.get().wrapping_add(1).max(1);
        next_morph_id.set(id);
        if assembly_3d {
            // Re-entering mid-exit: `#stage-3d` is still mounted and visible, so
            // turn back from the renderer's live pose instead of snapping to 2D.
            let reentry = matches!(*morph_phase.peek(), StageMorphPhase::Exiting3D { .. });
            morph_phase.set(StageMorphPhase::Entering3D {
                id,
                tween: CameraMorphTween {
                    id,
                    from: (!reentry).then_some(top_down),
                    to: iso,
                    duration_ms: ENTRY_MORPH_DURATION_MS,
                },
                first_frame_ready: reentry,
            });
        } else {
            morph_phase.set(StageMorphPhase::Exiting3D {
                id,
                tween: CameraMorphTween {
                    id,
                    from: None,
                    to: top_down,
                    duration_ms: EXIT_MORPH_DURATION_MS,
                },
            });
        }
    }));

    let on_first_frame = use_callback(move |frame_id: u64| {
        let current = *morph_phase.peek();
        if let StageMorphPhase::Entering3D {
            id,
            tween,
            first_frame_ready: false,
        } = current
            && id == frame_id
        {
            morph_phase.set(StageMorphPhase::Entering3D {
                id,
                tween,
                first_frame_ready: true,
            });
        }
    });
    let on_settled = use_callback(move |settled_id: u64| {
        let current = *morph_phase.peek();
        if let Some(next) = current.settled(settled_id) {
            morph_phase.set(next);
        }
    });

    let phase = morph_phase();
    let tween = phase.active_tween();
    // Watchdog: a canvas that never reports (mount failure, lost context,
    // unmounted mid-morph) must not park the stage in `Entering3D`/`Exiting3D`.
    // Re-armed per morph; a newer phase cancels it, and unmount drops the task.
    let watchdog = use_hook(|| Rc::new(RefCell::new(None::<dioxus::core::Task>)));
    use_effect(use_reactive((&tween,), move |(tween,)| {
        if let Some(task) = watchdog.borrow_mut().take() {
            task.cancel();
        }
        let Some(tween) = tween else {
            return;
        };
        let delay_ms = (tween.duration_ms.max(0.0) + MORPH_WATCHDOG_SLACK_MS) as u32;
        *watchdog.borrow_mut() = Some(spawn(async move {
            boardstudio_web_runtime::platform::sleep(delay_ms).await;
            let current = *morph_phase.peek();
            if let Some(next) = current.settled(tween.id) {
                morph_phase.set(next);
            }
        }));
    }));

    StageMorphHandle {
        phase,
        nodes: stage_nodes(phase),
        tween,
        on_settled,
        on_first_frame,
        inert_handlers,
    }
}

/// Render a single unified RSX structure across all morph phases so Dioxus
/// keeps `#stage-3d` (and its WebGL2 host) mounted on the same VNode slot
/// across `Entering3D -> Settled3D -> Exiting3D` without teardown/recreation.
pub fn render_morphed_stage(
    nodes: StageNodes,
    render_2d_settled: impl FnOnce() -> Element,
    render_2d_backdrop: impl FnOnce() -> Element,
    render_3d: impl FnOnce() -> Element,
) -> Element {
    rsx! {
        div { class: "relative flex min-h-0 min-w-0 flex-1 flex-col",
            if nodes.settled_2d {
                div {
                    id: "stage-2d",
                    class: "stage-layer stage-layer-2d",
                    "data-stage-mode": "2d",
                    {render_2d_settled()}
                }
            }
            if nodes.morph_backdrop {
                div {
                    id: "stage-2d-morph",
                    class: "stage-layer stage-layer-2d pointer-events-none",
                    style: "position:absolute;inset:0;z-index:0",
                    "aria-hidden": "true",
                    "inert": "true",
                    {render_2d_backdrop()}
                }
            }
            if let Some(presentation) = nodes.stage_3d {
                div {
                    id: "stage-3d",
                    class: "stage-layer stage-layer-3d",
                    "data-stage-mode": "3d",
                    "data-morph-canvas": presentation.canvas_hidden.then_some("hidden"),
                    "data-morph-exit": presentation.exiting.then_some("true"),
                    // Hidden or leaving: no focus, keyboard camera control or AT output.
                    "inert": presentation.inert.then_some("true"),
                    "aria-hidden": presentation.inert.then_some("true"),
                    style: if presentation.inert {
                        "position:relative;z-index:1;pointer-events:none"
                    } else {
                        "position:relative;z-index:1"
                    },
                    {render_3d()}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_nodes_mount_live_2d_only_when_settled_and_never_hide_3d_chrome() {
        let top =
            top_down_pose_from_view_rect((-50.0, -50.0, 100.0, 100.0), (800.0, 600.0), 0.8, 8.0);
        let tween = CameraMorphTween {
            id: 3,
            from: Some(top),
            to: iso_morph_target_from_top_down(top, 34.0),
            duration_ms: 360.0,
        };
        let shown = Stage3dPresentation {
            canvas_hidden: false,
            exiting: false,
            inert: false,
        };
        for (phase, settled_2d, morph_backdrop, stage_3d) in [
            (StageMorphPhase::Settled2D, true, false, None),
            (
                StageMorphPhase::Entering3D {
                    id: 3,
                    tween,
                    first_frame_ready: false,
                },
                false,
                true,
                Some(Stage3dPresentation {
                    canvas_hidden: true,
                    inert: true,
                    ..shown
                }),
            ),
            (
                StageMorphPhase::Entering3D {
                    id: 3,
                    tween,
                    first_frame_ready: true,
                },
                false,
                true,
                Some(shown),
            ),
            (StageMorphPhase::Settled3D, false, false, Some(shown)),
            (
                StageMorphPhase::Exiting3D { id: 3, tween },
                false,
                true,
                Some(Stage3dPresentation {
                    exiting: true,
                    inert: true,
                    ..shown
                }),
            ),
        ] {
            assert_eq!(
                stage_nodes(phase),
                StageNodes {
                    settled_2d,
                    morph_backdrop,
                    stage_3d,
                },
                "{phase:?}"
            );
        }
    }

    #[test]
    fn only_the_active_morph_settles_the_stage() {
        let top =
            top_down_pose_from_view_rect((-50.0, -50.0, 100.0, 100.0), (800.0, 600.0), 0.8, 8.0);
        let tween = CameraMorphTween {
            id: 7,
            from: None,
            to: top,
            duration_ms: 320.0,
        };
        let entering = StageMorphPhase::Entering3D {
            id: 7,
            tween,
            first_frame_ready: false,
        };
        let exiting = StageMorphPhase::Exiting3D { id: 7, tween };
        assert_eq!(entering.settled(7), Some(StageMorphPhase::Settled3D));
        assert_eq!(exiting.settled(7), Some(StageMorphPhase::Settled2D));
        assert_eq!(entering.settled(6), None);
        assert_eq!(exiting.settled(8), None);
        assert_eq!(StageMorphPhase::Settled3D.settled(7), None);
        assert_eq!(StageMorphPhase::Settled2D.settled(7), None);
    }

    #[test]
    fn morph_phase_keeps_3d_mounted_during_entry_and_exit_only() {
        let top =
            top_down_pose_from_view_rect((-50.0, -50.0, 100.0, 100.0), (800.0, 600.0), 0.8, 8.0);
        let iso = iso_morph_target_from_top_down(top, 34.0);
        let enter_tween = CameraMorphTween {
            id: 1,
            from: Some(top),
            to: iso,
            duration_ms: 360.0,
        };
        let exit_tween = CameraMorphTween {
            id: 2,
            from: None,
            to: top,
            duration_ms: 320.0,
        };

        assert!(!StageMorphPhase::Settled2D.keeps_3d_mounted());
        assert!(StageMorphPhase::Settled2D.active_tween().is_none());
        assert!(StageMorphPhase::Settled3D.keeps_3d_mounted());
        assert!(StageMorphPhase::Settled3D.active_tween().is_none());

        let entering = StageMorphPhase::Entering3D {
            id: 1,
            tween: enter_tween,
            first_frame_ready: false,
        };
        assert!(entering.keeps_3d_mounted());
        assert_eq!(entering.active_tween(), Some(enter_tween));

        let exiting = StageMorphPhase::Exiting3D {
            id: 2,
            tween: exit_tween,
        };
        assert!(exiting.keeps_3d_mounted());
        assert_eq!(exiting.active_tween(), Some(exit_tween));
    }
}
