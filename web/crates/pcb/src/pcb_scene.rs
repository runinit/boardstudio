//! Read-only host scene projection for the currently accepted PCB board.
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_model::model::{Net, ProjectDoc, Side, Vec2};
use boardstudio_web_ui_model::PtrArc;
use boardstudio_web_ui_shared::dom;
use boardstudio_web_ui_shared::footprint_graphics::{
    PadRenderStyle, pad_transform, points_rect, render_footprint_graphics, render_pad_contents,
};
use boardstudio_web_ui_shared::svg_points::polygon_points;
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use std::collections::{BTreeSet, HashMap};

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

#[component]
pub fn PcbScene(props: PcbSceneProps) -> Element {
    let PcbSceneProps {
        snapshot,
        document,
        scope,
        selected_ids,
        selected_net,
        generation,
        on_part_hit,
        on_part_pointer_down,
        on_module_select,
    } = props;
    let hidden_layers = (use_context::<super::LayerVisibility>().hidden)();

    if snapshot.session_epoch != scope.session_epoch || snapshot.document.id != scope.document_id {
        return rsx! {
            g { "data-scene-status": "stale", role: "status" }
        };
    }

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
    let contours = snapshot
        .scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
        .or_else(|| (document.boards.len() == 1).then_some(snapshot.scene.contours.as_slice()))
        .unwrap_or_default();
    let member_ids: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let definitions: HashMap<&str, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let transforms: HashMap<&str, _> = snapshot
        .scene
        .transforms
        .iter()
        .map(|transform| (transform.id.as_str(), transform.pose))
        .collect();
    let selected_set: BTreeSet<&str> = selected_ids.iter().map(String::as_str).collect();
    let board_parts: Vec<_> = document
        .parts
        .iter()
        .filter(|part| member_ids.contains(part.id.as_str()))
        .collect();
    // Deduplicate repeated part footprints + pads into SVG `<defs>` templates so large boards
    // mount one `<use>` per part instead of thousands of identical SVG primitives.
    type FootprintTemplateKey<'a> = (&'a str, Option<String>, bool);
    struct PcbFootprintTemplate<'a> {
        index: usize,
        definition: &'a boardstudio_model::model::PartDefinition,
        parameters: &'a Option<std::collections::BTreeMap<String, serde_json::Value>>,
        side: &'a Side,
    }
    let mut template_index: HashMap<FootprintTemplateKey<'_>, usize> = HashMap::new();
    let mut templates: Vec<PcbFootprintTemplate<'_>> = Vec::new();
    let mut part_template_ids: Vec<Option<usize>> = Vec::with_capacity(board_parts.len());
    for part in &board_parts {
        let Some(definition) = definitions.get(part.definition_id.as_str()).copied() else {
            part_template_ids.push(None);
            continue;
        };
        let params_key = part
            .generator_parameters
            .as_ref()
            .filter(|params| !params.is_empty())
            .and_then(|params| serde_json::to_string(params).ok());
        let is_back = matches!(&part.side, Side::Back);
        let key = (definition.id.as_str(), params_key, is_back);
        let idx = *template_index.entry(key).or_insert_with(|| {
            let next = templates.len();
            templates.push(PcbFootprintTemplate {
                index: next,
                definition,
                parameters: &part.generator_parameters,
                side: &part.side,
            });
            next
        });
        part_template_ids.push(Some(idx));
    }
    let selected_net = selected_net.as_ref();
    let parts_by_id: HashMap<&str, _> = board_parts
        .iter()
        .map(|part| (part.id.as_str(), *part))
        .collect();
    let highlighted_pad_points: Vec<(f64, f64)> = selected_net
        .map(|net| {
            net.pins
                .iter()
                .filter(|pin| member_ids.contains(pin.part_id.as_str()))
                .filter_map(|pin| {
                    let part = parts_by_id.get(pin.part_id.as_str()).copied()?;
                    let pose = transforms
                        .get(part.id.as_str())
                        .copied()
                        .unwrap_or(part.pose);
                    let pad = definitions
                        .get(part.definition_id.as_str())
                        .and_then(|def| def.pads.iter().find(|p| p.id == pin.pad_id));
                    let local = pad.map(|p| p.at).unwrap_or_default();
                    let lx = if matches!(&part.side, Side::Back) {
                        -local.x
                    } else {
                        local.x
                    };
                    let rad = pose.rotation.to_radians();
                    let (sin, cos) = rad.sin_cos();
                    Some((
                        pose.at.x + lx * cos - local.y * sin,
                        pose.at.y + lx * sin + local.y * cos,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let has_highlighted_traces = selected_net.is_some_and(|net| {
        board
            .traces
            .iter()
            .any(|t| t.net_id.as_deref() == Some(net.id.as_str()))
    });
    let highlighted_net_id = selected_net.map(|n| n.id.as_str());
    let trace_visible = |layer: &Side| match layer {
        Side::Front => !hidden_layers.contains("F.Cu"),
        Side::Back => !hidden_layers.contains("B.Cu"),
    };
    let highlighted_ratline_points = (!has_highlighted_traces && highlighted_pad_points.len() >= 2)
        .then(|| {
            highlighted_pad_points
                .iter()
                .map(|(x, y)| format!("{x:.2},{y:.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        });
    rsx! {
        g { "data-board-id": board_id, "data-scene-status": "ready",
            defs {
                for tpl in templates {
                    g { key: "pcb-fp-{tpl.index}", id: "pcb-fp-{tpl.index}",
                        if tpl.definition.generator.is_some() {
                            {render_footprint_graphics(
                                tpl.definition,
                                tpl.parameters,
                                Some(&hidden_layers),
                                Some(tpl.side),
                            )}
                        }
                        for pad in &tpl.definition.pads {
                            {
                                let transform = pad_transform(pad);
                                rsx! {
                                    g {
                                        key: "pad-{tpl.index}-{pad.id}",
                                        transform: "{transform}",
                                        {render_pad_contents(pad, PadRenderStyle {
                                            show_copper: super::pcb_layers::pad_is_visible(pad, tpl.side, &hidden_layers),
                                            show_drill: !hidden_layers.contains("Holes"),
                                            show_number: false,
                                            copper_layer: Some("Pads"), drill_layer: Some("Holes"),
                                            rect_class: Some("fill-geometry-part stroke-none"),
                                            drill_class: "fill-canvas stroke-geometry-outline stroke-[0.1]",
                                            require_positive_drill: false,
                                        })}
                                    }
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
                        points: polygon_points(&contour.points),
                        class: if contour.hole { "fill-canvas stroke-destructive stroke-[0.3] [stroke-dasharray:0.8_0.55]" } else { "fill-geometry-fill stroke-geometry-board stroke-[0.3]" },
                    }
                }
            }
            for (part, template_id) in board_parts.into_iter().zip(part_template_ids) {
                {
                    let definition = definitions.get(part.definition_id.as_str()).copied();
                    let pose = transforms
                        .get(part.id.as_str())
                        .copied()
                        .unwrap_or(part.pose);
                    let is_back = matches!(&part.side, Side::Back);
                    let side_transform = if is_back { "scale(-1 1)" } else { "" };
                    let text_transform = if is_back { "scale(-1,-1)" } else { "scale(1,-1)" };
                    let selected = selected_set.contains(part.id.as_str());
                    let part_id = part.id.clone();
                    let keyboard_id = part_id.clone();
                    let click_scope = scope.clone();
                    let pointer_scope = scope.clone();
                    let keyboard_scope = scope.clone();
                    let token = snapshot.token;
                    let click_hit = on_part_hit;
                    let pointer_down = on_part_pointer_down;
                    let keyboard_hit = on_part_hit;
                    let click_generation = generation;
                    let keyboard_generation = generation;
                    let reference = part.reference.clone();
                    let click_id = part_id.clone();
                    let definition_name = definition.map(|definition| definition.name.as_str()).unwrap_or("Part definition unavailable");
                    let label = format!("{reference}, {definition_name}, X {:.2} Y {:.2}", pose.at.x, pose.at.y);
                    let resolved = definition.map(|definition| definition.effective_courtyard(part.keycap));
                    let courtyard_points: &[Vec2] = resolved.as_ref().map(|resolved| &*resolved.points).unwrap_or(&[]);
                    let courtyard = polygon_points(courtyard_points);
                    // Preserve the missing-definition hit affordance without drawing a courtyard.
                    let hit_bounds = points_rect(courtyard_points).unwrap_or((-4.0, -4.0, 8.0, 8.0));
                    rsx! {
                        g {
                            key: "part-{part_id}",
                            class: "cursor-grab",
                            style: "cursor: pointer",
                            transform: "translate({pose.at.x} {pose.at.y}) rotate({pose.rotation}) {side_transform}",
                            role: "button",
                            tabindex: "0",
                            "aria-pressed": "{selected}",
                            "aria-label": "{label}",
                            "data-part-id": "{part.id}",
                            onpointerdown: move |event: PointerEvent| {
                                if event.trigger_button() != Some(MouseButton::Primary) { return; }
                                // Stop Dioxus bubbling as well as the native event below.
                                // A deselected part starts no drag to guard the empty-space path.
                                event.prevent_default();
                                event.stop_propagation();
                                let modifiers = event.data().modifiers();
                                let client = event.client_coordinates();
                                pointer_down.call(PcbPartPointerDown {
                                    scope: pointer_scope.clone(),
                                    token,
                                    generation,
                                    part_id: part_id.clone(),
                                    pointer_id: i64::from(event.pointer_id()),
                                    client_x: client.x as i32,
                                    client_y: client.y as i32,
                                    additive: modifiers.ctrl() || modifiers.meta(),
                                    range: modifiers.shift(),
                                });
                            },
                            onclick: move |event: MouseEvent| {
                                event.stop_propagation();
                                // Pointer selection is already applied on pointerdown.
                                // Capture can retarget this compatibility click to the SVG.
                                // Keep click-only accessibility activation, without toggling twice.
                                if dom::mouse_click_from_pointer(&event) {
                                    return;
                                }
                                let modifiers = event.data().modifiers();
                                click_hit.call(PcbPartHit {
                                    scope: click_scope.clone(),
                                    token,
                                    generation: click_generation,
                                    part_id: click_id.clone(),
                                    additive: modifiers.ctrl() || modifiers.meta(),
                                    range: modifiers.shift(),
                                });
                            },
                            onkeydown: move |event: KeyboardEvent| {
                                let key = event.data().key().to_string();
                                if key != "Enter" && key != " " { return; }
                                event.prevent_default();
                                event.stop_propagation();
                                let modifiers = event.data().modifiers();
                                keyboard_hit.call(PcbPartHit {
                                    scope: keyboard_scope.clone(),
                                    token,
                                    generation: keyboard_generation,
                                    part_id: keyboard_id.clone(),
                                    additive: modifiers.ctrl() || modifiers.meta(),
                                    range: modifiers.shift(),
                                });
                            },
                            if !courtyard.is_empty() && !hidden_layers.contains("Courtyards") {
                                polygon { points: "{courtyard}", "data-layer": "Courtyards", class: if selected { "fill-selected stroke-primary stroke-[0.8] cursor-grab" } else { "fill-geometry-body stroke-geometry-part stroke-[0.4] cursor-grab" } }
                            }
                            if let Some(idx) = template_id {
                                r#use { href: "#pcb-fp-{idx}" }
                            }
                            if !hidden_layers.contains("References") {
                                text { transform: "{text_transform}", text_anchor: "middle", class: "font-mono text-[1.8px] fill-geometry-label pointer-events-none", "data-layer": "References", x: "0", y: "-5.2", "{reference}" }
                            }
                            rect {
                                class: "fill-transparent stroke-none [pointer-events:all] cursor-grab",
                                style: "cursor: pointer",
                                x: "{hit_bounds.0}",
                                y: "{hit_bounds.1}",
                                width: "{hit_bounds.2}",
                                height: "{hit_bounds.3}",
                            }
                        }
                    }
                }
            }
            for trace in board.traces.iter().filter(|trace| trace_visible(&trace.layer)) {
                {
                    let is_net_selected = highlighted_net_id.is_some()
                        && trace.net_id.as_deref() == highlighted_net_id;
                    let stroke_w = if is_net_selected {
                        trace.width.max(0.45) * 1.4
                    } else {
                        trace.width.max(0.25)
                    };
                    rsx! {
                        line {
                            key: "trace-{trace.id}",
                            "data-layer": if matches!(trace.layer, Side::Front) { "F.Cu" } else { "B.Cu" },
                            "data-net-selected": is_net_selected,
                            x1: "{trace.start.x}",
                            y1: "{trace.start.y}",
                            x2: "{trace.end.x}",
                            y2: "{trace.end.y}",
                            stroke_width: "{stroke_w}",
                            stroke_linecap: "round",
                            class: if is_net_selected { "stroke-primary" } else { "stroke-geometry-board opacity-85" },
                        }
                    }
                }
            }
            if let Some(points) = highlighted_ratline_points {
                polyline {
                    "data-net-highlight": "ratline",
                    points: "{points}",
                    fill: "none",
                    class: "pointer-events-none stroke-primary stroke-[0.45] [stroke-dasharray:1.4_1.0]",
                }
            }
            for (index, (px, py)) in highlighted_pad_points.into_iter().enumerate() {
                circle {
                    key: "net-pad-hi-{index}",
                    "data-net-highlight": "pad",
                    cx: "{px}",
                    cy: "{py}",
                    r: "1.35",
                    class: "pointer-events-none fill-primary/25 stroke-primary stroke-[0.38]",
                }
            }
            for module in snapshot.scene.module_scenes.iter().filter(|module| {
                document.modules.iter().any(|instance| instance.id == module.id && instance.host_board_id == scope.board_id)
            }) {
                super::pcb_module_footprints::ModuleSourceFootprints {
                    key: "{module.id}",
                    module_id: module.id.clone(),
                    snapshot: snapshot.clone(),
                    on_select: on_module_select,
                }
            }
            super::pcb_module_footprints::PcbFindingMarkers {
                snapshot: snapshot.clone(), board_id: scope.board_id.clone(),
            }
        }
    }
}
