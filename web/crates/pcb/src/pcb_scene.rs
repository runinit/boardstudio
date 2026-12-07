//! Read-only host scene projection for the currently accepted PCB board.
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_model::model::{Net, Part, PartDefinition, Pose2, ProjectDoc, SceneDelta, Side};
use boardstudio_web_ui_model::PtrArc;
use boardstudio_web_ui_shared::footprint_graphics::{
    render_batched_pads_svg, render_footprint_graphics,
};
use boardstudio_web_ui_shared::svg_points::polygon_points_display;
use dioxus::prelude::*;
use std::{
    collections::{BTreeSet, HashMap},
    rc::Rc,
};

mod mount_holes;
mod nets;
mod parts;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcbPartHit {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub generation: u64,
    pub part_id: String,
    pub additive: bool,
    pub range: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcbPartPointerDown {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub generation: u64,
    pub part_id: String,
    pub pointer_id: i64,
    pub client_x: i32,
    pub client_y: i32,
    pub additive: bool,
    pub range: bool,
}

#[derive(Props, Clone)]
pub struct PcbSceneProps {
    pub snapshot: AcceptedSnapshot,
    pub document: PtrArc<ProjectDoc>,
    pub scope: Scope,
    pub selected_ids: Vec<String>,
    #[props(default)]
    pub selected_net: Option<Net>,
    pub generation: u64,
    pub on_part_hit: EventHandler<PcbPartHit>,
    pub on_part_pointer_down: EventHandler<PcbPartPointerDown>,
    pub on_module_select: EventHandler<String>,
}

impl PartialEq for PcbSceneProps {
    fn eq(&self, other: &Self) -> bool {
        self.snapshot.token == other.snapshot.token
            && self.snapshot.document.revision == other.snapshot.document.revision
            && self.document == other.document
            && self.scope == other.scope
            && self.selected_ids == other.selected_ids
            && self.selected_net == other.selected_net
            && self.generation == other.generation
    }
}

/// Templates are indexed separately from the instance SVG so selection and
/// layer changes can reuse the board's generator-parameter keys.
#[derive(PartialEq, Eq)]
struct PcbFootprints {
    templates: Vec<(usize, usize)>,
    assignments: Vec<(usize, Option<usize>)>,
}

impl PcbFootprints {
    fn instances<'a>(
        &'a self,
        document: &'a ProjectDoc,
    ) -> impl Iterator<Item = (&'a Part, Option<&'a PartDefinition>, Option<usize>)> {
        self.assignments.iter().map(|&(part_index, template_id)| {
            let part = &document.parts[part_index];
            let definition = template_id.map(|id| &document.definitions[self.templates[id].0]);
            (part, definition, template_id)
        })
    }

    fn project(document: &ProjectDoc, board_id: &str) -> Self {
        let members: BTreeSet<_> = document
            .boards
            .iter()
            .find(|board| board.id == board_id)
            .into_iter()
            .flat_map(|board| board.part_ids.iter().map(String::as_str))
            .collect();
        let definitions: HashMap<_, _> = document
            .definitions
            .iter()
            .enumerate()
            .map(|(index, definition)| (definition.id.as_str(), index))
            .collect();
        let mut template_index = HashMap::new();
        let mut templates = Vec::new();
        let assignments = document
            .parts
            .iter()
            .enumerate()
            .filter(|(_, part)| members.contains(part.id.as_str()))
            .map(|(part_index, part)| {
                let template_id =
                    definitions
                        .get(part.definition_id.as_str())
                        .map(|&definition_index| {
                            let params_key = part
                                .generator_parameters
                                .as_ref()
                                .filter(|params| !params.is_empty())
                                .and_then(|params| serde_json::to_string(params).ok());
                            let key = (
                                definition_index,
                                params_key,
                                matches!(part.side, Side::Back),
                            );
                            *template_index.entry(key).or_insert_with(|| {
                                let next = templates.len();
                                templates.push((definition_index, part_index));
                                next
                            })
                        });
                (part_index, template_id)
            })
            .collect();
        Self {
            templates,
            assignments,
        }
    }
}

#[component]
fn PcbFootprintDefsAndOutline(
    document: PtrArc<ProjectDoc>,
    scene: PtrArc<SceneDelta>,
    board_id: String,
    footprints: Rc<PcbFootprints>,
    hidden_layers: BTreeSet<String>,
    show_footprints: bool,
) -> Element {
    let contours = scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
        .or_else(|| (document.boards.len() == 1).then_some(scene.contours.as_slice()))
        .unwrap_or_default();
    rsx! {
        if show_footprints {
            defs {
                for (index, &(definition_index, part_index)) in footprints.templates.iter().enumerate() {
                    {
                        let definition = &document.definitions[definition_index];
                        let part = &document.parts[part_index];
                        rsx! {
                            g { key: "pcb-fp-{index}", id: "pcb-fp-{index}",
                                if definition.generator.is_some() {
                                    {render_footprint_graphics(
                                        definition,
                                        &part.generator_parameters,
                                        Some(&hidden_layers),
                                        Some(&part.side),
                                    )}
                                }
                                {render_batched_pads_svg(
                                    &definition.pads,
                                    |pad| super::pcb_layers::pad_is_visible(pad, &part.side, &hidden_layers),
                                    !hidden_layers.contains("Holes"),
                                    Some("Pads"),
                                    Some("Holes"),
                                    "fill-geometry-part stroke-none",
                                    "fill-canvas stroke-none",
                                )}
                            }
                        }
                    }
                }
            }
        }
        if !hidden_layers.contains("Edge.Cuts") {
            for (index, contour) in contours.iter().enumerate() {
                polygon {
                    key: "outline-{index}",
                    "data-layer": "Edge.Cuts",
                    points: polygon_points_display(&contour.points),
                    class: if contour.hole { "fill-canvas stroke-destructive stroke-[0.3]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
                }
            }
        }
    }
}

fn part_pose(transforms: &HashMap<&str, Pose2>, part: &Part) -> Pose2 {
    transforms
        .get(part.id.as_str())
        .copied()
        .unwrap_or(part.pose)
}

#[component]
pub fn PcbScene(props: PcbSceneProps) -> Element {
    let PcbSceneProps {
        snapshot,
        document,
        scope,
        selected_net,
        on_module_select,
        ..
    } = &props;
    let hidden_layers = (use_context::<super::LayerVisibility>().hidden)();
    // Paint board outline, courtyards, references and traces on frame 1; hydrate
    // dense `<defs>`/`<use>` footprint silkscreen and pads right after paint so
    // switching into or past PCB never blocks first paint on footprint raster.
    let mut show_footprints = use_signal(|| !cfg!(target_arch = "wasm32"));
    use_effect(move || {
        if *show_footprints.peek() {
            return;
        }
        spawn(async move {
            boardstudio_web_runtime::platform::yield_for_paint().await;
            #[cfg(target_arch = "wasm32")]
            boardstudio_web_runtime::platform::sleep(25).await;
            show_footprints.set(true);
        });
    });
    let show_footprints = show_footprints();

    let footprints = use_memo(use_reactive(
        (
            &snapshot.token,
            &snapshot.document.revision,
            document,
            scope,
        ),
        |(_, _, document, scope)| Rc::new(PcbFootprints::project(&document, &scope.board_id)),
    ))();

    if snapshot.session_epoch != scope.session_epoch || snapshot.document.id != scope.document_id {
        return rsx! {
            g { "data-scene-status": "stale", role: "status" }
        };
    }

    let document_handle = document;
    let document = &*document.0;
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
    else {
        return rsx! {
            g { "data-scene-status": "unavailable", role: "status" }
        };
    };
    let board_id = board.id.as_str();
    let transforms: HashMap<&str, _> = snapshot
        .scene
        .transforms
        .iter()
        .map(|transform| (transform.id.as_str(), transform.pose))
        .collect();
    rsx! {
        g { "data-board-id": board_id, "data-scene-status": "ready",
            PcbFootprintDefsAndOutline {
                document: document_handle.clone(),
                scene: PtrArc(snapshot.scene.clone()),
                board_id: scope.board_id.clone(),
                footprints: footprints.clone(),
                hidden_layers: hidden_layers.clone(),
                show_footprints,
            }
            {parts::render(&props, &footprints, &transforms, &hidden_layers, show_footprints)}
            {nets::render(board, selected_net.as_ref(), &footprints, document, &transforms, &hidden_layers)}
            for module in snapshot.scene.module_scenes.iter().filter(|module| {
                document.modules.iter().any(|instance| instance.id == module.id && instance.host_board_id == scope.board_id)
            }) {
                super::pcb_module_footprints::ModuleSourceFootprints {
                    key: "{module.id}",
                    module_id: module.id.clone(),
                    snapshot: snapshot.clone(),
                    on_select: *on_module_select,
                }
            }
            super::pcb_module_footprints::PcbFindingMarkers {
                snapshot: snapshot.clone(), board_id: scope.board_id.clone(),
            }
            mount_holes::PcbMountHoleOverlay { scope: scope.clone(), token: snapshot.token }
        }
    }
}
