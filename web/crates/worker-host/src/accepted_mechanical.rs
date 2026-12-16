//! The accepted mechanical resolver shared by the page's explicit APIs and the worker.

use boardstudio_body_preview::{PreviewMesh, PreviewOptions, mesh_body};
use boardstudio_core_kernel::case::grouped_extrude_ops;
#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
use boardstudio_core_mechanical_compilers::mechanical::types::resolve_target;
use boardstudio_core_mechanical_compilers::mechanical::{
    ClosureProposalCache, MechanicalInputs, MechanicalTarget, effective_inputs,
    inputs::effective_document_with_contours, preview::MechanicalPreviewPatch,
    resolve_accepted_timed,
};
use boardstudio_core_mirrored_half::project_document;
use boardstudio_model::model::*;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Serialize, Deserialize)]
pub enum MechanicalWorkerFrame<'a> {
    Mechanical(MechanicalRequest<'a>),
    PreviewPcb(Cow<'a, PrepareExportRequest>),
    PreviewPcbWithBoard {
        request: Cow<'a, PrepareExportRequest>,
        key: String,
    },
    PreviewParametric {
        session_epoch: u64,
        base_revision: u64,
        target: MechanicalTarget,
        patch: MechanicalPreviewPatch,
    },
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
mod board_packet;
mod parametric;
mod preview_metadata;
pub mod preview_packet;
pub use parametric::{ParametricPreviewError, ParametricPreviewReply};
pub use preview_metadata::decode_preview_metadata;

#[derive(Serialize, Deserialize)]
pub struct MechanicalRequest<'a> {
    pub session_epoch: u64,
    pub document: Cow<'a, ProjectDoc>,
    pub target: MechanicalTarget,
    pub board_contours: Cow<'a, [BoardContours]>,
    // The accepted scene's pre-tab provenance is skipped by its public wire format.
    pub outline: Option<MechanicalOutline<'a>>,
    pub physical_contours: Option<Cow<'a, [Contour]>>,
}

#[derive(Serialize, Deserialize)]
pub enum MechanicalOutline<'a> {
    Unchanged,
    PcbFeatures {
        base: Option<Cow<'a, [Contour]>>,
        tabs: Cow<'a, [ResolvedMountingTab]>,
    },
    Failed(Cow<'a, str>),
}

impl<'a> From<&'a CaseOutlineProjection> for MechanicalOutline<'a> {
    fn from(outline: &'a CaseOutlineProjection) -> Self {
        match outline {
            CaseOutlineProjection::Unchanged => Self::Unchanged,
            CaseOutlineProjection::PcbFeatures(features) => Self::PcbFeatures {
                base: features.base_contours.as_deref().map(Cow::Borrowed),
                tabs: Cow::Borrowed(&features.mounting_tabs),
            },
            CaseOutlineProjection::Failed(reason) => Self::Failed(Cow::Borrowed(reason)),
        }
    }
}

impl MechanicalOutline<'_> {
    fn into_projection(self) -> CaseOutlineProjection {
        match self {
            Self::Unchanged => CaseOutlineProjection::Unchanged,
            Self::PcbFeatures { base, tabs } => {
                CaseOutlineProjection::PcbFeatures(std::sync::Arc::new(CasePcbFeatures {
                    base_contours: base.map(Cow::into_owned),
                    mounting_tabs: tabs.into_owned(),
                }))
            }
            Self::Failed(reason) => CaseOutlineProjection::Failed(reason.as_ref().into()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MechanicalTimings {
    pub parse_request_ms: f64,
    pub effective_document_ms: f64,
    pub resolve_accepted_ms: f64,
    pub stage_placement_ms: f64,
    pub stage_compile_ms: f64,
    pub stage_joints_ports_ms: f64,
    pub stage_finalize_ms: f64,
    /// `stage_finalize_ms` sub-stages, in execution order.
    pub finalize_case_preparation_ms: f64,
    pub finalize_gasket_motion_ms: f64,
    pub finalize_manufacturing_checks_ms: f64,
    pub finalize_module_findings_ms: f64,
    pub finalize_mechanical_checks_ms: f64,
    pub finalize_descriptors_and_requirements_ms: f64,
    pub finalize_plate_ms: f64,
    pub effective_inputs_ms: f64,
    pub counterpart_inputs_ms: f64,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct MechanicalResolution {
    pub assembly: MechanicalAssembly,
    pub inputs: Option<MechanicalInputs>,
    pub counterpart_inputs: Option<(String, MechanicalInputs)>,
    /// `case::prepare(&assembly.case)` from the resolver's own finalization
    /// pass, so CAD generation does not prepare the same case again on the page.
    #[serde(default)]
    pub prepared: Option<PreparedCaseAssemblyIR>,
    #[serde(default)]
    pub worker_timings: Option<MechanicalTimings>,
    /// Why the worker sent no Tier 1 preview for this case.
    #[serde(default)]
    pub preview_error: Option<String>,
}

impl MechanicalRequest<'_> {
    pub fn resolve_frame(
        mut self,
        proposals: &mut ClosureProposalCache,
    ) -> Result<MechanicalResolution, String> {
        let effective_doc_start = crate::perf::now();
        let (effective, _) = {
            let _span = crate::perf::PerfSpan::new("bs:worker_effective_document");
            effective_document_with_contours(&self.document, &self.target, &self.board_contours)?
        };
        let effective_document_ms = crate::perf::elapsed_ms(effective_doc_start);
        let outline = self.outline.take().map(MechanicalOutline::into_projection);
        let mut resolution = self.resolve(&effective, outline.as_ref(), proposals);
        if let Some(timings) = resolution.worker_timings.as_mut() {
            timings.effective_document_ms = effective_document_ms;
        }
        Ok(resolution)
    }

    #[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
    fn resolve_frame_for_cache(
        &mut self,
        proposals: &mut ClosureProposalCache,
    ) -> Result<
        (
            MechanicalResolution,
            Option<CaseOutlineProjection>,
            Option<String>,
        ),
        String,
    > {
        let effective_doc_start = crate::perf::now();
        let (effective, _) = {
            let _span = crate::perf::PerfSpan::new("bs:worker_effective_document");
            effective_document_with_contours(&self.document, &self.target, &self.board_contours)?
        };
        let effective_document_ms = crate::perf::elapsed_ms(effective_doc_start);
        let outline = self.outline.take().map(MechanicalOutline::into_projection);
        let outline_board_id = outline.as_ref().and_then(|_| {
            effective
                .mechanical
                .as_ref()
                .map(|m| m.board_id.clone())
                .or_else(|| {
                    resolve_target(&self.document, &self.target)
                        .ok()
                        .map(|(b, _)| b)
                })
        });
        let mut resolution = self.resolve_ref(&effective, outline.as_ref(), proposals);
        if let Some(timings) = resolution.worker_timings.as_mut() {
            timings.effective_document_ms = effective_document_ms;
        }
        Ok((resolution, outline, outline_board_id))
    }

    pub fn resolve(
        self,
        effective: &ProjectDoc,
        accepted_outline: Option<&CaseOutlineProjection>,
        proposals: &mut ClosureProposalCache,
    ) -> MechanicalResolution {
        self.resolve_ref(effective, accepted_outline, proposals)
    }

    fn resolve_ref(
        &self,
        effective: &ProjectDoc,
        accepted_outline: Option<&CaseOutlineProjection>,
        proposals: &mut ClosureProposalCache,
    ) -> MechanicalResolution {
        let contours = self.physical_contours.as_deref().unwrap_or_else(|| {
            effective
                .mechanical
                .as_ref()
                .and_then(|configuration| {
                    self.board_contours
                        .iter()
                        .find(|entry| entry.board_id == configuration.board_id)
                })
                .map_or(&[], |entry| entry.contours.as_slice())
        });
        // Finalization prepares `assembly.case` and nothing after it edits the
        // case IR, so this is exactly the CAD preparation for the assembly.
        let resolve_start = crate::perf::now();
        let (mut assembly, prepared, stage_timings) = {
            let _span = crate::perf::PerfSpan::new("bs:worker_resolve_accepted");
            resolve_accepted_timed(
                project_document(effective).geometry(),
                contours,
                accepted_outline,
                proposals,
                crate::perf::now,
            )
        };
        let resolve_accepted_ms = crate::perf::elapsed_ms(resolve_start);
        let inputs_start = crate::perf::now();
        let inputs = {
            let _span = crate::perf::PerfSpan::new("bs:worker_effective_inputs");
            effective_inputs(&self.document, &self.board_contours, &self.target).ok()
        };
        let effective_inputs_ms = crate::perf::elapsed_ms(inputs_start);
        if effective
            .hardware
            .as_ref()
            .is_some_and(|hardware| !hardware.pairs.is_empty())
            && let Some(inputs) = &inputs
        {
            // Keep the Case findings in the same order as the explicit host resolver.
            assembly.generation_blocked |= !inputs.case_findings_are_clear();
            assembly.diagnostics.extend(
                inputs
                    .findings
                    .iter()
                    .filter(|finding| finding.scope == Scope::Case)
                    .cloned(),
            );
        }
        let counterpart_start = crate::perf::now();
        let counterpart_inputs = {
            let _span = crate::perf::PerfSpan::new("bs:worker_counterpart_inputs");
            self.counterpart_inputs()
        };
        let counterpart_inputs_ms = crate::perf::elapsed_ms(counterpart_start);
        #[cfg(target_arch = "wasm32")]
        let worker_timings = Some(MechanicalTimings {
            parse_request_ms: 0.0,
            effective_document_ms: 0.0,
            resolve_accepted_ms,
            stage_placement_ms: stage_timings.outline_and_placement_ms,
            stage_compile_ms: stage_timings.compile_ms,
            stage_joints_ports_ms: stage_timings.joints_and_ports_ms,
            stage_finalize_ms: stage_timings.finalize_ms,
            finalize_case_preparation_ms: stage_timings.finalize_case_preparation_ms,
            finalize_gasket_motion_ms: stage_timings.finalize_gasket_motion_ms,
            finalize_manufacturing_checks_ms: stage_timings.finalize_manufacturing_checks_ms,
            finalize_module_findings_ms: stage_timings.finalize_module_findings_ms,
            finalize_mechanical_checks_ms: stage_timings.finalize_mechanical_checks_ms,
            finalize_descriptors_and_requirements_ms: stage_timings
                .finalize_descriptors_and_requirements_ms,
            finalize_plate_ms: stage_timings.finalize_plate_ms,
            effective_inputs_ms,
            counterpart_inputs_ms,
        });
        #[cfg(not(target_arch = "wasm32"))]
        let worker_timings = {
            let _ = (
                resolve_accepted_ms,
                stage_timings,
                effective_inputs_ms,
                counterpart_inputs_ms,
            );
            None
        };
        MechanicalResolution {
            assembly,
            inputs,
            counterpart_inputs,
            prepared,
            worker_timings,
            preview_error: None,
        }
    }

    fn counterpart_inputs(&self) -> Option<(String, MechanicalInputs)> {
        let MechanicalTarget::Instance { instance_id } = &self.target else {
            return None;
        };
        let peer = self
            .document
            .hardware
            .as_ref()?
            .pairs
            .iter()
            .find(|pair| pair.members.contains(instance_id))?
            .members
            .iter()
            .find(|member| *member != instance_id)?;
        effective_inputs(
            &self.document,
            &self.board_contours,
            &MechanicalTarget::Instance {
                instance_id: peer.clone(),
            },
        )
        .ok()
        .map(|inputs| (peer.clone(), inputs))
    }
}

/// Tier 1 render meshes for every body of a resolved case, as a
/// [`preview_packet`]; empty when the case has no bodies. One body the mesher
/// rejects fails the whole scene, so the page never shows a case missing a body.
pub fn preview_bodies_packet(assembly: &MechanicalAssembly) -> Result<Vec<u8>, String> {
    preview_case_bodies_packet(&assembly.case.bodies)
}

pub(crate) fn preview_case_bodies_packet(bodies: &[CaseIR]) -> Result<Vec<u8>, String> {
    if bodies.is_empty() {
        return Ok(Vec::new());
    }
    let meshes = bodies
        .iter()
        .map(mesh_case_body)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(preview_packet::encode(
        bodies.iter().map(|ir| ir.body.name.as_str()).zip(&meshes),
    ))
}

fn mesh_case_body(ir: &CaseIR) -> Result<PreviewMesh, String> {
    let options = PreviewOptions::default();
    let body = &ir.body;
    if body.ops.is_empty() && body.pcb_source.is_some() {
        // Imported-source stock carries no ops: preview a plain slab of its contours.
        let z = body.z.unwrap_or(0.0);
        let mut slab = body.clone();
        slab.ops =
            grouped_extrude_ops(&ir.contours, &body.id, "pcb-preview", z, z + body.thickness)?;
        return mesh_body(&slab, &options);
    }
    mesh_body(body, &options)
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
#[derive(Default)]
struct WorkerCache {
    proposals: Option<(u64, String, ClosureProposalCache)>,
    doc: Option<parametric::CachedMechanicalDoc>,
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
impl WorkerCache {
    const fn empty() -> Self {
        Self {
            proposals: None,
            doc: None,
        }
    }
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
fn parse_worker_frame(frame: &[u8]) -> Result<MechanicalWorkerFrame<'_>, String> {
    serde_json::from_slice(frame).map_err(|error| error.to_string())
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
fn resolve_frame_with_cache(
    cache: &mut WorkerCache,
    frame: &[u8],
    send_preview: impl FnOnce(Vec<u8>) -> Result<(), String>,
) -> Result<(Vec<u8>, bool), String> {
    let parse_start = crate::perf::now();
    let parsed = {
        let _span = crate::perf::PerfSpan::new("bs:worker_parse_request");
        parse_worker_frame(frame)?
    };
    let parse_request_ms = crate::perf::elapsed_ms(parse_start);
    match parsed {
        MechanicalWorkerFrame::Mechanical(mut request) => {
            let reset = cache.proposals.as_ref().is_some_and(|(epoch, id, _)| {
                *epoch != request.session_epoch || *id != request.document.id
            });
            if reset {
                cache.proposals = None;
            }
            if cache.doc.as_ref().is_some_and(|doc| {
                doc.session_epoch != request.session_epoch || doc.document_id != request.document.id
            }) {
                cache.doc = None;
            }
            let (_, _, proposals) = cache.proposals.get_or_insert_with(|| {
                (
                    request.session_epoch,
                    request.document.id.clone(),
                    ClosureProposalCache::default(),
                )
            });
            let (mut resolution, outline, outline_board_id) =
                request.resolve_frame_for_cache(proposals)?;
            parametric::cache_mechanical_doc(cache, request, outline, outline_board_id);
            if let Some(timings) = resolution.worker_timings.as_mut() {
                timings.parse_request_ms = parse_request_ms;
            } else {
                let _ = parse_request_ms;
            }
            // The Tier 1 meshes go first, in their own transferable buffer. An
            // empty buffer means this case has no preview.
            let preview = {
                let _span = crate::perf::PerfSpan::new("bs:worker_preview_mesh");
                preview_bodies_packet(&resolution.assembly)
            }
            .unwrap_or_else(|error| {
                resolution.preview_error = Some(error);
                Vec::new()
            });
            send_preview(preview)?;
            let bytes = {
                let _span = crate::perf::PerfSpan::new("bs:worker_serialize_reply");
                serde_json::to_vec(&resolution).map_err(|error| error.to_string())?
            };
            Ok((bytes, reset))
        }
        MechanicalWorkerFrame::PreviewPcbWithBoard { request, key } => {
            // Authored Case uses the captured contours. The parsed KiCad
            // contours can differ after export rounding and edge emission.
            let contours = request.contours.clone();
            let preview = preview_pcb(request.into_owned())?;
            send_preview(preview_metadata::encode_preview_metadata(&preview)?)?;
            let packet = board_packet::build(&preview, &contours, key)?;
            Ok((packet, false))
        }
        MechanicalWorkerFrame::PreviewPcb(request) => {
            let preview = preview_pcb(request.into_owned())?;
            let bytes = {
                let _span = crate::perf::PerfSpan::new("bs:worker_serialize_reply");
                serde_json::to_vec(&preview).map_err(|error| error.to_string())?
            };
            Ok((bytes, false))
        }
        MechanicalWorkerFrame::PreviewParametric {
            session_epoch,
            base_revision,
            target,
            patch,
        } => parametric::resolve_preview_parametric(
            cache.doc.as_ref(),
            session_epoch,
            base_revision,
            target,
            patch,
            send_preview,
        )
        .map_err(|error| error.to_string()),
    }
}

#[cfg(any(target_arch = "wasm32", test, feature = "test-support"))]
fn preview_pcb(request: PrepareExportRequest) -> Result<PcbPreview, String> {
    let _span = crate::perf::PerfSpan::new("bs:worker_preview_pcb");
    boardstudio_core_artifact::artifact::preview_pcb(request)
        .map_err(|error| error.format_with_diagnostics())
}

/// Exercise the browser worker's actual response order from native demo fixtures.
#[cfg(feature = "test-support")]
pub fn resolve_test_frame(
    frame: &[u8],
    send_preview: impl FnOnce(Vec<u8>) -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    resolve_frame_with_cache(&mut WorkerCache::empty(), frame, send_preview).map(|(reply, _)| reply)
}

#[cfg(target_arch = "wasm32")]
mod worker {
    use super::*;
    use std::cell::RefCell;
    use wasm_bindgen::prelude::*;

    thread_local! {
        static PROPOSALS: RefCell<WorkerCache> =
            const { RefCell::new(WorkerCache::empty()) };
    }

    pub fn resolve_accepted_mechanical_frame(
        frame: &[u8],
        send_preview: &js_sys::Function,
    ) -> Result<Vec<u8>, JsError> {
        PROPOSALS
            .with_borrow_mut(|cache| {
                resolve_frame_with_cache(cache, frame, |preview| {
                    let buffer = js_sys::Uint8Array::from(preview.as_slice()).buffer();
                    send_preview
                        .call1(&JsValue::UNDEFINED, &buffer)
                        .map(|_| ())
                        .map_err(|error| format!("{error:?}"))
                })
            })
            .map(|(bytes, _)| bytes)
            .map_err(|error| JsError::new(&error))
    }
}

#[cfg(target_arch = "wasm32")]
pub use worker::resolve_accepted_mechanical_frame;

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_frame_with_cache(
        cache: &mut WorkerCache,
        frame: &[u8],
    ) -> Result<(Vec<u8>, bool), String> {
        super::resolve_frame_with_cache(cache, frame, |_| Ok(()))
    }

    fn sandwich_document(id: &str) -> ProjectDoc {
        let mut document = ProjectDoc::empty(id, "Sandwich");
        document.boards.push(
            serde_json::from_value(serde_json::json!({
                "id": "board",
                "name": "Board",
                "outlineIds": ["outline"],
                "partIds": [],
                "netIds": [],
                "thickness": 1.6,
                "traces": [],
                "vias": []
            }))
            .unwrap(),
        );
        document.outline.push(
            serde_json::from_value(serde_json::json!({
                "kind": "polygon",
                "id": "outline",
                "operation": "add",
                "points": [
                    {"x": 0.0, "y": 0.0},
                    {"x": 120.0, "y": 0.0},
                    {"x": 120.0, "y": 60.0},
                    {"x": 0.0, "y": 60.0}
                ]
            }))
            .unwrap(),
        );
        let mut config = boardstudio_core_mechanical::mechanical::edit::default_configuration(
            &document, "board",
        )
        .unwrap();
        config.architecture = EnclosureArchitecture::Sandwich {
            layers: vec![
                StackLayerSpec {
                    id: "base".into(),
                    name: "Base".into(),
                    kind: StackLayerKind::ClosedPlate,
                    thickness: 2.0,
                    inset: None,
                },
                StackLayerSpec {
                    id: "mid".into(),
                    name: "Mid".into(),
                    kind: StackLayerKind::OpenMidFrame,
                    thickness: 6.0,
                    inset: None,
                },
                StackLayerSpec {
                    id: "plate".into(),
                    name: "Plate".into(),
                    kind: StackLayerKind::SwitchPlate,
                    thickness: 1.5,
                    inset: None,
                },
            ],
        };
        document.mechanical = Some(config);
        document
    }

    fn frame_bytes(session_epoch: u64, document: &ProjectDoc) -> Vec<u8> {
        let board_contours = vec![BoardContours {
            board_id: "board".into(),
            contours: vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 120.0, y: 0.0 },
                    Vec2 { x: 120.0, y: 60.0 },
                    Vec2 { x: 0.0, y: 60.0 },
                ],
                hole: false,
            }],
        }];
        let request = MechanicalRequest {
            session_epoch,
            document: Cow::Borrowed(document),
            target: MechanicalTarget::Board {
                board_id: "board".into(),
            },
            board_contours: Cow::Borrowed(&board_contours),
            outline: None,
            physical_contours: None,
        };
        serde_json::to_vec(&MechanicalWorkerFrame::Mechanical(request)).unwrap()
    }

    #[test]
    fn resolution_carries_the_preparation_of_its_case_over_the_wire() {
        let document = sandwich_document("doc-a");
        let (bytes, _) =
            resolve_frame_with_cache(&mut WorkerCache::empty(), &frame_bytes(1, &document))
                .unwrap();
        let resolution: MechanicalResolution = serde_json::from_slice(&bytes).unwrap();
        let prepared = resolution
            .prepared
            .expect("the worker returns its preparation");
        assert!(!prepared.bodies.is_empty());
        assert_eq!(
            prepared,
            boardstudio_core_kernel::case::prepare(&resolution.assembly.case).unwrap()
        );
    }

    #[test]
    fn mechanical_frame_sends_a_preview_mesh_for_every_body_before_the_resolution() {
        let document = sandwich_document("doc-a");
        let mut packet = None;
        let (bytes, _) = super::resolve_frame_with_cache(
            &mut WorkerCache::empty(),
            &frame_bytes(1, &document),
            |preview| {
                packet = Some(preview);
                Ok(())
            },
        )
        .unwrap();
        let resolution: MechanicalResolution = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(resolution.preview_error, None);
        let meshes =
            preview_packet::decode(&packet.expect("the packet precedes the reply")).unwrap();
        let bodies = &resolution.assembly.case.bodies;
        assert!(
            bodies.len() >= 2,
            "a valid body must precede the failing one"
        );
        assert_eq!(meshes.len(), bodies.len());
        for (mesh, ir) in meshes.iter().zip(bodies) {
            assert_eq!((&mesh.id, &mesh.name), (&ir.body.id, &ir.body.name));
            assert!(!mesh.positions.is_empty(), "body {} is empty", mesh.id);
        }

        // One body the mesher rejects suppresses the whole scene.
        let mut assembly = resolution.assembly;
        let last = assembly.case.bodies.last_mut().unwrap();
        last.body.ops.clear();
        let error = preview_bodies_packet(&assembly).unwrap_err();
        assert!(error.contains("no BodyOps"), "{error}");
    }

    #[test]
    fn proposal_cache_reuses_same_project_and_resets_on_epoch_or_document_change() {
        let mut cache = WorkerCache::empty();
        let doc_a = sandwich_document("doc-a");
        let doc_b = sandwich_document("doc-b");

        let (first, reset) = resolve_frame_with_cache(&mut cache, &frame_bytes(1, &doc_a)).unwrap();
        assert!(!reset);
        assert!(
            cache
                .proposals
                .as_ref()
                .is_some_and(|(e, id, _)| *e == 1 && id == "doc-a")
        );

        // Same (session_epoch, document.id) reuses the warm cache slot.
        let (second, reset) =
            resolve_frame_with_cache(&mut cache, &frame_bytes(1, &doc_a)).unwrap();
        assert!(!reset);
        assert_eq!(first, second);

        // Changing session_epoch with the same document.id resets the proposal cache.
        let (third, reset) = resolve_frame_with_cache(&mut cache, &frame_bytes(2, &doc_a)).unwrap();
        assert!(reset);
        assert_eq!(first, third);
        assert!(
            cache
                .proposals
                .as_ref()
                .is_some_and(|(e, id, _)| *e == 2 && id == "doc-a")
        );

        // Changing document.id at the same session_epoch resets the proposal cache.
        let (_, reset) = resolve_frame_with_cache(&mut cache, &frame_bytes(2, &doc_b)).unwrap();
        assert!(reset);
        assert!(
            cache
                .proposals
                .as_ref()
                .is_some_and(|(e, id, _)| *e == 2 && id == "doc-b")
        );
    }

    #[test]
    fn tagged_mechanical_and_preview_pcb_frames_round_trip() {
        let document = sandwich_document("doc-a");
        let tagged_mech_bytes = frame_bytes(1, &document);

        let mut cache = WorkerCache::empty();
        let (tagged_reply, reset) =
            resolve_frame_with_cache(&mut cache, &tagged_mech_bytes).unwrap();
        assert!(!reset);
        let _: MechanicalResolution = serde_json::from_slice(&tagged_reply).unwrap();
        assert!(
            cache
                .proposals
                .as_ref()
                .is_some_and(|(e, id, _)| *e == 1 && id == "doc-a")
        );

        let prepare = PrepareExportRequest {
            snapshot_token: "preview-1".into(),
            expected_revision: document.revision,
            document: document.clone(),
            target: ExportTarget::Board {
                board_id: "board".into(),
            },
            contours: vec![Contour {
                points: vec![
                    Vec2 { x: 0.0, y: 0.0 },
                    Vec2 { x: 120.0, y: 0.0 },
                    Vec2 { x: 120.0, y: 60.0 },
                    Vec2 { x: 0.0, y: 60.0 },
                ],
                hole: false,
            }],
            model_paths: Default::default(),
        };
        let preview_bytes =
            serde_json::to_vec(&MechanicalWorkerFrame::PreviewPcb(Cow::Borrowed(&prepare)))
                .unwrap();
        let (reply_bytes, reset) = resolve_frame_with_cache(&mut cache, &preview_bytes).unwrap();
        assert!(!reset);
        // PreviewPcb preserves the warm proposal cache.
        assert!(
            cache
                .proposals
                .as_ref()
                .is_some_and(|(e, id, _)| *e == 1 && id == "doc-a")
        );
        let preview: PcbPreview = serde_json::from_slice(&reply_bytes).unwrap();
        assert_eq!(preview.revision, document.revision);
        assert!(!preview.contours.is_empty());

        let invalid = PrepareExportRequest {
            expected_revision: document.revision + 1,
            ..prepare
        };
        let invalid_bytes =
            serde_json::to_vec(&MechanicalWorkerFrame::PreviewPcb(Cow::Owned(invalid))).unwrap();
        assert!(resolve_frame_with_cache(&mut cache, &invalid_bytes).is_err());
    }
}
