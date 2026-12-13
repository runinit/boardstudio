use super::*;
#[cfg(any(target_arch = "wasm32", test))]
use crate::mechanical_worker::{
    EarlyPreviewWaiters, MechanicalLaneJob, MechanicalLaneReply, MechanicalRequestJob,
    ParametricPreviewJob, PreviewPcbJob, PreviewPcbResult, Resolution,
};
#[cfg(target_arch = "wasm32")]
use crate::mechanical_worker::{MechanicalWorker, ParametricPreviewResult, WorkerJob, WorkerLane};
#[cfg(any(target_arch = "wasm32", test))]
use crate::types::PreviewPcbCaller;
#[cfg(any(target_arch = "wasm32", test))]
use boardstudio_web_host::renderer_host::{BoardMeshReply, BoardMeshes};
#[cfg(any(target_arch = "wasm32", test))]
use futures_channel::oneshot;
#[cfg(target_arch = "wasm32")]
use {
    crate::captured_case::{
        captured_case_inputs_cached, mechanical_request, publish_mechanical_resolution,
        publish_preview_packet, try_preview_bodies_cached, try_resolved_mechanical_cached,
    },
    boardstudio_web_host::accepted_mechanical::{
        MechanicalResolution, MechanicalWorkerFrame, ParametricPreviewReply,
        decode_preview_metadata,
    },
    boardstudio_web_host::renderer_host::PendingBoardMeshes,
    js_sys::Uint8Array,
    std::borrow::Cow,
};

#[cfg(any(target_arch = "wasm32", test))]
fn mechanical_reply_error_alert(
    foreground: bool,
    in_flight_foreground: bool,
    source_is_current: bool,
) -> Option<&'static str> {
    (foreground || (in_flight_foreground && source_is_current))
        .then_some("Could not resolve the accepted Case")
}

#[cfg(not(target_arch = "wasm32"))]
impl Runtime {
    pub fn has_prewarmed_mechanical_worker(&self) -> bool {
        false
    }

    pub fn prewarm_mechanical_worker(&self) {}
}

#[cfg(target_arch = "wasm32")]
impl Runtime {
    pub fn has_prewarmed_mechanical_worker(&self) -> bool {
        self.worker_lanes.mechanical.has_worker()
    }

    /// Boot both independent worker lanes before sending their first request.
    pub fn prewarm_mechanical_worker(&self) {
        if self.with_model(|model| model.lifecycle != Lifecycle::Ready) {
            return;
        }
        // The lanes reuse idle worker instances and retire in-flight requests
        // by session epoch. Worker-side proposal caches also key on the epoch.
        self.worker_lanes
            .mechanical
            .prewarm_worker(MechanicalWorker::new);
        self.worker_lanes
            .preview
            .prewarm_worker(MechanicalWorker::new);
    }

    /// Resolve the current accepted Case settings without running the resolver on the page.
    pub async fn request_accepted_mechanical_settings(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) -> Resolution {
        self.ensure_accepted_mechanical_source_current(&accepted, &scope)?;
        if let Some((assembly, _)) = try_resolved_mechanical_cached(&accepted, &scope) {
            return Ok(assembly);
        }

        let (reply, receive) = oneshot::channel();
        self.worker_lanes.mechanical.submit(
            true,
            MechanicalLaneJob::Mechanical(MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                companion: false,
                reply,
            }),
        );
        self.ensure_worker_loop(
            |runtime| &runtime.worker_lanes.mechanical,
            Self::resolve_mechanical_lane_in_worker,
        );
        let assembly = receive
            .await
            .map_err(|_| "Mechanical request was superseded".to_owned())??;
        self.ensure_accepted_mechanical_source_current(&accepted, &scope)?;
        Ok(assembly)
    }

    /// Mesh the split board's other half in the mechanical worker, so the page
    /// never resolves it. Returns once [`Runtime::case_fast_preview`] can serve
    /// `scope`, if it ever can.
    pub async fn request_companion_fast_preview(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) {
        if self
            .ensure_accepted_mechanical_project_current(&accepted)
            .is_err()
            || try_preview_bodies_cached(&accepted, &scope).is_some()
        {
            return;
        }
        let (reply, receive) = oneshot::channel();
        self.worker_lanes.mechanical.submit(
            true,
            MechanicalLaneJob::Mechanical(MechanicalRequestJob {
                accepted,
                scope,
                companion: true,
                reply,
            }),
        );
        self.ensure_worker_loop(
            |runtime| &runtime.worker_lanes.mechanical,
            Self::resolve_mechanical_lane_in_worker,
        );
        let _ = receive.await;
    }

    /// Background mechanical prefetch for the predicted Case scope while the user
    /// is idle in another workspace. Never overwrites a foreground request and
    /// never surfaces background failures/superseded jobs as alerts.
    pub async fn prefetch_accepted_mechanical_settings(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        scope: Scope,
    ) {
        if self
            .ensure_accepted_mechanical_project_current(&accepted)
            .is_err()
            || try_resolved_mechanical_cached(&accepted, &scope).is_some()
            || self.worker_lanes.mechanical.has_foreground()
        {
            return;
        }
        let (reply, receive) = oneshot::channel();
        if !self.worker_lanes.mechanical.submit(
            false,
            MechanicalLaneJob::Mechanical(MechanicalRequestJob {
                accepted,
                scope,
                companion: false,
                reply,
            }),
        ) {
            return;
        }
        self.ensure_worker_loop(
            |runtime| &runtime.worker_lanes.mechanical,
            Self::resolve_mechanical_lane_in_worker,
        );
        let _ = receive.await;
    }

    pub(in crate::runtime) fn submit_parametric_preview_job(
        self: &Rc<Self>,
        job: ParametricPreviewJob,
    ) {
        self.worker_lanes
            .mechanical
            .submit(true, MechanicalLaneJob::ParametricPreview(job));
        self.ensure_worker_loop(
            |runtime| &runtime.worker_lanes.mechanical,
            Self::resolve_mechanical_lane_in_worker,
        );
    }

    async fn resolve_mechanical_lane_in_worker(
        &self,
        job: &MechanicalLaneJob,
        foreground: bool,
    ) -> MechanicalLaneReply {
        match job {
            MechanicalLaneJob::Mechanical(request) => MechanicalLaneReply::Mechanical(
                self.resolve_mechanical_in_worker(request, foreground).await,
            ),
            MechanicalLaneJob::ParametricPreview(request) => {
                MechanicalLaneReply::ParametricPreview(
                    self.resolve_parametric_preview_in_worker(request).await,
                )
            }
        }
    }

    pub(in crate::runtime) async fn resolve_pcb_preview_in_worker(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        request: PrepareExportRequest,
        cache_key: Option<[u8; 32]>,
        caller: PreviewPcbCaller,
        share_surface_cache: bool,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<(PcbPreview, Option<PendingBoardMeshes>), String> {
        self.ensure_preview_pcb_project_current(&accepted)?;
        if !is_current() {
            return Err("Accepted board preview source became stale".into());
        }
        let expected_revision = request.expected_revision;
        let prebuilt = caller == PreviewPcbCaller::Case && cache_key.is_some();
        // An idle prefetch (or an earlier visit) already holds this board.
        if let Some(cache_key) = cache_key.filter(|_| prebuilt)
            && let Some((preview, board)) = self.cached_prebuilt_board(cache_key, expected_revision)
        {
            let meshes = PendingBoardMeshes::ready(BoardMeshReply::Prebuilt(board));
            return Ok((preview, Some(meshes)));
        }
        let (reply, receive) = oneshot::channel();
        let (early, first) = oneshot::channel();
        // A Case request joins an in-flight prebuilt prefetch for the same key
        // and shares its first message and meshes.
        let waiters = EarlyPreviewWaiters::default();
        if prebuilt {
            waiters.add(early);
        }
        self.worker_lanes.preview.submit(
            true,
            PreviewPcbJob {
                accepted,
                request,
                cache_key,
                share_surface_cache,
                caller: Some(caller),
                is_current: Some(is_current),
                reply,
                prebuilt,
                early: waiters,
            },
        );
        self.ensure_worker_loop(
            |runtime| &runtime.worker_lanes.preview,
            Self::run_pcb_preview_in_worker,
        );
        use futures_util::future::{Either, select};
        let complete = match select(first, receive).await {
            Either::Left((Ok((mut preview, meshes)), _)) => {
                // Rebind revision when joining an in-flight prefetch started at an
                // earlier revision with the same board content fingerprint.
                preview.revision = expected_revision;
                return Ok((preview, Some(meshes)));
            }
            Either::Left((Err(_), receive)) => receive.await,
            Either::Right((complete, _)) => complete,
        };
        complete
            .map_err(|_| "PCB preview request was superseded".to_owned())?
            .map(|mut preview| {
                preview.revision = expected_revision;
                (preview, None)
            })
    }

    pub(in crate::runtime) async fn prefetch_pcb_preview_in_worker(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        request: PrepareExportRequest,
        cache_key: Option<[u8; 32]>,
    ) -> PreviewPcbResult {
        self.ensure_accepted_mechanical_project_current(&accepted)?;
        let lane = &self.worker_lanes.preview;
        if lane.has_foreground() {
            return Err("Foreground PCB preview is active".into());
        }
        let (reply, receive) = oneshot::channel();
        if !lane.submit(
            false,
            PreviewPcbJob {
                accepted,
                request,
                cache_key,
                share_surface_cache: true,
                caller: None,
                is_current: None,
                reply,
                prebuilt: cache_key.is_some(),
                early: EarlyPreviewWaiters::default(),
            },
        ) {
            return Err("Foreground PCB preview is active".into());
        }
        self.ensure_worker_loop(
            |runtime| &runtime.worker_lanes.preview,
            Self::run_pcb_preview_in_worker,
        );
        receive
            .await
            .map_err(|_| "PCB preview prefetch was superseded".to_owned())?
    }

    async fn call_worker_json<J: WorkerJob, Resp: serde::de::DeserializeOwned>(
        lane: &WorkerLane<MechanicalWorker, J>,
        session_epoch: boardstudio_application::SessionEpoch,
        // Perf span names, then the decode-failure message prefix.
        (encode_span, rtt_span, decode_span, decode_error): (
            &'static str,
            &'static str,
            &'static str,
            &'static str,
        ),
        alert_on_reply_error: impl Fn(&str),
        first: Option<Box<dyn FnOnce(js_sys::ArrayBuffer)>>,
        encode: impl FnOnce() -> Result<Vec<u8>, String>,
        ensure_current: impl Fn() -> Result<(), String>,
    ) -> Result<(Resp, f64, f64), String> {
        let bytes = {
            let _span = crate::perf::PerfSpan::new(encode_span);
            encode()?
        };
        let rtt_start = crate::perf::now();
        let (worker, reply) = {
            let _span = crate::perf::PerfSpan::new(rtt_span);
            let worker = lane.acquire_worker(session_epoch, MechanicalWorker::new)?;
            let reply = worker.resolve(bytes, first).await;
            (worker, reply)
        };
        let rtt_end = crate::perf::now();
        lane.finish_worker(&worker, reply.is_ok());
        // The worker handles one frame at a time. Reject superseded replies before
        // copying them into page WASM or decoding them. A still-current result
        // can also satisfy Export if the Case component unmounted in the meantime.
        ensure_current()?;
        let buffer = reply.inspect_err(|error| alert_on_reply_error(error))?;
        let response = {
            let _span = crate::perf::PerfSpan::new(decode_span);
            let bytes = Uint8Array::new(buffer.as_ref()).to_vec();
            serde_json::from_slice(&bytes).map_err(|error| {
                lane.finish_worker(&worker, false);
                format!("{decode_error}: {error}")
            })?
        };
        Ok((response, rtt_start, rtt_end))
    }

    async fn resolve_mechanical_in_worker(
        &self,
        request: &MechanicalRequestJob,
        foreground: bool,
    ) -> Resolution {
        let (accepted, scope) = (&request.accepted, &request.scope);
        // A companion half is never the current scope, so it only has to stay
        // within the accepted project.
        let foreground = foreground && !request.companion;
        let ensure_current = || {
            if foreground {
                self.ensure_accepted_mechanical_source_current(accepted, scope)
            } else {
                self.ensure_accepted_mechanical_project_current(accepted)
            }
        };
        ensure_current()?;
        if let Some((assembly, _)) = try_resolved_mechanical_cached(accepted, scope)
            && (!request.companion || try_preview_bodies_cached(accepted, scope).is_some())
        {
            return Ok(assembly);
        }
        // The worker sends its Tier 1 meshes ahead of the resolution.
        let preview = Rc::new(RefCell::new(None::<js_sys::ArrayBuffer>));
        let received = preview.clone();
        let (resolution, rtt_start, rtt_end): (MechanicalResolution, f64, f64) =
            Self::call_worker_json(
                &self.worker_lanes.mechanical,
                accepted.session_epoch,
                (
                    "bs:mech_encode",
                    "bs:mech_rtt",
                    "bs:mech_decode",
                    "Invalid mechanical worker output",
                ),
                |error| {
                    if let Some(prefix) = mechanical_reply_error_alert(
                        foreground,
                        self.worker_lanes.mechanical.in_flight_foreground(),
                        foreground
                            || self
                                .ensure_accepted_mechanical_source_current(accepted, scope)
                                .is_ok(),
                    ) {
                        self.alert(format!("{prefix}: {error}"));
                    }
                },
                Some(Box::new(move |buffer| {
                    *received.borrow_mut() = Some(buffer);
                })),
                || {
                    let captured = captured_case_inputs_cached(accepted, scope)
                        .map_err(|error| format!("{error:?}"))?;
                    let source = mechanical_request(accepted, scope, &captured)
                        .map_err(|error| format!("{error:?}"))?;
                    serde_json::to_vec(&MechanicalWorkerFrame::Mechanical(source))
                        .map_err(|error| error.to_string())
                },
                ensure_current,
            )
            .await?;
        if let Some(timings) = resolution.worker_timings.as_ref()
            && rtt_start >= 0.0
            && rtt_end >= rtt_start
        {
            let mut cursor = rtt_start;
            for (name, dur) in [
                ("bs:mech_worker_parse_request", timings.parse_request_ms),
                (
                    "bs:mech_worker_effective_document",
                    timings.effective_document_ms,
                ),
                (
                    "bs:mech_worker_resolve_accepted",
                    timings.resolve_accepted_ms,
                ),
                (
                    "bs:mech_worker_effective_inputs",
                    timings.effective_inputs_ms,
                ),
                (
                    "bs:mech_worker_counterpart_inputs",
                    timings.counterpart_inputs_ms,
                ),
            ] {
                if dur >= 0.0 {
                    let start = cursor;
                    let end = (cursor + dur).min(rtt_end);
                    let clamped = (end - start).max(0.0);
                    crate::perf::record_duration(name, start, clamped);
                    if name == "bs:mech_worker_resolve_accepted" {
                        let mut stage_cursor = start;
                        for (stage_name, stage_dur) in [
                            ("bs:mech_worker_stage_placement", timings.stage_placement_ms),
                            ("bs:mech_worker_stage_compile", timings.stage_compile_ms),
                            (
                                "bs:mech_worker_stage_joints_ports",
                                timings.stage_joints_ports_ms,
                            ),
                            ("bs:mech_worker_stage_finalize", timings.stage_finalize_ms),
                        ] {
                            if stage_dur >= 0.0 {
                                let stage_end = (stage_cursor + stage_dur).min(end);
                                let stage_clamped = (stage_end - stage_cursor).max(0.0);
                                crate::perf::record_duration(
                                    stage_name,
                                    stage_cursor,
                                    stage_clamped,
                                );
                                if stage_name == "bs:mech_worker_stage_finalize" {
                                    let mut sub_cursor = stage_cursor;
                                    for (sub_name, sub_dur) in [
                                        (
                                            "bs:mech_worker_finalize_case_preparation",
                                            timings.finalize_case_preparation_ms,
                                        ),
                                        (
                                            "bs:mech_worker_finalize_gasket_motion",
                                            timings.finalize_gasket_motion_ms,
                                        ),
                                        (
                                            "bs:mech_worker_finalize_manufacturing_checks",
                                            timings.finalize_manufacturing_checks_ms,
                                        ),
                                        (
                                            "bs:mech_worker_finalize_module_findings",
                                            timings.finalize_module_findings_ms,
                                        ),
                                        (
                                            "bs:mech_worker_finalize_mechanical_checks",
                                            timings.finalize_mechanical_checks_ms,
                                        ),
                                        (
                                            "bs:mech_worker_finalize_descriptors_requirements",
                                            timings.finalize_descriptors_and_requirements_ms,
                                        ),
                                        (
                                            "bs:mech_worker_finalize_plate",
                                            timings.finalize_plate_ms,
                                        ),
                                    ] {
                                        let sub_end =
                                            (sub_cursor + sub_dur.max(0.0)).min(stage_end);
                                        crate::perf::record_duration(
                                            sub_name,
                                            sub_cursor,
                                            (sub_end - sub_cursor).max(0.0),
                                        );
                                        sub_cursor = sub_end;
                                    }
                                }
                                stage_cursor = stage_end;
                            }
                        }
                    }
                    cursor = end;
                }
            }
        }
        let (assembly, _) = publish_mechanical_resolution(accepted, scope, resolution)
            .map_err(|error| format!("{error:?}"))?;
        if let Some(buffer) = preview.borrow_mut().take() {
            let _span = crate::perf::PerfSpan::new("bs:mech_decode_preview");
            let packet = Uint8Array::new(buffer.as_ref()).to_vec();
            if let Err(error) = publish_preview_packet(accepted, scope, &packet) {
                crate::platform::warn(&format!("Case preview unavailable: {error}"));
            }
        }
        Ok(assembly)
    }

    async fn resolve_parametric_preview_in_worker(
        &self,
        request: &ParametricPreviewJob,
    ) -> ParametricPreviewResult {
        let (accepted, scope) = (&request.accepted, &request.scope);
        self.ensure_parametric_preview_source_current(accepted, scope)?;
        let target = match &scope.instance_id {
            Some(instance_id) => {
                boardstudio_core_mechanical::mechanical::MechanicalTarget::Instance {
                    instance_id: instance_id.clone(),
                }
            }
            None => boardstudio_core_mechanical::mechanical::MechanicalTarget::Board {
                board_id: scope.board_id.clone(),
            },
        };
        let frame = {
            let _span = crate::perf::PerfSpan::new("bs:parametric_encode");
            serde_json::to_vec(&MechanicalWorkerFrame::PreviewParametric {
                session_epoch: accepted.session_epoch.0,
                base_revision: accepted.document.revision,
                target,
                patch: request.patch.clone(),
            })
            .map_err(|error| error.to_string())?
        };
        let preview = Rc::new(RefCell::new(None::<js_sys::ArrayBuffer>));
        let received = preview.clone();
        let lane = &self.worker_lanes.mechanical;
        let (worker, reply) = {
            let _span = crate::perf::PerfSpan::new("bs:parametric_rtt");
            let worker = lane.acquire_worker(accepted.session_epoch, MechanicalWorker::new)?;
            let reply = worker
                .resolve(
                    frame,
                    Some(Box::new(move |buffer| {
                        *received.borrow_mut() = Some(buffer);
                    })),
                )
                .await;
            (worker, reply)
        };
        let worker_healthy = match &reply {
            Ok(_) => true,
            Err(error) => !is_worker_transport_error(error),
        };
        lane.finish_worker(&worker, worker_healthy);
        self.ensure_parametric_preview_source_current(accepted, scope)?;
        let buffer = reply.map_err(|error| normalize_worker_error(&error))?;
        let header: ParametricPreviewReply = {
            let _span = crate::perf::PerfSpan::new("bs:parametric_decode");
            let bytes = Uint8Array::new(buffer.as_ref()).to_vec();
            serde_json::from_slice(&bytes).map_err(|error| {
                lane.finish_worker(&worker, false);
                format!("Invalid parametric preview worker output: {error}")
            })?
        };
        if header.base_revision != accepted.document.revision {
            return Err(format!(
                "parametric preview stale: reply revision {} != expected {}",
                header.base_revision, accepted.document.revision
            ));
        }
        let packet_buf = preview
            .borrow_mut()
            .take()
            .ok_or_else(|| "Missing parametric preview mesh packet".to_owned())?;
        let bodies = if packet_buf.byte_length() == 0 {
            Vec::new()
        } else {
            let _span = crate::perf::PerfSpan::new("bs:parametric_decode_preview");
            let packet = Uint8Array::new(packet_buf.as_ref()).to_vec();
            boardstudio_web_host::accepted_mechanical::preview_packet::decode(&packet)?
        };
        Ok(crate::runtime::ParametricPreviewFrame {
            scope: scope.clone(),
            base_revision: header.base_revision,
            seq: request.seq,
            bodies,
            battery: header.battery,
            battery_pose: header.battery_pose,
            stack: header.stack,
            blocked: header.blocked,
            summary_diagnostic: header.summary_diagnostic,
        })
    }

    async fn run_pcb_preview_in_worker(
        &self,
        job: &PreviewPcbJob,
        foreground: bool,
    ) -> PreviewPcbResult {
        let accepted = &job.accepted;
        let ensure_current = || {
            if foreground {
                self.ensure_preview_pcb_project_current(accepted)?;
            } else {
                self.ensure_accepted_mechanical_project_current(accepted)?;
            }
            if !job.is_still_current() {
                return Err("Accepted board preview source became stale".into());
            }
            Ok(())
        };
        ensure_current()?;
        if let Some(cache_key) = job.cache_key.filter(|_| job.prebuilt) {
            return self
                .run_prebuilt_preview(job, cache_key, ensure_current)
                .await;
        }
        self.run_surface_preview(job, ensure_current).await
    }

    async fn run_prebuilt_preview(
        &self,
        job: &PreviewPcbJob,
        cache_key: [u8; 32],
        ensure_current: impl Fn() -> Result<(), String>,
    ) -> PreviewPcbResult {
        use std::fmt::Write as _;

        // A Case request queued behind the idle prefetch for its board reads the
        // prefetch's meshes instead of building them again.
        if let Some((preview, board)) =
            self.cached_prebuilt_board(cache_key, job.request.expected_revision)
        {
            let meshes = PendingBoardMeshes::ready(BoardMeshReply::Prebuilt(board));
            job.early.send((preview.clone(), meshes));
            return Ok(preview);
        }
        // The cached board is replaced only once this one builds, so a failed
        // build or a prefetch for another scope keeps it.
        let mut key = String::with_capacity(64);
        for byte in cache_key {
            let _ = write!(key, "{byte:02x}");
        }
        let request = &job.request;
        let revision = request.expected_revision;
        let lane = &self.worker_lanes.preview;
        let (send_board, receive_board) = oneshot::channel();
        let pending = PendingBoardMeshes::new(receive_board);
        let first = Rc::new(RefCell::new(None));
        let first_preview = first.clone();
        let is_current = job.is_current.clone();
        let early = job.early.clone();
        let first_message = move |buffer: js_sys::ArrayBuffer| {
            if is_current.as_ref().is_some_and(|check| !check()) {
                return;
            }
            let _span = crate::perf::PerfSpan::new("bs:preview_pcb_decode");
            let bytes = Uint8Array::new(buffer.as_ref()).to_vec();
            if let Ok(preview) = decode_preview_metadata(&bytes)
                && preview.revision == revision
            {
                *first_preview.borrow_mut() = Some(preview.clone());
                early.send((preview, pending));
            }
        };
        let frame = {
            let _span = crate::perf::PerfSpan::new("bs:preview_pcb_encode");
            serde_json::to_vec(&MechanicalWorkerFrame::PreviewPcbWithBoard {
                request: Cow::Borrowed(request),
                key: key.clone(),
            })
            .map_err(|error| error.to_string())
        };
        let binary = async {
            let frame = frame?;
            let _span = crate::perf::PerfSpan::new("bs:preview_pcb_worker_rtt");
            let worker = lane.acquire_worker(job.accepted.session_epoch, MechanicalWorker::new)?;
            let result = worker.resolve(frame, Some(Box::new(first_message))).await;
            lane.finish_worker(&worker, result.is_ok());
            result
        }
        .await;
        let metadata = first.borrow_mut().take();
        let ensure_reply_current = || {
            // The first reply already published an immutable base. Finish that
            // base across viewport switches as long as its project is open.
            if metadata.is_some() {
                self.ensure_preview_pcb_project_current(&job.accepted)
            } else {
                ensure_current()
            }
        };
        if let Err(error) = ensure_reply_current() {
            let _ = send_board.send(Err(error.clone()));
            return Err(error);
        }
        let board = binary.and_then(|buffer| {
            if metadata.is_none() {
                return Err("Missing PCB preview metadata".into());
            }
            // Only the packet header is read. The mesh stays in its ArrayBuffer.
            let key_in_reply = prebuilt_packet_key(&buffer)?;
            Ok((
                key_in_reply,
                BoardMeshes {
                    key: key.clone(),
                    buffer,
                },
            ))
        });
        let result =
            prebuilt_or_surfaces(matching_prebuilt(&key, board).map(Rc::new), async || {
                // Reuse the established surfaces response, even when the worker
                // failed to start or died after sending the metadata.
                match self.run_surface_preview(job, &ensure_reply_current).await {
                    Ok(preview) => Ok(preview),
                    // Only a waiting Case, including one that joined this
                    // prefetch, may block the page to build the board.
                    Err(error) if !lane.in_flight_foreground() => Err(error),
                    Err(_) => {
                        ensure_reply_current()?;
                        let _span =
                            crate::perf::PerfSpan::new("bs:preview_pcb_main_thread_fallback");
                        boardstudio_core_artifact::artifact::preview_pcb(request.clone())
                            .map_err(|error| error.format_with_diagnostics())
                    }
                }
            })
            .await;
        match (metadata, result) {
            (Some(metadata), Ok(BoardMeshReply::Prebuilt(board))) => {
                self.cache_prebuilt_board(
                    &job.accepted,
                    cache_key,
                    revision,
                    &metadata,
                    board.clone(),
                );
                let _ = send_board.send(Ok(BoardMeshReply::Prebuilt(board)));
                Ok(metadata)
            }
            (_, Ok(BoardMeshReply::Surfaces(preview))) => {
                let complete = preview.as_ref().clone();
                let _ = send_board.send(Ok(BoardMeshReply::Surfaces(preview)));
                Ok(complete)
            }
            (_, Err(error)) => {
                let _ = send_board.send(Err(error.clone()));
                Err(error)
            }
            (None, Ok(BoardMeshReply::Prebuilt(_))) => Err("Missing PCB preview metadata".into()),
        }
    }

    async fn run_surface_preview(
        &self,
        job: &PreviewPcbJob,
        ensure_current: impl Fn() -> Result<(), String>,
    ) -> PreviewPcbResult {
        let accepted = &job.accepted;
        let request = &job.request;
        ensure_current()?;
        if let Some(cache_key) = job.cache_key.filter(|_| job.share_surface_cache)
            && let Some(cached) = self.cached_pcb_preview(cache_key, request.expected_revision)
        {
            return Ok(cached);
        }
        let (preview, _, _): (PcbPreview, f64, f64) = Self::call_worker_json(
            &self.worker_lanes.preview,
            accepted.session_epoch,
            (
                "bs:preview_pcb_encode",
                "bs:preview_pcb_worker_rtt",
                "bs:preview_pcb_decode",
                "Invalid mechanical worker PCB preview output",
            ),
            |_| {},
            None,
            || {
                serde_json::to_vec(&MechanicalWorkerFrame::PreviewPcb(Cow::Borrowed(request)))
                    .map_err(|error| error.to_string())
            },
            ensure_current,
        )
        .await?;
        if preview.revision != request.expected_revision {
            return Err("Core returned a board preview for another revision".into());
        }
        let _ = self.cache_worker_pcb_preview(
            accepted,
            job.cache_key.filter(|_| job.share_surface_cache),
            request.expected_revision,
            &preview,
        );
        Ok(preview)
    }
}

#[cfg(target_arch = "wasm32")]
fn is_worker_transport_error(error: &str) -> bool {
    error.starts_with("Mechanical ") || error.starts_with("Invalid mechanical worker")
}

#[cfg(target_arch = "wasm32")]
fn normalize_worker_error(error: &str) -> String {
    error.strip_prefix("Error: ").unwrap_or(error).to_owned()
}

#[cfg(any(target_arch = "wasm32", test))]
fn matching_prebuilt<T>(expected: &str, packet: Result<(String, T), String>) -> Result<T, String> {
    let (actual, board) = packet?;
    (actual == expected)
        .then_some(board)
        .ok_or_else(|| "Stale prebuilt board mesh".into())
}

#[cfg(any(target_arch = "wasm32", test))]
async fn prebuilt_or_surfaces(
    packet: Result<Rc<BoardMeshes>, String>,
    surfaces: impl AsyncFnOnce() -> PreviewPcbResult,
) -> Result<BoardMeshReply, String> {
    match packet {
        Ok(board) => Ok(BoardMeshReply::Prebuilt(board)),
        Err(_) => surfaces()
            .await
            .map(|preview| BoardMeshReply::Surfaces(Rc::new(preview))),
    }
}

#[cfg(target_arch = "wasm32")]
fn prebuilt_packet_key(buffer: &js_sys::ArrayBuffer) -> Result<String, String> {
    use wasm_bindgen::JsCast as _;
    let bytes = Uint8Array::new(buffer.as_ref());
    if bytes.length() < 4 {
        return Err("Missing board mesh header length".into());
    }
    let length = u32::from_le_bytes(std::array::from_fn(|i| bytes.get_index(i as u32)));
    let end = length
        .checked_add(4)
        .filter(|end| {
            end.checked_next_multiple_of(4)
                .is_some_and(|end| end <= bytes.length())
        })
        .ok_or("Truncated board mesh header")?;
    let text = web_sys::TextDecoder::new()
        .and_then(|decoder| decoder.decode_with_js_u8_array(&bytes.subarray(4, end)))
        .map_err(|_| "Invalid board mesh header")?;
    let header = js_sys::JSON::parse(&text).map_err(|_| "Invalid board mesh header")?;
    let key = js_sys::Reflect::get(&header, &"key".into()).map_err(|_| "Invalid board mesh key")?;
    key.dyn_into::<js_sys::JsString>()
        .ok()
        .map(String::from)
        .ok_or_else(|| "Missing board mesh key".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical_worker::{MechanicalWorkerPort, WorkerJob, WorkerLane, WorkerLanes};
    use crate::test_support::in_process_support::opened_session;
    use boardstudio_application::SessionEpoch;
    use std::{
        cell::Cell,
        future::{Future, pending, poll_fn},
        pin::{Pin, pin},
        task::{Context, Poll},
    };

    fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
        future.poll(&mut Context::from_waker(std::task::Waker::noop()))
    }

    struct FakeWorker {
        id: usize,
        aborted: Cell<bool>,
        requests: Cell<usize>,
    }

    impl FakeWorker {
        fn new(id: usize) -> Self {
            Self {
                id,
                aborted: Cell::new(false),
                requests: Cell::new(0),
            }
        }

        async fn resolve<T>(&self, ready: &Cell<bool>) -> Result<T, String> {
            self.requests.set(self.requests.get() + 1);
            poll_fn(|_| {
                if self.aborted.get() {
                    Poll::Ready(Err("fake worker aborted".into()))
                } else if ready.get() {
                    Poll::Ready(Err("fake worker reply".into()))
                } else {
                    Poll::Pending
                }
            })
            .await
        }
    }

    impl MechanicalWorkerPort for FakeWorker {
        fn abort(&self) {
            self.aborted.set(true);
        }
    }

    #[test]
    fn idle_worker_stays_warm_across_project_switches_and_closes() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker, MechanicalRequestJob>::default();
        let spawns = Cell::new(0);
        let spawn = || {
            let next = spawns.get() + 1;
            spawns.set(next);
            Ok(FakeWorker::new(next))
        };

        let first = lane.acquire_worker(SessionEpoch(1), spawn).unwrap();
        assert_eq!(first.id, 1);
        assert_eq!(spawns.get(), 1);
        lane.finish_worker(&first, true);

        // Stale pending requests for the old project are still discarded, while the
        // idle worker stays warm across close (`None`) and open (`Some(2)`).
        let (job, mut rx) = mech_job(&accepted, &scope);
        assert!(lane.submit(true, job));
        lane.retire_other_project(None);
        assert!(rx.try_recv().is_err());
        assert!(!first.aborted.get());

        lane.retire_other_project(Some(SessionEpoch(2)));
        assert!(!first.aborted.get());

        let reused = lane.acquire_worker(SessionEpoch(2), spawn).unwrap();
        assert!(Rc::ptr_eq(&first, &reused));
        assert_eq!(spawns.get(), 1);
        lane.finish_worker(&reused, true);
    }

    #[test]
    fn in_flight_worker_is_terminated_only_for_a_different_project_epoch() {
        let lane = WorkerLane::<FakeWorker, MechanicalRequestJob>::default();
        let spawns = Cell::new(0);
        let spawn = || {
            let next = spawns.get() + 1;
            spawns.set(next);
            Ok(FakeWorker::new(next))
        };

        let first = lane.acquire_worker(SessionEpoch(1), spawn).unwrap();
        // Same-project edit/refresh keeps the in-flight worker alive.
        lane.retire_other_project(Some(SessionEpoch(1)));
        assert!(!first.aborted.get());

        // Switching to another project while in flight aborts and evicts the worker.
        lane.retire_other_project(Some(SessionEpoch(2)));
        assert!(first.aborted.get());
        lane.finish_worker(&first, false);

        let second = lane.acquire_worker(SessionEpoch(2), spawn).unwrap();
        assert_eq!(second.id, 2);
        assert!(!Rc::ptr_eq(&first, &second));

        // Closing while in flight also aborts and evicts the worker.
        lane.retire_other_project(None);
        assert!(second.aborted.get());

        // Worker error/timeout evicts an unhealthy worker cleanly.
        let third = lane.acquire_worker(SessionEpoch(3), spawn).unwrap();
        lane.finish_worker(&third, false);
        let fourth = lane.acquire_worker(SessionEpoch(3), spawn).unwrap();
        assert_eq!(fourth.id, 4);
    }

    fn preview_request_for(accepted: &AcceptedSnapshot, board_id: &str) -> PrepareExportRequest {
        PrepareExportRequest {
            snapshot_token: format!("tok-{}", accepted.token.0),
            expected_revision: accepted.document.revision,
            document: (*accepted.document).clone(),
            target: boardstudio_model::model::ExportTarget::Board {
                board_id: board_id.to_owned(),
            },
            contours: vec![],
            model_paths: Default::default(),
        }
    }

    fn mech_job(
        accepted: &AcceptedSnapshot,
        scope: &Scope,
    ) -> (MechanicalRequestJob, oneshot::Receiver<Resolution>) {
        let (reply, rx) = oneshot::channel();
        (
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                companion: false,
                reply,
            },
            rx,
        )
    }

    #[test]
    fn stale_or_failed_prebuilt_preview_uses_full_surfaces() {
        let preview: PcbPreview = serde_json::from_value(serde_json::json!({
            "revision": 1, "thickness": 1.6, "contours": [], "holes": [],
            "surfaces": [{
                "layer": "F.SilkS", "points": [{"x": 1.0, "y": 1.0}],
                "width": 0.0, "filled": false, "text": "R1", "rotation": 0.0, "textSize": 1.0
            }],
            "models": [], "diagnostics": []
        }))
        .unwrap();
        let board = Rc::new(BoardMeshes {
            key: "current".into(),
            #[cfg(target_arch = "wasm32")]
            buffer: js_sys::ArrayBuffer::new(0),
        });
        for packet in [
            Ok(("obsolete".into(), board.clone())),
            Err("worker timed out".into()),
        ] {
            let selected = crate::test_support::block_on(prebuilt_or_surfaces(
                matching_prebuilt("current", packet),
                async || Ok(preview.clone()),
            ))
            .unwrap();
            let BoardMeshReply::Surfaces(fallback) = selected else {
                panic!("use full surfaces after an invalid or failed prebuilt reply");
            };
            assert_eq!(*fallback, preview);
        }
        let selected = crate::test_support::block_on(prebuilt_or_surfaces(
            matching_prebuilt("current", Ok(("current".into(), board.clone()))),
            async || panic!("valid packet should bypass the fallback"),
        ))
        .unwrap();
        let BoardMeshReply::Prebuilt(selected) = selected else {
            panic!("use the matching prebuilt buffer");
        };
        assert!(Rc::ptr_eq(&selected, &board));
    }

    fn preview_job(
        accepted: &AcceptedSnapshot,
        board_id: &str,
        caller: Option<PreviewPcbCaller>,
    ) -> (PreviewPcbJob, oneshot::Receiver<PreviewPcbResult>) {
        let (reply, rx) = oneshot::channel();
        (
            PreviewPcbJob {
                accepted: accepted.clone(),
                request: preview_request_for(accepted, board_id),
                cache_key: None,
                caller,
                is_current: None,
                reply,
                prebuilt: false,
                early: EarlyPreviewWaiters::default(),
                #[cfg(target_arch = "wasm32")]
                share_surface_cache: true,
            },
            rx,
        )
    }

    #[test]
    fn foreground_requests_preempt_background_prefetch_in_their_lane() {
        let (_, accepted, scope) = opened_session();
        let lanes = WorkerLanes::<FakeWorker>::default();
        let (bg_job, mut bg_mech_rx) = mech_job(&accepted, &scope);
        let (fg_job, _fg_mech_rx) = mech_job(&accepted, &scope);
        assert!(
            lanes
                .mechanical
                .submit(false, MechanicalLaneJob::Mechanical(bg_job))
        );
        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::Mechanical(fg_job))
        );
        assert!(bg_mech_rx.try_recv().is_err());
        assert!(!lanes.mechanical.submit(
            false,
            MechanicalLaneJob::Mechanical(mech_job(&accepted, &scope).0)
        ));

        let (bg_job, mut bg_preview_rx) = preview_job(&accepted, &scope.board_id, None);
        let (fg_job, _fg_preview_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
        assert!(lanes.preview.submit(false, bg_job));
        assert!(lanes.preview.submit(true, fg_job));
        assert!(bg_preview_rx.try_recv().is_err());
        assert!(
            !lanes
                .preview
                .submit(false, preview_job(&accepted, &scope.board_id, None).0)
        );
    }

    #[test]
    fn foreground_mechanical_does_not_block_preview_prefetch() {
        let (_, accepted, scope) = opened_session();
        let lanes = WorkerLanes::<FakeWorker>::default();
        let (mechanical, mut mechanical_rx) = mech_job(&accepted, &scope);
        let mechanical_ready = Cell::new(false);
        let preview_ready = Cell::new(false);
        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::Mechanical(mechanical))
        );
        let mut mechanical_task = pin!(lanes.mechanical.drain(async |job, _| {
            let MechanicalLaneJob::Mechanical(job) = job else {
                unreachable!();
            };
            let result = match lanes
                .mechanical
                .acquire_worker(job.accepted.session_epoch, || Ok(FakeWorker::new(1)))
            {
                Ok(worker) => worker.resolve(&mechanical_ready).await,
                Err(error) => Err(error),
            };
            MechanicalLaneReply::Mechanical(result)
        }));
        assert!(poll_once(mechanical_task.as_mut()).is_pending());
        assert!(lanes.mechanical.has_foreground());

        let (preview, mut preview_rx) = preview_job(&accepted, &scope.board_id, None);
        assert!(!lanes.preview.has_foreground());
        assert!(lanes.preview.submit(false, preview));
        let mut preview_task = pin!(lanes.preview.drain(async |job, _| {
            let worker = lanes
                .preview
                .acquire_worker(job.accepted.session_epoch, || Ok(FakeWorker::new(2)))?;
            assert_eq!(worker.id, 2);
            worker.resolve(&preview_ready).await
        }));
        assert!(poll_once(preview_task.as_mut()).is_pending());

        preview_ready.set(true);
        assert!(poll_once(preview_task.as_mut()).is_ready());
        assert!(matches!(preview_rx.try_recv(), Ok(Some(Err(_)))));
        assert!(matches!(mechanical_rx.try_recv(), Ok(None)));
        assert!(poll_once(mechanical_task.as_mut()).is_pending());
        mechanical_ready.set(true);
        assert!(poll_once(mechanical_task.as_mut()).is_ready());
    }

    #[test]
    fn epoch_change_aborts_both_workers_and_drops_stale_queues() {
        let (_, accepted, scope) = opened_session();
        let lanes = WorkerLanes::<FakeWorker>::default();
        let epoch = accepted.session_epoch;
        let mechanical = lanes
            .mechanical
            .acquire_worker(epoch, || Ok(FakeWorker::new(1)))
            .unwrap();
        let preview = lanes
            .preview
            .acquire_worker(epoch, || Ok(FakeWorker::new(2)))
            .unwrap();
        let ready = Cell::new(false);

        let (active_mechanical, mut active_mechanical_rx) = mech_job(&accepted, &scope);
        let (active_preview, mut active_preview_rx) = preview_job(&accepted, &scope.board_id, None);
        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::Mechanical(active_mechanical))
        );
        assert!(lanes.preview.submit(false, active_preview));
        let mut mechanical_task = pin!(lanes.mechanical.drain(async |_, _| {
            MechanicalLaneReply::Mechanical(mechanical.resolve(&ready).await)
        }));
        let mut preview_task = pin!(
            lanes
                .preview
                .drain(async |_, _| preview.resolve(&ready).await)
        );
        assert!(poll_once(mechanical_task.as_mut()).is_pending());
        assert!(poll_once(preview_task.as_mut()).is_pending());

        let (queued_mechanical, mut queued_mechanical_rx) = mech_job(
            &accepted,
            &Scope {
                instance_id: Some("other".into()),
                ..scope.clone()
            },
        );
        let (queued_preview, mut queued_preview_rx) = preview_job(&accepted, &scope.board_id, None);
        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::Mechanical(queued_mechanical))
        );
        assert!(lanes.preview.submit(false, queued_preview));

        lanes.retire_other_project(Some(epoch));
        assert!(!mechanical.aborted.get());
        assert!(!preview.aborted.get());
        assert!(matches!(queued_mechanical_rx.try_recv(), Ok(None)));
        assert!(matches!(queued_preview_rx.try_recv(), Ok(None)));

        lanes.retire_other_project(Some(SessionEpoch(epoch.0 + 1)));
        assert!(queued_mechanical_rx.try_recv().is_err());
        assert!(queued_preview_rx.try_recv().is_err());
        assert!(poll_once(mechanical_task.as_mut()).is_ready());
        assert!(poll_once(preview_task.as_mut()).is_ready());
        assert_eq!(
            active_mechanical_rx.try_recv().unwrap(),
            Some(Err("fake worker aborted".into()))
        );
        assert!(
            matches!(active_preview_rx.try_recv(), Ok(Some(Err(error))) if error == "fake worker aborted")
        );
    }

    #[test]
    fn cross_scope_project_liveness_allows_case_prefetch_from_layout_scope() {
        use crate::test_support::{
            in_process_support::board_document, new_native_runtime,
            project_name_test_support::open_document,
        };
        use boardstudio_model::model::{
            HardwareConfiguration, HardwareTopology, PhysicalBoardInstance,
        };

        let runtime = new_native_runtime();
        let mut doc = board_document();
        let board_id = doc.boards[0].id.clone();
        doc.hardware = Some(HardwareConfiguration {
            topology: HardwareTopology::Split,
            instances: [("left", "central", false), ("right", "peripheral", true)]
                .into_iter()
                .map(|(half, role, flipped)| PhysicalBoardInstance {
                    id: half.into(),
                    name: half.into(),
                    board_id: board_id.clone(),
                    half: half.into(),
                    role: role.into(),
                    flipped,
                    controller_part_id: None,
                    mechanical: None,
                    mechanical_disabled: false,
                    construction_ownership: Default::default(),
                    mechanical_identity_reservation: None,
                })
                .collect(),
            ..Default::default()
        });
        crate::test_support::block_on(open_document(&runtime, doc));

        let layout_scope = runtime.scope().unwrap();
        assert_eq!(layout_scope.instance_id, None);
        let accepted = runtime.accepted_snapshot().unwrap();
        let case_left_scope = Scope {
            instance_id: Some("left".into()),
            ..layout_scope.clone()
        };

        // Strict foreground check rejects `Some("left")` while runtime is on Layout (`None`),
        // whereas cross-scope project liveness allows background Case prefetch.
        assert!(
            runtime
                .ensure_accepted_mechanical_source_current(&accepted, &case_left_scope)
                .is_err()
        );
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&accepted)
                .is_ok()
        );

        let revised = runtime
            .commit_with("Advance revision", |_| {
                boardstudio_application::Resolution::submit(
                    vec![],
                    boardstudio_model::model::EditOperation::RenameProject {
                        name: "Updated".into(),
                    },
                )
            })
            .unwrap();
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&accepted)
                .is_err()
        );
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&revised)
                .is_ok()
        );

        runtime.close();
        crate::test_support::block_on(crate::test_support::project_name_test_support::run_pending(
            &runtime,
        ));
        assert!(
            runtime
                .ensure_accepted_mechanical_project_current(&revised)
                .is_err()
        );
    }

    #[test]
    fn queued_foreground_previews_dedupe_per_caller_and_skip_stale_jobs() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker, PreviewPcbJob>::default();
        let (layout1, mut layout1_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Layout));
        let (mut layout2, mut layout2_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Layout));
        layout2.request.snapshot_token = "layout-nudge-2".into();
        let (mut case, mut case_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
        let case_live = Rc::new(Cell::new(true));
        case.is_current = Some({
            let case_live = case_live.clone();
            Rc::new(move || case_live.get())
        });

        assert!(lane.submit(true, layout1));
        assert!(lane.submit(true, case));
        assert!(lane.submit(true, layout2));
        assert!(layout1_rx.try_recv().is_err());
        assert!(matches!(case_rx.try_recv(), Ok(None)));

        case_live.set(false);
        crate::test_support::block_on(lane.drain(async |job, foreground| {
            assert!(foreground);
            assert_eq!(job.request.snapshot_token, "layout-nudge-2");
            Err("fake worker reply".into())
        }));
        assert!(case_rx.try_recv().is_err());
        assert!(matches!(layout2_rx.try_recv(), Ok(Some(Err(_)))));
    }

    #[test]
    fn prebuilt_prefetch_runs_after_its_waiter_leaves_and_never_serves_surfaces_waiters() {
        let (_, accepted, scope) = opened_session();
        let key = [7; 32];
        let lane = WorkerLane::<FakeWorker, PreviewPcbJob>::default();
        let (mut prefetch, prefetch_rx) = preview_job(&accepted, &scope.board_id, None);
        prefetch.cache_key = Some(key);
        prefetch.prebuilt = true;
        // The router cancels its idle task on the Case click. The prefetch's
        // meshes still fill the page-side cache that the Case request reads.
        drop(prefetch_rx);
        assert!(prefetch.is_still_current());
        assert_eq!(
            prefetch.key(),
            Some((key, true)),
            "metadata-only reply has no surfaces"
        );
        assert!(lane.submit(false, prefetch));
        let runs = Cell::new(0);
        crate::test_support::block_on(lane.drain(async |job, foreground| {
            assert!(!foreground && job.prebuilt);
            runs.set(runs.get() + 1);
            Err("fake worker reply".into())
        }));
        assert_eq!(runs.get(), 1);

        // A surfaces prefetch whose waiter left is still dropped unrun.
        let (mut surfaces, surfaces_rx) = preview_job(&accepted, &scope.board_id, None);
        surfaces.cache_key = Some(key);
        drop(surfaces_rx);
        assert!(!surfaces.is_still_current());
        assert_eq!(surfaces.key(), Some((key, false)));

        // A Case request stays current only while its owner does.
        let (mut case, _case_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
        case.cache_key = Some(key);
        case.prebuilt = true;
        let live = Rc::new(Cell::new(true));
        case.is_current = Some({
            let live = live.clone();
            Rc::new(move || live.get())
        });
        assert!(case.is_still_current());
        live.set(false);
        assert!(!case.is_still_current());
    }

    #[test]
    fn foreground_prebuilt_case_joins_in_flight_prefetch_and_shares_its_first_message() {
        use boardstudio_web_host::renderer_host::PendingBoardMeshes;

        let (_, accepted, scope) = opened_session();
        let key = [9; 32];
        let preview: PcbPreview = serde_json::from_value(serde_json::json!({
            "revision": accepted.document.revision, "thickness": 1.6, "contours": [],
            "holes": [], "surfaces": [], "models": [], "diagnostics": []
        }))
        .unwrap();
        #[cfg(not(target_arch = "wasm32"))]
        let meshes = || PendingBoardMeshes;
        #[cfg(target_arch = "wasm32")]
        let meshes = || PendingBoardMeshes::new(oneshot::channel().1);
        let lane = WorkerLane::<FakeWorker, PreviewPcbJob>::default();
        let worker = lane
            .acquire_worker(accepted.session_epoch, || Ok(FakeWorker::new(1)))
            .unwrap();
        let case_job = || {
            let (mut case, case_rx) =
                preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
            case.cache_key = Some(key);
            case.prebuilt = true;
            let (early, first) = oneshot::channel();
            case.early.add(early);
            (case, case_rx, first)
        };

        let (mut prefetch, mut prefetch_rx) = preview_job(&accepted, &scope.board_id, None);
        prefetch.cache_key = Some(key);
        prefetch.prebuilt = true;
        assert!(lane.submit(false, prefetch));
        let first_ready = Cell::new(false);
        let ready = Cell::new(false);
        let mut task = pin!(lane.drain(async |job, foreground| {
            assert!(!foreground && job.prebuilt);
            poll_fn(|_| {
                if first_ready.get() {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
            job.early.send((preview.clone(), meshes()));
            worker.resolve(&ready).await
        }));
        assert!(poll_once(task.as_mut()).is_pending());

        // A Case that joins before the first message waits for it.
        let (early_case, mut early_case_rx, mut early_first) = case_job();
        let (mut surfaces, _surfaces_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
        surfaces.cache_key = Some(key);
        assert_ne!(
            surfaces.key(),
            early_case.key(),
            "surfaces never join prebuilt"
        );
        assert!(lane.submit(true, early_case));
        assert!(lane.in_flight_foreground());
        assert!(matches!(early_first.try_recv(), Ok(None)));

        first_ready.set(true);
        assert!(poll_once(task.as_mut()).is_pending());
        assert!(matches!(early_first.try_recv(), Ok(Some((first, _))) if first == preview));

        // A Case that joins after the first message reads it at once, before
        // the prefetch finishes its meshes.
        let (late_case, mut late_case_rx, mut late_first) = case_job();
        assert!(lane.submit(true, late_case));
        assert!(matches!(late_first.try_recv(), Ok(Some((first, _))) if first == preview));
        assert!(matches!(late_case_rx.try_recv(), Ok(None)));

        ready.set(true);
        assert!(poll_once(task.as_mut()).is_ready());
        assert_eq!(worker.requests.get(), 1);
        for receiver in [&mut prefetch_rx, &mut early_case_rx, &mut late_case_rx] {
            assert!(
                matches!(receiver.try_recv(), Ok(Some(Err(error))) if error == "fake worker reply")
            );
        }
    }

    #[test]
    fn concurrent_matching_preview_callers_issue_one_worker_request() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker, PreviewPcbJob>::default();
        let (mut background, mut background_rx) = preview_job(&accepted, &scope.board_id, None);
        let (mut foreground, mut foreground_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
        background.cache_key = Some([7; 32]);
        foreground.cache_key = background.cache_key;
        let ready = Cell::new(false);
        let worker = lane
            .acquire_worker(accepted.session_epoch, || Ok(FakeWorker::new(1)))
            .unwrap();
        assert!(lane.submit(false, background));
        let mut task = pin!(lane.drain(async |_, _| worker.resolve(&ready).await));
        assert!(poll_once(task.as_mut()).is_pending());
        assert!(lane.submit(true, foreground));
        assert!(lane.has_foreground());

        ready.set(true);
        assert!(poll_once(task.as_mut()).is_ready());
        assert_eq!(worker.requests.get(), 1);
        for receiver in [&mut background_rx, &mut foreground_rx] {
            assert!(
                matches!(receiver.try_recv(), Ok(Some(Err(error))) if error == "fake worker reply")
            );
        }
    }

    #[test]
    fn foreground_mechanical_joins_matching_in_flight_job_and_retires_with_epoch() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker, MechanicalRequestJob>::default();
        let (background, _background_rx) = mech_job(&accepted, &scope);
        let (foreground, mut foreground_rx) = mech_job(&accepted, &scope);
        let other_scope = Scope {
            instance_id: Some("other".into()),
            ..scope.clone()
        };
        let (other, mut other_rx) = mech_job(&accepted, &other_scope);

        assert!(lane.submit(false, background));
        let mut task = pin!(lane.drain(async |_, _| pending().await));
        assert!(poll_once(task.as_mut()).is_pending());
        assert!(!lane.has_foreground());
        assert!(lane.submit(true, foreground));
        assert!(lane.in_flight_foreground());
        assert!(lane.submit(true, other));

        lane.retire_other_project(Some(accepted.session_epoch));
        assert!(matches!(foreground_rx.try_recv(), Ok(None)));
        assert!(matches!(other_rx.try_recv(), Ok(None)));
        lane.retire_other_project(Some(SessionEpoch(accepted.session_epoch.0 + 1)));
        assert!(foreground_rx.try_recv().is_err());
        assert!(other_rx.try_recv().is_err());
        assert!(!lane.has_foreground());
    }

    #[test]
    fn companion_half_queues_beside_the_current_mechanical_request() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker, MechanicalRequestJob>::default();
        let other = Scope {
            instance_id: Some("other".into()),
            ..scope.clone()
        };
        let (primary, mut primary_rx) = mech_job(&accepted, &scope);
        let (mut companion, mut companion_rx) = mech_job(&accepted, &other);
        companion.companion = true;
        assert!(lane.submit(true, primary));
        assert!(lane.submit(true, companion));
        assert!(matches!(primary_rx.try_recv(), Ok(None)));

        // A newer request replaces only its own kind.
        let (mut newer, _newer_rx) = mech_job(&accepted, &other);
        newer.companion = true;
        assert!(lane.submit(true, newer));
        assert!(companion_rx.try_recv().is_err());
        assert!(matches!(primary_rx.try_recv(), Ok(None)));
    }

    #[test]
    fn parametric_preview_does_not_supersede_mechanical_and_supersedes_only_parametric() {
        use boardstudio_core_mechanical::mechanical::preview::MechanicalPreviewPatch;

        let (_, accepted, scope) = opened_session();
        let lanes = WorkerLanes::<FakeWorker>::default();
        let (mech, mut mech_rx) = mech_job(&accepted, &scope);
        let (p1_tx, mut p1_rx) = oneshot::channel();
        let (p2_tx, mut p2_rx) = oneshot::channel();
        let p1 = ParametricPreviewJob {
            accepted: accepted.clone(),
            scope: scope.clone(),
            patch: MechanicalPreviewPatch::WallThickness(2.0),
            seq: 1,
            reply: p1_tx,
        };
        let p2 = ParametricPreviewJob {
            accepted: accepted.clone(),
            scope: scope.clone(),
            patch: MechanicalPreviewPatch::WallThickness(3.0),
            seq: 2,
            reply: p2_tx,
        };

        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::Mechanical(mech))
        );
        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::ParametricPreview(p1))
        );
        assert!(
            lanes
                .mechanical
                .submit(true, MechanicalLaneJob::ParametricPreview(p2))
        );
        assert!(matches!(mech_rx.try_recv(), Ok(None)));
        assert!(p1_rx.try_recv().is_err());

        crate::test_support::block_on(lanes.mechanical.drain(async |job, _| match job {
            MechanicalLaneJob::Mechanical(_) => {
                MechanicalLaneReply::Mechanical(Err("mech done".into()))
            }
            MechanicalLaneJob::ParametricPreview(req) => {
                MechanicalLaneReply::ParametricPreview(Ok(crate::runtime::ParametricPreviewFrame {
                    scope: req.scope.clone(),
                    base_revision: req.accepted.document.revision,
                    seq: req.seq,
                    bodies: Vec::new(),
                    battery: None,
                    battery_pose: None,
                    stack: Vec::new(),
                    blocked: false,
                    summary_diagnostic: None,
                }))
            }
        }));
        assert_eq!(mech_rx.try_recv().unwrap(), Some(Err("mech done".into())));
        assert_eq!(p2_rx.try_recv().unwrap().unwrap().unwrap().seq, 2);
    }

    #[test]
    fn joined_background_mechanical_alerts_only_when_foreground_and_current() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker, MechanicalRequestJob>::default();
        let (background, _background_rx) = mech_job(&accepted, &scope);
        let (foreground, _foreground_rx) = mech_job(&accepted, &scope);
        assert!(lane.submit(false, background));
        let mut task = pin!(lane.drain(async |_, _| pending().await));
        assert!(poll_once(task.as_mut()).is_pending());
        let reply_alert =
            |current| mechanical_reply_error_alert(false, lane.in_flight_foreground(), current);
        assert_eq!(reply_alert(true), None);

        assert!(lane.submit(true, foreground));
        assert_eq!(
            reply_alert(true),
            Some("Could not resolve the accepted Case")
        );
        assert_eq!(reply_alert(false), None);

        lane.retire_other_project(Some(SessionEpoch(accepted.session_epoch.0 + 1)));
        assert_eq!(reply_alert(true), None);
    }

    #[test]
    fn parametric_preview_supersedes_queued_requests_and_preserves_accepted_state_and_caches() {
        use crate::test_support::{
            in_process_support::board_document, new_native_runtime,
            project_name_test_support::open_document,
        };
        use boardstudio_core_mechanical::mechanical::preview::MechanicalPreviewPatch;
        use boardstudio_web_host::cad_jobs::CadBodyMesh;

        crate::platform::clear_detached();
        let runtime = new_native_runtime();
        crate::test_support::block_on(open_document(&runtime, board_document()));
        let accepted = runtime.accepted_snapshot().unwrap();
        let scope = runtime.scope().unwrap();
        let (before_token, before_rev, before_doc_ptr, before_durability) =
            runtime.with_model(|m| {
                let acc = m.accepted.as_ref().unwrap();
                (
                    acc.token,
                    acc.document.revision,
                    std::sync::Arc::as_ptr(&acc.document),
                    m.durability.clone(),
                )
            });

        let executed = Rc::new(RefCell::new(Vec::<(MechanicalPreviewPatch, u64)>::new()));
        let executed_ref = executed.clone();
        runtime.set_parametric_preview_executor_test(Rc::new(move |acc, sc, patch, seq| {
            executed_ref.borrow_mut().push((patch, seq));
            Box::pin(async move {
                Ok(crate::runtime::ParametricPreviewFrame {
                    scope: sc,
                    base_revision: acc.document.revision,
                    seq,
                    bodies: vec![CadBodyMesh {
                        id: "bottom".into(),
                        name: "Bottom".into(),
                        positions: vec![0.0; 9].into(),
                        normals: vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0].into(),
                        edge_starts: None,
                        edge_ends: None,
                    }],
                    battery: None,
                    battery_pose: None,
                    stack: Vec::new(),
                    blocked: false,
                    summary_diagnostic: None,
                })
            })
        }));

        let mut first = pin!(runtime.request_parametric_preview(
            accepted.clone(),
            scope.clone(),
            MechanicalPreviewPatch::WallThickness(2.5),
        ));
        let mut second = pin!(runtime.request_parametric_preview(
            accepted.clone(),
            scope.clone(),
            MechanicalPreviewPatch::WallThickness(3.5),
        ));
        assert!(poll_once(first.as_mut()).is_pending());
        assert!(poll_once(second.as_mut()).is_pending());

        crate::platform::poll_detached();
        let Poll::Ready(first_res) = poll_once(first.as_mut()) else {
            panic!("first request should settle");
        };
        let Poll::Ready(second_res) = poll_once(second.as_mut()) else {
            panic!("second request should settle");
        };

        let first_err = first_res.unwrap_err();
        assert!(first_err.contains("superseded"), "{first_err}");
        let frame = second_res.expect("latest request resolves Ok");
        assert_eq!(frame.seq, 2);
        assert_eq!(frame.base_revision, before_rev);
        assert_eq!(frame.bodies.len(), 1);
        assert_eq!(
            executed.borrow().as_slice(),
            &[(MechanicalPreviewPatch::WallThickness(3.5), 2)]
        );

        // Zero mutation of accepted state, undo history, durability, or warm caches.
        runtime.with_model(|m| {
            let acc = m.accepted.as_ref().unwrap();
            assert_eq!(acc.token, before_token);
            assert_eq!(acc.document.revision, before_rev);
            assert_eq!(std::sync::Arc::as_ptr(&acc.document), before_doc_ptr);
            assert_eq!(m.durability, before_durability);
        });
        assert!(runtime.undo().is_err());
        assert!(runtime.cad_scene().is_none());
        assert!(crate::captured_case::try_resolved_mechanical_cached(&accepted, &scope).is_none());
    }

    #[test]
    fn parametric_preview_coalesces_backlog_in_flight_and_guards_revision_changes() {
        use crate::test_support::{
            in_process_support::board_document, new_native_runtime,
            project_name_test_support::open_document,
        };
        use boardstudio_core_mechanical::mechanical::preview::MechanicalPreviewPatch;

        crate::platform::clear_detached();
        let runtime = new_native_runtime();
        crate::test_support::block_on(open_document(&runtime, board_document()));
        let accepted = runtime.accepted_snapshot().unwrap();
        let scope = runtime.scope().unwrap();

        let gates: Rc<RefCell<Vec<oneshot::Receiver<u64>>>> = Rc::default();
        let (tx1, rx1) = oneshot::channel();
        let (tx3, rx3) = oneshot::channel();
        gates.borrow_mut().push(rx3);
        gates.borrow_mut().push(rx1);

        let seen = Rc::new(RefCell::new(Vec::<u64>::new()));
        let seen_ref = seen.clone();
        let gates_ref = gates.clone();
        runtime.set_parametric_preview_executor_test(Rc::new(move |_acc, sc, _patch, seq| {
            seen_ref.borrow_mut().push(seq);
            let gate = gates_ref.borrow_mut().pop();
            Box::pin(async move {
                let rev = match gate {
                    Some(rx) => rx.await.unwrap(),
                    None => 1,
                };
                Ok(crate::runtime::ParametricPreviewFrame {
                    scope: sc,
                    base_revision: rev,
                    seq,
                    bodies: Vec::new(),
                    battery: None,
                    battery_pose: None,
                    stack: Vec::new(),
                    blocked: false,
                    summary_diagnostic: None,
                })
            })
        }));

        let mut req1 = pin!(runtime.request_parametric_preview(
            accepted.clone(),
            scope.clone(),
            MechanicalPreviewPatch::TypingAngleDeg(3.0),
        ));
        assert!(poll_once(req1.as_mut()).is_pending());
        // Enter req1 on the worker lane (awaits rx1).
        crate::platform::poll_detached();
        assert_eq!(seen.borrow().as_slice(), &[1]);

        // Two rapid queued requests while req1 is in-flight: req2 is superseded by req3.
        let mut req2 = pin!(runtime.request_parametric_preview(
            accepted.clone(),
            scope.clone(),
            MechanicalPreviewPatch::TypingAngleDeg(5.0),
        ));
        let mut req3 = pin!(runtime.request_parametric_preview(
            accepted.clone(),
            scope.clone(),
            MechanicalPreviewPatch::TypingAngleDeg(7.0),
        ));
        assert!(poll_once(req2.as_mut()).is_pending());
        assert!(poll_once(req3.as_mut()).is_pending());

        // Complete req1 -> req1 resolves Ok(seq=1), req2 got superseded, req3 enters worker.
        tx1.send(accepted.document.revision).unwrap();
        crate::platform::poll_detached();
        let Poll::Ready(Ok(frame1)) = poll_once(req1.as_mut()) else {
            panic!("in-flight req1 should complete Ok");
        };
        assert_eq!(frame1.seq, 1);
        let Poll::Ready(Err(err2)) = poll_once(req2.as_mut()) else {
            panic!("queued req2 should be superseded");
        };
        assert!(err2.contains("superseded"), "{err2}");
        assert_eq!(seen.borrow().as_slice(), &[1, 3]);

        // Mismatched base_revision on reply is rejected by the revision guard.
        tx3.send(accepted.document.revision + 99).unwrap();
        crate::platform::poll_detached();
        let Poll::Ready(Err(err3)) = poll_once(req3.as_mut()) else {
            panic!("mismatched revision reply must be rejected");
        };
        assert!(err3.contains("revision"), "{err3}");

        // Committing a new revision invalidates any request for the prior snapshot.
        let _revised = runtime
            .commit_with("Advance revision", |_| {
                boardstudio_application::Resolution::submit(
                    vec![],
                    boardstudio_model::model::EditOperation::RenameProject {
                        name: "Updated".into(),
                    },
                )
            })
            .unwrap();
        let stale = crate::test_support::block_on(runtime.request_parametric_preview(
            accepted,
            scope,
            MechanicalPreviewPatch::TypingAngleDeg(4.0),
        ));
        assert!(stale.is_err());
    }
}
