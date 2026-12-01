//! Live-preview pose deltas over the accepted canonical 3D scene.
//!
//! While a drag is in flight, [`build_live_preview_buffers`] poses the retained
//! canonical scene with per-object rigid overrides instead of re-projecting it,
//! as long as [`is_pose_only_board_compatible`] still holds.

use super::geometry::{
    PROCEDURAL_KEYCAP_PREFIX, PROCEDURAL_LEGEND_PREFIX, enabled_board_reference,
    legacy_key_bindings, procedural_legend,
};
use boardstudio_model::model::{
    BoardReference, Contour, Part, PartKind, PcbModel, Pose2, ProjectDoc, ResolvedModule,
    SceneDelta, Transform, Vec2,
};
use boardstudio_web_host::renderer_host::{
    LivePreviewBuffers, OutlineContour, TransientBoardOutline,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::Rc,
};

/// Poses closer than this (mm, degrees) count as unmoved, so a part dragged back
/// to its accepted seat gets no override and the renderer returns it to identity.
const LIVE_POSE_EPSILON: f64 = 1e-6;

/// Column-major rigid motion carrying geometry seated at `from` to `to`: a
/// rotation about Z by `to.rotation - from.rotation` plus an XY translation, in
/// board-local millimetres. Geometry already placed through the board
/// `reference` (board-local -> world) gets the conjugated motion `W·Δ·W⁻¹`; the
/// reference's elevation cancels because the motion has no Z component.
#[must_use]
pub fn rigid_2d_delta_matrix(
    from: Pose2,
    to: Pose2,
    reference: Option<&BoardReference>,
) -> [f32; 16] {
    let (sin, cos) = (to.rotation - from.rotation).to_radians().sin_cos();
    let rotate = |x: f64, y: f64, sin: f64, cos: f64| (cos * x - sin * y, sin * x + cos * y);
    let (fx, fy) = rotate(from.at.x, from.at.y, sin, cos);
    let (mut tx, mut ty) = (to.at.x - fx, to.at.y - fy);
    if let Some(reference) = reference {
        // W·Δ·W⁻¹ translation: r + R_ref·t − R_Δ·r.
        let (ref_sin, ref_cos) = reference.pose.rotation.to_radians().sin_cos();
        let (rx, ry) = (reference.pose.at.x, reference.pose.at.y);
        let (wx, wy) = rotate(tx, ty, ref_sin, ref_cos);
        let (dx, dy) = rotate(rx, ry, sin, cos);
        (tx, ty) = (rx + wx - dx, ry + wy - dy);
    }
    let (sin, cos) = (sin as f32, cos as f32);
    [
        cos, sin, 0.0, 0.0, -sin, cos, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx as f32, ty as f32, 0.0, 1.0,
    ]
}

/// Column-major pure XY translation from `from` to `to`, for proxies and
/// parts that slide without rotating (mounts, standoffs). Non-finite inputs
/// yield a non-finite matrix, which the renderer rejects atomically.
#[must_use]
pub fn live_translation_matrix(from: Vec2, to: Vec2) -> [f32; 16] {
    [
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        (to.x - from.x) as f32,
        (to.y - from.y) as f32,
        0.0,
        1.0,
    ]
}

/// Append one posed id to a live frame, keeping `ids` and `matrices` in sync.
pub fn push_live_pose(buffers: &mut LivePreviewBuffers, id: &str, matrix: [f32; 16]) {
    buffers.ids.push(id.to_owned());
    buffers.matrices.extend_from_slice(&matrix);
}

/// Draft-mesh builders (triangulation, extrusion, proxies), factored out into
/// [`super::draft_mesh`]; re-exported here so existing paths keep resolving.
pub use super::draft_mesh::{
    BOSS_PROXY_SEGMENTS, boss_cylinder_proxy, extruded_polygon_mesh, hollow_rim_mesh,
    is_strict_inset, oriented_box_proxy, sloped_prism_mesh, triangulate_simple_polygon,
};
/// The accepted canonical Layout scene a live frame is posed against.
pub(super) struct LiveBaseline<'a> {
    /// Resolved document the canonical scene was projected from.
    pub document: &'a ProjectDoc,
    pub transforms: &'a [Transform],
    pub module_scenes: &'a [ResolvedModule],
    pub contours: &'a [Contour],
    pub models: &'a [PcbModel],
    pub model_parts: &'a BTreeMap<String, String>,
    /// Parts drawn by a delivered model (no placeholder housing).
    pub delivered_parts: BTreeSet<&'a str>,
    pub board_reference: Option<&'a BoardReference>,
    /// Rendered CAD keycap and legend body ids (`keycap:<part>`, `keycap-legend:<part>`).
    pub keycap_body_ids: BTreeSet<&'a str>,
}

/// How a live frame reaches the renderer's accepted canonical scene.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LivePreviewResolution {
    /// The frame matches the accepted scene.
    NoChange,
    /// Rigid poses (and maybe a board outline) over the accepted scene.
    Overrides(Rc<LivePreviewBuffers>),
    /// Not a pose-only change of the accepted scene (parts added/removed, a
    /// module moved): re-project the procedural scene instead.
    FallbackToProcedural,
}

fn transform_poses(transforms: &[Transform]) -> BTreeMap<&str, Pose2> {
    transforms.iter().map(|t| (t.id.as_str(), t.pose)).collect()
}

/// Resolved modules hosted by `board_id`, in scene order.
fn board_module_scenes<'a>(
    modules: &'a [ResolvedModule],
    document: &'a ProjectDoc,
    board_id: &'a str,
) -> impl Iterator<Item = &'a ResolvedModule> {
    modules.iter().filter(move |resolved| {
        document
            .modules
            .iter()
            .any(|module| module.id == resolved.id && module.host_board_id == board_id)
    })
}

fn board_contours<'a>(scene: &'a SceneDelta, board_id: &str) -> Option<&'a [Contour]> {
    scene
        .board_contours
        .iter()
        .find(|entry| entry.board_id == board_id)
        .map(|entry| entry.contours.as_slice())
}

/// Per-object rigid overrides that move the accepted canonical scene to
/// `target_scene` (over `target_document`, resolved):
/// - placeholders (`part.id`), procedural keycaps, and their legends move about
///   their evaluated seat, through the board reference like their geometry;
/// - delivered models on authored boards (`part.id`) move about their canonical
///   `PcbModel` seat; on imported boards the asset's models stay put (they never
///   follow Layout parts), so a delivered part gets no override;
/// - CAD keycaps and legends move in board-local space, as they are drawn.
///
/// A changed board outline rides along, keeping the accepted drills only while no
/// part moved (pads move with parts; their batched copper refreshes on commit).
pub(super) fn build_live_preview_buffers(
    baseline: &LiveBaseline<'_>,
    target_document: &ProjectDoc,
    target_scene: &SceneDelta,
    board_id: &str,
) -> LivePreviewResolution {
    let base_poses = transform_poses(baseline.transforms);
    let target_poses = transform_poses(&target_scene.transforms);
    fn board_parts<'a>(document: &'a ProjectDoc, board_id: &str) -> Option<BTreeSet<&'a str>> {
        document
            .boards
            .iter()
            .find(|board| board.id == board_id)
            .map(|board| board.part_ids.iter().map(String::as_str).collect())
    }
    if !base_poses.keys().eq(target_poses.keys())
        || board_parts(baseline.document, board_id) != board_parts(target_document, board_id)
        || !board_module_scenes(baseline.module_scenes, baseline.document, board_id).eq(
            board_module_scenes(&target_scene.module_scenes, target_document, board_id),
        )
    {
        return LivePreviewResolution::FallbackToProcedural;
    }
    let base_parts: BTreeMap<_, _> = baseline
        .document
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part.pose))
        .collect();
    let mut model_seats = BTreeMap::new();
    if baseline.board_reference.is_none() {
        for model in baseline.models {
            if let Some(part_id) = baseline.model_parts.get(&model.id) {
                model_seats.entry(part_id.as_str()).or_insert(model.pose.at);
            }
        }
    }
    let switch_definitions: BTreeSet<_> = target_document
        .definitions
        .iter()
        .filter(|definition| definition.kind == PartKind::Switch)
        .map(|definition| definition.id.as_str())
        .collect();
    let mut moved = false;
    let mut ids = Vec::new();
    let mut matrices = Vec::new();
    let mut push = |id: String, matrix: [f32; 16]| {
        ids.push(id);
        matrices.extend_from_slice(&matrix);
    };
    for part in boardstudio_web_ui_model::tree::board_visible_parts(target_document, board_id) {
        let Some(from) = base_poses
            .get(part.id.as_str())
            .or_else(|| base_parts.get(part.id.as_str()))
            .copied()
        else {
            return LivePreviewResolution::FallbackToProcedural;
        };
        let to = target_poses
            .get(part.id.as_str())
            .copied()
            .unwrap_or(part.pose);
        if (to.at.x - from.at.x).abs() <= LIVE_POSE_EPSILON
            && (to.at.y - from.at.y).abs() <= LIVE_POSE_EPSILON
            && (to.rotation - from.rotation).abs() <= LIVE_POSE_EPSILON
        {
            continue;
        }
        moved = true;
        for prefix in ["keycap:", "keycap-legend:"] {
            let id = format!("{prefix}{}", part.id);
            if baseline.keycap_body_ids.contains(id.as_str()) {
                push(id, rigid_2d_delta_matrix(from, to, None));
            }
        }
        let procedural_pose = || rigid_2d_delta_matrix(from, to, baseline.board_reference);
        if switch_definitions.contains(part.definition_id.as_str())
            && !baseline
                .keycap_body_ids
                .contains(format!("keycap:{}", part.id).as_str())
        {
            let pose = procedural_pose();
            push(format!("{PROCEDURAL_KEYCAP_PREFIX}{}", part.id), pose);
            let doc = baseline.document;
            let key = doc
                .keycaps
                .as_ref()
                .and_then(|keys| keys.keys.get(&part.id));
            if procedural_legend(doc, board_id, &part.id, key).is_some() {
                push(format!("{PROCEDURAL_LEGEND_PREFIX}{}", part.id), pose);
            }
        }
        if !baseline.delivered_parts.contains(part.id.as_str()) {
            push(part.id.clone(), procedural_pose());
        } else if baseline.board_reference.is_none() {
            let pivot = Pose2 {
                at: model_seats
                    .get(part.id.as_str())
                    .copied()
                    .unwrap_or(from.at),
                rotation: from.rotation,
            };
            push(part.id.clone(), rigid_2d_delta_matrix(pivot, to, None));
        }
    }
    let board_outline = board_contours(target_scene, board_id)
        .filter(|contours| *contours != baseline.contours)
        .map(|contours| TransientBoardOutline {
            contours: contours
                .iter()
                .map(|contour| OutlineContour {
                    points: contour
                        .points
                        .iter()
                        .map(|point| [point.x as f32, point.y as f32])
                        .collect(),
                    hole: contour.hole,
                })
                .collect(),
            keep_holes: !moved,
        });
    if ids.is_empty() && board_outline.is_none() {
        return LivePreviewResolution::NoChange;
    }
    LivePreviewResolution::Overrides(Rc::new(LivePreviewBuffers {
        ids,
        matrices,
        board_outline,
        highlights: Vec::new(),
        proxies: Vec::new(),
    }))
}

/// Whether `next` still renders `board_id` as the canonical scene captured from
/// `prev` apart from part placement: same parts, nets, routing, thickness, board
/// reference, mounted modules (and their resolved scenes), referenced definitions,
/// matrix membership for keycap profiles, and every board Part equal except
/// `pose`/`anchor`. Only then may a retained
/// canonical scene, posed by live overrides, stand in for `next`.
#[must_use]
pub fn is_pose_only_board_compatible(
    prev: &ProjectDoc,
    next: &ProjectDoc,
    prev_modules: &[ResolvedModule],
    next_modules: &[ResolvedModule],
    board_id: &str,
) -> bool {
    let Some(a) = prev.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let Some(b) = next.boards.iter().find(|board| board.id == board_id) else {
        return false;
    };
    let keycap_matrix_members_changed = prev
        .keycaps
        .as_ref()
        .is_some_and(|keycaps| !keycaps.matrices.is_empty())
        && !prev
            .matrices
            .iter()
            .map(|matrix| (&matrix.id, &matrix.part_ids))
            .eq(next
                .matrices
                .iter()
                .map(|matrix| (&matrix.id, &matrix.part_ids)));
    if a.part_ids != b.part_ids
        || a.net_ids != b.net_ids
        || a.traces != b.traces
        || a.vias != b.vias
        || a.thickness != b.thickness
        || prev.assets != next.assets
        || prev.keycaps != next.keycaps
        || keycap_matrix_members_changed
        || prev.keymap != next.keymap
        || legacy_key_bindings(prev, board_id) != legacy_key_bindings(next, board_id)
        || !prev
            .nets
            .iter()
            .filter(|net| a.net_ids.contains(&net.id))
            .eq(next.nets.iter().filter(|net| b.net_ids.contains(&net.id)))
        || enabled_board_reference(prev, board_id) != enabled_board_reference(next, board_id)
    {
        return false;
    }
    let hosted = prev
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id);
    if !hosted.clone().eq(next
        .modules
        .iter()
        .filter(|module| module.host_board_id == board_id))
        || !board_module_scenes(prev_modules, prev, board_id).eq(board_module_scenes(
            next_modules,
            next,
            board_id,
        ))
    {
        return false;
    }
    // Pre-index parts, definitions and module definitions once: the pose-only
    // tail below used to `find` linearly per part (`O(P^2)`) and clone a `Part`
    // per id. Index maps make it `O(P)` with zero clones.
    let prev_parts: HashMap<&str, &Part> = prev
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let next_parts: HashMap<&str, &Part> = next
        .parts
        .iter()
        .map(|part| (part.id.as_str(), part))
        .collect();
    let prev_definitions: HashMap<&str, _> = prev
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let next_definitions: HashMap<&str, _> = next
        .definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let prev_module_definitions: HashMap<&str, _> = prev
        .module_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let next_module_definitions: HashMap<&str, _> = next
        .module_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    if hosted.into_iter().any(|module| {
        prev_module_definitions.get(module.definition_id.as_str())
            != next_module_definitions.get(module.definition_id.as_str())
    }) {
        return false;
    }
    a.part_ids.iter().all(|id| {
        let (Some(before), Some(after)) =
            (prev_parts.get(id.as_str()), next_parts.get(id.as_str()))
        else {
            return false;
        };
        same_part_pose_only(before, after)
            && prev_definitions.get(before.definition_id.as_str())
                == next_definitions.get(after.definition_id.as_str())
    })
}

/// Pose-only equivalence for [`is_pose_only_board_compatible`]: every field
/// except the live `pose`/`anchor` must match, checked without cloning.
fn same_part_pose_only(before: &Part, after: &Part) -> bool {
    before.id == after.id
        && before.definition_id == after.definition_id
        && before.reference == after.reference
        && before.side == after.side
        && before.keycap == after.keycap
        && before.outline == after.outline
        && before.locked == after.locked
        && before.properties == after.properties
        && before.generator_parameters == after.generator_parameters
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport_3d::geometry::{
        PrismPlacement, procedural_layout_bodies_filtered, procedural_part_for_pick,
        transformed_module_points,
    };

    use boardstudio_model::model::{
        BoardContours, CopperTrace, CopperVia, ModuleDefinition, MountedModule, Net, PartAnchor,
        PartOutline, Side, Vec2, Vec3,
    };

    use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};

    use serde_json::json;

    fn pose(x: f64, y: f64, rotation: f64) -> Pose2 {
        Pose2 {
            at: Vec2 { x, y },
            rotation,
        }
    }

    fn reference() -> BoardReference {
        BoardReference {
            id: "reference".into(),
            board_id: "board".into(),
            asset_id: "asset".into(),
            enabled: true,
            pose: pose(17.25, -8.5, 31.),
            elevation: 4.75,
            model_assets: BTreeMap::new(),
        }
    }

    #[test]
    fn rigid_delta_carries_front_and_back_geometry_through_board_placement() {
        let reference = reference();
        let from = pose(3., -5., 28.);
        let to = pose(-9., 7., -67.);
        for reference in [None, Some(&reference)] {
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: reference.map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let matrix = rigid_2d_delta_matrix(from, to, reference);
            for z in [4., -2.] {
                let before = placement(from).apply(1.3, -2.7, z);
                let expected = placement(to).apply(1.3, -2.7, z);
                let actual = transformed_module_points(&before, &matrix.map(f64::from));
                for (a, b) in actual.iter().zip(expected) {
                    assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
                }
            }
        }
    }

    fn test_module() -> (MountedModule, ResolvedModule, ModuleDefinition) {
        let placement = serde_json::from_value(json!({
            "id": "mount", "definitionId": "module", "hostBoardId": "board",
            "hostFace": "front", "facingFace": "front", "at": {"x": 0, "y": 0},
            "rotation": 0, "gap": 0, "attachment": "board"
        }))
        .unwrap();
        let resolved = serde_json::from_value(json!({
            "id": "mount", "definitionId": "module", "at": {"x": 0, "y": 0},
            "rotation": 0, "midplaneZ": 1, "flipped": false,
            "board": [], "volumes": [], "openings": [], "mounts": [], "models": [], "gates": []
        }))
        .unwrap();
        let definition = serde_json::from_value(json!({
            "id": "module", "name": "Module", "family": "test", "variant": "test",
            "source": {"repository": "fixture", "revision": "fixture", "path": "fixture", "license": "MIT"},
            "board": {"contours": []}, "electrical": {"protocol": "pass-through"}
        })).unwrap();
        (placement, resolved, definition)
    }

    #[test]
    fn live_buffers_follow_mirrored_ids_model_seats_and_keycap_markings() {
        let (mount, module, _) = test_module();
        let document = TestDoc::new("doc")
            .board("board", &["left/sw", "right/sw"])
            .part("left/sw", 2., 5.)
            .part("right/sw", 14., 5.)
            .with(|doc| {
                doc.definitions[0].kind = PartKind::Switch;
                for part in &mut doc.parts {
                    part.reference = "SW1".into();
                }
                let mut map = boardstudio_model::model::KeymapConfiguration::default();
                map.layers[0].bindings.insert(
                    "left/sw".into(),
                    boardstudio_model::model::KeyBinding::KeyPress {
                        keycode: "Q".into(),
                    },
                );
                doc.keymap = Some(map);
                doc.modules.push(mount);
            })
            .build();
        let transforms = document
            .parts
            .iter()
            .map(|part| Transform {
                id: part.id.clone(),
                pose: part.pose,
            })
            .collect::<Vec<_>>();
        let models = [PcbModel {
            id: "model-left".into(),
            reference: "SW1".into(),
            path: "fixture.step".into(),
            pose: pose(3., 5., 0.),
            side: Side::Front,
            offset: Vec3::default(),
            rotation: Vec3::default(),
            scale: Vec3 {
                x: 1.,
                y: 1.,
                z: 1.,
            },
        }];
        let model_parts = BTreeMap::from([("model-left".into(), "left/sw".into())]);
        let module_scenes = [module];
        let baseline = LiveBaseline {
            document: &document,
            transforms: &transforms,
            module_scenes: &module_scenes,
            contours: &[],
            models: &models,
            model_parts: &model_parts,
            delivered_parts: BTreeSet::from(["left/sw"]),
            board_reference: None,
            keycap_body_ids: BTreeSet::from(["keycap:left/sw", "keycap-legend:left/sw"]),
        };
        let mut target = (*empty_scene(1)).clone();
        target.transforms.clone_from(&transforms);
        target.module_scenes = module_scenes.to_vec();
        target.transforms[1].pose.at.y += 0.5e-6;
        assert_eq!(
            build_live_preview_buffers(&baseline, &document, &target, "board"),
            LivePreviewResolution::NoChange
        );

        target.transforms[0].pose = pose(10., 12., 90.);
        let LivePreviewResolution::Overrides(buffers) =
            build_live_preview_buffers(&baseline, &document, &target, "board")
        else {
            panic!("expected rigid overrides");
        };
        assert_eq!(
            buffers.ids,
            ["keycap:left/sw", "keycap-legend:left/sw", "left/sw"]
        );
        let matrices = buffers.matrices.as_chunks::<16>().0;
        assert_eq!(matrices[0], matrices[1]);
        let destination = [10., 12., 3.];
        for (matrix, seat) in [(matrices[0], [2., 5., 3.]), (matrices[2], [3., 5., 3.])] {
            assert_eq!(
                transformed_module_points(&seat, &matrix.map(f64::from)),
                destination
            );
        }

        let reference = reference();
        let imported = LiveBaseline {
            board_reference: Some(&reference),
            delivered_parts: BTreeSet::from(["left/sw", "right/sw"]),
            keycap_body_ids: BTreeSet::new(),
            ..baseline
        };
        for board_reference in [None, Some(&reference)] {
            let procedural_caps = LiveBaseline {
                board_reference,
                delivered_parts: imported.delivered_parts.clone(),
                keycap_body_ids: BTreeSet::new(),
                ..imported
            };
            let LivePreviewResolution::Overrides(buffers) =
                build_live_preview_buffers(&procedural_caps, &document, &target, "board")
            else {
                panic!("expected the procedural cap to follow the switch");
            };
            let cap_id = "keycap-prism:left/sw";
            let legend_id = "keycap-prism-legend:left/sw";
            assert_eq!(buffers.ids[0], cap_id);
            assert_eq!(buffers.ids[1], legend_id);
            assert_eq!(
                buffers.ids.len(),
                if board_reference.is_some() { 2 } else { 3 }
            );
            let placement = |pose: Pose2| PrismPlacement {
                center: pose.at,
                rotation_deg: pose.rotation,
                reference: board_reference
                    .map(|r| (r.pose.at, r.pose.rotation, r.elevation as f32)),
            };
            let before = placement(transforms[0].pose).apply(2., -1., 8.);
            let after = placement(target.transforms[0].pose).apply(2., -1., 8.);
            let matrices = buffers.matrices.as_chunks::<16>().0;
            assert_eq!(matrices[0], matrices[1]);
            let cap_matrix = matrices[1].map(f64::from);
            for (actual, expected) in transformed_module_points(&before, &cap_matrix)
                .iter()
                .zip(after)
            {
                assert!((actual - expected).abs() < 1e-5);
            }
            assert_eq!(
                procedural_part_for_pick(&document, "board", legend_id).as_deref(),
                Some("left/sw")
            );
        }

        let mut changed = target.clone();
        changed.transforms.pop();
        assert_eq!(
            build_live_preview_buffers(&imported, &document, &changed, "board"),
            LivePreviewResolution::FallbackToProcedural
        );
        let fallback = procedural_layout_bodies_filtered(
            &document,
            Some(&changed.transforms),
            true,
            "board",
            1.6,
            "light",
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(
            fallback
                .iter()
                .map(|body| body.id.as_str())
                .collect::<Vec<_>>(),
            [
                "left/sw",
                "keycap-prism:left/sw",
                "keycap-prism-legend:left/sw"
            ]
        );
        let mut missing_part = document.clone();
        missing_part.boards[0].part_ids.pop();
        assert_eq!(
            build_live_preview_buffers(&imported, &missing_part, &target, "board"),
            LivePreviewResolution::FallbackToProcedural
        );
        changed = target.clone();
        changed.module_scenes[0].at.x += 3.;
        assert_eq!(
            build_live_preview_buffers(&imported, &document, &changed, "board"),
            LivePreviewResolution::FallbackToProcedural
        );

        target.board_contours.push(BoardContours {
            board_id: "board".into(),
            contours: vec![Contour {
                points: vec![
                    Vec2 { x: 0., y: 0. },
                    Vec2 { x: 5., y: 0. },
                    Vec2 { x: 0., y: 5. },
                ],
                hole: false,
            }],
        });
        for (transforms, keep_holes) in [
            (target.transforms.clone(), false),
            (transforms.clone(), true),
        ] {
            target.transforms = transforms;
            let LivePreviewResolution::Overrides(buffers) =
                build_live_preview_buffers(&imported, &document, &target, "board")
            else {
                panic!("expected changed outline");
            };
            let outline = buffers.board_outline.as_ref().unwrap();
            assert_eq!(outline.keep_holes, keep_holes);
            assert_eq!(outline.contours[0].points, [[0., 0.], [5., 0.], [0., 5.]]);
        }
    }

    #[test]
    fn retained_board_requires_matching_canonical_geometry_inputs() {
        let (mount, module, definition) = test_module();
        let base = TestDoc::new("doc")
            .board("board", &["part"])
            .part("part", 4., 5.)
            .with(|doc| {
                doc.boards[0].net_ids.push("net".into());
                doc.nets.push(Net {
                    id: "net".into(),
                    name: "net".into(),
                    pins: vec![],
                });
                doc.board_references.push(reference());
                doc.modules.push(mount);
                doc.module_definitions.push(definition);
            })
            .build();
        let current = [module];
        let compatible = |next: &ProjectDoc, modules: &[ResolvedModule]| {
            is_pose_only_board_compatible(&base, next, &current, modules, "board")
        };
        let mut moved = base.clone();
        moved.revision += 1;
        moved.parts[0].pose = pose(6., 12., 50.);
        moved.parts[0].anchor = Some(PartAnchor::default());
        assert!(compatible(&moved, &current));
        type DocumentEdit = fn(&mut ProjectDoc);
        let changes: [(&str, DocumentEdit); 17] = [
            ("keymap", |doc| {
                doc.keymap = Some(boardstudio_model::model::KeymapConfiguration::default());
            }),
            ("hardware bindings", |doc| {
                doc.hardware = Some(boardstudio_model::model::HardwareConfiguration {
                    boards: vec![boardstudio_model::model::ElectricalBoardConfiguration {
                        board_id: "board".into(),
                        key_bindings: BTreeMap::from([("part".into(), "&kp Q".into())]),
                        ..Default::default()
                    }],
                    ..Default::default()
                });
            }),
            ("board removal", |doc| {
                doc.boards.clear();
            }),
            ("part membership", |doc| {
                doc.boards[0].part_ids.clear();
            }),
            ("part removal", |doc| {
                doc.parts.clear();
            }),
            ("net membership", |doc| {
                doc.boards[0].net_ids.clear();
            }),
            ("net content", |doc| {
                doc.nets[0].name = "other".into();
            }),
            ("trace", |doc| {
                doc.boards[0].traces.push(CopperTrace {
                    id: "trace".into(),
                    start: Vec2::default(),
                    end: Vec2 { x: 6., y: 7. },
                    width: 0.5,
                    layer: Side::Front,
                    net_id: Some("net".into()),
                })
            }),
            ("via", |doc| {
                doc.boards[0].vias.push(CopperVia {
                    id: "via".into(),
                    at: Vec2::default(),
                    size: 1.,
                    drill: 0.5,
                    net_id: None,
                })
            }),
            ("thickness", |doc| {
                doc.boards[0].thickness = 2.;
            }),
            ("reference", |doc| {
                doc.board_references[0].elevation += 2.;
            }),
            ("module placement", |doc| {
                doc.modules[0].rotation += 20.;
            }),
            ("module definition", |doc| {
                doc.module_definitions[0].board.thickness = Some(2.);
            }),
            ("part definition", |doc| {
                doc.definitions[0].courtyard[0].x += 2.;
            }),
            ("part properties", |doc| {
                doc.parts[0].properties = Some(BTreeMap::new());
            }),
            ("part outline", |doc| {
                doc.parts[0].outline = Some(PartOutline {
                    ..Default::default()
                });
            }),
            ("part side", |doc| {
                doc.parts[0].side = Side::Back;
            }),
        ];
        for (label, change) in changes {
            let mut edited = moved.clone();
            change(&mut edited);
            assert!(!compatible(&edited, &current), "{label}");
        }
        let mut moved_module = current.clone();
        moved_module[0].at.x += 5.;
        assert!(!compatible(&moved, &moved_module));
    }

    #[test]
    fn live_frame_helpers_keep_ids_and_matrices_in_sync() {
        let mut buffers = LivePreviewBuffers::default();
        push_live_pose(
            &mut buffers,
            "live-proxy:mount:m1",
            live_translation_matrix(Vec2 { x: 3., y: 4. }, Vec2 { x: 10., y: -2. }),
        );
        push_live_pose(
            &mut buffers,
            "left/sw",
            rigid_2d_delta_matrix(pose(0., 0., 0.), pose(1., 1., 0.), None),
        );
        assert_eq!(buffers.ids, ["live-proxy:mount:m1", "left/sw"]);
        assert_eq!(buffers.matrices.len(), 32);
        let translation = &buffers.matrices[..16];
        assert_eq!(
            [
                translation[0],
                translation[5],
                translation[10],
                translation[15]
            ],
            [1.; 4]
        );
        assert_eq!(
            [translation[12], translation[13], translation[14]],
            [7., -6., 0.]
        );
        assert!(buffers.highlights.is_empty() && buffers.proxies.is_empty());
    }
}
