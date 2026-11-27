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
        /// The outgoing 3D canvas painted a frame (`Settled3D`, or `Entering3D`
        /// past its first frame). Without one there is nothing to fade from, so
        /// the 2D backdrop stays fully visible instead of flashing blank.
        revealed: bool,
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

    /// Active `Entering3D` morph ID while still awaiting its first rendered frame.
    #[must_use]
    pub const fn entering_id(self) -> Option<u64> {
        match self {
            Self::Entering3D {
                id,
                first_frame_ready: false,
                ..
            } => Some(id),
            _ => None,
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
        StageMorphPhase::Exiting3D { revealed, .. } => Some(Stage3dPresentation {
            canvas_hidden: !revealed,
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

/// Forced layout read of the live `#stage-3d` box. Called only on the single
/// 3D -> 2D toggle render (never per frame), where `surface_size` is stale.
fn stage_3d_css_size() -> Option<(f64, f64)> {
    let stage = crate::dom::get_element_by_id("stage-3d")?;
    let (_, _, width, height) = crate::dom::client_rect(&stage)?;
    (width.is_finite() && height.is_finite() && width > 1.0 && height > 1.0)
        .then_some((width, height))
}

/// Copyable stage presentation handle passed to [`render_morphed_stage`], keeping
/// `revealed_morph_id` isolated to the leaf `#stage-3d` wrapper so `on_first_frame`
/// never re-renders the workspace body.
#[derive(Clone, Copy)]
pub struct StageMorphView {
    pub nodes: StageNodes,
    entering_id: Option<u64>,
    revealed_morph_id: Signal<Option<u64>>,
}

#[derive(Clone)]
pub struct StageMorphHandle {
    pub phase: StageMorphPhase,
    pub nodes: StageNodes,
    pub tween: Option<CameraMorphTween>,
    pub on_settled: EventHandler<u64>,
    pub on_first_frame: EventHandler<u64>,
    pub inert_handlers: CanvasEventHandlers,
    revealed_morph_id: Signal<Option<u64>>,
}

impl StageMorphHandle {
    #[must_use]
    pub const fn view(&self) -> StageMorphView {
        StageMorphView {
            nodes: self.nodes,
            entering_id: self.phase.entering_id(),
            revealed_morph_id: self.revealed_morph_id,
        }
    }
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
    let phase_cell =
        use_hook(|| Rc::new(Cell::new(StageMorphPhase::from_assembly_3d(assembly_3d))));
    let mut phase_version = use_signal(|| 0_u64);
    let mut revealed_morph_id = use_signal(|| None::<u64>);
    let next_morph_id = use_hook(|| Rc::new(Cell::new(0_u64)));
    let prev_assembly_3d = use_hook(|| Rc::new(Cell::new(assembly_3d)));
    let inert_handlers = use_hook(inert_canvas_handlers);

    // Transition synchronously on the toggle render (without writing a signal) so
    // clicking 2D/3D enters `Entering3D`/`Exiting3D` in one render instead of two.
    if prev_assembly_3d.get() != assembly_3d {
        prev_assembly_3d.set(assembly_3d);
        if !enabled || crate::dom::prefers_reduced_motion() {
            phase_cell.set(StageMorphPhase::from_assembly_3d(assembly_3d));
        } else {
            let view_rect = camera_view_rect(bounds, &store_camera.peek());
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
                target_z,
                MORPH_FOV_START_DEGREES,
            );
            let iso = iso_morph_target_from_top_down(top_down, MORPH_FOV_END_DEGREES);
            let id = next_morph_id.get().wrapping_add(1).max(1);
            next_morph_id.set(id);
            if assembly_3d {
                // Re-entering mid-exit: `#stage-3d` is still mounted and visible, so
                // turn back from the renderer's live pose instead of snapping to 2D.
                let reentry = matches!(
                    phase_cell.get(),
                    StageMorphPhase::Exiting3D { revealed: true, .. }
                );
                phase_cell.set(StageMorphPhase::Entering3D {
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
                let revealed = matches!(
                    phase_cell.get(),
                    StageMorphPhase::Settled3D
                        | StageMorphPhase::Entering3D {
                            first_frame_ready: true,
                            ..
                        }
                        | StageMorphPhase::Exiting3D { revealed: true, .. }
                );
                phase_cell.set(StageMorphPhase::Exiting3D {
                    id,
                    revealed,
                    tween: CameraMorphTween {
                        id,
                        from: None,
                        to: top_down,
                        duration_ms: EXIT_MORPH_DURATION_MS,
                    },
                });
            }
        }
    }

    let on_first_frame = {
        let phase_cell = phase_cell.clone();
        use_callback(move |frame_id: u64| {
            if let StageMorphPhase::Entering3D {
                id,
                tween,
                first_frame_ready: false,
            } = phase_cell.get()
                && id == frame_id
            {
                // Update `phase_cell` without bumping `phase_version`: only the
                // leaf `Stage3dLayer` subscribes to `revealed_morph_id`, avoiding
                // a full workspace re-render just to reveal the canvas.
                phase_cell.set(StageMorphPhase::Entering3D {
                    id,
                    tween,
                    first_frame_ready: true,
                });
                revealed_morph_id.set(Some(id));
            }
        })
    };
    let on_settled = {
        let phase_cell = phase_cell.clone();
        use_callback(move |settled_id: u64| {
            if let Some(next) = phase_cell.get().settled(settled_id) {
                phase_cell.set(next);
                let next_version = phase_version.peek().wrapping_add(1);
                phase_version.set(next_version);
            }
        })
    };

    let _ = phase_version();
    let phase = phase_cell.get();
    let tween = phase.active_tween();
    // Watchdog: a canvas that never reports (mount failure, lost context,
    // unmounted mid-morph) must not park the stage in `Entering3D`/`Exiting3D`.
    // Re-armed per morph; a newer phase cancels it, and unmount drops the task.
    let watchdog = use_hook(|| Rc::new(RefCell::new(None::<dioxus::core::Task>)));
    use_effect(use_reactive((&tween,), {
        let phase_cell = phase_cell.clone();
        move |(tween,)| {
            if let Some(task) = watchdog.borrow_mut().take() {
                task.cancel();
            }
            let Some(tween) = tween else {
                return;
            };
            let delay_ms = (tween.duration_ms.max(0.0) + MORPH_WATCHDOG_SLACK_MS) as u32;
            let phase_cell = phase_cell.clone();
            *watchdog.borrow_mut() = Some(spawn(async move {
                boardstudio_web_runtime::platform::sleep(delay_ms).await;
                if let Some(next) = phase_cell.get().settled(tween.id) {
                    phase_cell.set(next);
                    let _ = phase_version
                        .try_write()
                        .map(|mut version| *version = version.wrapping_add(1));
                }
            }));
        }
    }));

    StageMorphHandle {
        phase,
        nodes: stage_nodes(phase),
        tween,
        on_settled,
        on_first_frame,
        inert_handlers,
        revealed_morph_id,
    }
}

/// `#stage-2d-morph` presentation. `revealed` is the leaf's live first-frame flag
/// for the entering morph. An exit only crossfades (`exit-reveal`) from a 3D frame
/// that actually painted; otherwise the backdrop stays `visible` throughout.
const fn backdrop_state(presentation: Stage3dPresentation, revealed: bool) -> &'static str {
    let canvas_shown = !presentation.canvas_hidden || revealed;
    match (presentation.exiting, canvas_shown) {
        (true, true) => "exit-reveal",
        (false, true) => "hidden",
        (_, false) => "visible",
    }
}

/// `#stage-3d` `(canvas_hidden, inert)` for `presentation` and the live
/// first-frame flag of the entering morph.
const fn stage_3d_flags(presentation: Stage3dPresentation, revealed: bool) -> (bool, bool) {
    let canvas_hidden = presentation.canvas_hidden && !revealed;
    let inert = presentation.inert && (!presentation.canvas_hidden || !revealed);
    (canvas_hidden, inert)
}

/// Leaf `#stage-2d-morph` backdrop wrapper: subscribes to `revealed_morph_id` in
/// isolation so the 2D SVG fades out the instant `#stage-3d` paints its aligned
/// top-down frame (preventing the 2D SVG from ghosting through the transparent
/// WebGL2 canvas during the front-tilt morph).
#[component]
fn Stage2dBackdropLayer(
    presentation: Stage3dPresentation,
    entering_id: Option<u64>,
    revealed_morph_id: Signal<Option<u64>>,
    children: Element,
) -> Element {
    let revealed = entering_id.is_some() && revealed_morph_id() == entering_id;
    let backdrop_state = backdrop_state(presentation, revealed);
    rsx! {
        div {
            id: "stage-2d-morph",
            class: "stage-layer stage-layer-2d pointer-events-none",
            style: "position:absolute;inset:0;z-index:0",
            "data-morph-backdrop": backdrop_state,
            "aria-hidden": "true",
            "inert": "true",
            {children}
        }
    }
}

/// Leaf `#stage-3d` wrapper: subscribes to `revealed_morph_id` in isolation so
/// unhiding the canvas on the first morph frame never re-renders the workspace.
#[component]
fn Stage3dLayer(
    presentation: Stage3dPresentation,
    entering_id: Option<u64>,
    revealed_morph_id: Signal<Option<u64>>,
    children: Element,
) -> Element {
    let revealed = entering_id.is_some() && revealed_morph_id() == entering_id;
    let (canvas_hidden, inert) = stage_3d_flags(presentation, revealed);
    rsx! {
        div {
            id: "stage-3d",
            class: if inert {
                "stage-layer stage-layer-3d pointer-events-none"
            } else {
                "stage-layer stage-layer-3d"
            },
            "data-stage-mode": "3d",
            "data-morph-canvas": canvas_hidden.then_some("hidden"),
            "data-morph-exit": presentation.exiting.then_some("true"),
            // Hidden or leaving: no focus, keyboard camera control or AT output.
            "inert": inert.then_some("true"),
            "aria-hidden": inert.then_some("true"),
            style: "position:relative;z-index:1",
            {children}
        }
    }
}

/// Render a single unified RSX structure across all morph phases so Dioxus
/// keeps `#stage-3d` (and its WebGL2 host) mounted on the same VNode slot
/// across `Entering3D -> Settled3D -> Exiting3D` without teardown/recreation.
pub fn render_morphed_stage(
    view: StageMorphView,
    render_2d_settled: impl FnOnce() -> Element,
    render_2d_backdrop: impl FnOnce() -> Element,
    render_3d: impl FnOnce() -> Element,
) -> Element {
    let nodes = view.nodes;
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
            if nodes.morph_backdrop
                && let Some(presentation) = nodes.stage_3d
            {
                Stage2dBackdropLayer {
                    presentation,
                    entering_id: view.entering_id,
                    revealed_morph_id: view.revealed_morph_id,
                    {render_2d_backdrop()}
                }
            }
            if let Some(presentation) = nodes.stage_3d {
                Stage3dLayer {
                    presentation,
                    entering_id: view.entering_id,
                    revealed_morph_id: view.revealed_morph_id,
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
                StageMorphPhase::Exiting3D {
                    id: 3,
                    tween,
                    revealed: true,
                },
                false,
                true,
                Some(Stage3dPresentation {
                    exiting: true,
                    inert: true,
                    ..shown
                }),
            ),
            (
                StageMorphPhase::Exiting3D {
                    id: 3,
                    tween,
                    revealed: false,
                },
                false,
                true,
                Some(Stage3dPresentation {
                    canvas_hidden: true,
                    exiting: true,
                    inert: true,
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
        let exiting = StageMorphPhase::Exiting3D {
            id: 7,
            tween,
            revealed: true,
        };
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
            revealed: true,
        };
        assert!(exiting.keeps_3d_mounted());
        assert_eq!(exiting.active_tween(), Some(exit_tween));
    }

    #[test]
    fn morph_layers_reveal_on_first_frame_and_never_blank_an_unrevealed_exit() {
        let shown = Stage3dPresentation {
            canvas_hidden: false,
            exiting: false,
            inert: false,
        };
        let entering = Stage3dPresentation {
            canvas_hidden: true,
            inert: true,
            ..shown
        };
        let exit = |canvas_hidden| Stage3dPresentation {
            canvas_hidden,
            exiting: true,
            inert: true,
        };
        // (presentation, live first-frame flag) -> (backdrop, canvas_hidden, inert)
        for (presentation, revealed, backdrop, canvas_hidden, inert) in [
            (entering, false, "visible", true, true),
            (entering, true, "hidden", false, false),
            (shown, false, "hidden", false, false),
            (exit(false), false, "exit-reveal", false, true),
            (exit(true), false, "visible", true, true),
        ] {
            assert_eq!(
                (
                    backdrop_state(presentation, revealed),
                    stage_3d_flags(presentation, revealed)
                ),
                (backdrop, (canvas_hidden, inert)),
                "{presentation:?} revealed={revealed}"
            );
        }
    }
}
