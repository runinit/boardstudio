//! Ephemeral `PreviewParametric` worker handler and single-entry cached document state.

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use super::{MechanicalRequest, WorkerCache, preview_case_bodies_packet};
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use boardstudio_core_mechanical_compilers::mechanical::preview::{
    MechanicalPreviewPatch, PreviewCompileOptions, resolve_preview_bodies_with_outline,
};
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use boardstudio_core_mechanical_compilers::mechanical::{MechanicalTarget, types::resolve_target};
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use boardstudio_model::model::{BoardContours, CaseOutlineProjection, ProjectDoc};
use boardstudio_model::model::{MechanicalBattery, MechanicalStackLayer, Pose3};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Typed error returned by `MechanicalWorkerFrame::PreviewParametric`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ParametricPreviewError {
    /// Worker has no matching cached `(session_epoch, base_revision)` document.
    Cold(String),
    /// `resolve_preview_bodies_with_outline` rejected the patch or target.
    Compile(String),
    /// Tier 1 `mesh_body` rejected at least one body; the entire frame is withheld.
    Mesh(String),
}

impl fmt::Display for ParametricPreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cold(reason) => write!(f, "cold: {reason}"),
            Self::Compile(reason) => write!(f, "compile: {reason}"),
            Self::Mesh(reason) => write!(f, "mesh: {reason}"),
        }
    }
}

impl std::error::Error for ParametricPreviewError {}

/// Small JSON header returned alongside the transferable BSPV packet for
/// `MechanicalWorkerFrame::PreviewParametric`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParametricPreviewReply {
    pub base_revision: u64,
    pub battery: Option<MechanicalBattery>,
    pub battery_pose: Option<Pose3>,
    pub stack: Vec<MechanicalStackLayer>,
    pub blocked: bool,
    pub summary_diagnostic: Option<String>,
}

/// Bounded 1-entry cache of the latest accepted mechanical inputs in the worker.
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub(super) struct CachedMechanicalDoc {
    pub(super) session_epoch: u64,
    pub(super) document_id: String,
    pub(super) revision: u64,
    pub(super) document: ProjectDoc,
    pub(super) board_contours: Vec<BoardContours>,
    pub(super) outline: Option<CaseOutlineProjection>,
    pub(super) outline_board_id: Option<String>,
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub(super) fn cache_mechanical_doc(
    cache: &mut WorkerCache,
    request: MechanicalRequest<'_>,
    outline: Option<CaseOutlineProjection>,
    outline_board_id: Option<String>,
) {
    let session_epoch = request.session_epoch;
    let revision = request.document.revision;
    let document = request.document.into_owned();
    let document_id = document.id.clone();
    let board_contours = request.board_contours.into_owned();
    cache.doc = Some(CachedMechanicalDoc {
        session_epoch,
        document_id,
        revision,
        document,
        board_contours,
        outline,
        outline_board_id,
    });
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
pub(super) fn resolve_preview_parametric(
    cached: Option<&CachedMechanicalDoc>,
    session_epoch: u64,
    base_revision: u64,
    target: MechanicalTarget,
    patch: MechanicalPreviewPatch,
    send_preview: impl FnOnce(Vec<u8>) -> Result<(), String>,
) -> Result<(Vec<u8>, bool), ParametricPreviewError> {
    let Some(cached) = cached else {
        return Err(ParametricPreviewError::Cold(
            "no cached mechanical document".into(),
        ));
    };
    if cached.session_epoch != session_epoch {
        return Err(ParametricPreviewError::Cold(format!(
            "session epoch mismatch (cached {}, requested {session_epoch})",
            cached.session_epoch
        )));
    }
    if cached.revision != base_revision {
        return Err(ParametricPreviewError::Cold(format!(
            "revision mismatch (cached {}, requested {base_revision})",
            cached.revision
        )));
    }

    let outline = match resolve_target(&cached.document, &target) {
        Ok((board_id, instance))
            if !instance.is_some_and(|inst| inst.flipped)
                && cached.outline_board_id.as_deref() == Some(board_id.as_str()) =>
        {
            cached.outline.as_ref()
        }
        _ => None,
    };

    let output = resolve_preview_bodies_with_outline(
        &cached.document,
        &cached.board_contours,
        &target,
        outline,
        &patch,
        &PreviewCompileOptions {
            xy_outline_simplify_mm: 0.05,
        },
    )
    .map_err(ParametricPreviewError::Compile)?;

    let preview = {
        let _span = crate::perf::PerfSpan::new("bs:worker_parametric_preview_mesh");
        preview_case_bodies_packet(&output.bodies).map_err(ParametricPreviewError::Mesh)?
    };
    let header = ParametricPreviewReply {
        base_revision: cached.revision,
        battery: output.battery,
        battery_pose: output.battery_pose,
        stack: output.stack,
        blocked: output.blocked,
        summary_diagnostic: output.summary_diagnostic,
    };
    let bytes = {
        let _span = crate::perf::PerfSpan::new("bs:worker_parametric_serialize_reply");
        serde_json::to_vec(&header)
            .map_err(|error| ParametricPreviewError::Compile(error.to_string()))?
    };
    send_preview(preview).map_err(ParametricPreviewError::Mesh)?;
    Ok((bytes, false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accepted_mechanical::{
        MechanicalRequest, MechanicalWorkerFrame, resolve_frame_with_cache,
    };
    use boardstudio_body_preview::PreviewMesh;
    use boardstudio_model::model::{
        Contour, EnclosureArchitecture, ExteriorProfileSpec, PlateMethod, TrayProfile, Vec2,
    };
    use std::borrow::Cow;

    fn board_contours() -> Vec<BoardContours> {
        let pts = |x, y| Vec2 { x, y };
        vec![BoardContours {
            board_id: "board".into(),
            contours: vec![Contour {
                points: vec![
                    pts(0.0, 0.0),
                    pts(120.0, 0.0),
                    pts(120.0, 60.0),
                    pts(0.0, 60.0),
                ],
                hole: false,
            }],
        }]
    }

    fn tray_document(id: &str, revision: u64) -> ProjectDoc {
        use boardstudio_core_mechanical::mechanical::edit::default_configuration;
        let mut document = ProjectDoc::empty(id, "Tray");
        document.revision = revision;
        document.boards.push(
            serde_json::from_value(serde_json::json!({
                "id": "board", "name": "Board", "outlineIds": ["outline"], "partIds": [],
                "netIds": [], "thickness": 1.6, "traces": [], "vias": []
            }))
            .unwrap(),
        );
        document.outline.push(
            serde_json::from_value(serde_json::json!({
                "kind": "polygon", "id": "outline", "operation": "add",
                "points": [{"x": 0.0, "y": 0.0}, {"x": 120.0, "y": 0.0}, {"x": 120.0, "y": 60.0}, {"x": 0.0, "y": 60.0}]
            }))
            .unwrap(),
        );
        let mut config = default_configuration(&document, "board").unwrap();
        config.method = PlateMethod::Cnc;
        config.architecture = EnclosureArchitecture::Tray {
            profile: TrayProfile::Recessed,
            rim_height_mm: Some(9.0),
        };
        config.exterior_profile = ExteriorProfileSpec {
            typing_angle_deg: 5.0,
            front_chin_height_mm: Some(12.0),
            ..Default::default()
        };
        document.mechanical = Some(config);
        document
    }

    fn board_target() -> MechanicalTarget {
        MechanicalTarget::Board {
            board_id: "board".into(),
        }
    }

    fn mechanical_frame(session_epoch: u64, document: &ProjectDoc) -> Vec<u8> {
        let contours = board_contours();
        serde_json::to_vec(&MechanicalWorkerFrame::Mechanical(MechanicalRequest {
            session_epoch,
            document: Cow::Borrowed(document),
            target: board_target(),
            board_contours: Cow::Borrowed(&contours),
            outline: None,
            physical_contours: None,
        }))
        .unwrap()
    }

    fn parametric_frame(
        session_epoch: u64,
        base_revision: u64,
        patch: MechanicalPreviewPatch,
    ) -> Vec<u8> {
        serde_json::to_vec(&MechanicalWorkerFrame::PreviewParametric {
            session_epoch,
            base_revision,
            target: board_target(),
            patch,
        })
        .unwrap()
    }

    fn decode_bspv(bytes: &[u8]) -> Result<Vec<(String, PreviewMesh)>, String> {
        let mut at = 0usize;
        let take = |at: &mut usize, n: usize| -> Result<&[u8], String> {
            let end = at
                .checked_add(n)
                .filter(|e| *e <= bytes.len())
                .ok_or("eof")?;
            let s = &bytes[*at..end];
            *at = end;
            Ok(s)
        };
        let u32_le = |at: &mut usize| -> Result<u32, String> {
            Ok(u32::from_le_bytes(
                take(at, 4)?.try_into().map_err(|_| "u32")?,
            ))
        };
        let str_le = |at: &mut usize| -> Result<String, String> {
            let n = u32_le(at)? as usize;
            let s = std::str::from_utf8(take(at, n)?)
                .map_err(|_| "utf8")?
                .to_owned();
            take(at, n.next_multiple_of(4) - n)?;
            Ok(s)
        };
        let f32s = |at: &mut usize| -> Result<Vec<f32>, String> {
            let n = u32_le(at)? as usize;
            Ok(take(at, n * 4)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect())
        };
        if take(&mut at, 4)? != b"BSPV" || u32_le(&mut at)? != 1 {
            return Err("bad header".into());
        }
        let mut out = Vec::new();
        for _ in 0..u32_le(&mut at)? {
            let (id, name) = (str_le(&mut at)?, str_le(&mut at)?);
            out.push((
                name,
                PreviewMesh {
                    id,
                    positions: f32s(&mut at)?,
                    normals: f32s(&mut at)?,
                    edge_starts: f32s(&mut at)?,
                    edge_ends: f32s(&mut at)?,
                },
            ));
        }
        assert_eq!(at, bytes.len());
        Ok(out)
    }

    #[test]
    fn cold_epoch_mismatch_and_revision_mismatch_return_typed_cold_error() {
        let mut cache = WorkerCache::empty();
        let doc = tray_document("doc-a", 7);
        let mut sent = false;
        let check_cold =
            |cached: Option<&CachedMechanicalDoc>, epoch, rev, needle: &str, sent: &mut bool| {
                let err = resolve_preview_parametric(
                    cached,
                    epoch,
                    rev,
                    board_target(),
                    MechanicalPreviewPatch::WallThickness(2.5),
                    |_| {
                        *sent = true;
                        Ok(())
                    },
                )
                .unwrap_err();
                assert!(
                    matches!(err, ParametricPreviewError::Cold(_))
                        && err.to_string().contains(needle)
                );
                assert!(!*sent);
            };
        check_cold(None, 1, 1, "cold:", &mut sent);
        resolve_frame_with_cache(&mut cache, &mechanical_frame(10, &doc), |_| Ok(())).unwrap();
        check_cold(
            cache.doc.as_ref(),
            11,
            7,
            "session epoch mismatch",
            &mut sent,
        );
        check_cold(cache.doc.as_ref(), 10, 8, "revision mismatch", &mut sent);
    }

    #[test]
    fn cache_hit_and_bspv_packet_round_trip_with_single_entry_replacement() {
        let mut cache = WorkerCache::empty();
        let doc_v1 = tray_document("doc-a", 1);
        resolve_frame_with_cache(&mut cache, &mechanical_frame(1, &doc_v1), |_| Ok(())).unwrap();

        let mut packets = Vec::new();
        let (reply_bytes, reset) = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(1, 1, MechanicalPreviewPatch::WallThickness(3.5)),
            |packet| {
                packets.push(packet);
                Ok(())
            },
        )
        .unwrap();
        assert!(!reset);
        assert_eq!(packets.len(), 1);
        let reply: ParametricPreviewReply = serde_json::from_slice(&reply_bytes).unwrap();
        assert_eq!(reply.base_revision, 1);
        assert!(!reply.blocked);
        assert!(!reply.stack.is_empty());

        let meshes = decode_bspv(&packets[0]).expect("valid BSPV packet");
        assert!(!meshes.is_empty());
        assert!(
            meshes
                .iter()
                .any(|(_, m)| m.id == "bottom" && !m.positions.is_empty())
        );
        assert!(
            meshes
                .iter()
                .any(|(_, m)| m.id == "plate" && !m.positions.is_empty())
        );

        // Replacing with a new revision on the same epoch updates the 1-entry cache.
        let doc_v2 = tray_document("doc-a", 2);
        resolve_frame_with_cache(&mut cache, &mechanical_frame(1, &doc_v2), |_| Ok(())).unwrap();
        let stale_rev = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(1, 1, MechanicalPreviewPatch::TypingAngleDeg(7.0)),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(stale_rev.starts_with("cold:"));

        let mut v2_packet = None;
        let (v2_bytes, _) = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(1, 2, MechanicalPreviewPatch::TypingAngleDeg(7.0)),
            |packet| {
                v2_packet = Some(packet);
                Ok(())
            },
        )
        .unwrap();
        let v2_reply: ParametricPreviewReply = serde_json::from_slice(&v2_bytes).unwrap();
        assert_eq!(v2_reply.base_revision, 2);
        assert!(!decode_bspv(&v2_packet.unwrap()).unwrap().is_empty());

        // Switching session_epoch evicts the previous project's cached doc.
        let doc_other = tray_document("doc-b", 1);
        let (_, reset) =
            resolve_frame_with_cache(&mut cache, &mechanical_frame(2, &doc_other), |_| Ok(()))
                .unwrap();
        assert!(reset);
        let old_epoch_err = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(1, 2, MechanicalPreviewPatch::WallThickness(2.5)),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(old_epoch_err.starts_with("cold:"));
    }

    #[test]
    fn compile_or_mesh_error_withholds_the_whole_parametric_frame() {
        let mut cache = WorkerCache::empty();
        let doc = tray_document("doc-a", 4);
        resolve_frame_with_cache(&mut cache, &mechanical_frame(1, &doc), |_| Ok(())).unwrap();

        let mut sent = false;
        let err = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(1, 4, MechanicalPreviewPatch::WallThickness(0.0)),
            |_| {
                sent = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.starts_with("compile:"));
        assert!(!sent);

        // Bottom chamfer on a wedged tray succeeds and emits a live preview packet.
        let mut chamfer_packet = None;
        let (chamfer_bytes, _) = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(1, 4, MechanicalPreviewPatch::BottomChamferMm(0.5)),
            |packet| {
                chamfer_packet = Some(packet);
                Ok(())
            },
        )
        .unwrap();
        let chamfer_reply: ParametricPreviewReply = serde_json::from_slice(&chamfer_bytes).unwrap();
        assert_eq!(chamfer_reply.base_revision, 4);
        assert!(!chamfer_reply.blocked);
        let chamfer_meshes =
            decode_bspv(&chamfer_packet.expect("chamfer preview packet")).expect("valid BSPV");
        assert!(chamfer_meshes.iter().any(|(_, m)| m.id == "bottom"
            && !m.positions.is_empty()
            && !m.edge_starts.is_empty()));
        assert!(
            chamfer_meshes
                .iter()
                .any(|(_, m)| m.id == "plate" && !m.positions.is_empty())
        );

        // When mesh_body genuinely rejects a body (coordinates outside the ±2048 mm grid),
        // the entire PreviewParametric frame is withheld and send_preview is not called.
        let mut out_of_grid_doc = tray_document("doc-oob", 5);
        out_of_grid_doc.outline[0] = serde_json::from_value(serde_json::json!({
            "kind": "polygon", "id": "outline", "operation": "add",
            "points": [{"x": 2500.0, "y": 0.0}, {"x": 2620.0, "y": 0.0}, {"x": 2620.0, "y": 60.0}, {"x": 2500.0, "y": 60.0}]
        }))
        .unwrap();
        let pts = |x, y| Vec2 { x, y };
        let oob_contours = vec![BoardContours {
            board_id: "board".into(),
            contours: vec![Contour {
                points: vec![
                    pts(2500.0, 0.0),
                    pts(2620.0, 0.0),
                    pts(2620.0, 60.0),
                    pts(2500.0, 60.0),
                ],
                hole: false,
            }],
        }];
        let oob_frame = serde_json::to_vec(&MechanicalWorkerFrame::Mechanical(MechanicalRequest {
            session_epoch: 9,
            document: Cow::Borrowed(&out_of_grid_doc),
            target: board_target(),
            board_contours: Cow::Borrowed(&oob_contours),
            outline: None,
            physical_contours: None,
        }))
        .unwrap();
        resolve_frame_with_cache(&mut cache, &oob_frame, |_| Ok(())).unwrap();
        let mut mesh_sent = false;
        let mesh_err = resolve_frame_with_cache(
            &mut cache,
            &parametric_frame(9, 5, MechanicalPreviewPatch::WallThickness(2.5)),
            |_| {
                mesh_sent = true;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(mesh_err.starts_with("mesh:"), "{mesh_err}");
        assert!(!mesh_sent);

        // One failing body in preview_case_bodies_packet withholds the whole packet.
        let compiled = resolve_preview_bodies_with_outline(
            &doc,
            &board_contours(),
            &MechanicalTarget::Board {
                board_id: "board".into(),
            },
            None,
            &MechanicalPreviewPatch::WallThickness(2.5),
            &PreviewCompileOptions::default(),
        )
        .unwrap();
        let mut bad_body = compiled.bodies[0].clone();
        bad_body.body.ops.clear();
        assert!(preview_case_bodies_packet(&[compiled.bodies[0].clone(), bad_body]).is_err());
    }
}
