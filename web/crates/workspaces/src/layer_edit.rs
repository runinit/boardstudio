//! Layer edit requests and their resolver.
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope, SnapshotToken};
use boardstudio_model::keymap::{LayerReference, zmk_binding};
use boardstudio_model::model::{
    EditOperation, EncoderDirection, KeymapChange, MacroStep, ProjectDoc,
};

#[derive(Clone, Debug, PartialEq)]
pub enum KeymapLayerOperation {
    Add,
    Rename {
        layer_id: String,
        name: String,
    },
    Remove {
        layer_id: String,
        replacement_id: Option<String>,
        reviewed_scope: Scope,
        reviewed_token: SnapshotToken,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum KeymapLayerFeedback {
    Failed(String),
}

#[derive(Clone, PartialEq)]
pub(crate) struct LayerRemovalReview {
    pub layer_id: String,
    pub layer_name: String,
    pub affected: Vec<String>,
    pub replacements: Vec<(String, String)>,
    pub scope: Scope,
    pub token: SnapshotToken,
}

impl LayerRemovalReview {
    pub fn new(
        document: &ProjectDoc,
        scope: Scope,
        token: SnapshotToken,
        layer_id: &str,
    ) -> Option<Self> {
        let map = document.keymap.as_ref()?;
        let layer = map
            .layers
            .iter()
            .skip(1)
            .find(|layer| layer.id == layer_id)?;
        let reference = |key_id: &str| {
            let part_id = key_id.strip_suffix("/push").unwrap_or(key_id);
            document
                .parts
                .iter()
                .find(|part| part.id == part_id)
                .map_or_else(
                    || key_id.to_owned(),
                    |part| {
                        if key_id == part_id {
                            part.reference.clone()
                        } else {
                            format!("{} push", part.reference)
                        }
                    },
                )
        };
        let affected = map
            .layer_references(layer_id)
            .map(|(location, binding)| {
                let label = match location {
                    LayerReference::Key { layer, key_id } => {
                        format!("{} · {}", reference(&key_id), map.layers[layer].name)
                    }
                    LayerReference::Encoder {
                        layer,
                        encoder_id,
                        direction,
                    } => {
                        let direction = match direction {
                            EncoderDirection::Clockwise => "clockwise",
                            EncoderDirection::Counterclockwise => "counterclockwise",
                        };
                        format!(
                            "{} {direction} · {}",
                            reference(&encoder_id),
                            map.layers[layer].name
                        )
                    }
                    LayerReference::MacroStep { item, step } => {
                        let item = &map.macros[item];
                        let action = match item.steps[step] {
                            MacroStep::Tap { .. } => "tap",
                            MacroStep::Press { .. } => "press",
                            MacroStep::Release { .. } => "release",
                            MacroStep::Wait { .. } => "wait",
                        };
                        format!("{} · Step {} ({action})", item.name, step + 1)
                    }
                };
                let behavior = zmk_binding(binding, map).unwrap_or_else(|error| error);
                format!("{label} · {behavior}")
            })
            .collect();
        Some(Self {
            layer_id: layer.id.clone(),
            layer_name: layer.name.clone(),
            affected,
            replacements: map
                .layers
                .iter()
                .enumerate()
                .filter(|(_, other)| other.id != layer_id)
                .map(|(index, other)| (other.id.clone(), format!("{index} · {}", other.name)))
                .collect(),
            scope,
            token,
        })
    }
}

pub(crate) fn layer_resolver(
    scope: Scope,
    request: KeymapLayerOperation,
    seed: u64,
) -> EditResolver {
    EditResolver::new("keymap-layer", move |accepted: &AcceptedSnapshot| {
        if !accepted
            .document
            .boards
            .iter()
            .any(|b| b.id == scope.board_id)
        {
            return Resolution::Retire("This board no longer exists.".into());
        }
        let map = accepted.document.keymap.as_ref();
        if map.is_some_and(|m| m.layers.is_empty()) {
            return Resolution::Retire("The keymap has no base layer.".into());
        }
        let change = match &request {
            KeymapLayerOperation::Add => {
                let count = map.map_or(1, |m| m.layers.len());
                if count >= 32 {
                    return Resolution::Retire("The keymap already has 32 layers.".into());
                }
                let mut id = format!("keymap-layer-{seed}");
                let mut suffix = 0u64;
                while map.is_some_and(|m| m.layers.iter().any(|l| l.id == id)) {
                    suffix += 1;
                    id = format!("keymap-layer-{seed}-{suffix}");
                }
                KeymapChange::AddLayer {
                    id,
                    name: format!("Layer {count}"),
                }
            }
            KeymapLayerOperation::Rename { layer_id, name } => {
                let cur = map
                    .and_then(|m| m.layers.iter().find(|l| l.id == *layer_id))
                    .map(|l| l.name.as_str())
                    .or_else(|| (map.is_none() && layer_id == "base").then_some("Base"));
                let Some(cur) = cur else {
                    return Resolution::Retire("This layer no longer exists.".into());
                };
                if cur == name {
                    return Resolution::Unchanged;
                }
                KeymapChange::RenameLayer {
                    id: layer_id.clone(),
                    name: name.clone(),
                }
            }
            KeymapLayerOperation::Remove {
                layer_id,
                replacement_id,
                reviewed_scope,
                reviewed_token,
            } => {
                if &scope != reviewed_scope || accepted.token != *reviewed_token {
                    return Resolution::Retire(
                        "The design changed. Review the layer removal again.".into(),
                    );
                }
                let Some(idx) = map.and_then(|m| m.layers.iter().position(|l| l.id == *layer_id))
                else {
                    return Resolution::Retire("This layer no longer exists.".into());
                };
                if idx == 0 {
                    return Resolution::Retire("The base layer cannot be removed.".into());
                }
                match replacement_id {
                    Some(replacement_id) => KeymapChange::ReplaceLayer {
                        id: layer_id.clone(),
                        replacement_id: replacement_id.clone(),
                    },
                    None => KeymapChange::RemoveLayer {
                        id: layer_id.clone(),
                    },
                }
            }
        };
        Resolution::submit(
            vec![scope.board_id.clone()],
            EditOperation::EditKeymap { change },
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_model::keymap::{KeyBinding, KeymapMacro};
    use boardstudio_model::model::ProjectDoc;
    use boardstudio_web_runtime::runtime::Runtime;

    #[test]
    fn add_rename_remove_layer_round_trip() {
        let mut doc = ProjectDoc::empty("layer-edits", "Layers");
        doc.boards.push(
            serde_json::from_value(serde_json::json!({
                "id": "board", "name": "Board", "outlineIds": [], "partIds": [],
                "netIds": [], "thickness": 1.6, "traces": [], "vias": []
            }))
            .unwrap(),
        );
        let rt = Runtime::new().unwrap();
        let _ = rt.open_project(doc);
        let mut scope = rt.scope().unwrap();
        scope.board_id = "board".into();
        assert!(
            rt.commit(
                "keymap-layer",
                layer_resolver(scope.clone(), KeymapLayerOperation::Add, 7)
            )
            .is_ok()
        );
        let id = rt
            .model()
            .accepted
            .unwrap()
            .document
            .keymap
            .as_ref()
            .unwrap()
            .layers[1]
            .id
            .clone();
        assert!(
            rt.commit(
                "keymap-layer",
                layer_resolver(
                    scope.clone(),
                    KeymapLayerOperation::Rename {
                        layer_id: id.clone(),
                        name: "Symbols".into()
                    },
                    8
                )
            )
            .is_ok()
        );
        assert_eq!(
            rt.model()
                .accepted
                .unwrap()
                .document
                .keymap
                .as_ref()
                .unwrap()
                .layers[1]
                .name,
            "Symbols"
        );
        let stale = rt.model().accepted.unwrap();
        let reviewed_request = |snapshot: &AcceptedSnapshot| {
            let review =
                LayerRemovalReview::new(&snapshot.document, scope.clone(), snapshot.token, &id)
                    .unwrap();
            let request = KeymapLayerOperation::Remove {
                layer_id: review.layer_id,
                replacement_id: Some("base".into()),
                reviewed_scope: review.scope,
                reviewed_token: review.token,
            };
            (review.affected, layer_resolver(scope.clone(), request, 9))
        };
        let (affected, stale_request) = reviewed_request(&stale);
        assert!(affected.is_empty());
        let binding = KeyBinding::MomentaryLayer {
            layer_id: id.clone(),
        };
        let value = KeymapMacro {
            id: "menu".into(),
            name: "Menu".into(),
            steps: vec![MacroStep::Tap { binding }],
            tap_ms: 40,
            wait_ms: 40,
        };
        let before = rt
            .commit(
                "test-macro",
                EditResolver::new("test-macro", move |_: &AcceptedSnapshot| {
                    Resolution::submit(
                        vec!["board".into()],
                        EditOperation::EditKeymap {
                            change: KeymapChange::SaveMacro {
                                value: value.clone(),
                            },
                        },
                    )
                }),
            )
            .unwrap();
        assert!(rt.commit("keymap-layer", stale_request).is_err());
        assert_eq!(rt.model().accepted.unwrap().token, before.token);
        let (affected, request) = reviewed_request(&before);
        assert_eq!(affected, ["Menu · Step 1 (tap) · &mo 1"]);
        let after = rt.commit("keymap-layer", request).unwrap();
        assert_eq!(after.document.revision, before.document.revision + 1);
        let map = after.document.keymap.as_ref().unwrap();
        assert_eq!(map.layers.len(), 1);
        assert_eq!(
            map.macros[0].steps[0],
            MacroStep::Tap {
                binding: KeyBinding::MomentaryLayer {
                    layer_id: "base".into()
                }
            },
        );
        let undone = rt.undo().unwrap();
        assert_eq!(undone.document.keymap, before.document.keymap);
    }
}
