//! Persisted keymap semantics and deterministic ZMK source. UI never emits DTS.
use crate::model::ProjectDoc;
pub use boardstudio_model::keymap::*;
use std::collections::BTreeMap;

pub fn apply_edit(doc: &mut ProjectDoc, change: &KeymapChange) -> Result<Vec<String>, String> {
    let (map, targets) = edit(doc, change)?;
    doc.keymap = Some(map);
    Ok(targets)
}

/// Applies `change` to the canonical keymap, validating key and encoder identity
/// against `resolved` so derived mirror halves are addressable.
pub fn apply_edit_resolved(
    doc: &mut ProjectDoc,
    resolved: &ProjectDoc,
    change: &KeymapChange,
) -> Result<Vec<String>, String> {
    let (map, targets) = edit(resolved, change)?;
    doc.keymap = Some(map);
    Ok(targets)
}

fn edit(
    doc: &ProjectDoc,
    change: &KeymapChange,
) -> Result<(KeymapConfiguration, Vec<String>), String> {
    let mut map = doc.keymap.clone().unwrap_or_default();
    let targets = match change {
        KeymapChange::EditMacro { macro_id, change } => {
            let mac = map
                .macros
                .iter_mut()
                .find(|mac| mac.id == *macro_id)
                .ok_or("Unknown macro")?;
            match change {
                MacroChange::Name { value } => mac.name = value.clone(),
                MacroChange::TapMs { value } => mac.tap_ms = *value,
                MacroChange::WaitMs { value } => mac.wait_ms = *value,
                MacroChange::AddStep { value } => mac.steps.push(value.clone()),
                MacroChange::Step { index, value } => {
                    *mac.steps.get_mut(*index).ok_or("Unknown macro step")? = value.clone()
                }
                MacroChange::RemoveStep { index } => {
                    if *index >= mac.steps.len() {
                        return Err("Unknown macro step".into());
                    }
                    mac.steps.remove(*index);
                }
            }
            vec![doc.id.clone()]
        }
        KeymapChange::Binding {
            layer_id,
            key_id,
            binding,
        } => {
            let id = key_id.strip_suffix("/push").unwrap_or(key_id);
            let part = doc
                .parts
                .iter()
                .find(|p| p.id == id)
                .ok_or_else(|| format!("Unknown key {key_id}"))?;
            let def = doc
                .definitions
                .iter()
                .find(|d| d.id == part.definition_id)
                .ok_or("Key definition missing")?;
            let push = key_id.ends_with("/push")
                && doc.boards.iter().any(|b| {
                    crate::electrical_peripherals::describe(doc, &b.id)
                        .iter()
                        .any(|p| {
                            (p.kind == "encoder" || p.kind == "press")
                                && p.part_id == id
                                && p.press_key_id.as_deref() == Some(key_id.as_str())
                        })
                });
            let matrix_press = crate::inputs::profile(def).press.is_some()
                && crate::inputs::matrix_member(doc, part);
            if (key_id.ends_with("/push") && !push)
                || (!key_id.ends_with("/push")
                    && def.kind != crate::model::PartKind::Switch
                    && !matrix_press)
            {
                return Err("Keymap bindings require switches or encoder push inputs".into());
            }
            map.layers
                .iter_mut()
                .find(|l| l.id == *layer_id)
                .ok_or("Unknown layer")?
                .bindings
                .insert(key_id.clone(), binding.clone());
            vec![key_id.clone()]
        }
        KeymapChange::AddLayer { id, name } => {
            map.layers.push(KeymapLayer {
                id: id.clone(),
                name: name.clone(),
                bindings: BTreeMap::new(),
                sensors: BTreeMap::new(),
            });
            vec![doc.id.clone()]
        }
        KeymapChange::RenameLayer { id, name } => {
            map.layers
                .iter_mut()
                .find(|l| l.id == *id)
                .ok_or("Unknown layer")?
                .name = name.clone();
            vec![doc.id.clone()]
        }
        KeymapChange::RemoveLayer { id } | KeymapChange::ReplaceLayer { id, .. } => {
            if map.layers.first().is_some_and(|l| l.id == *id) {
                return Err("The base layer cannot be removed".into());
            }
            if let KeymapChange::ReplaceLayer { replacement_id, .. } = change {
                if !map.layers.iter().any(|layer| &layer.id == id) {
                    return Err("Unknown layer".into());
                }
                if replacement_id == id
                    || !map.layers.iter().any(|layer| &layer.id == replacement_id)
                {
                    return Err("Choose a surviving replacement layer".into());
                }
                map.rewrite_layer_references(id, replacement_id);
            }
            map.layers.retain(|l| l.id != *id);
            vec![doc.id.clone()]
        }
        KeymapChange::SaveMacro { value } => {
            if let Some(m) = map.macros.iter_mut().find(|m| m.id == value.id) {
                *m = value.clone()
            } else {
                map.macros.push(value.clone())
            }
            vec![doc.id.clone()]
        }
        KeymapChange::RemoveMacro { id } => {
            map.macros.retain(|m| m.id != *id);
            vec![doc.id.clone()]
        }
        KeymapChange::Encoder {
            layer_id,
            encoder_id,
            direction,
            binding,
        } => {
            if !doc.boards.iter().any(|b| {
                crate::electrical_peripherals::describe(doc, &b.id)
                    .iter()
                    .any(|p| p.kind == "encoder" && p.part_id == *encoder_id)
            }) {
                return Err("Unknown physical encoder".into());
            }
            let value = map
                .layers
                .iter_mut()
                .find(|l| l.id == *layer_id)
                .ok_or("Unknown layer")?
                .sensors
                .entry(encoder_id.clone())
                .or_insert(EncoderBinding {
                    clockwise: KeyBinding::None,
                    counterclockwise: KeyBinding::None,
                });
            match direction {
                EncoderDirection::Clockwise => value.clockwise = binding.clone(),
                EncoderDirection::Counterclockwise => value.counterclockwise = binding.clone(),
            }
            vec![encoder_id.clone()]
        }
    };
    validate(&map)?;
    Ok((map, targets))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(keycode: &str) -> MacroStep {
        MacroStep::Tap {
            binding: KeyBinding::KeyPress {
                keycode: keycode.into(),
            },
        }
    }

    fn macro_value(id: &str, steps: Vec<MacroStep>) -> KeymapMacro {
        KeymapMacro {
            id: id.into(),
            name: id.into(),
            steps,
            tap_ms: 30,
            wait_ms: 30,
        }
    }

    fn keymap(doc: &ProjectDoc) -> &KeymapConfiguration {
        doc.keymap.as_ref().expect("stored keymap")
    }

    #[test]
    fn macro_step_edits_address_by_index_and_reject_stale_targets_atomically() {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        let save = |value| KeymapChange::SaveMacro { value };
        apply_edit(&mut doc, &save(macro_value("hello", vec![tap("A")]))).unwrap();
        // Saving an existing id replaces it instead of appending a second record.
        apply_edit(&mut doc, &save(macro_value("hello", vec![tap("B")]))).unwrap();
        assert_eq!(keymap(&doc).macros.len(), 1);
        let edit = |change| KeymapChange::EditMacro {
            macro_id: "hello".into(),
            change,
        };
        apply_edit(&mut doc, &edit(MacroChange::AddStep { value: tap("C") })).unwrap();
        apply_edit(
            &mut doc,
            &edit(MacroChange::Step {
                index: 0,
                value: tap("D"),
            }),
        )
        .unwrap();
        assert_eq!(keymap(&doc).macros[0].steps, [tap("D"), tap("C")]);

        let before = doc.clone();
        for change in [
            edit(MacroChange::Step {
                index: 2,
                value: tap("E"),
            }),
            edit(MacroChange::RemoveStep { index: 2 }),
            KeymapChange::EditMacro {
                macro_id: "ghost".into(),
                change: MacroChange::TapMs { value: 1 },
            },
        ] {
            assert!(apply_edit(&mut doc, &change).is_err(), "{change:?}");
            assert_eq!(doc, before, "a rejected edit must not mutate the document");
        }

        apply_edit(&mut doc, &edit(MacroChange::RemoveStep { index: 0 })).unwrap();
        assert_eq!(keymap(&doc).macros[0].steps, [tap("C")]);
        // A macro must keep at least one step, so emptying it is refused.
        assert!(apply_edit(&mut doc, &edit(MacroChange::RemoveStep { index: 0 })).is_err());
        assert_eq!(keymap(&doc).macros[0].steps.len(), 1);
        apply_edit(&mut doc, &KeymapChange::RemoveMacro { id: "hello".into() }).unwrap();
        assert!(keymap(&doc).macros.is_empty());
    }

    #[test]
    fn layer_edits_protect_the_base_layer_and_referenced_layer_ids() {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        let add = |id: &str| KeymapChange::AddLayer {
            id: id.into(),
            name: id.into(),
        };
        apply_edit(&mut doc, &add("nav")).unwrap();
        apply_edit(
            &mut doc,
            &KeymapChange::RenameLayer {
                id: "nav".into(),
                name: "Navigation".into(),
            },
        )
        .unwrap();
        let ids: Vec<_> = keymap(&doc).layers.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, ["base", "nav"]);
        assert_eq!(keymap(&doc).layers[1].name, "Navigation");

        // A binding that names the layer by id resolves through its index.
        keymap_with_binding(&mut doc, "nav");
        let before = doc.clone();
        for change in [
            add("nav"),
            KeymapChange::RemoveLayer { id: "base".into() },
            KeymapChange::RemoveLayer { id: "nav".into() },
            KeymapChange::RenameLayer {
                id: "ghost".into(),
                name: "Ghost".into(),
            },
        ] {
            assert!(apply_edit(&mut doc, &change).is_err(), "{change:?}");
            assert_eq!(doc, before, "a rejected edit must not mutate the document");
        }

        doc.keymap.as_mut().unwrap().layers[0].bindings.clear();
        apply_edit(&mut doc, &KeymapChange::RemoveLayer { id: "nav".into() }).unwrap();
        assert_eq!(keymap(&doc).layers.len(), 1);
    }

    /// Points a base-layer binding at `layer_id`, so removing that layer is refused.
    fn keymap_with_binding(doc: &mut ProjectDoc, layer_id: &str) {
        doc.keymap.as_mut().unwrap().layers[0].bindings.insert(
            "key".into(),
            KeyBinding::MomentaryLayer {
                layer_id: layer_id.into(),
            },
        );
    }

    #[test]
    fn replacement_rewrites_the_reviewed_keys_encoders_and_macro_steps() {
        let mut doc = ProjectDoc::empty("doc", "Fixture");
        for id in ["nav", "fn"] {
            apply_edit(
                &mut doc,
                &KeymapChange::AddLayer {
                    id: id.into(),
                    name: id.into(),
                },
            )
            .unwrap();
        }
        let layer_tap = KeyBinding::LayerTap {
            layer_id: "nav".into(),
            tap: "TAB".into(),
        };
        let toggle = KeyBinding::ToggleLayer {
            layer_id: "nav".into(),
        };
        let to = KeyBinding::ToLayer {
            layer_id: "nav".into(),
        };
        let sticky = KeyBinding::StickyLayer {
            layer_id: "nav".into(),
        };
        let momentary = KeyBinding::MomentaryLayer {
            layer_id: "nav".into(),
        };
        let map = doc.keymap.as_mut().unwrap();
        map.layers[0].bindings.insert("key".into(), layer_tap);
        map.layers[1]
            .bindings
            .insert("removed".into(), toggle.clone());
        map.layers[2].sensors.insert(
            "encoder".into(),
            EncoderBinding {
                clockwise: toggle,
                counterclockwise: to,
            },
        );
        map.macros.push(macro_value(
            "sequence",
            vec![
                MacroStep::Tap { binding: sticky },
                MacroStep::Press {
                    binding: momentary.clone(),
                },
                MacroStep::Wait { ms: 50 },
                MacroStep::Release { binding: momentary },
                tap("A"),
            ],
        ));
        let reviewed: Vec<_> = map
            .layer_references("nav")
            .map(|(location, _)| location)
            .collect();
        assert_eq!(
            reviewed,
            [
                LayerReference::Key {
                    layer: 0,
                    key_id: "key".into()
                },
                LayerReference::Encoder {
                    layer: 2,
                    encoder_id: "encoder".into(),
                    direction: EncoderDirection::Clockwise
                },
                LayerReference::Encoder {
                    layer: 2,
                    encoder_id: "encoder".into(),
                    direction: EncoderDirection::Counterclockwise
                },
                LayerReference::MacroStep { item: 0, step: 0 },
                LayerReference::MacroStep { item: 0, step: 1 },
                LayerReference::MacroStep { item: 0, step: 3 },
            ]
        );
        let before = doc.clone();
        for replacement_id in ["nav", "unknown"] {
            assert!(
                apply_edit(
                    &mut doc,
                    &KeymapChange::ReplaceLayer {
                        id: "nav".into(),
                        replacement_id: replacement_id.into()
                    }
                )
                .is_err()
            );
            assert_eq!(doc, before);
        }
        apply_edit(
            &mut doc,
            &KeymapChange::ReplaceLayer {
                id: "nav".into(),
                replacement_id: "fn".into(),
            },
        )
        .unwrap();
        let map = keymap(&doc);
        assert_eq!(map.layers.len(), 2);
        assert_eq!(map.layer_references("nav").count(), 0);
        let bindings: Vec<_> = map
            .layer_references("fn")
            .map(|(_, binding)| zmk_binding(binding, map).unwrap())
            .collect();
        assert_eq!(bindings, ["&lt 1 TAB", "&sl 1", "&mo 1", "&mo 1"]);
        let encoder = &map.layers[1].sensors["encoder"];
        assert_eq!(zmk_binding(&encoder.clockwise, map).unwrap(), "&tog 1");
        assert_eq!(
            zmk_binding(&encoder.counterclockwise, map).unwrap(),
            "&to 1"
        );
        assert_eq!(map.macros[0].steps[2], MacroStep::Wait { ms: 50 });
        assert_eq!(map.macros[0].steps[4], tap("A"));
    }
}
