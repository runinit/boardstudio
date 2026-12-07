use super::{
    SceneMeshBuffers,
    body_patch::{authored_scene_matches, same_buffer},
};
use boardstudio_model::model::PcbModel;
use serde_json::Value;
use std::{collections::HashMap, rc::Rc};

/// Find unchanged placed rows against the complete source still owned by this
/// renderer. Moved rows use their original buffers to bake the new placement.
pub(super) fn retained_models(
    old_input: &Value,
    old: &SceneMeshBuffers,
    input: &Value,
    next: &SceneMeshBuffers,
) -> Option<Vec<bool>> {
    if old.models.is_empty()
        || next.models.is_empty()
        || !old.halves.is_empty()
        || !next.halves.is_empty()
        || !authored_scene_matches(old_input, input)
    {
        return None;
    }
    let old_base = old.base_scene.as_ref()?;
    let base = next.base_scene.as_ref()?;
    if !old_base.same_placement(base) {
        return None;
    }
    let old_descriptors = model_descriptors(&old_base.preview().models)?;
    let descriptors = model_descriptors(&base.preview().models)?;
    let mut old_rows: HashMap<_, _> = old
        .models
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect();
    if old_rows.len() != old.models.len() {
        return None;
    }
    let retained: Vec<_> = next
        .models
        .iter()
        .map(|row| {
            let id = row.id.as_str();
            old_rows.remove(id).is_some_and(|old_row| {
                descriptors
                    .get(id)
                    .is_some_and(|descriptor| old_descriptors.get(id) == Some(descriptor))
                    && Rc::ptr_eq(&old_row.positions, &row.positions)
                    && Rc::ptr_eq(&old_row.normals, &row.normals)
                    && same_optional(&old_row.colors, &row.colors, Rc::ptr_eq)
                    // STEP render lines can be copied when projecting a new base.
                    && same_optional(&old_row.lines, &row.lines, same_buffer)
            })
        })
        .collect();
    retained.contains(&true).then_some(retained)
}

fn model_descriptors(models: &[PcbModel]) -> Option<HashMap<&str, &PcbModel>> {
    let mut by_id = HashMap::with_capacity(models.len());
    for model in models {
        if by_id.insert(model.id.as_str(), model).is_some() {
            return None;
        }
    }
    Some(by_id)
}

fn same_optional(
    old: &Option<Rc<[f32]>>,
    next: &Option<Rc<[f32]>>,
    same: impl FnOnce(&Rc<[f32]>, &Rc<[f32]>) -> bool,
) -> bool {
    match (old, next) {
        (Some(old), Some(next)) => same(old, next),
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::renderer_host::{CaseSceneBase, SceneMeshEntry};
    use boardstudio_model::model::{BoardReference, Pose2, Side, Vec2, Vec3};
    use serde_json::json;

    #[test]
    fn reuse_tracks_exact_rows_across_board_and_asset_changes() {
        let input = json!({
            "view": "assembled", "keepCamera": true,
            "hidden": [], "mechanicalStack": []
        });
        let base = |at| {
            let mut base = CaseSceneBase::outline(1.6, Vec::new());
            base.preview.models = [
                ("stable", 1.0),
                ("moved", at),
                ("changed-asset", 3.0),
                ("changed-lines", 4.0),
            ]
            .into_iter()
            .map(|(id, x)| PcbModel {
                id: id.into(),
                reference: id.into(),
                path: "models/part.step".into(),
                pose: Pose2 {
                    at: Vec2 { x, y: 0.0 },
                    rotation: 0.0,
                },
                side: Side::Front,
                offset: Vec3::default(),
                rotation: Vec3::default(),
                scale: Vec3 {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            })
            .collect();
            Rc::new(base)
        };
        let entry = |id: &str| SceneMeshEntry {
            id: id.into(),
            name: None,
            color: None,
            explosion_group: None,
            positions: Rc::from([1., 2., 3.]),
            normals: Rc::from([0., 0., 1.]),
            colors: None,
            lines: Some(Rc::from([1., 2., 3., 4., 5., 6.])),
            edge_starts: None,
            edge_ends: None,
        };
        let old = SceneMeshBuffers {
            base_scene: Some(base(2.0)),
            models: ["stable", "moved", "changed-asset", "changed-lines"]
                .into_iter()
                .map(entry)
                .collect(),
            ..Default::default()
        };
        let mut next = old.clone();
        next.base_scene = Some(base(5.0));
        next.models[0].lines = entry("stable").lines;
        next.models[2].positions = Rc::from([4., 5., 6.]);
        next.models[3].lines = Some(Rc::from([1., 2., 3., 4., 5., 7.]));
        next.models.insert(0, entry("new"));
        next.models.swap(1, 4);
        assert_eq!(
            retained_models(&input, &old, &input, &next),
            Some(vec![false, false, false, false, true])
        );
        Rc::get_mut(next.base_scene.as_mut().unwrap())
            .unwrap()
            .reference = Some(BoardReference {
            id: "import".into(),
            board_id: "board".into(),
            asset_id: "pcb".into(),
            enabled: true,
            pose: Pose2 {
                at: Vec2 { x: 1.0, y: 0.0 },
                rotation: 0.0,
            },
            elevation: 0.0,
            model_assets: Default::default(),
        });
        assert_eq!(retained_models(&input, &old, &input, &next), None);
    }
}
