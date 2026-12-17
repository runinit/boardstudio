//! Canvas Anchor pick mode for an anchored matrix or an independent part. The Anchor token arms
//! it; every committable key then draws a pick button, hovering previews the Core-evaluated
//! post-commit poses, and a click commits one `SetMatrixAnchor` / `SetPartAnchor` Undo
//! entry. Esc, a second token press or a selection change leaves pick mode without a revision.
use super::layout_rail::{GLYPH_ANCHOR, LayoutTransformRuntime, raise_toast};
use super::shared_types::TreeContext;
use crate::anchor_pick::{
    AnchorPickCandidates, PickCommit, PickTarget, anchor_is_target, anchor_key_label,
    anchor_pick_candidates, pick_commit, preview_anchor_poses,
};
use crate::canvas_interaction::{CanvasMode, LayoutInteraction};
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, SnapshotToken};
use boardstudio_core_kernel::matrix::layout::evaluated_part_pose;
use boardstudio_model::model::{Matrix, MatrixScene, Pose2, ProjectDoc, Vec2};
use boardstudio_web_ui_model::transform_feedback::{FeedbackDelta, FeedbackEvent, FeedbackState};
use dioxus::prelude::*;
use std::{collections::HashMap, rc::Rc};

/// Which selection a canvas Anchor pick retargets.
#[derive(Clone, PartialEq)]
pub enum AnchorPickOwner {
    Matrix {
        matrix: Rc<Matrix>,
        projection: Rc<MatrixScene>,
        context: TreeContext,
    },
    Part {
        part_id: String,
    },
}

impl AnchorPickOwner {
    fn context(&self) -> TreeContext {
        match self {
            Self::Matrix { context, .. } => context.clone(),
            Self::Part { part_id } => TreeContext::Component {
                part_id: Some(part_id.clone()),
                matrix_id: None,
                row: None,
                column: None,
                assembly_id: None,
            },
        }
    }
}

/// Resolve one anchor pick commit against the accepted snapshot it is handed.
/// The commit is evaluated once by the caller on the same synchronous stack;
/// the resolver only re-checks that the snapshot it runs against is still the
/// submitted one before submitting the precomputed operation.
fn pick_resolver(
    context: TreeContext,
    commit: PickCommit,
    token: SnapshotToken,
    revision: u64,
) -> EditResolver {
    EditResolver::new("layout-anchor-pick", move |accepted: &AcceptedSnapshot| {
        if accepted.token != token || accepted.document.revision != revision {
            return Resolution::Retire("The anchor target is no longer available.".into());
        }
        let owner = match &context {
            TreeContext::Matrix { matrix_id } => matrix_id.clone(),
            TreeContext::Component {
                part_id: Some(part_id),
                ..
            } => part_id.clone(),
            _ => return Resolution::Retire("The selection can no longer anchor.".into()),
        };
        Resolution::submit(vec![owner], commit.operation.clone())
    })
}

fn toggle_rail_anchor_pick(
    interaction: LayoutInteraction,
    mut armed: Signal<bool>,
    disarm: impl Fn() + 'static,
) -> bool {
    if *armed.peek() {
        disarm();
    } else if interaction.begin(CanvasMode::PickingRailAnchor) {
        armed.set(true);
        interaction.on_cancel(disarm);
        return true;
    }
    false
}

type AnchorProjection = Callback<Vec<(String, Vec2)>, Vec<Option<(f64, f64)>>>;

/// Supplies the rail's current placement and inserts the picker's Anchor button.
#[derive(Clone)]
pub struct ProjectedRailRenderer(Rc<dyn Fn(Option<Element>) -> Element>);

impl<F: Fn(Option<Element>) -> Element + 'static> From<F> for ProjectedRailRenderer {
    fn from(render: F) -> Self {
        Self(Rc::new(render))
    }
}

impl PartialEq for ProjectedRailRenderer {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[component]
pub fn LayoutAnchorPickOverlay(
    runtime: LayoutTransformRuntime,
    pick_owner: AnchorPickOwner,
    #[props(default)] project: Option<AnchorProjection>,
    #[props(default)] projected_rail: Option<ProjectedRailRenderer>,
) -> Element {
    let runtime = runtime.0;
    let interaction = use_context::<LayoutInteraction>();
    let mode = CanvasMode::PickingRailAnchor;
    let armed = use_signal(|| false);
    let preview = use_signal(Vec::<(String, Pose2)>::new);
    let feedback = use_signal(FeedbackState::default);
    let toast_gen = use_signal(|| 0_u64);
    let context = pick_owner.context();
    let disarm = move || {
        let (mut armed, mut preview) = (armed, preview);
        if !*armed.peek() {
            return;
        }
        interaction.end(mode);
        armed.set(false);
        preview.set(Vec::new());
        // peek: the stale-arm effect calls this and must not subscribe to the feedback it writes.
        let mut feedback = feedback;
        let dismissed = boardstudio_web_ui_model::transform_feedback::advance_feedback(
            &feedback.peek(),
            FeedbackEvent::Dismiss,
        );
        feedback.set(dismissed);
    };
    // A stale arm (owner or selection moved on) drops without writing.
    use_effect(use_reactive((&context,), move |_| disarm()));
    use_drop(move || {
        if armed.try_peek().is_ok_and(|armed| *armed) {
            interaction.end(mode);
        }
    });

    // Subscribe narrowly to live camera updates while pick mode is armed so 2D
    // anchor-pick targets follow pan/zoom without re-rendering the workspace body.
    if let Some(store) = try_use_context::<boardstudio_web_ui_model::AppStore>()
        && armed()
    {
        let _ = store.camera.read();
    }
    let Some(accepted) = runtime.model().accepted else {
        return rsx! {};
    };
    let document = accepted.document;
    let scenes = accepted.scene.matrix_scenes.as_slice();
    let Some(projected) = anchor_pick_candidates(&document, &context) else {
        return projected_rail.map_or_else(|| rsx! {}, |rail| (rail.0)(None));
    };
    let current_poses: HashMap<String, Pose2> = match &pick_owner {
        AnchorPickOwner::Matrix { projection, .. } => projection
            .cells
            .iter()
            .filter_map(|cell| cell.member_id.clone().map(|id| (id, cell.pose)))
            .collect(),
        AnchorPickOwner::Part { part_id } => document
            .parts
            .iter()
            .find(|part| part.id == *part_id)
            .map(|part| (part.id.clone(), evaluated_part_pose(&document, part)))
            .into_iter()
            .collect(),
    };
    let hover_ring = {
        let (document, context) = (document.clone(), context.clone());
        Rc::new(move |target: Option<PickTarget>| {
            let mut preview = preview;
            match target {
                Some(target) => {
                    preview.set(preview_anchor_poses(&document, &context, &target));
                }
                None => {
                    preview.set(Vec::new());
                }
            }
        })
    };
    // Clicking a ring commits one Undo entry and leaves pick mode; a stale pick reports and disarms.
    let commit_pick = {
        let (runtime, context) = (runtime.clone(), context.clone());
        Rc::new(move |target: PickTarget| {
            if interaction.current() != Some(mode) || runtime.model().gesture.is_some() {
                return;
            }
            // Single evaluation: the labels and the committed operation come
            // from one `pick_commit` call against the live accepted snapshot;
            // the resolver runs synchronously against that same snapshot.
            let before = runtime.model().accepted.as_ref().and_then(|accepted| {
                pick_commit(&accepted.document, &context, &target)
                    .map(|commit| (accepted.token, accepted.document.revision, commit))
            });
            let Some((token, revision, commit)) = before else {
                runtime.report("The anchor target is no longer available.");
                disarm();
                return;
            };
            // The labels name the anchor before the edit lands.
            let labels = (
                commit.item_label.clone(),
                commit.old_anchor_label.clone(),
                commit.new_anchor_label.clone(),
            );
            match runtime.commit(
                "layout-anchor-pick",
                pick_resolver(context.clone(), commit, token, revision),
            ) {
                Ok(snapshot) if anchor_is_target(&snapshot.document, &context, &target) => {
                    raise_toast(
                        feedback,
                        toast_gen,
                        format!("{} anchored to {}", labels.0, labels.2),
                        FeedbackDelta::Text(format!("was {}", labels.1)),
                    );
                }
                Ok(_) => runtime.report("The anchor target is no longer available."),
                Err(message) => runtime.report(message),
            }
            disarm();
        })
    };
    let toggle = Rc::new(move || {
        toggle_rail_anchor_pick(interaction, armed, disarm);
    });
    let (Some(project), Some(rail)) = (project, projected_rail) else {
        return rsx! {};
    };
    let is_armed = armed();
    let button = rsx! {
        button {
            r#type: "button",
            "data-pick": "anchor",
            aria_label: "Pick anchor",
            aria_pressed: is_armed,
            aria_controls: "anchorPoints",
            onclick: move |_| toggle(),
            svg { view_box: "-8 -8 16 16", "aria-hidden": "true",
                path { d: "{GLYPH_ANCHOR}", fill: "none", stroke: "currentColor", stroke_width: "1.5" }
            }
        }
    };
    let anchors = is_armed.then(|| {
        projected_anchor_points(
            &document,
            scenes,
            &projected,
            project,
            hover_ring,
            commit_pick,
        )
    });
    let moved = if is_armed {
        preview()
            .into_iter()
            .filter(|(id, pose)| current_poses.get(id).is_some_and(|current| current != pose))
            .map(|(id, pose)| (id, pose.at))
            .collect()
    } else {
        Vec::new()
    };
    let preview_points = project.call(moved);
    rsx! {
        {(rail.0)(Some(button))}
        div {
            id: "anchorPoints",
            class: "anchor-points",
            hidden: !is_armed,
            inert: (!is_armed).then_some(""),
            {anchors}
            for (x, y) in preview_points.into_iter().flatten() {
                span { class: "anchor-point-preview", "data-anchor-pick-preview": "true",
                    aria_hidden: "true", style: "left:{x}px;top:{y}px" }
            }
        }
        if let Some(toast) = feedback().toast {
            div { class: "layout-stage-toast", role: "status", "{toast.text()} · 1 Undo step" }
        }
    }
}

/// Only the shared resolver's live key candidates enter the projected picker.
fn projected_anchor_candidates(
    candidates: &AnchorPickCandidates,
    scenes: &[MatrixScene],
    project: impl FnOnce(Vec<(String, Vec2)>) -> Vec<Option<(f64, f64)>>,
) -> Vec<(PickTarget, bool, (f64, f64))> {
    let candidates: Vec<_> = candidates
        .keys
        .iter()
        .filter_map(|key| {
            let scene = scenes
                .iter()
                .find(|scene| scene.matrix_id == key.matrix_id)?;
            let cell = scene
                .cells
                .iter()
                .find(|cell| cell.enabled && cell.row == key.row && cell.column == key.column)?;
            let target = PickTarget {
                matrix_id: key.matrix_id.clone(),
                row: key.row,
                column: key.column,
            };
            Some((target, key.current, (cell.member_id.clone()?, cell.pose.at)))
        })
        .collect();
    let positions = project(
        candidates
            .iter()
            .map(|(_, _, position)| position.clone())
            .collect(),
    );
    candidates
        .into_iter()
        .zip(positions)
        .filter_map(|((target, current, _), point)| Some((target, current, point?)))
        .collect()
}

fn projected_anchor_points(
    document: &ProjectDoc,
    scenes: &[MatrixScene],
    candidates: &AnchorPickCandidates,
    project: AnchorProjection,
    hover: Rc<dyn Fn(Option<PickTarget>)>,
    commit: Rc<dyn Fn(PickTarget)>,
) -> Element {
    let points =
        projected_anchor_candidates(candidates, scenes, |positions| project.call(positions));
    rsx! {
        for (target, current, (x, y)) in points {
            {
                let id = format!("{}:{}:{}", target.matrix_id, target.row, target.column);
                let label = anchor_key_label(document, &target.matrix_id, target.row, target.column);
                let class = if current { "anchor-point is-set" } else { "anchor-point" };
                let (enter, leave, focus, blur, commit) = (hover.clone(), hover.clone(), hover.clone(), hover.clone(), commit.clone());
                let (hover_target, focus_target) = (target.clone(), target.clone());
                rsx! {
                    button {
                        key: "{id}",
                        r#type: "button",
                        class,
                        "data-anchor-pick-candidate": "true",
                        "data-anchor": "{id}",
                        aria_label: if current { "Current anchor: {label}" } else { "Anchor to {label}" },
                        disabled: current,
                        style: "left:{x}px;top:{y}px",
                        onpointerenter: move |_| enter(Some(hover_target.clone())),
                        onpointerleave: move |_| leave(None),
                        onfocus: move |_| focus(Some(focus_target.clone())),
                        onblur: move |_| blur(None),
                        onclick: move |_| commit(target.clone()),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::test_support::{one_key_scene, scene};
    use boardstudio_web_layout_core::anchor_pick::AnchorKeyCandidate;

    #[test]
    fn shared_anchor_pick_esc_and_second_press_cancel_without_an_edit() {
        use crate::canvas_interaction::{CanvasEvent, CanvasKey};
        use std::cell::Cell;

        type Probe = Rc<Cell<Option<(LayoutInteraction, Signal<bool>)>>>;
        fn mount() -> Element {
            let probe = use_context::<Probe>();
            probe.set(Some((
                crate::canvas_interaction::use_layout_interaction(),
                use_signal(|| false),
            )));
            rsx! {}
        }

        let runtime =
            crate::ported_suite::open_runtime(crate::workspace::test_support::switch_document(
                "anchor-cancel",
                "Anchor cancel",
                &["part"],
            ));
        let revision = crate::ported_suite::revision(&runtime);
        let probe = Probe::default();
        let mut dom = VirtualDom::new(mount);
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();
        let (interaction, armed) = probe.get().expect("picker mounted");
        let disarm = move || {
            interaction.end(CanvasMode::PickingRailAnchor);
            let mut armed = armed;
            armed.set(false);
        };
        for escape in [true, false] {
            assert!(toggle_rail_anchor_pick(interaction, armed, disarm));
            assert_eq!(interaction.current(), Some(CanvasMode::PickingRailAnchor));
            if escape {
                interaction.handle(CanvasEvent::KeyDown {
                    key: CanvasKey::Escape,
                    layout: true,
                    canvas: true,
                    typing: false,
                    prevented: false,
                });
            } else {
                assert!(!toggle_rail_anchor_pick(interaction, armed, disarm));
            }
            assert!(!*armed.peek());
            assert_eq!(interaction.current(), None);
            assert_eq!(crate::ported_suite::revision(&runtime), revision);
        }
    }

    #[test]
    fn projected_picker_omits_missing_and_offscreen_keys_and_marks_current() {
        let scenes = scene(&[
            one_key_scene("current", 1.0, 2.0, &[]),
            one_key_scene("offscreen", 3.0, 4.0, &[]),
            one_key_scene("excluded", 5.0, 6.0, &[]),
        ]);
        let candidates = AnchorPickCandidates {
            keys: ["current", "missing", "offscreen"]
                .into_iter()
                .map(|id| AnchorKeyCandidate {
                    matrix_id: id.to_owned(),
                    row: 0,
                    column: 0,
                    current: id == "current",
                })
                .collect(),
            majors: vec![],
        };
        let actual = projected_anchor_candidates(&candidates, &scenes.matrix_scenes, |points| {
            assert_eq!(
                points,
                vec![
                    ("matrix/current/r0c0".to_owned(), Vec2 { x: 1.0, y: 2.0 }),
                    ("matrix/offscreen/r0c0".to_owned(), Vec2 { x: 3.0, y: 4.0 }),
                ]
            );
            vec![Some((20.0, 30.0)), None]
        });
        assert_eq!(
            actual,
            vec![(
                PickTarget {
                    matrix_id: "current".into(),
                    row: 0,
                    column: 0
                },
                true,
                (20.0, 30.0)
            )]
        );
    }
}
