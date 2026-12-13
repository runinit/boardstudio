use super::{LegendDecal, SceneMeshBuffers, SceneMeshEntry};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

pub(super) struct BodyPatch<'a> {
    pub upserts: Vec<(&'a SceneMeshEntry, Option<u64>)>,
    pub removals: Vec<&'a str>,
    pub pcb_z_shift: Option<f32>,
    /// A changed slice replaces the atlas and batch, even when bodies were reused.
    pub legends: Option<&'a [LegendDecal]>,
}

impl<'a> BodyPatch<'a> {
    /// Check the accepted renderer's static inputs before creating JS objects
    /// or copying any typed buffers. The projection's cache key also covers
    /// procedural bodies, which are part of the delta, not the static base.
    pub fn plan(
        old_input: &Value,
        old: &'a SceneMeshBuffers,
        input: &Value,
        next: &'a SceneMeshBuffers,
    ) -> Option<Self> {
        if !old.halves.is_empty() || !next.halves.is_empty() {
            return None;
        }
        let old_base = old.base_scene.as_ref()?;
        let base = next.base_scene.as_ref()?;
        if !authored_scene_matches(old_input, input)
            || !(Rc::ptr_eq(old_base, base) || old_base.same_board(base))
            || old.models.len() != next.models.len()
            || !old
                .models
                .iter()
                .zip(&next.models)
                .all(|(a, b)| same_mesh(a, b))
        {
            return None;
        }

        let old_indices: HashMap<_, _> = old
            .bodies
            .iter()
            .enumerate()
            .map(|(index, body)| (body.id.as_str(), index))
            .collect();
        if old_indices.len() != old.bodies.len() {
            return None;
        }
        let mut seen = HashSet::with_capacity(next.bodies.len());
        let mut next_index = 0;
        let mut upserts = Vec::new();
        for (index, body) in next.bodies.iter().enumerate() {
            if !seen.insert(body.id.as_str()) {
                return None;
            }
            let hash = next.body_hashes.get(index).copied().flatten();
            if let Some(&old_index) = old_indices.get(body.id.as_str()) {
                // patchBodies replaces objects in place and appends new ones.
                // Preserve full-scene draw/pick order, including equal depths.
                if old_index < next_index {
                    return None;
                }
                next_index = old_index + 1;
                let old_hash = old.body_hashes.get(old_index).copied().flatten();
                if hash.zip(old_hash).is_none_or(|(a, b)| a == b)
                    && same_mesh(&old.bodies[old_index], body)
                {
                    continue;
                }
            } else {
                next_index = old.bodies.len();
            }
            upserts.push((body, hash));
        }
        let removals = old
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .filter(|id| !seen.contains(id))
            .collect();
        let old_stack_empty = old_input["mechanicalStack"]
            .as_array()
            .is_some_and(Vec::is_empty);
        let next_stack_empty = input["mechanicalStack"]
            .as_array()
            .is_some_and(Vec::is_empty);
        // The renderer places the board, print layers, models and module
        // bodies under one PCB transform, so the shift moves all of them.
        let pcb_z_shift =
            (old_stack_empty && !next_stack_empty).then_some(-(base.preview.thickness as f32));
        Some(Self {
            upserts,
            removals,
            pcb_z_shift,
            legends: (!Rc::ptr_eq(&old.legends, &next.legends) && old.legends != next.legends)
                .then_some(&next.legends),
        })
    }
}

pub(super) fn authored_scene_matches(old: &Value, next: &Value) -> bool {
    // Runtime display and selection use setState. These authored fields
    // instead change the objects built by setScene. Stack updates are safe
    // within the same PCB frame, and `[] -> [..]` shifts the PCB via `pcbZShift`.
    const FIELDS: &[&str] = &[
        "theme",
        "boardStyle",
        "view",
        "keepCamera",
        "selectedLayer",
        "hidden",
        "assemblyRoles",
    ];
    let old_stack_empty = old["mechanicalStack"].as_array().is_some_and(Vec::is_empty);
    let next_stack_empty = next["mechanicalStack"]
        .as_array()
        .is_some_and(Vec::is_empty);
    matches!(
        next["view"].as_str(),
        Some("assembled" | "exploded" | "section")
    ) && next["keepCamera"] == true
        && next["hidden"].is_array()
        && (old_stack_empty || !next_stack_empty)
        && [old, next].into_iter().all(|input| {
            input["mechanicalStack"].is_array()
                && input.as_object().is_some_and(|fields| {
                    fields.keys().all(|key| {
                        FIELDS.contains(&key.as_str())
                            || matches!(key.as_str(), "revision" | "mechanicalStack")
                    })
                })
        })
        && FIELDS.iter().all(|key| old.get(*key) == next.get(*key))
}

pub(super) fn same_buffer(a: &Rc<[f32]>, b: &Rc<[f32]>) -> bool {
    Rc::ptr_eq(a, b)
        || (a.len() == b.len()
            && a.iter()
                .zip(b.iter())
                .all(|(a, b)| a.to_bits() == b.to_bits()))
}

fn same_mesh(a: &SceneMeshEntry, b: &SceneMeshEntry) -> bool {
    let optional_match = |a: &Option<Rc<[f32]>>, b: &Option<Rc<[f32]>>| match (a, b) {
        (Some(a), Some(b)) => same_buffer(a, b),
        _ => a.is_none() && b.is_none(),
    };
    a.id == b.id
        && a.name == b.name
        && a.color == b.color
        && a.explosion_group == b.explosion_group
        && same_buffer(&a.positions, &b.positions)
        && same_buffer(&a.normals, &b.normals)
        && optional_match(&a.colors, &b.colors)
        && optional_match(&a.lines, &b.lines)
        && optional_match(&a.edge_starts, &b.edge_starts)
        && optional_match(&a.edge_ends, &b.edge_ends)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_host::CaseSceneBase;
    use boardstudio_model::model::{BoardReference, PcbPreview};
    use serde_json::json;

    fn mesh(id: &str) -> SceneMeshEntry {
        SceneMeshEntry {
            id: id.into(),
            name: None,
            color: None,
            explosion_group: None,
            positions: Rc::from([1., 2., 3.]),
            normals: Rc::from([0., 0., 1.]),
            colors: Some(Rc::from([0., 1., 0.])),
            lines: Some(Rc::from([1., 1., 1., 2., 2., 2.])),
            edge_starts: None,
            edge_ends: None,
        }
    }

    fn scene() -> (Value, SceneMeshBuffers) {
        let input = json!({
            "theme": "light", "boardStyle": "pcb",
            "view": "assembled", "keepCamera": true, "hidden": [], "selectedLayer": "",
            "mechanicalStack": [{"id": "pcb", "z": 0.0}, {"id": "top", "z": 2.0}],
        });
        let mut pcb: PcbPreview = serde_json::from_value(json!({
            "revision": 1, "thickness": 1.6, "diagnostics": [],
            "contours": [{"hole": false, "points": [{"x": 0.0, "y": 1.0}, {"x": 1.0, "y": 0.0}]}],
            "holes": [[{"x": 0.5, "y": 0.5}, {"x": 0.6, "y": 0.5}]],
            "surfaces": [
                {"layer": "F.SilkS", "text": "1", "points": [], "width": 0.0, "filled": false, "rotation": 0.0, "textSize": 1.0},
                {"layer": "F.Cu", "text": "", "points": [], "width": 0.2, "filled": false, "rotation": 0.0, "textSize": 0.0}
            ],
            "models": [{
                "id": "switch:0", "reference": "SW1", "path": "models/old.step",
                "pose": {"at": {"x": 1.0, "y": 0.0}, "rotation": 0.0}, "side": "front",
                "offset": {"x": 0.0, "y": 0.0, "z": 0.0},
                "rotation": {"x": 0.0, "y": 0.0, "z": 0.0},
                "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
            }]
        })).unwrap();
        let reference: BoardReference = serde_json::from_value(json!({
            "id": "import", "boardId": "board", "assetId": "pcb",
            "enabled": true, "modelAssets": {}, "elevation": 1.0,
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}
        }))
        .unwrap();
        let contours = std::mem::take(&mut pcb.contours);
        let meshes = SceneMeshBuffers {
            base_scene: Some(Rc::new(CaseSceneBase::new(pcb, contours, Some(reference)))),
            bodies: vec![mesh("remove"), mesh("top"), mesh("stable"), mesh("lines")],
            body_hashes: vec![Some(1); 4],
            models: vec![mesh("switch:0")],
            ..SceneMeshBuffers::default()
        };
        (input, meshes)
    }

    #[test]
    fn matching_ordered_pcb_and_loaded_model_admit_body_and_stack_changes() {
        let (input, old) = scene();
        let (mut next_input, mut next) = scene();
        next_input["mechanicalStack"][1]["z"] = json!(3.0);
        next.bodies.remove(0);
        next.bodies[0].colors = Some(Rc::from([1., 0., 0.]));
        next.bodies[2].lines = None;
        next.bodies.push(mesh("add"));

        let patch = BodyPatch::plan(&input, &old, &next_input, &next).unwrap();
        assert_eq!(patch.pcb_z_shift, None);
        assert_eq!(patch.removals, ["remove"]);
        assert_eq!(
            patch
                .upserts
                .iter()
                .map(|(body, _)| body.id.as_str())
                .collect::<Vec<_>>(),
            ["top", "lines", "add"]
        );
    }

    #[test]
    fn same_mesh_tracks_precomputed_edge_halves() {
        let edged = || {
            let mut entry = mesh("edges");
            entry.edge_starts = Some(Rc::from([0., 0., 0.]));
            entry.edge_ends = Some(Rc::from([1., 0., 0.]));
            entry
        };
        assert!(same_mesh(&edged(), &edged()));
        assert!(!same_mesh(&mesh("edges"), &edged()));
        let mut changed = edged();
        changed.edge_ends = Some(Rc::from([2., 0., 0.]));
        assert!(!same_mesh(&edged(), &changed));
        let mut dropped = edged();
        dropped.edge_starts = None;
        assert!(!same_mesh(&edged(), &dropped));
    }

    #[test]
    fn legend_only_body_patches_replace_or_clear_the_atlas() {
        let (input, blank) = scene();
        let mut marked = blank.clone();
        let decal = LegendDecal {
            owner_id: "keycap:sw".into(),
            text: "↑".into(),
            color: "#abcdef".into(),
            positions: vec![[0., 0., 1.], [1., 0., 1.], [0., 1., 1.]],
            uvs: vec![[0., 1.], [1., 1.], [0., 0.]],
            indices: vec![0, 1, 2],
        };
        marked.legends = Rc::from([decal.clone()]);
        let add = BodyPatch::plan(&input, &blank, &input, &marked).unwrap();
        assert!(add.upserts.is_empty() && add.removals.is_empty());
        assert_eq!(add.legends, Some([decal].as_slice()));
        let retained = marked.clone();
        let keep = BodyPatch::plan(&input, &marked, &input, &retained).unwrap();
        assert!(keep.legends.is_none());
        let clear = BodyPatch::plan(&input, &marked, &input, &blank).unwrap();
        assert_eq!(clear.legends, Some([].as_slice()));
    }

    #[test]
    fn empty_to_populated_mechanical_stack_admits_patch_with_pcb_z_shift() {
        let (mut old_input, mut old) = scene();
        old_input["mechanicalStack"] = json!([]);
        old.bodies.clear();
        old.body_hashes.clear();
        let (next_input, next) = scene();
        // Loaded component models stay in the static base: the renderer keeps
        // them board-local under the PCB transform, so `pcbZShift` moves them
        // with the board (Case base packets carry no module bodies).
        assert!(!next.models.is_empty());
        assert!(
            !next
                .base_scene
                .as_ref()
                .unwrap()
                .preview()
                .models
                .is_empty()
        );

        let patch = BodyPatch::plan(&old_input, &old, &next_input, &next).unwrap();
        assert_eq!(patch.pcb_z_shift, Some(-1.6));
        assert!(
            patch
                .upserts
                .iter()
                .all(|(body, _)| next.models.iter().all(|model| model.id != body.id))
        );
        assert!(patch.removals.is_empty());
        assert_eq!(
            patch
                .upserts
                .iter()
                .map(|(body, _)| body.id.as_str())
                .collect::<Vec<_>>(),
            ["remove", "top", "stable", "lines"]
        );
    }

    #[test]
    fn changed_canonical_pcb_asset_or_appearance_requires_a_complete_scene() {
        let (input, old) = scene();
        for (field, change) in [
            (
                "thickness",
                (|base: &mut CaseSceneBase| base.preview.thickness = 2.0) as fn(&mut CaseSceneBase),
            ),
            ("contours", |base| base.contours[0].points[0].x = 0.1),
            ("holes", |base| base.preview.holes[0][0].x = 0.7),
            ("surfaces", |base| base.preview.surfaces.swap(0, 1)),
            ("model asset", |base| {
                base.preview.models[0].path = "models/new.step".into()
            }),
            ("model pose", |base| base.preview.models[0].pose.at.x = 2.0),
            ("reference", |base| {
                base.reference.as_mut().unwrap().elevation = 1.5
            }),
        ] {
            let (_, mut next) = scene();
            change(Rc::get_mut(next.base_scene.as_mut().unwrap()).unwrap());
            assert!(
                BodyPatch::plan(&input, &old, &input, &next).is_none(),
                "{field}"
            );
        }
        for change in [
            |mesh: &mut SceneMeshEntry| mesh.positions = Rc::from([1., 2., 4.]),
            |mesh: &mut SceneMeshEntry| mesh.normals = Rc::from([1., 0., 0.]),
            |mesh: &mut SceneMeshEntry| mesh.colors = Some(Rc::from([0., 0., 1.])),
            |mesh: &mut SceneMeshEntry| mesh.lines = None,
            |mesh: &mut SceneMeshEntry| mesh.edge_starts = Some(Rc::from([0., 0., 0.])),
            |mesh: &mut SceneMeshEntry| {
                mesh.edge_starts = Some(Rc::from([0., 0., 0.]));
                mesh.edge_ends = Some(Rc::from([1., 0., 0.]));
            },
        ] {
            let mut next = old.clone();
            change(&mut next.models[0]);
            assert!(BodyPatch::plan(&input, &old, &input, &next).is_none());
        }
        let mut next = old.clone();
        next.models.clear();
        assert!(BodyPatch::plan(&input, &old, &input, &next).is_none());
    }

    #[test]
    fn patch_defers_when_authored_state_or_draw_order_requires_rebuilding() {
        let (input, old) = scene();
        for (field, replacement) in [
            ("theme", json!("dark")),
            ("boardStyle", json!("layout")),
            ("mechanicalStack", json!([])),
            ("view", json!("exploded")),
            ("keepCamera", json!(false)),
            ("selectedLayer", json!("switch")),
            ("hidden", json!(["Models"])),
        ] {
            let mut next_input = input.clone();
            next_input[field] = replacement;
            assert!(
                BodyPatch::plan(&input, &old, &next_input, &old).is_none(),
                "{field}"
            );
        }
        // Unchanged exploded/section views and unchanged hidden arrays admit patches;
        // unsupported views or non-array hidden fields still force a rebuild.
        for view in ["assembled", "exploded", "section"] {
            let mut same = input.clone();
            same["view"] = json!(view);
            same["hidden"] = json!(["Models"]);
            assert!(
                BodyPatch::plan(&same, &old, &same, &old).is_some(),
                "{view}"
            );
        }
        for (field, invalid) in [("view", json!("wireframe")), ("hidden", json!("Models"))] {
            let mut bad = input.clone();
            bad[field] = invalid;
            assert!(BodyPatch::plan(&bad, &old, &bad, &old).is_none(), "{field}");
        }
        let mut next = old.clone();
        next.bodies.swap(0, 1);
        assert!(BodyPatch::plan(&input, &old, &input, &next).is_none());
        let mut next = old.clone();
        next.bodies.insert(1, mesh("in-between"));
        assert!(BodyPatch::plan(&input, &old, &input, &next).is_none());
    }

    #[test]
    fn battery_add_move_yaw_pose_elevation_and_remove_patch_incrementally() {
        let battery_body = |positions: [f32; 3], normals: [f32; 3], hash: u64| {
            let mut entry = mesh("battery");
            entry.explosion_group = Some("battery".into());
            entry.color = None;
            entry.positions = Rc::from(positions);
            entry.normals = Rc::from(normals);
            entry.lines = None;
            (entry, hash)
        };

        let (mut base_input, base_meshes) = scene();
        base_input["mechanicalStack"] = json!([
            {"id": "pcb", "z": -1.6, "thickness": 1.6},
            {"id": "battery", "z": -6.6, "thickness": 5.0}
        ]);

        let flat_entry = battery_body([10.0, 5.0, -4.1], [0.0, 0.0, 1.0], 101);
        let mut with_flat = base_meshes.clone();
        with_flat.bodies.push(flat_entry.0.clone());
        with_flat.body_hashes.push(Some(flat_entry.1));

        // Add battery -> Some(BodyPatch) upserting "battery".
        let add_patch =
            BodyPatch::plan(&base_input, &base_meshes, &base_input, &with_flat).unwrap();
        assert!(add_patch.removals.is_empty());
        assert_eq!(
            add_patch
                .upserts
                .iter()
                .map(|(b, _)| b.id.as_str())
                .collect::<Vec<_>>(),
            ["battery"]
        );

        // Unchanged battery -> Some(BodyPatch) with no upserts or removals.
        let keep_patch = BodyPatch::plan(&base_input, &with_flat, &base_input, &with_flat).unwrap();
        assert!(keep_patch.upserts.is_empty() && keep_patch.removals.is_empty());

        // Move, yaw rotation, and sloped pose -> Some(BodyPatch) upserting "battery".
        for (label, next_pos, next_norm, next_hash) in [
            ("move", [15.0, 5.0, -4.1], [0.0, 0.0, 1.0], 102),
            ("yaw", [10.0, 5.0, -4.1], [0.707, 0.707, 0.0], 103),
            ("sloped-pose", [10.0, 5.0, -3.5], [0.0, 0.6, 0.8], 104),
        ] {
            let mut next = base_meshes.clone();
            let entry = battery_body(next_pos, next_norm, next_hash);
            next.bodies.push(entry.0);
            next.body_hashes.push(Some(entry.1));
            let patch = BodyPatch::plan(&base_input, &with_flat, &base_input, &next)
                .unwrap_or_else(|| panic!("{label} must produce a BodyPatch"));
            assert!(patch.removals.is_empty(), "{label}");
            assert_eq!(
                patch
                    .upserts
                    .iter()
                    .map(|(b, _)| b.id.as_str())
                    .collect::<Vec<_>>(),
                ["battery"],
                "{label}"
            );
        }

        // Shifting the battery stack elevation (and its body vertices) -> Some(BodyPatch).
        let mut shifted_input = base_input.clone();
        shifted_input["mechanicalStack"][1]["z"] = json!(-9.0);
        let mut shifted_meshes = base_meshes.clone();
        let shifted_entry = battery_body([10.0, 5.0, -6.5], [0.0, 0.0, 1.0], 105);
        shifted_meshes.bodies.push(shifted_entry.0);
        shifted_meshes.body_hashes.push(Some(shifted_entry.1));
        let elev_patch =
            BodyPatch::plan(&base_input, &with_flat, &shifted_input, &shifted_meshes).unwrap();
        assert!(elev_patch.removals.is_empty());
        assert_eq!(
            elev_patch
                .upserts
                .iter()
                .map(|(b, _)| b.id.as_str())
                .collect::<Vec<_>>(),
            ["battery"]
        );

        // Remove battery -> Some(BodyPatch) removing "battery".
        let remove_patch =
            BodyPatch::plan(&base_input, &with_flat, &base_input, &base_meshes).unwrap();
        assert!(remove_patch.upserts.is_empty());
        assert_eq!(remove_patch.removals, ["battery"]);
    }
}
