use super::*;
#[cfg(any(target_arch = "wasm32", test))]
use crate::mechanical_worker::{MechanicalRequestJob, PreviewPcbJob, PreviewPcbResult, Resolution};
#[cfg(target_arch = "wasm32")]
use crate::mechanical_worker::{MechanicalWorker, WorkerJob, WorkerLane};
#[cfg(any(target_arch = "wasm32", test))]
use crate::types::PreviewPcbCaller;
#[cfg(any(target_arch = "wasm32", test))]
use futures_channel::oneshot;
#[cfg(target_arch = "wasm32")]
use {
    boardstudio_web_host::accepted_mechanical::{MechanicalResolution, MechanicalWorkerFrame},
    boardstudio_web_host::cad_jobs::{
        captured_case_inputs_cached, mechanical_request, publish_mechanical_resolution,
        try_resolved_mechanical_cached,
    },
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

    /// Boot and park the mechanical worker in the background once the active
    /// workspace settles so the first Case visit avoids cold WASM startup.
    pub fn prewarm_mechanical_worker(&self) {
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) {
            return;
        }
        self.worker_lanes
            .mechanical
            .prewarm_worker(MechanicalWorker::new);
    }

    fn ensure_mechanical_worker_loop(self: &Rc<Self>) {
        if self.worker_lanes.mechanical.running.replace(true) {
            return;
        }
        let runtime = self.clone();
        crate::platform::spawn_detached(async move {
            let lane = &runtime.worker_lanes.mechanical;
            lane.drain(async |job, foreground| {
                runtime.resolve_mechanical_in_worker(job, foreground).await
            })
            .await;
            lane.running.set(false);
        });
    }

    fn ensure_pcb_preview_worker_loop(self: &Rc<Self>) {
        if self.worker_lanes.preview.running.replace(true) {
            return;
        }
        let runtime = self.clone();
        crate::platform::spawn_detached(async move {
            let lane = &runtime.worker_lanes.preview;
            lane.drain(async |job, foreground| {
                runtime.run_pcb_preview_in_worker(job, foreground).await
            })
            .await;
            lane.running.set(false);
        });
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
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: scope.clone(),
                reply,
            },
        );
        self.ensure_mechanical_worker_loop();
        let assembly = receive
            .await
            .map_err(|_| "Mechanical request was superseded".to_owned())??;
        self.ensure_accepted_mechanical_source_current(&accepted, &scope)?;
        Ok(assembly)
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
            MechanicalRequestJob {
                accepted,
                scope,
                reply,
            },
        ) {
            return;
        }
        self.ensure_mechanical_worker_loop();
        let _ = receive.await;
    }

    pub(in crate::runtime) async fn resolve_pcb_preview_in_worker(
        self: &Rc<Self>,
        accepted: AcceptedSnapshot,
        request: PrepareExportRequest,
        cache_key: Option<[u8; 32]>,
        caller: PreviewPcbCaller,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> PreviewPcbResult {
        self.ensure_preview_pcb_project_current(&accepted)?;
        if !is_current() {
            return Err("Accepted board preview source became stale".into());
        }
        let (reply, receive) = oneshot::channel();
        self.worker_lanes.preview.submit(
            true,
            PreviewPcbJob {
                accepted,
                request,
                cache_key,
                caller: Some(caller),
                is_current: Some(is_current),
                reply,
            },
        );
        self.ensure_pcb_preview_worker_loop();
        receive
            .await
            .map_err(|_| "PCB preview request was superseded".to_owned())?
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
                caller: None,
                is_current: None,
                reply,
            },
        ) {
            return Err("Foreground PCB preview is active".into());
        }
        self.ensure_pcb_preview_worker_loop();
        receive
            .await
            .map_err(|_| "PCB preview prefetch was superseded".to_owned())?
    }

    async fn call_worker_json<J: WorkerJob, Resp: serde::de::DeserializeOwned>(
        lane: &WorkerLane<MechanicalWorker, J>,
        session_epoch: boardstudio_application::SessionEpoch,
        (encode_span, rtt_span, decode_span): (&'static str, &'static str, &'static str),
        decode_error: &'static str,
        alert_on_reply_error: impl Fn(&str),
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
            let reply = worker.resolve(bytes).await;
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
        let ensure_current = || {
            if foreground {
                self.ensure_accepted_mechanical_source_current(accepted, scope)
            } else {
                self.ensure_accepted_mechanical_project_current(accepted)
            }
        };
        ensure_current()?;
        if let Some((assembly, _)) = try_resolved_mechanical_cached(accepted, scope) {
            return Ok(assembly);
        }
        let (resolution, rtt_start, rtt_end): (MechanicalResolution, f64, f64) =
            Self::call_worker_json(
                &self.worker_lanes.mechanical,
                accepted.session_epoch,
                ("bs:mech_encode", "bs:mech_rtt", "bs:mech_decode"),
                "Invalid mechanical worker output",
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
                                stage_cursor = stage_end;
                            }
                        }
                    }
                    cursor = end;
                }
            }
        }
        publish_mechanical_resolution(accepted, scope, resolution)
            .map(|(assembly, _)| assembly)
            .map_err(|error| format!("{error:?}"))
    }

    async fn run_pcb_preview_in_worker(
        &self,
        job: &PreviewPcbJob,
        foreground: bool,
    ) -> PreviewPcbResult {
        let accepted = &job.accepted;
        let request = &job.request;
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
        if let Some(cache_key) = job.cache_key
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
            ),
            "Invalid mechanical worker PCB preview output",
            |_| {},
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
            job.cache_key,
            request.expected_revision,
            &preview,
        );
        Ok(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mechanical_worker::{MechanicalWorkerPort, WorkerLane, WorkerLanes};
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
                reply,
            },
            rx,
        )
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
        assert!(lanes.mechanical.submit(false, bg_job));
        assert!(lanes.mechanical.submit(true, fg_job));
        assert!(bg_mech_rx.try_recv().is_err());
        assert!(
            !lanes
                .mechanical
                .submit(false, mech_job(&accepted, &scope).0)
        );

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
        assert!(lanes.mechanical.submit(true, mechanical));
        let mut mechanical_task = pin!(lanes.mechanical.drain(async |job, _| {
            let worker = lanes
                .mechanical
                .acquire_worker(job.accepted.session_epoch, || Ok(FakeWorker::new(1)))?;
            worker.resolve(&mechanical_ready).await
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
        assert!(lanes.mechanical.submit(true, active_mechanical));
        assert!(lanes.preview.submit(false, active_preview));
        let mut mechanical_task = pin!(
            lanes
                .mechanical
                .drain(async |_, _| mechanical.resolve(&ready).await)
        );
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
        assert!(lanes.mechanical.submit(true, queued_mechanical));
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
}
