use super::*;
use crate::mechanical_worker::{MechanicalRequestJob, PreviewPcbJob, WorkerJob};
#[cfg(target_arch = "wasm32")]
use crate::mechanical_worker::{MechanicalWorker, WorkerSlot};
use crate::types::PreviewPcbCaller;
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

type Resolution = Result<Rc<MechanicalAssembly>, String>;
type PreviewPcbResult = Result<PcbPreview, String>;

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
        self.mechanical_worker.worker.borrow().is_some()
    }

    /// Boot and park the mechanical worker in the background once the active
    /// workspace settles so the first Case visit avoids cold WASM startup.
    pub fn prewarm_mechanical_worker(&self) {
        if self.with_model(|model| model.lifecycle == Lifecycle::Closed) {
            return;
        }
        let mut slot = self.mechanical_worker.worker.borrow_mut();
        if slot.is_some() {
            return;
        }
        if let Ok(worker) = MechanicalWorker::new() {
            *slot = Some(WorkerSlot {
                in_flight_epoch: None,
                worker: Rc::new(worker),
            });
        }
    }

    fn ensure_worker_loop(self: &Rc<Self>) {
        let lane = &self.mechanical_worker;
        if lane.running.replace(true) {
            return;
        }
        let runtime = self.clone();
        crate::platform::spawn_detached(async move {
            let lane = &runtime.mechanical_worker;
            loop {
                let next = lane.pending.borrow_mut().pop_next();
                let Some(job) = next else {
                    break;
                };
                match job {
                    WorkerJob::Mechanical { foreground, job } => {
                        if job.reply.is_canceled() {
                            continue;
                        }
                        lane.begin_in_flight_mechanical(&job.accepted, &job.scope, foreground);
                        let result = runtime.resolve_mechanical_in_worker(&job, foreground).await;
                        let (_, joined) = lane.finish_in_flight_mechanical();
                        for waiter in joined {
                            let _ = waiter.send(result.clone());
                        }
                        let _ = job.reply.send(result);
                    }
                    WorkerJob::PreviewPcb { foreground, job } => {
                        if !job.is_still_current() {
                            continue;
                        }
                        lane.begin_in_flight_preview_pcb(
                            job.accepted.session_epoch,
                            job.cache_key,
                            foreground,
                        );
                        let result = runtime.run_pcb_preview_in_worker(&job, foreground).await;
                        let (_, joined) = lane.finish_in_flight_preview_pcb();
                        for waiter in joined {
                            let _ = waiter.send(result.clone());
                        }
                        let _ = job.reply.send(result);
                    }
                }
            }
            lane.in_flight_foreground.set(false);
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
        if let Err(reply) = self
            .mechanical_worker
            .try_join_in_flight_mechanical(&accepted, &scope, true, reply)
        {
            let _ = self.mechanical_worker.enqueue_mechanical(
                true,
                MechanicalRequestJob {
                    accepted: accepted.clone(),
                    scope: scope.clone(),
                    reply,
                },
            );
            self.ensure_worker_loop();
        }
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
            || self.mechanical_worker.has_foreground()
        {
            return;
        }
        let (reply, receive) = oneshot::channel();
        if let Err(reply) = self
            .mechanical_worker
            .try_join_in_flight_mechanical(&accepted, &scope, false, reply)
        {
            if !self.mechanical_worker.enqueue_mechanical(
                false,
                MechanicalRequestJob {
                    accepted,
                    scope,
                    reply,
                },
            ) {
                return;
            }
            self.ensure_worker_loop();
        }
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
        let reply = match cache_key {
            Some(key) => self
                .mechanical_worker
                .try_join_in_flight_preview_pcb(accepted.session_epoch, key, true, reply)
                .err(),
            None => Some(reply),
        };
        if let Some(reply) = reply {
            let _ = self.mechanical_worker.enqueue_preview_pcb(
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
            self.ensure_worker_loop();
        }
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
        if self.mechanical_worker.has_foreground() {
            return Err("Foreground mechanical work is active".into());
        }
        let (reply, receive) = oneshot::channel();
        let reply = match cache_key {
            Some(key) => self
                .mechanical_worker
                .try_join_in_flight_preview_pcb(accepted.session_epoch, key, false, reply)
                .err(),
            None => Some(reply),
        };
        if let Some(reply) = reply {
            if !self.mechanical_worker.enqueue_preview_pcb(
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
                return Err("Foreground mechanical work is active".into());
            }
            self.ensure_worker_loop();
        }
        receive
            .await
            .map_err(|_| "PCB preview prefetch was superseded".to_owned())?
    }

    async fn call_worker_json<Resp: serde::de::DeserializeOwned>(
        &self,
        session_epoch: boardstudio_application::SessionEpoch,
        (encode_span, rtt_span, decode_span): (&'static str, &'static str, &'static str),
        decode_error: &'static str,
        alert_on_reply_error: impl Fn() -> Option<&'static str>,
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
            let worker = self
                .mechanical_worker
                .acquire_worker(session_epoch, MechanicalWorker::new)?;
            let reply = worker.resolve(bytes).await;
            (worker, reply)
        };
        let rtt_end = crate::perf::now();
        self.mechanical_worker.finish_worker(&worker, reply.is_ok());
        // The worker handles one frame at a time. Reject superseded replies before
        // copying them into page WASM or decoding them. A still-current result
        // can also satisfy Export if the Case component unmounted in the meantime.
        ensure_current()?;
        let buffer = reply.inspect_err(|error| {
            if let Some(prefix) = alert_on_reply_error() {
                self.alert(format!("{prefix}: {error}"));
            }
        })?;
        let response = {
            let _span = crate::perf::PerfSpan::new(decode_span);
            let bytes = Uint8Array::new(buffer.as_ref()).to_vec();
            serde_json::from_slice(&bytes).map_err(|error| {
                self.mechanical_worker.finish_worker(&worker, false);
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
        let (resolution, rtt_start, rtt_end): (MechanicalResolution, f64, f64) = self
            .call_worker_json(
                accepted.session_epoch,
                ("bs:mech_encode", "bs:mech_rtt", "bs:mech_decode"),
                "Invalid mechanical worker output",
                || {
                    mechanical_reply_error_alert(
                        foreground,
                        self.mechanical_worker.in_flight_foreground.get(),
                        foreground
                            || self
                                .ensure_accepted_mechanical_source_current(accepted, scope)
                                .is_ok(),
                    )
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
        let (preview, _, _): (PcbPreview, f64, f64) = self
            .call_worker_json(
                accepted.session_epoch,
                (
                    "bs:preview_pcb_encode",
                    "bs:preview_pcb_worker_rtt",
                    "bs:preview_pcb_decode",
                ),
                "Invalid mechanical worker PCB preview output",
                || None,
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
    use crate::mechanical_worker::{MechanicalWorkerPort, WorkerLane};
    use crate::test_support::in_process_support::opened_session;
    use boardstudio_application::SessionEpoch;
    use std::cell::Cell;

    struct FakeWorker {
        id: usize,
        aborted: Cell<bool>,
    }

    impl FakeWorker {
        fn new(id: usize) -> Self {
            Self {
                id,
                aborted: Cell::new(false),
            }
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
        let lane = WorkerLane::<FakeWorker>::default();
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
        assert!(lane.enqueue_mechanical(true, job));
        lane.retire_other_project(None);
        assert!(rx.try_recv().is_err());
        assert!(lane.pending.borrow_mut().pop_next().is_none());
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
        let lane = WorkerLane::<FakeWorker>::default();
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
    fn foreground_requests_preempt_background_prefetch_and_never_get_overwritten() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();

        // Background mechanical prefetch is superseded by foreground mechanical.
        let (bg_job, mut bg_mech_rx) = mech_job(&accepted, &scope);
        assert!(lane.enqueue_mechanical(false, bg_job));
        let (fg_job, _fg_mech_rx) = mech_job(&accepted, &scope);
        assert!(lane.enqueue_mechanical(true, fg_job));
        assert!(bg_mech_rx.try_recv().is_err());
        assert!(lane.has_foreground());

        // Background prefetches never overwrite or queue behind pending foreground work.
        assert!(!lane.enqueue_mechanical(false, mech_job(&accepted, &scope).0));
        assert!(!lane.enqueue_preview_pcb(false, preview_job(&accepted, &scope.board_id, None).0));

        // Foreground PreviewPcb coexists with foreground Mechanical without clobbering it.
        assert!(lane.enqueue_preview_pcb(
            true,
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case)).0,
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::Mechanical {
                foreground: true,
                ..
            })
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::PreviewPcb {
                foreground: true,
                ..
            })
        ));
        assert!(lane.pending.borrow_mut().pop_next().is_none());

        // Foreground work also skips background enqueue while in_flight_foreground is true.
        lane.in_flight_foreground.set(true);
        assert!(!lane.enqueue_preview_pcb(false, preview_job(&accepted, &scope.board_id, None).0));
        lane.in_flight_foreground.set(false);

        // Background PreviewPcb yields to a later foreground Mechanical request.
        assert!(lane.enqueue_preview_pcb(false, preview_job(&accepted, &scope.board_id, None).0));
        assert!(lane.enqueue_mechanical(true, mech_job(&accepted, &scope).0));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::Mechanical {
                foreground: true,
                ..
            })
        ));
        assert!(matches!(
            lane.pending.borrow_mut().pop_next(),
            Some(WorkerJob::PreviewPcb {
                foreground: false,
                ..
            })
        ));
    }

    #[test]
    fn retire_other_project_clears_foreground_and_background_queues() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();

        for (foreground, caller, other_epoch) in [
            (false, None, None),
            (
                true,
                Some(PreviewPcbCaller::Layout),
                Some(SessionEpoch(accepted.session_epoch.0 + 1)),
            ),
        ] {
            let (mech, mut mech_rx) = mech_job(&accepted, &scope);
            let (pcb, mut pcb_rx) = preview_job(&accepted, &scope.board_id, caller);
            assert!(lane.enqueue_mechanical(foreground, mech));
            assert!(lane.enqueue_preview_pcb(foreground, pcb));

            lane.retire_other_project(Some(accepted.session_epoch));
            if foreground {
                assert!(lane.has_foreground());
            } else {
                assert!(lane.pending.borrow().background_mechanical.is_some());
                assert!(lane.pending.borrow().background_preview_pcb.is_some());
            }

            lane.retire_other_project(other_epoch);
            assert!(!lane.has_foreground());
            assert!(lane.pending.borrow_mut().pop_next().is_none());
            assert!(mech_rx.try_recv().is_err());
            assert!(pcb_rx.try_recv().is_err());
        }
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
    fn concurrent_foreground_preview_pcb_requests_dedupe_per_caller_and_prune_stale() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();
        let (mut layout1_job, mut layout1_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Layout));
        layout1_job.request.snapshot_token = "layout-nudge-1".into();
        layout1_job.cache_key = Some([1; 32]);
        layout1_job.is_current = Some(Rc::new(|| true));

        let (mut layout2_job, mut layout2_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Layout));
        layout2_job.request.snapshot_token = "layout-nudge-2".into();
        layout2_job.cache_key = Some([3; 32]);
        layout2_job.is_current = Some(Rc::new(|| true));

        let case_live = Rc::new(Cell::new(true));
        let (mut case_job, mut case_rx) =
            preview_job(&accepted, &scope.board_id, Some(PreviewPcbCaller::Case));
        case_job.request.snapshot_token = "case-preview".into();
        case_job.cache_key = Some([2; 32]);
        case_job.is_current = Some({
            let case_live = case_live.clone();
            Rc::new(move || case_live.get())
        });

        assert!(lane.enqueue_preview_pcb(true, layout1_job));
        assert!(lane.enqueue_preview_pcb(true, case_job));
        // Distinct callers coexist without superseding each other.
        assert!(matches!(layout1_rx.try_recv(), Ok(None)));
        assert!(matches!(case_rx.try_recv(), Ok(None)));

        // A second Layout request supersedes the queued Layout nudge while
        // preserving the live Case request.
        assert!(lane.enqueue_preview_pcb(true, layout2_job));
        assert!(layout1_rx.try_recv().is_err());
        assert!(matches!(layout2_rx.try_recv(), Ok(None)));
        assert!(matches!(case_rx.try_recv(), Ok(None)));

        // Marking the Case lease stale makes `is_still_current()` false even
        // while `case_rx` is still held alive by the awaiting future.
        case_live.set(false);
        let first = lane.pending.borrow_mut().pop_next();
        let second = lane.pending.borrow_mut().pop_next();
        assert!(matches!(
            first,
            Some(WorkerJob::PreviewPcb {
                foreground: true,
                ref job
            }) if job.request.snapshot_token == "case-preview" && !job.is_still_current()
        ));
        assert!(matches!(
            second,
            Some(WorkerJob::PreviewPcb {
                foreground: true,
                ref job
            }) if job.request.snapshot_token == "layout-nudge-2" && job.is_still_current()
        ));
        assert!(lane.pending.borrow_mut().pop_next().is_none());
    }

    #[test]
    fn canceled_background_preview_pcb_is_observable_before_dispatch_and_retains_cache_key() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();
        let (mut bg_job, bg_rx) = preview_job(&accepted, &scope.board_id, None);
        let cache_key = [7_u8; 32];
        bg_job.cache_key = Some(cache_key);
        assert!(lane.enqueue_preview_pcb(false, bg_job));
        drop(bg_rx);
        let popped = lane.pending.borrow_mut().pop_next();
        assert!(matches!(
            popped,
            Some(WorkerJob::PreviewPcb {
                foreground: false,
                ref job
            }) if !job.is_still_current() && job.cache_key == Some(cache_key)
        ));
    }

    #[test]
    fn foreground_request_joins_matching_in_flight_background_mechanical_job() {
        let (_, accepted, scope) = opened_session();
        let lane = WorkerLane::<FakeWorker>::default();

        // Start a background mechanical job and pop it into flight.
        let (bg_job, mut bg_rx) = mech_job(&accepted, &scope);
        assert!(lane.enqueue_mechanical(false, bg_job));
        let popped = lane.pending.borrow_mut().pop_next();
        let Some(WorkerJob::Mechanical {
            foreground: false,
            job: active_job,
        }) = popped
        else {
            panic!("expected background mechanical job");
        };
        lane.begin_in_flight_mechanical(&active_job.accepted, &active_job.scope, false);
        assert!(!lane.has_foreground());

        // A matching foreground request joins the in-flight job instead of
        // enqueuing a duplicate job, and upgrades in_flight_foreground.
        let (fg_reply, mut fg_rx) = oneshot::channel();
        assert!(
            lane.try_join_in_flight_mechanical(&accepted, &scope, true, fg_reply)
                .is_ok()
        );
        assert!(lane.has_foreground());
        assert!(lane.pending.borrow_mut().pop_next().is_none());

        // Mismatched scope does not join and must enqueue separately.
        let other_scope = Scope {
            instance_id: Some("other".into()),
            ..scope.clone()
        };
        let (other_reply, _other_rx) = oneshot::channel();
        let returned = lane
            .try_join_in_flight_mechanical(&accepted, &other_scope, true, other_reply)
            .expect_err("mismatched scope should not join");
        assert!(lane.enqueue_mechanical(
            true,
            MechanicalRequestJob {
                accepted: accepted.clone(),
                scope: other_scope,
                reply: returned,
            },
        ));
        assert!(lane.pending.borrow_mut().pop_next().is_some());

        // Completing the in-flight job fans out the result to joined waiters
        // and reports that the run was upgraded to foreground.
        let (was_foreground, joined) = lane.finish_in_flight_mechanical();
        assert!(was_foreground);
        assert!(!lane.in_flight_foreground.get());
        assert_eq!(joined.len(), 1);
        let err_result: Resolution = Err("boom".into());
        for waiter in joined {
            let _ = waiter.send(err_result.clone());
        }
        let _ = active_job.reply.send(err_result);
        assert_eq!(bg_rx.try_recv().unwrap(), Some(Err("boom".into())));
        assert_eq!(fg_rx.try_recv().unwrap(), Some(Err("boom".into())));

        // Retiring another project drops joined waiters for the old epoch.
        lane.begin_in_flight_mechanical(&accepted, &scope, false);
        let (joined_reply, mut joined_rx) = oneshot::channel();
        assert!(
            lane.try_join_in_flight_mechanical(&accepted, &scope, true, joined_reply)
                .is_ok()
        );
        lane.retire_other_project(Some(accepted.session_epoch));
        assert!(matches!(joined_rx.try_recv(), Ok(None)));
        lane.retire_other_project(Some(SessionEpoch(accepted.session_epoch.0 + 1)));
        assert!(joined_rx.try_recv().is_err());
        assert!(!lane.has_foreground());
        assert!(!lane.in_flight_foreground.get());
        let (was_foreground, remaining) = lane.finish_in_flight_mechanical();
        assert!(!was_foreground);
        assert!(remaining.is_empty());
    }

    #[test]
    fn joined_background_mechanical_alerts_only_when_foreground_and_current() {
        use crate::test_support::{
            in_process_support::board_document, new_native_runtime,
            project_name_test_support::open_document,
        };

        let runtime = new_native_runtime();
        crate::test_support::block_on(open_document(&runtime, board_document()));
        let scope = runtime.scope().unwrap();
        let accepted = runtime.accepted_snapshot().unwrap();
        let lane = WorkerLane::<FakeWorker>::default();

        assert_eq!(
            mechanical_reply_error_alert(
                false,
                lane.in_flight_foreground.get(),
                runtime
                    .ensure_accepted_mechanical_source_current(&accepted, &scope)
                    .is_ok(),
            ),
            None
        );

        lane.begin_in_flight_mechanical(&accepted, &scope, false);
        let (fg_reply, _fg_rx) = oneshot::channel();
        assert!(
            lane.try_join_in_flight_mechanical(&accepted, &scope, true, fg_reply)
                .is_ok()
        );
        // Active foreground join on current Case source raises the alert prefix on reply error.
        assert_eq!(
            mechanical_reply_error_alert(
                false,
                lane.in_flight_foreground.get(),
                runtime
                    .ensure_accepted_mechanical_source_current(&accepted, &scope)
                    .is_ok(),
            ),
            Some("Could not resolve the accepted Case")
        );

        // Switching scope away from the joined Case source suppresses spurious background alerts.
        let other_scope = Scope {
            instance_id: Some("other".into()),
            ..scope.clone()
        };
        assert_eq!(
            mechanical_reply_error_alert(
                false,
                lane.in_flight_foreground.get(),
                runtime
                    .ensure_accepted_mechanical_source_current(&accepted, &other_scope)
                    .is_ok(),
            ),
            None
        );

        // Retiring the project clears `in_flight_foreground` as well as joined waiters.
        lane.retire_other_project(Some(SessionEpoch(accepted.session_epoch.0 + 1)));
        assert!(!lane.has_foreground());
        assert_eq!(
            mechanical_reply_error_alert(
                false,
                lane.in_flight_foreground.get(),
                runtime
                    .ensure_accepted_mechanical_source_current(&accepted, &scope)
                    .is_ok(),
            ),
            None
        );
    }
}
