//! Layer inventory and visibility grouping for accepted host PCB scene geometry.
use super::canvas_layers::{CanvasLayer, CanvasLayerGroup, CanvasLayers};
use super::footprint_graphics::generator_drawings_sync;
use crate::pcb_layer_inventory::{GeneratorLayerSource, extend_generator_layers};
use crate::pcb_layer_projection::pad_copper_layers;
pub use crate::pcb_layer_projection::pad_is_visible;
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{Part, ProjectDoc};
use boardstudio_web_ui_model::PtrArc;
use dioxus::prelude::*;
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Props, Clone)]
pub struct PcbLayerControlsProps {
    #[props(default)]
    initially_open: bool,
    snapshot: AcceptedSnapshot,
    document: PtrArc<ProjectDoc>,
    scope: Scope,
}

impl PartialEq for PcbLayerControlsProps {
    fn eq(&self, other: &Self) -> bool {
        self.initially_open == other.initially_open
            && self.snapshot.token == other.snapshot.token
            && self.snapshot.document.revision == other.snapshot.document.revision
            && self.document == other.document
            && self.scope == other.scope
    }
}

#[component]
pub fn PcbLayerControls(props: PcbLayerControlsProps) -> Element {
    let groups = use_layer_groups(&props.snapshot, &props.document.0, &props.scope);
    rsx! {
        CanvasLayers {
            initially_open: props.initially_open,
            trigger_label: "PCB layers".to_owned(),
            trigger_id: String::from("m1-pcb-layers-trigger"),
            list_id: String::from("m1-pcb-layers-list"),
            groups,
        }
    }
}

pub fn use_layer_groups(
    snapshot: &AcceptedSnapshot,
    document: &ProjectDoc,
    scope: &Scope,
) -> Vec<CanvasLayerGroup> {
    if snapshot.session_epoch != scope.session_epoch || document.id != scope.document_id {
        return Vec::new();
    }
    let sources = generator_sources(document, scope);
    let mut generated_layers = BTreeSet::new();
    for source in &sources {
        let result = generator_drawings_sync(&source.definition, &source.parameters, Some(false));
        extend_generator_layers(&mut generated_layers, &source.side, result);
    }
    layer_groups_for_resolved_scene(
        document,
        &snapshot.scene.board_contours,
        &snapshot.scene.contours,
        scope,
        generated_layers,
    )
}

fn generator_sources(document: &ProjectDoc, scope: &Scope) -> Vec<GeneratorLayerSource> {
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
    else {
        return Vec::new();
    };
    let members: HashSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let definitions: HashMap<&str, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let mut unique = Vec::new();
    for part in &document.parts {
        if !members.contains(part.id.as_str()) {
            continue;
        }
        let Some(definition) = definitions.get(part.definition_id.as_str()).copied() else {
            continue;
        };
        if definition.generator.is_none() {
            continue;
        }
        let candidate = GeneratorLayerSource {
            definition: definition.clone(),
            parameters: part.generator_parameters.clone(),
            side: part.side.clone(),
        };
        if !unique.contains(&candidate) {
            unique.push(candidate);
        }
    }
    unique
}

pub fn layer_groups_for_scene(
    document: &ProjectDoc,
    board_contours: &[boardstudio_model::model::BoardContours],
    scene_contours: &[boardstudio_model::model::Contour],
    scope: &Scope,
    layers: BTreeSet<String>,
) -> Vec<CanvasLayerGroup> {
    if document.id != scope.document_id {
        return Vec::new();
    }
    let document = boardstudio_application::resolved_document(document);
    layer_groups_for_resolved_scene(&document, board_contours, scene_contours, scope, layers)
}

fn layer_groups_for_resolved_scene(
    document: &ProjectDoc,
    board_contours: &[boardstudio_model::model::BoardContours],
    scene_contours: &[boardstudio_model::model::Contour],
    scope: &Scope,
    mut layers: BTreeSet<String>,
) -> Vec<CanvasLayerGroup> {
    if document.id != scope.document_id {
        return Vec::new();
    }
    let Some(board) = document
        .boards
        .iter()
        .find(|board| board.id == scope.board_id)
    else {
        return Vec::new();
    };
    let contours = board_contours
        .iter()
        .find(|contours| contours.board_id == board.id)
        .map(|entry| entry.contours.as_slice())
        .or_else(|| (document.boards.len() == 1).then_some(scene_contours))
        .unwrap_or_default();
    let has_edge_cuts = !contours.is_empty() || layers.contains("Edge.Cuts");
    let members: HashSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let definitions: HashMap<&str, _> = document
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let parts: Vec<&Part> = document
        .parts
        .iter()
        .filter(|part| members.contains(part.id.as_str()))
        .collect();

    let (mut has_courtyards, mut has_pads, mut has_holes, mut has_references) =
        (false, false, false, false);
    for part in &parts {
        has_references |= !part.reference.is_empty();
        if let Some(definition) = definitions.get(part.definition_id.as_str()).copied() {
            has_courtyards |= !definition
                .effective_courtyard(part.keycap)
                .points
                .is_empty();
            for pad in &definition.pads {
                has_holes |= pad.drill.is_some();
                if pad.plated != Some(false) {
                    layers.extend(pad_copper_layers(pad, &part.side));
                    has_pads = true;
                }
            }
        }
    }

    let copper = layers
        .iter()
        .filter(|layer| layer.ends_with(".Cu"))
        .map(|layer| CanvasLayer::hidden(layer.clone(), visible_layer_label(layer)))
        .collect::<Vec<_>>();
    let technical = layers
        .iter()
        .filter(|layer| {
            layer.contains('.') && !layer.ends_with(".Cu") && layer.as_str() != "Edge.Cuts"
        })
        .map(|layer| CanvasLayer::hidden(layer.clone(), layer.clone()))
        .collect::<Vec<_>>();
    let mut objects = layers
        .iter()
        .filter(|layer| !layer.contains('.') && layer.as_str() != "Edge.Cuts")
        .map(|layer| CanvasLayer::hidden(layer.clone(), visible_layer_label(layer)))
        .collect::<Vec<_>>();
    if has_edge_cuts {
        objects.push(CanvasLayer::hidden("Edge.Cuts", "Board outline"));
    }
    if has_courtyards {
        objects.push(CanvasLayer::hidden("Courtyards", "Courtyards"));
    }
    if has_pads {
        objects.push(CanvasLayer::hidden("Pads", "Pads"));
    }
    if has_holes {
        objects.push(CanvasLayer::hidden("Holes", "Holes"));
    }
    if has_references {
        objects.push(CanvasLayer::hidden("References", "References"));
    }
    let mut groups = Vec::new();
    if !copper.is_empty() {
        groups.push(CanvasLayerGroup::titled("Copper", copper));
    }
    if !technical.is_empty() {
        groups.push(CanvasLayerGroup::titled("Technical", technical));
    }
    if !objects.is_empty() {
        groups.push(CanvasLayerGroup::titled(
            "Objects",
            std::mem::take(&mut objects),
        ));
    }
    groups.push(CanvasLayerGroup::titled(
        "Mounted modules",
        [
            ("module-footprints", "Footprints"),
            ("module-outlines", "Board outlines"),
            ("module-clearances", "Clearance & service"),
            ("module-holes", "Mounting holes"),
            ("module-standoffs", "Standoffs"),
            ("module-silkscreen-front", "Front silkscreen"),
            ("module-silkscreen-back", "Back silkscreen"),
            ("module-fab-front", "Front fabrication"),
            ("module-fab-back", "Back fabrication"),
            ("module-findings", "Findings & clearances"),
        ]
        .into_iter()
        .map(|(id, label)| CanvasLayer::module_hidden(id, label))
        .collect(),
    ));
    groups
}

fn visible_layer_label(layer: &str) -> String {
    match layer {
        "F.Cu" => "Front copper".into(),
        "B.Cu" => "Back copper".into(),
        "Edge.Cuts" => "Board outline".into(),
        _ => layer.to_owned(),
    }
}
