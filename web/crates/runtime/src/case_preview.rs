//! Page-private source capture and identity for the native Case board preview.
//!
//! This is a render-only accepted projection. It deliberately does not depend on
//! a mechanical `CadScene`. Authored and imported boards share the physical Case
//! owner while retaining their existing, distinct Core preview producers.

use crate::bundled_models::model_extension;
use crate::captured_case::captured_case_inputs_cached;
use crate::fingerprint::content_fingerprint;
use crate::model_delivery::{
    PreviewLease, PreviewSlot, capture_board_contours, capture_board_preview_request,
    impl_preview_snapshot,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SnapshotToken};
use boardstudio_model::model::Contour;
use boardstudio_model::model::{Part, PcbPreview, ProjectDoc, Transform, Vec2};
use boardstudio_web_host::renderer_host::{CaseSceneBase, PendingBoardMeshes};
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::{Rc, Weak},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCasePreviewKey {
    pub scope: Scope,
    pub content_fingerprint: [u8; 32],
}

pub type CapturedCaseInputs = (ProjectDoc, Arc<boardstudio_model::model::SceneDelta>);

thread_local! {
    // Projection identity comes from the host's scope- and snapshot-checked cache.
    static PCB_FINGERPRINT: std::cell::RefCell<Option<(Weak<CapturedCaseInputs>, [u8; 32])>> =
        const { std::cell::RefCell::new(None) };
}

pub fn pcb_preview_fingerprint(snapshot: &AcceptedSnapshot, scope: &Scope) -> Option<[u8; 32]> {
    let captured = captured_case_inputs_cached(snapshot, scope).ok()?;
    PCB_FINGERPRINT.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((source, fingerprint)) = cache.as_ref()
            && source
                .upgrade()
                .is_some_and(|source| Rc::ptr_eq(&source, &captured))
        {
            return Some(*fingerprint);
        }
        let (document, scene) = captured.as_ref();
        let contours =
            capture_board_contours(document, scene, &scope.board_id, "accepted Case", false)
                .ok()?;
        let fingerprint = pcb_fingerprint_for_inputs(
            document,
            &scope.board_id,
            &contours,
            &preview_model_paths(document),
        )?;
        *cache = Some((Rc::downgrade(&captured), fingerprint));
        Some(fingerprint)
    })
}

/// The board and model inputs are already projected to the producer's frame.
/// Mounted modules also read mechanical support and placement configuration.
pub(crate) fn pcb_fingerprint_for_inputs(
    document: &ProjectDoc,
    board_id: &str,
    contours: &[Contour],
    model_paths: &BTreeMap<String, String>,
) -> Option<[u8; 32]> {
    let board = document.boards.iter().find(|board| board.id == board_id)?;
    let part_ids: BTreeSet<_> = board.part_ids.iter().collect();
    let parts: Vec<_> = document
        .parts
        .iter()
        .filter(|part| part_ids.contains(&part.id))
        .map(|part| {
            (
                part,
                boardstudio_core_kernel::matrix::layout::evaluated_part_pose(document, part),
            )
        })
        .collect();
    let definition_ids: BTreeSet<_> = parts.iter().map(|(part, _)| &part.definition_id).collect();
    let definitions: Vec<_> = document
        .definitions
        .iter()
        .filter(|definition| definition_ids.contains(&definition.id))
        .collect();
    let board_references: Vec<_> = document
        .board_references
        .iter()
        .filter(|reference| reference.board_id == board_id)
        .collect();
    let flipped = document.physical_instance_id.as_deref().is_some_and(|id| {
        document
            .hardware
            .as_ref()
            .is_some_and(|hardware| hardware.is_flipped(id))
    });
    let module_context = (!document.modules.is_empty()).then_some((
        &document.mechanical,
        document.mechanical_auto,
        &document.mirrored_pairs,
        &document.physical_instance_id,
        &document.hardware,
        &document.boards,
        &document.parts,
        &document.definitions,
        &document.matrices,
        &document.layouts,
    ));
    content_fingerprint(&(
        (
            &document.id,
            &document.name,
            &document.format,
            board,
            flipped,
            contours,
        ),
        (parts, definitions, &document.nets),
        (board_references, model_paths, &document.assets),
        (
            &document.modules,
            &document.module_definitions,
            &document.embedded_circuits,
            module_context,
        ),
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CasePreviewOwnerIdentity {
    pub scope: Scope,
    pub snapshot_token: SnapshotToken,
    pub projection_generation: u64,
    pub request_token: String,
    pub content_fingerprint: [u8; 32],
}

impl CasePreviewOwnerIdentity {
    pub fn capture(
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        projection_generation: u64,
        request_token: String,
        content_fingerprint: [u8; 32],
    ) -> Self {
        Self {
            scope: scope.clone(),
            snapshot_token: snapshot.token,
            projection_generation,
            request_token,
            content_fingerprint,
        }
    }
}

pub use crate::model_delivery::BoardPreviewRequest as CasePreviewRequest;
pub type CasePreviewOwnerLease = PreviewLease<CasePreviewOwnerIdentity>;

#[derive(Clone, Debug)]
pub struct NativePreviewCapture {
    pub content_fingerprint: [u8; 32],
    pub owner: CasePreviewOwnerIdentity,
    pub lease: Rc<CasePreviewOwnerLease>,
    pub inputs: Rc<CapturedCaseInputs>,
    pub contours: Vec<boardstudio_model::model::Contour>,
    pub path_assets: BTreeMap<String, String>,
    pub request: CasePreviewRequest,
}

#[derive(Clone, Debug)]
pub struct NativePreviewSnapshot {
    pub content_fingerprint: [u8; 32],
    pub owner: CasePreviewOwnerIdentity,
    pub lease: Rc<CasePreviewOwnerLease>,
    pub inputs: Rc<CapturedCaseInputs>,
    pub path_assets: BTreeMap<String, String>,
    pub pcb: Rc<CaseSceneBase>,
}

impl PartialEq for NativePreviewSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.owner == other.owner && Rc::ptr_eq(&self.lease, &other.lease)
    }
}

impl Eq for NativePreviewSnapshot {}

/// KiCad writes footprint placements to 1e-4 mm; anything closer is the same seat.
const MODEL_POSE_TOLERANCE_MM: f64 = 1e-3;

/// Map each preview model ID to the board Part it renders, against a resolved
/// `document`. Mirrored halves share `part.reference`, so several candidates are
/// disambiguated by the model's placement: `kicad.rs` writes `(x, -y)` of the
/// part's evaluated pose (`transforms`) or its stored pose, and the preview
/// reader negates Y back, so `PcbModel.pose.at` equals that pose in Part space.
/// Models matching no Part, or more than one, are left unmapped.
pub fn preview_model_part_ids(
    document: &ProjectDoc,
    transforms: &[Transform],
    board_id: &str,
    preview: &PcbPreview,
) -> BTreeMap<String, String> {
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return BTreeMap::new();
    };
    let on_board: BTreeSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    let mut by_reference: BTreeMap<&str, Vec<&Part>> = BTreeMap::new();
    for part in document
        .parts
        .iter()
        .filter(|part| on_board.contains(part.id.as_str()))
    {
        by_reference
            .entry(part.reference.as_str())
            .or_default()
            .push(part);
    }
    let evaluated: BTreeMap<&str, Vec2> = transforms
        .iter()
        .map(|transform| (transform.id.as_str(), transform.pose.at))
        .collect();
    let seated = |part: &Part, at: Vec2| {
        let near = |pose: Vec2| {
            (pose.x - at.x).abs() < MODEL_POSE_TOLERANCE_MM
                && (pose.y - at.y).abs() < MODEL_POSE_TOLERANCE_MM
        };
        near(part.pose.at)
            || evaluated
                .get(part.id.as_str())
                .is_some_and(|pose| near(*pose))
    };
    preview
        .models
        .iter()
        .filter_map(|model| {
            let part = match by_reference.get(model.reference.as_str())?.as_slice() {
                [only] => *only,
                halves => {
                    let mut hits = halves.iter().filter(|part| seated(part, model.pose.at));
                    let hit = hits.next()?;
                    if hits.next().is_some() {
                        return None;
                    }
                    *hit
                }
            };
            Some((model.id.clone(), part.id.clone()))
        })
        .collect()
}

/// Resolve a renderer pick to the unique Part on the preview's board. Case picks
/// carry the model reference; Layout renames delivered models to their mapped
/// Part ID (see [`preview_model_part_ids`]), so either form resolves here.
pub fn part_for_native_preview_reference(
    document: &ProjectDoc,
    transforms: &[Transform],
    board_id: &str,
    preview: &PcbPreview,
    pick: &str,
) -> Option<String> {
    let parts = preview_model_part_ids(document, transforms, board_id, preview);
    let mut matches = preview
        .models
        .iter()
        .filter_map(|model| {
            let part = parts.get(&model.id);
            (model.reference == pick || part.is_some_and(|part| part == pick)).then_some(part)
        })
        .peekable();
    matches.peek()?;
    let mut parts = matches.collect::<Option<BTreeSet<&String>>>()?.into_iter();
    let part = parts.next()?;
    parts.next().is_none().then(|| part.clone())
}

/// Validate the producer-owned source/renderer identity before resolving a
/// native-preview pick to an accepted board Part. `model_reference` is the
/// renderer pick ID; renderer-sequence freshness is checked by its scoped
/// signal owner and is a distinct identity domain from the producer lease.
pub fn native_preview_pick_part_id(
    preview: &NativePreviewSnapshot,
    scope: &Scope,
    model_reference: &str,
) -> Option<String> {
    let owner = &preview.owner;
    if !preview.lease.matches(owner)
        || !owner.scope.same_location(scope)
        || preview.inputs.0.id != scope.document_id
    {
        return None;
    }
    part_for_native_preview_reference(
        &preview.inputs.0,
        &preview.inputs.1.transforms,
        &owner.scope.board_id,
        preview.pcb.preview(),
        model_reference,
    )
}

impl_preview_snapshot!(NativePreviewSnapshot, CasePreviewOwnerIdentity);

pub type NativePreviewState = PreviewSlot<CasePreviewOwnerIdentity, NativePreviewSnapshot>;

/// Capture the physical document and contours used by the native preview from
/// the accepted source projection before mechanical Case preparation/CAD.
pub fn capture_native_preview(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    projection_generation: u64,

    request_token: String,
) -> Result<NativePreviewCapture, String> {
    if request_token.is_empty() {
        return Err("Case preview request token must not be empty".into());
    }
    let captured = captured_case_inputs_cached(snapshot, scope)
        .map_err(|error| format!("Could not capture accepted physical Case inputs: {error:?}"))?;
    let (document, scene) = captured.as_ref();
    if document.revision != snapshot.document.revision {
        return Err("Physical Case projection changed the accepted revision".into());
    }
    if document.physical_instance_id.as_deref() != scope.instance_id.as_deref() {
        return Err("Physical Case projection selected another instance".into());
    }
    let contours =
        capture_board_contours(document, scene, &scope.board_id, "accepted Case", false)?;
    let path_assets = preview_model_paths(document);
    let content_fingerprint = pcb_preview_fingerprint(snapshot, scope)
        .ok_or("Could not fingerprint the accepted Case board preview")?;
    let owner = CasePreviewOwnerIdentity::capture(
        snapshot,
        scope,
        projection_generation,
        request_token.clone(),
        content_fingerprint,
    );
    // `captured_case_document` already projects `mirrored_pairs` via `resolved_document`.
    // Re-running `resolved_document` here would duplicate every mirrored part ID.
    let request = capture_board_preview_request(
        document,
        &scope.board_id,
        &contours,
        &path_assets,
        request_token,
        "accepted Case document",
    )?;

    let lease = CasePreviewOwnerLease::new(owner.clone());
    Ok(NativePreviewCapture {
        content_fingerprint,
        owner,
        lease,
        inputs: captured,
        contours,
        path_assets,
        request,
    })
}

pub fn accept_native_preview(
    capture: NativePreviewCapture,
    preview: PcbPreview,
) -> Result<NativePreviewSnapshot, String> {
    accept_native_preview_with_meshes(capture, preview, None)
}

pub(crate) fn accept_native_preview_with_meshes(
    capture: NativePreviewCapture,
    preview: PcbPreview,
    meshes: Option<PendingBoardMeshes>,
) -> Result<NativePreviewSnapshot, String> {
    if preview.revision != capture.inputs.0.revision {
        return Err("Core returned a Case board preview for another revision".into());
    }
    let board_reference = capture.request.board_reference();
    if let CasePreviewRequest::Authored(request) = &capture.request
        && (request.expected_revision != capture.inputs.0.revision
            || request.snapshot_token != capture.owner.request_token)
    {
        return Err("Case preview request identity does not match its accepted source".into());
    }
    let contours = if board_reference.is_some() {
        preview.contours.clone()
    } else {
        capture.contours
    };
    let pcb = CaseSceneBase::new(preview, contours, board_reference);
    #[cfg(target_arch = "wasm32")]
    let pcb = pcb.with_board_meshes(meshes);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = meshes;
    Ok(NativePreviewSnapshot {
        content_fingerprint: capture.content_fingerprint,
        owner: capture.owner,
        lease: capture.lease,
        inputs: capture.inputs,
        path_assets: capture.path_assets,
        pcb: Rc::new(pcb),
    })
}

/// Build the existing export-relative path table for preview model resolution.
/// Layout and Case share this metadata rule; their accepted source projections
/// and freshness owners remain separate.
pub fn preview_model_paths(document: &ProjectDoc) -> BTreeMap<String, String> {
    let mut path_assets: BTreeMap<String, String> = document
        .assets
        .iter()
        .filter_map(|asset| {
            let ext = model_extension(&asset.name)?;
            (!asset.id.is_empty() && !asset.sha256.is_empty())
                .then(|| (asset.id.clone(), format!("models/{}.{ext}", asset.sha256)))
        })
        .collect();
    for (asset_id, path) in crate::bundled_models::preview_model_paths() {
        if !document.assets.iter().any(|asset| asset.id == asset_id) {
            path_assets.insert(asset_id.to_owned(), path.to_owned());
        }
    }
    path_assets
}

#[cfg(test)]
mod native_preview_pick_tests {
    use super::*;
    use boardstudio_application::SessionEpoch;
    use boardstudio_model::model::{Board, Part, PcbModel, Pose2, Side, Vec2, Vec3};

    pub(super) fn source() -> (ProjectDoc, PcbPreview) {
        let mut document = ProjectDoc::empty("doc", "Sofle");
        document.revision = 12;
        document.parts.push(Part {
            anchor: None,
            keycap: None,
            outline: None,
            id: "left/U1".into(),
            definition_id: "controller".into(),
            reference: "left-U1".into(),
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            locked: None,
            properties: None,
            generator_parameters: None,
        });
        document.boards.push(Board {
            id: "left".into(),
            name: "Left PCB".into(),
            outline_ids: vec![],
            part_ids: vec!["left/U1".into()],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        let preview = PcbPreview {
            revision: 12,
            thickness: 1.6,
            contours: vec![],
            surfaces: vec![],
            holes: vec![],
            models: vec![PcbModel {
                id: "left-U1:0".into(),
                reference: "left-U1".into(),
                path: "models/mcu.step".into(),
                pose: document.parts[0].pose,
                side: Side::Front,
                offset: Vec3::default(),
                rotation: Vec3::default(),
                scale: Vec3 {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            }],
            diagnostics: vec![],
        };
        (document, preview)
    }

    #[test]
    fn picked_renderer_reference_resolves_to_board_part_and_not_asset_or_mesh_id() {
        let (document, preview) = source();
        assert_eq!(
            part_for_native_preview_reference(&document, &[], "left", &preview, "left-U1"),
            Some("left/U1".into())
        );
        assert!(
            part_for_native_preview_reference(&document, &[], "left", &preview, "left-U1:0")
                .is_none(),
            "renderer picks carry references, not model IDs or asset IDs"
        );
        let mut repeated_model_reference = preview.clone();
        repeated_model_reference.models.push(PcbModel {
            id: "left-U1:1".into(),
            ..repeated_model_reference.models[0].clone()
        });
        assert_eq!(
            part_for_native_preview_reference(
                &document,
                &[],
                "left",
                &repeated_model_reference,
                "left-U1"
            ),
            Some("left/U1".into()),
            "a component may have multiple rendered models for one reference"
        );
        let mut duplicate_reference = document.clone();
        duplicate_reference.parts.push(Part {
            anchor: None,
            id: "left/other".into(),
            ..duplicate_reference.parts[0].clone()
        });
        duplicate_reference.boards[0]
            .part_ids
            .push("left/other".into());
        assert!(
            part_for_native_preview_reference(
                &duplicate_reference,
                &[],
                "left",
                &preview,
                "left-U1"
            )
            .is_none(),
            "ambiguous board references must not select an arbitrary Part"
        );
    }

    #[test]
    fn mirrored_halves_sharing_a_reference_resolve_by_model_placement() {
        let (mut document, mut preview) = source();
        let mut mirrored = document.parts[0].clone();
        mirrored.id = "mirror/left/U1".into();
        mirrored.pose.at = Vec2 { x: -40.0, y: 5.0 };
        document.parts.push(mirrored);
        document.boards[0].part_ids.push("mirror/left/U1".into());
        // Matrix-evaluated seat of the mirrored half differs from its stored pose.
        let transforms = [Transform {
            id: "mirror/left/U1".into(),
            pose: Pose2 {
                at: Vec2 { x: -42.0, y: 6.0 },
                rotation: 0.0,
            },
        }];
        let mut second = preview.models[0].clone();
        second.id = "left-U1:1".into();
        second.pose.at = Vec2 { x: -42.0, y: 6.0 };
        preview.models.push(second);
        assert_eq!(
            preview_model_part_ids(&document, &transforms, "left", &preview),
            BTreeMap::from([
                ("left-U1:0".to_owned(), "left/U1".to_owned()),
                ("left-U1:1".to_owned(), "mirror/left/U1".to_owned()),
            ])
        );
        assert_eq!(
            part_for_native_preview_reference(
                &document,
                &transforms,
                "left",
                &preview,
                "mirror/left/U1"
            ),
            Some("mirror/left/U1".into()),
            "a renamed mirrored-half model picks its own half"
        );
        assert!(
            part_for_native_preview_reference(&document, &transforms, "left", &preview, "left-U1")
                .is_none(),
            "a bare shared reference never picks either half"
        );
    }

    #[test]
    fn exported_mirrored_halves_off_the_x_axis_map_to_their_own_parts() {
        use boardstudio_model::model::{
            Contour, ExportTarget, PartDefinition, PartKind, PartModel, PrepareExportRequest,
        };
        let (mut document, _) = source();
        document.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            id: "controller".into(),
            name: "Controller".into(),
            kind: PartKind::Custom,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: BTreeMap::new(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![
                Vec2 { x: -1.0, y: -1.0 },
                Vec2 { x: 1.0, y: -1.0 },
                Vec2 { x: 1.0, y: 1.0 },
                Vec2 { x: -1.0, y: 1.0 },
            ],
            pads: vec![],
            models: Some(vec![PartModel {
                asset_id: "mcu".into(),
                offset: Vec3::default(),
                rotation: Vec3::default(),
                scale: Vec3 {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            }]),
            generator: None,
        });
        document.parts[0].pose.at = Vec2 { x: 10.0, y: 5.0 };
        let mut mirrored = document.parts[0].clone();
        mirrored.id = "mirror/left/U1".into();
        mirrored.pose.at = Vec2 { x: -40.0, y: 7.5 };
        document.parts.push(mirrored);
        document.boards[0].part_ids.push("mirror/left/U1".into());
        let square = |size: f64| Contour {
            points: vec![
                Vec2 { x: -size, y: -size },
                Vec2 { x: size, y: -size },
                Vec2 { x: size, y: size },
                Vec2 { x: -size, y: size },
            ],
            hole: false,
        };
        let preview = boardstudio_core_artifact::artifact::preview_pcb(PrepareExportRequest {
            snapshot_token: "mirrored-export".into(),
            expected_revision: document.revision,
            document: document.clone(),
            target: ExportTarget::Board {
                board_id: "left".into(),
            },
            contours: vec![square(60.0)],
            model_paths: BTreeMap::from([("mcu".into(), "models/mcu.step".into())]),
        })
        .unwrap();
        assert_eq!(preview.models.len(), 2, "{:?}", preview.models);
        let mapped = preview_model_part_ids(&document, &[], "left", &preview);
        let parts: BTreeSet<&str> = mapped.values().map(String::as_str).collect();
        assert_eq!(mapped.len(), 2, "{mapped:?} for {:?}", preview.models);
        assert_eq!(parts, BTreeSet::from(["left/U1", "mirror/left/U1"]));
        for model in &preview.models {
            let part = document
                .parts
                .iter()
                .find(|part| Some(&part.id) == mapped.get(&model.id))
                .unwrap();
            assert!((model.pose.at.y - part.pose.at.y).abs() < MODEL_POSE_TOLERANCE_MM);
        }
    }

    #[test]
    fn back_side_source_and_socket_models_share_their_part_via_evaluated_matrix_pose() {
        use boardstudio_model::model::{
            Contour, ExportTarget, McuPinPreset, PartDefinition, PartKind, PartModel,
            PrepareExportRequest, encode_mcu_spec, encode_pcb_spec, is_parametric_socket_path,
        };
        let (mut document, _) = source();
        document.definitions.push(PartDefinition {
            hardware_profile: None,
            input_profile: None,
            mechanical_profile: None,
            port_interfaces: vec![],
            mounting_tabs: vec![],
            top_interfaces: vec![],
            id: "controller".into(),
            name: "Controller".into(),
            kind: PartKind::Custom,
            keycap: None,
            envelope_source: None,
            kicad_source: None,
            terminals: BTreeMap::new(),
            matrix_terminals: None,
            envelope_notice: None,
            courtyard: vec![
                Vec2 { x: -1.0, y: -1.0 },
                Vec2 { x: 1.0, y: -1.0 },
                Vec2 { x: 1.0, y: 1.0 },
                Vec2 { x: -1.0, y: 1.0 },
            ],
            pads: vec![],
            models: Some(vec![PartModel {
                asset_id: "mcu".into(),
                offset: Vec3::default(),
                rotation: Vec3::default(),
                scale: Vec3 {
                    x: 1.0,
                    y: 1.0,
                    z: 1.0,
                },
            }]),
            generator: None,
        });
        // Seat the part, export, then stale the stored pose: the
        // matrix-evaluated transform must still seat all rows.
        let seated = Vec2 { x: 20.0, y: 10.0 };
        document.parts[0].pose.at = seated;
        document.parts[0].side = Side::Back;
        let transforms = [Transform {
            id: "left/U1".into(),
            pose: Pose2 {
                at: seated,
                rotation: 0.0,
            },
        }];
        let square = |size: f64| Contour {
            points: vec![
                Vec2 { x: -size, y: -size },
                Vec2 { x: size, y: -size },
                Vec2 { x: size, y: size },
                Vec2 { x: -size, y: size },
            ],
            hole: false,
        };
        let mut preview = boardstudio_core_artifact::artifact::preview_pcb(PrepareExportRequest {
            snapshot_token: "back-side-export".into(),
            expected_revision: document.revision,
            document: document.clone(),
            target: ExportTarget::Board {
                board_id: "left".into(),
            },
            contours: vec![square(60.0)],
            model_paths: BTreeMap::from([("mcu".into(), "models/mcu.step".into())]),
        })
        .unwrap();
        assert_eq!(preview.models.len(), 1, "{:?}", preview.models);
        // Real export seats the source at the stored back-face pose; stale
        // the stored pose now so only the matrix transform seats the rows,
        // then attach the parametric contact rows sharing the same seat.
        document.parts[0].pose.at = Vec2 { x: 0.0, y: 0.0 };
        let contacts = vec![Vec2 { x: -7.62, y: 12.7 }, Vec2 { x: -7.62, y: 10.16 }];
        let pcb_spec = encode_pcb_spec(
            &[(
                [Vec2 { x: -8.89, y: 8.89 }, Vec2 { x: -6.35, y: 13.97 }],
                0.0,
                1.8,
            )],
            &contacts,
            (-2.6, 1.0),
        );
        let mcu_spec =
            encode_mcu_spec(McuPinPreset::MachinedRoundPin, (0.0, 5.0), &[], &contacts).unwrap();
        for (id, path) in [
            (
                "left-U1:1",
                format!("${{KIPRJMOD}}/models/parametric/{pcb_spec}.stl"),
            ),
            ("left-U1:2", format!("models/parametric/{mcu_spec}.stl")),
        ] {
            let mut contact = preview.models[0].clone();
            contact.id = id.into();
            contact.path = path;
            preview.models.push(contact);
        }
        let mapped = preview_model_part_ids(&document, &transforms, "left", &preview);
        assert_eq!(
            mapped,
            BTreeMap::from([
                (preview.models[0].id.clone(), "left/U1".to_owned()),
                ("left-U1:1".to_owned(), "left/U1".to_owned()),
                ("left-U1:2".to_owned(), "left/U1".to_owned()),
            ]),
            "source and contact rows on the back face share their part via the matrix pose"
        );
        assert!(
            !is_parametric_socket_path(&preview.models[0].path),
            "rendered source MCU model is not a contact row"
        );
        assert!(is_parametric_socket_path(&preview.models[1].path));
        assert!(is_parametric_socket_path(&preview.models[2].path));
        assert!(
            preview.models.iter().all(|model| model.side == Side::Back),
            "all rows stay on the back face: {:?}",
            preview
                .models
                .iter()
                .map(|model| &model.side)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn native_preview_picks_and_publication_require_the_current_source_owner() {
        let (document, board_preview) = source();
        let scope = Scope {
            session_epoch: SessionEpoch(2),
            scope_epoch: 0,
            document_id: document.id.clone(),
            board_id: "left".into(),
            instance_id: Some("left-half".into()),
        };
        let owner = CasePreviewOwnerIdentity {
            scope: scope.clone(),
            snapshot_token: SnapshotToken(43),
            projection_generation: 5,
            request_token: "request-9".into(),
            content_fingerprint: [0; 32],
        };
        let lease = CasePreviewOwnerLease::new(owner.clone());
        let empty_scene: std::sync::Arc<boardstudio_model::model::SceneDelta> = std::sync::Arc::new(
            serde_json::from_value(serde_json::json!({
                "revision": 0, "transactionId": "fixture", "changedIds": [],
                "transforms": [], "matrixScenes": [], "contours": [], "boardContours": [],
                "boardReadiness": [], "findings": [],
                "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
            }))
            .unwrap(),
        );
        let preview = NativePreviewSnapshot {
            content_fingerprint: [0; 32],
            owner,
            lease,
            inputs: Rc::new((document, empty_scene)),
            path_assets: BTreeMap::new(),
            pcb: Rc::new(CaseSceneBase::new(board_preview, vec![], None)),
        };

        assert_eq!(
            native_preview_pick_part_id(&preview, &scope, "left-U1"),
            Some("left/U1".into())
        );
        let mut stale_scope = scope.clone();
        stale_scope.instance_id = Some("right-half".into());
        for (scope, reference) in [(&stale_scope, "left-U1"), (&scope, "another-model")] {
            assert!(native_preview_pick_part_id(&preview, scope, reference).is_none());
        }

        let state = NativePreviewState::default();
        state.set_generation(preview.owner.projection_generation);
        state.begin(preview.lease.clone());
        state.begin(CasePreviewOwnerLease::new(preview.owner.clone()));
        assert!(state.publish(preview.clone(), 5, "cancelled").is_err());
        assert!(!preview.lease.is_active());
        state.fail(&preview.lease, "late error".into());
        assert!(state.published().is_none() && state.current_error(|_| true).is_none());
        assert!(state.owns(&preview.owner));
    }
}

#[cfg(test)]
mod capture_error_tests {
    use super::*;
    use boardstudio_model::model::BoardReference;

    #[test]
    fn missing_board_source_only_reports_to_the_captured_owner() {
        let (mut document, _) = super::native_preview_pick_tests::source();
        document.parts.clear();
        document.boards[0].part_ids.clear();
        document.board_references.push(BoardReference {
            id: "reference".into(),
            board_id: document.boards[0].id.clone(),
            asset_id: "missing-asset".into(),
            enabled: true,
            pose: boardstudio_model::model::Pose2 {
                at: Default::default(),
                rotation: 0.0,
            },
            elevation: 0.0,
            model_assets: Default::default(),
        });
        let board_id = document.boards[0].id.clone();
        let document_id = document.id.clone();
        let session_epoch = boardstudio_application::SessionEpoch(1);
        let empty_scene: Arc<boardstudio_model::model::SceneDelta> = Arc::new(
            serde_json::from_value(serde_json::json!({
                "revision": document.revision,
                "transactionId": "fixture",
                "changedIds": [],
                "transforms": [],
                "matrixScenes": [],
                "contours": [],
                "boardContours": [],
                "boardReadiness": [],
                "findings": [],
                "readiness": {"layout": true, "outline": false, "pcb": false, "case": false}
            }))
            .unwrap(),
        );
        let snapshot = AcceptedSnapshot {
            token: SnapshotToken(1),
            session_epoch,
            document: Arc::new(document),
            scene: empty_scene,
        };
        let scope = Scope {
            session_epoch,
            scope_epoch: 0,
            document_id,
            board_id,
            instance_id: None,
        };
        let error = capture_native_preview(&snapshot, &scope, 1, "capture".into())
            .err()
            .unwrap();
        assert!(
            error.contains("Imported board asset is unavailable"),
            "{error}"
        );
        let owner =
            CasePreviewOwnerIdentity::capture(&snapshot, &scope, 1, "capture".into(), [0; 32]);
        let state = NativePreviewState::default();
        state.fail_before_begin(owner, error.clone());
        assert_eq!(
            state.current_error(|owner| owner.scope == scope),
            Some(error)
        );
        assert!(state.pending().is_none() && state.published().is_none());
        assert_eq!(
            state.current_error(|owner| owner.scope.board_id == "another-board"),
            None
        );
    }
}
