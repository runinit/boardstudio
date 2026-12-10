use crate::keycap_support::keycap_size;
use crate::keycaps_scene::{BoardKeys, hardware_key_bindings, key_transforms};
use boardstudio_application::{AcceptedSnapshot, Scope};
use boardstudio_model::model::{KeyBinding, KeycapBoardSettings, KeymapLayer, Pose2, Vec2};
use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

#[derive(Debug, PartialEq)]
pub struct KeymapView {
    pub layers: Vec<KeymapLayerLabel>,
    pub keys: Vec<KeymapKey>,
}

#[derive(Debug, PartialEq)]
pub struct KeymapLayerLabel {
    pub id: Rc<str>,
    pub name: Rc<str>,
}

#[derive(Debug, PartialEq)]
pub struct KeymapKey {
    pub id: Rc<str>,
    pub reference: Rc<str>,
    pub pose: Pose2,
    pub binding_title: Rc<str>,
    pub color: Rc<str>,
    pub size: Vec2,
    pub search_index: String,
}

pub fn project(
    snapshot: &AcceptedSnapshot,
    scope: Option<&Scope>,
    board_id: &str,
    active_layer_id: &str,
) -> Option<Rc<KeymapView>> {
    let scope = scope?;
    if scope.session_epoch != snapshot.session_epoch
        || scope.document_id != snapshot.document.id
        || scope.board_id != board_id
    {
        return None;
    }
    // Mirrored halves exist only in the resolved document.
    let resolved = boardstudio_application::resolved_document(&snapshot.document);
    let doc: &boardstudio_model::model::ProjectDoc = &resolved;
    let board = doc.boards.iter().find(|b| b.id == board_id)?;
    let saved_map = doc.keymap.as_ref().filter(|k| !k.layers.is_empty());
    let saved_layers = saved_map.map_or(&[][..], |m| m.layers.as_slice());
    let layer_idx = saved_layers
        .iter()
        .position(|l| l.id == active_layer_id)
        .unwrap_or(0);
    let layers = if saved_layers.is_empty() {
        vec![KeymapLayerLabel {
            id: Rc::from("base"),
            name: Rc::from("Base"),
        }]
    } else {
        saved_layers
            .iter()
            .map(|l| KeymapLayerLabel {
                id: Rc::from(l.id.as_str()),
                name: Rc::from(l.name.as_str()),
            })
            .collect()
    };
    let default_color = KeycapBoardSettings::default().color;
    let board_color = doc
        .keycaps
        .as_ref()
        .and_then(|k| k.boards.get(board_id))
        .map_or(default_color.as_str(), |s| s.color.as_str());
    let macros: HashMap<_, _> = saved_map
        .into_iter()
        .flat_map(|map| map.macros.iter().rev())
        .map(|m| (m.id.as_str(), m.name.as_str()))
        .collect();
    let layer_names: HashMap<_, _> = saved_layers
        .iter()
        .rev()
        .map(|l| (l.id.as_str(), l.name.as_str()))
        .collect();
    let active_layer = saved_layers.get(layer_idx);
    let hardware_bindings = hardware_key_bindings(doc, board_id);

    let board_keys = BoardKeys::new(doc, board);
    let transforms = key_transforms(snapshot);
    let keys = board_keys
        .iter(&doc.parts)
        .map(|(p, def)| {
            let s = doc.keycaps.as_ref().and_then(|k| k.keys.get(&p.id));
            let mut pose = transforms.get(p.id.as_str()).copied().unwrap_or(p.pose);
            // Switch orientation rotates the footprint, not the keycap legend.
            pose.rotation -= boardstudio_model::matrix::doc_part_orientation_offset(doc, &p.id);
            let title = binding_title_for(
                hardware_bindings,
                &p.id,
                active_layer,
                layer_idx,
                &layer_names,
                &macros,
            );
            KeymapKey {
                id: Rc::from(p.id.as_str()),
                reference: Rc::from(p.reference.as_str()),
                pose,
                binding_title: Rc::from(title.as_str()),
                color: Rc::from(s.and_then(|s| s.color.as_deref()).unwrap_or(board_color)),
                size: keycap_size(p, def, s),
                search_index: format!("{} {title}", p.reference).to_lowercase(),
            }
        })
        .collect();
    Some(Rc::new(KeymapView { layers, keys }))
}

fn binding_title_for(
    hardware_bindings: Option<&BTreeMap<String, String>>,
    key_id: &str,
    layer: Option<&KeymapLayer>,
    layer_idx: usize,
    layers: &HashMap<&str, &str>,
    macros: &HashMap<&str, &str>,
) -> String {
    if let Some(b) = layer.and_then(|l| l.bindings.get(key_id)) {
        return binding_title(b, layers, macros);
    }
    if layer_idx > 0 {
        return "Transparent".into();
    }
    match hardware_bindings
        .and_then(|bindings| bindings.get(key_id))
        .map(String::as_str)
    {
        Some(v) if v.starts_with("&kp ") => v[4..].to_owned(),
        Some("&trans") => "Transparent".into(),
        _ => "Unassigned".into(),
    }
}

fn binding_title(
    b: &KeyBinding,
    layers: &HashMap<&str, &str>,
    macros: &HashMap<&str, &str>,
) -> String {
    let layer_name = |id: &str| layers.get(id).copied().unwrap_or("?");
    match b {
        KeyBinding::KeyPress { keycode } | KeyBinding::StickyKey { keycode } => keycode.clone(),
        KeyBinding::ModTap { hold, tap } => format!("{tap} / {hold}"),
        KeyBinding::LayerTap { layer_id, tap } => format!("{tap} / {}", layer_name(layer_id)),
        KeyBinding::MomentaryLayer { layer_id }
        | KeyBinding::ToggleLayer { layer_id }
        | KeyBinding::ToLayer { layer_id }
        | KeyBinding::StickyLayer { layer_id } => layer_name(layer_id).to_owned(),
        KeyBinding::Macro { macro_id } => macros
            .get(macro_id.as_str())
            .copied()
            .unwrap_or("Macro")
            .to_owned(),
        KeyBinding::Transparent => "Transparent".into(),
        KeyBinding::None => "Unassigned".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycaps_scene::{self, LegendSource};
    use boardstudio_application::{ReadModel, SessionEpoch, SnapshotToken};
    use boardstudio_model::model::{KeycapKeySettings, PartKind, Transform};
    use boardstudio_web_runtime::test_support::{
        TestDoc, builders::SWITCH_DEFINITION, empty_scene,
    };
    use dioxus::prelude::*;
    use std::sync::Arc;

    const MATRIX_KEY: &str = "matrix/left/r0c0";
    const MATRIX_COMPONENT: &str = "matrix/left/r0c0/diode";

    fn split_board() -> (AcceptedSnapshot, Scope) {
        let mut doc = TestDoc::new("p")
            .board("left", &["sw1", MATRIX_KEY, MATRIX_COMPONENT])
            .board("right", &["matrix/right/0"])
            .part(MATRIX_KEY, 5.0, 9.0)
            .part("matrix/right/0", 30.0, 30.0)
            .part(MATRIX_COMPONENT, 5.0, 9.0)
            .part("sw1", 2.0, 4.0)
            .build();
        let mut custom = doc.definitions[0].clone();
        custom.id = "custom".into();
        custom.kind = PartKind::Custom;
        custom.keycap = Some(Vec2 { x: 16.0, y: 17.0 });
        doc.definitions.push(custom);
        for part in &mut doc.parts {
            if part.id.starts_with("matrix/") {
                part.definition_id = "custom".into();
            }
        }
        for (id, board, part_ids) in [
            ("left", "left", &[MATRIX_KEY, MATRIX_COMPONENT][..]),
            ("aux", "left", &["sw1"][..]),
            ("right", "right", &["matrix/right/0"][..]),
        ] {
            doc.matrices.push(
                serde_json::from_value(serde_json::json!({
                    "id": id, "boardId": board, "rows": 1, "columns": 1,
                    "pitch": {"x": 19.05, "y": 19.05}, "origin": {"x": 0.0, "y": 0.0},
                    "definitionId": SWITCH_DEFINITION, "partIds": part_ids
                }))
                .unwrap(),
            );
        }
        let keymap = doc.keymap.get_or_insert_with(Default::default);
        keymap.layers[0].bindings.extend([
            (
                MATRIX_KEY.into(),
                KeyBinding::KeyPress {
                    keycode: "ENTER".into(),
                },
            ),
            (
                "sw1".into(),
                KeyBinding::KeyPress {
                    keycode: "A".into(),
                },
            ),
        ]);
        let keycaps = doc.keycaps.get_or_insert_with(Default::default);
        keycaps.boards.insert(
            "left".into(),
            KeycapBoardSettings {
                color: "#000000".into(),
                ..Default::default()
            },
        );
        keycaps.keys.insert(
            "sw1".into(),
            KeycapKeySettings {
                legend: Some("Alpha".into()),
                color: Some("#ffffff".into()),
                ..Default::default()
            },
        );
        let mut scene = empty_scene(0);
        Arc::make_mut(&mut scene).transforms.push(Transform {
            id: MATRIX_KEY.into(),
            pose: Pose2 {
                at: Vec2 { x: -8.0, y: 12.0 },
                rotation: 25.0,
            },
        });
        let snap = AcceptedSnapshot {
            session_epoch: SessionEpoch(1),
            token: SnapshotToken(1),
            document: Arc::new(doc),
            scene,
        };
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "p".into(),
            board_id: "left".into(),
            instance_id: None,
        };
        (snap, scope)
    }

    #[test]
    fn split_board_projections_preserve_key_order_pose_size_color_and_labels() {
        let (snap, scope) = split_board();
        let map = project(&snap, Some(&scope), "left", "base").unwrap();
        let caps = keycaps_scene::project(&snap, &scope, "left").unwrap();

        assert_eq!(map.layers[0].id.as_ref(), "base");
        assert_eq!(caps.assigned_count, 2);
        assert_eq!(
            caps.matrices
                .iter()
                .map(|m| m.id.as_ref())
                .collect::<Vec<_>>(),
            ["left", "aux"]
        );
        assert_eq!((map.keys.len(), caps.keys.len()), (2, 2));
        for ((map, caps), (id, pose, size, color, binding, legend, source)) in
            map.keys.iter().zip(&caps.keys).zip([
                (
                    MATRIX_KEY,
                    snap.scene.transforms[0].pose,
                    Vec2 { x: 16.0, y: 17.0 },
                    "#000000",
                    "ENTER",
                    "Enter",
                    LegendSource::Binding,
                ),
                (
                    "sw1",
                    snap.document.parts[3].pose,
                    Vec2 { x: 18.2, y: 18.2 },
                    "#ffffff",
                    "A",
                    "Alpha",
                    LegendSource::Explicit,
                ),
            ])
        {
            assert_eq!((map.id.as_ref(), caps.id.as_ref()), (id, id));
            assert_eq!((map.pose, caps.pose), (pose, pose));
            assert_eq!((map.size, caps.size), (size, size));
            assert_eq!((map.color.as_ref(), caps.color.as_ref()), (color, color));
            assert_eq!(map.binding_title.as_ref(), binding);
            assert_eq!((caps.legend.as_ref(), caps.legend_source), (legend, source));
        }
        assert!(project(&snap, None, "left", "base").is_none());
        assert!(keycaps_scene::project(&snap, &scope, "right").is_none());
    }

    #[test]
    fn north_facing_switch_preserves_keymap_legend_orientation() {
        let (mut snap, scope) = split_board();
        let expected = snap.scene.transforms[0].pose;
        let matrix = &mut Arc::make_mut(&mut snap.document).matrices[0];
        matrix.cells.push(
            serde_json::from_value(serde_json::json!({
                "row": 0, "column": 0, "enabled": true, "rotation": 180.0,
                "variant": "preset/choc/north"
            }))
            .unwrap(),
        );
        Arc::make_mut(&mut snap.scene).transforms[0].pose.rotation += 180.0;

        let view = project(&snap, Some(&scope), "left", "base").unwrap();
        assert_eq!(view.keys[0].id.as_ref(), MATRIX_KEY);
        assert_eq!(view.keys[0].pose, expected);
    }

    #[test]
    fn key_selection_index_matches_board_projection_and_live_edits() {
        fn selection_probe() -> Element {
            let (snap, scope) = split_board();
            let selectable = keycaps_scene::use_board_key_selection(&snap, &scope.board_id);
            let mut model = ReadModel {
                accepted: Some(snap),
                ..Default::default()
            };
            for (key, expected) in [
                (MATRIX_KEY, true),
                ("sw1", true),
                (MATRIX_COMPONENT, false),
                ("matrix/right/0", false),
                ("unknown", false),
            ] {
                assert_eq!(selectable(&model, &scope, key), expected, "{key}");
            }
            let snap = model.accepted.as_mut().unwrap();
            Arc::make_mut(&mut snap.document).boards[0]
                .part_ids
                .retain(|id| id != MATRIX_KEY);
            assert!(!selectable(&model, &scope, MATRIX_KEY));
            assert!(selectable(&model, &scope, "sw1"));
            rsx! {}
        }

        VirtualDom::new(selection_probe).rebuild_to_vec();
    }
}
