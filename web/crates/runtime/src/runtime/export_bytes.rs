//! STEP, keycap STL and firmware artifact bytes.
use super::*;
use crate::keycap_package::{KeycapPackageGroup, KeycapPackageMember};
use boardstudio_model::model::{KeycapMount, KeycapProfile, Pose2, Side, Vec2};
use std::cmp::Reverse;
use std::collections::BTreeMap;

const PARALLEL_KEYCAPS_PRINT_MIN_CAPS: usize = 16;
const EXPORT_HELPER_READY_GRACE_MS: u32 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct KeycapGeometryKey {
    profile: u8,
    mount: u8,
    row: u8,
    size: [u64; 2],
    top_size: [u64; 2],
    height: u64,
    tilt: u64,
    dish_depth: u64,
    spherical: bool,
    wall_thickness: u64,
}

impl KeycapGeometryKey {
    fn from_spec(spec: &KeycapSpec) -> Self {
        // Exhaustive destructure so adding any geometry-affecting field to
        // `KeycapSpec` fails to compile instead of silently merging caps.
        let KeycapSpec {
            id: _,
            reference: _,
            profile,
            mount,
            row,
            size,
            top_size,
            height,
            tilt,
            dish_depth,
            spherical,
            wall_thickness,
            pose: _,
            side: _,
            z: _,
            travel: _,
            legend: _,
            color: _,
            legend_color: _,
        } = *spec;
        let f64_key = |value: f64| if value == 0.0 { 0 } else { value.to_bits() };
        let profile = match profile {
            KeycapProfile::Cherry => 0,
            KeycapProfile::Oem => 1,
            KeycapProfile::Dcs => 2,
            KeycapProfile::Dsa => 3,
            KeycapProfile::Sa => 4,
            KeycapProfile::HiPro => 5,
            KeycapProfile::G20 => 6,
            KeycapProfile::Choc => 7,
        };
        let mount = match mount {
            KeycapMount::Mx => 0,
            KeycapMount::ChocV1 => 1,
            KeycapMount::ChocV2 => 2,
            KeycapMount::Alps => 3,
        };
        Self {
            profile,
            mount,
            row,
            size: [f64_key(size.x), f64_key(size.y)],
            top_size: [f64_key(top_size.x), f64_key(top_size.y)],
            height: f64_key(height),
            tilt: f64_key(tilt),
            dish_depth: f64_key(dish_depth),
            spherical,
            wall_thickness: f64_key(wall_thickness),
        }
    }
}

/// Groups keycaps deterministically (first-appearance order) by printable geometry key
/// so each unique blank keycap shape is built once and emitted as a single STL with its
/// member keys and quantity recorded in `keycaps.json`.
fn deduplicate_keycaps_for_print(specs: Vec<KeycapSpec>) -> Vec<KeycapPackageGroup> {
    let mut group_index_by_key = BTreeMap::<KeycapGeometryKey, usize>::new();
    let mut groups = Vec::<KeycapPackageGroup>::new();
    for spec in specs {
        let key = KeycapGeometryKey::from_spec(&spec);
        let member = KeycapPackageMember {
            id: spec.id.clone(),
            reference: spec.reference.clone(),
        };
        if let Some(&group_idx) = group_index_by_key.get(&key) {
            groups[group_idx].keys.push(member);
        } else {
            let group_idx = groups.len();
            let mut representative = spec;
            // Printable STLs are cap-local and blank so every unique type sits flat on the bed.
            representative.pose = Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            };
            representative.side = Side::Front;
            representative.z = 0.0;
            representative.legend.clear();
            group_index_by_key.insert(key, group_idx);
            groups.push(KeycapPackageGroup {
                representative,
                keys: vec![member],
            });
        }
    }
    groups
}

/// Groups keycaps by geometry key so no two workers rebuild the same `shell ∪ stem` solid,
/// and assigns groups longest-first.
fn partition_keycaps_print_batches(specs: &[KeycapSpec], max_workers: usize) -> Vec<Vec<usize>> {
    if specs.is_empty() {
        return Vec::new();
    }
    if specs.len() < PARALLEL_KEYCAPS_PRINT_MIN_CAPS || max_workers <= 1 {
        return vec![(0..specs.len()).collect()];
    }

    let mut groups = BTreeMap::<KeycapGeometryKey, (Vec<usize>, usize)>::new();
    for (index, spec) in specs.iter().enumerate() {
        let (indices, weight) = groups
            .entry(KeycapGeometryKey::from_spec(spec))
            .or_default();
        indices.push(index);
        *weight += 1 + usize::from(spec.dish_depth > 0.0) + usize::from(spec.spherical);
    }

    let worker_count = max_workers.min(groups.len()).max(1);
    if worker_count <= 1 {
        return vec![(0..specs.len()).collect()];
    }

    let mut ordered_groups: Vec<_> = groups.into_values().collect();
    ordered_groups.sort_by_key(|(_, weight)| Reverse(*weight));

    let mut worker_loads = vec![0usize; worker_count];
    let mut batches = vec![Vec::new(); worker_count];
    for (indices, weight) in ordered_groups {
        let mut best_slot = 0usize;
        for slot in 1..worker_count {
            if worker_loads[slot] < worker_loads[best_slot] {
                best_slot = slot;
            }
        }
        batches[best_slot].extend(indices);
        worker_loads[best_slot] += weight;
    }
    for batch in &mut batches {
        batch.sort_unstable();
    }
    batches
}

async fn wait_workers_ready(
    workers: &[Rc<CadWorker>],
) -> Result<(Vec<Rc<CadWorker>>, Vec<Rc<CadWorker>>), String> {
    let mut pending = workers
        .iter()
        .map(|worker| Some(Box::pin(worker.ready())))
        .collect::<Vec<_>>();
    let mut primary_failure = None;
    let mut failed_helpers = Vec::new();
    let mut grace_sleep: Option<std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>> = None;
    std::future::poll_fn(|context| {
        for i in 0..pending.len() {
            let Some(future) = pending[i].as_mut() else {
                continue;
            };
            if let std::task::Poll::Ready(result) = future.as_mut().poll(context) {
                pending[i] = None;
                match result {
                    Err(error) => {
                        if i == 0 {
                            primary_failure = Some(error.to_string());
                            pending.clear();
                            return std::task::Poll::Ready(());
                        }
                        failed_helpers.push(workers[i].clone());
                    }
                    Ok(()) => {
                        if i == 0
                            && grace_sleep.is_none()
                            && pending.iter().skip(1).any(Option::is_some)
                        {
                            grace_sleep =
                                Some(Box::pin(platform::sleep(EXPORT_HELPER_READY_GRACE_MS)));
                        }
                    }
                }
            }
        }
        if !pending.iter().any(Option::is_some) {
            return std::task::Poll::Ready(());
        }
        if let Some(sleep) = grace_sleep.as_mut()
            && sleep.as_mut().poll(context).is_ready()
        {
            grace_sleep = None;
            return std::task::Poll::Ready(());
        }
        std::task::Poll::Pending
    })
    .await;
    match primary_failure {
        Some(error) => Err(error),
        None => {
            let unready_helpers = pending
                .iter()
                .enumerate()
                .skip(1)
                .filter_map(|(i, slot)| slot.as_ref().map(|_| workers[i].clone()))
                .collect();
            Ok((failed_helpers, unready_helpers))
        }
    }
}

fn retain_ready_workers(
    workers: &mut Vec<Rc<CadWorker>>,
    failed: &[Rc<CadWorker>],
    unready: &[Rc<CadWorker>],
) {
    workers.retain(|worker| {
        !failed
            .iter()
            .chain(unready)
            .any(|removed| Rc::ptr_eq(worker, removed))
    });
}

impl Runtime {
    fn export_worker_capacity(&self) -> usize {
        #[cfg(all(test, not(target_arch = "wasm32")))]
        if let Some(size) = self.test.export_pool_size.get() {
            return size.clamp(1, 3);
        }
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            let test_helpers = self
                .test
                .export_helper_workers
                .borrow()
                .len()
                .max(self.workers.retained_export_helper_count());
            if test_helpers > 0 {
                return (1 + test_helpers).clamp(1, 3);
            }
        }
        platform::cad_pool_size().clamp(1, 3)
    }

    pub(super) async fn with_export_worker<T>(
        &self,
        operation: OperationId,
        build: impl AsyncFnOnce(&CadWorker) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_export_workers(operation, 1, false, async |workers| {
            let worker = workers
                .first()
                .ok_or_else(|| "Export worker unavailable.".to_owned())?;
            build(worker).await
        })
        .await
    }

    pub(super) async fn with_export_workers<T>(
        &self,
        operation: OperationId,
        max_workers: usize,
        evict_on_error: bool,
        build: impl AsyncFnOnce(&[Rc<CadWorker>]) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut guard = self.workers.acquire_export_slot(operation).await?;
        let mut workers = match self.workers.get_or_create_export_workers(max_workers, || {
            #[cfg(all(test, not(target_arch = "wasm32")))]
            {
                if let Some(primary) = self.test.export_worker.borrow_mut().take() {
                    return Ok(primary);
                }
                if let Some(helper) = self.test.export_helper_workers.borrow_mut().pop_front() {
                    return Ok(helper);
                }
                new_cad_worker()
            }
            #[cfg(not(all(test, not(target_arch = "wasm32"))))]
            {
                new_cad_worker()
            }
        }) {
            Ok(workers) => workers,
            Err(error) => {
                guard.evict_worker = true;
                let cancel_reason = guard.release();
                return Err(cancel_reason.map_or(error, str::to_owned));
            }
        };
        guard.has_workers = true;

        let result = match wait_workers_ready(&workers).await {
            Ok((failed_helpers, unready_helpers)) => {
                if !failed_helpers.is_empty() || !unready_helpers.is_empty() {
                    self.workers
                        .close_failed_export_helpers(&failed_helpers, &unready_helpers);
                    retain_ready_workers(&mut workers, &failed_helpers, &unready_helpers);
                }
                build(&workers).await
            }
            Err(error) => {
                guard.evict_worker = true;
                Err(error)
            }
        };
        if (result.is_err() && evict_on_error) || workers.iter().any(|worker| worker.is_closed()) {
            guard.evict_worker = true;
        }
        let cancel_reason = guard.release();
        if let Some(reason) = cancel_reason {
            return Err(reason.to_owned());
        }
        result
    }

    pub(super) async fn keycaps_stl_bytes(
        &self,
        operation_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<Vec<u8>, String> {
        let guard = || self.require_export_current(operation_id, snapshot, scope);
        guard()?;
        let resolution = self.resolve_case_keycaps_preview(
            scope.clone(),
            snapshot.token,
            snapshot.document.revision,
        )?;
        guard()?;
        let errors = resolution
            .findings
            .iter()
            .filter(|finding| finding.severity == boardstudio_model::model::Severity::Error)
            .map(|finding| finding.message.as_str())
            .collect::<Vec<_>>();
        if !errors.is_empty() {
            return Err(errors.join("\n"));
        }
        if resolution.specs.is_empty() {
            return Err("Choose a keycap profile before exporting keycap STLs.".into());
        }
        let identity = snapshot_identity(snapshot, scope);
        let files = self
            .print_keycaps_package_files(operation_id, identity, resolution.specs, &guard)
            .await?;
        guard()?;
        crate::portable_archive::pack_files(files)
    }

    async fn print_keycaps_package_files(
        &self,
        operation_id: OperationId,
        identity: CadSnapshotIdentity,
        specs: Vec<KeycapSpec>,
        guard: &impl Fn() -> Result<(), String>,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let groups = deduplicate_keycaps_for_print(specs);
        let unique_specs = groups
            .iter()
            .map(|group| group.representative.clone())
            .collect::<Vec<_>>();
        let desired_workers =
            partition_keycaps_print_batches(&unique_specs, self.export_worker_capacity())
                .len()
                .max(1);
        self.with_export_workers(operation_id, desired_workers, true, async |workers| {
            guard()?;
            let batches = partition_keycaps_print_batches(&unique_specs, workers.len());
            if batches.len() <= 1 {
                let worker = workers
                    .first()
                    .ok_or_else(|| "Export worker unavailable.".to_owned())?;
                let result = worker
                    .request_keycaps_print(
                        format!("keycaps-stl-{}", operation_id.0),
                        format!("keycaps-print-{}", operation_id.0),
                        identity,
                        unique_specs,
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                guard()?;
                return crate::keycap_package::files(result, &groups);
            }

            let job_id = format!("keycaps-print-{}", operation_id.0);
            let slots = batches
                .into_iter()
                .enumerate()
                .map(|(slot, indices)| {
                    let batch_specs = indices
                        .iter()
                        .map(|&index| unique_specs[index].clone())
                        .collect::<Vec<_>>();
                    (slot, indices, batch_specs)
                })
                .collect::<Vec<_>>();

            let mut tasks = workers
                .iter()
                .zip(slots)
                .map(|(worker, (slot, indices, batch_specs))| {
                    let job_id = &job_id;
                    let identity = &identity;
                    Some(Box::pin(async move {
                        guard()?;
                        let result = worker
                            .request_keycaps_print(
                                format!("keycaps-stl-{}-w{slot}", operation_id.0),
                                job_id.clone(),
                                identity.clone(),
                                batch_specs,
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        guard()?;
                        if result.bodies.len() != indices.len() {
                            return Err(
                                "Keycap CAD print returned a mismatched number of bodies.".into()
                            );
                        }
                        Ok(indices.into_iter().zip(result.bodies).collect::<Vec<_>>())
                    }))
                })
                .collect::<Vec<_>>();

            let mut indexed_bodies = Vec::with_capacity(unique_specs.len());
            let mut failure = None;
            std::future::poll_fn(|context| {
                if let Err(error) = guard() {
                    failure = Some(error);
                    for worker in workers {
                        let _ = worker.cancel(&job_id);
                    }
                    tasks.clear();
                    return std::task::Poll::Ready(());
                }
                for i in 0..tasks.len() {
                    let Some(future) = tasks[i].as_mut() else {
                        continue;
                    };
                    if let std::task::Poll::Ready(result) = future.as_mut().poll(context) {
                        tasks[i] = None;
                        match result {
                            Ok(batch) => indexed_bodies.extend(batch),
                            Err(error) => {
                                failure = Some(error);
                                for worker in workers {
                                    let _ = worker.cancel(&job_id);
                                }
                                tasks.clear();
                                return std::task::Poll::Ready(());
                            }
                        }
                    }
                }
                if tasks.iter().any(Option::is_some) {
                    std::task::Poll::Pending
                } else {
                    std::task::Poll::Ready(())
                }
            })
            .await;

            if let Some(error) = failure {
                return Err(error);
            }
            guard()?;
            indexed_bodies.sort_unstable_by_key(|(index, _)| *index);
            let merged = CadResult {
                revision: identity.revision,
                bodies: indexed_bodies.into_iter().map(|(_, body)| body).collect(),
                ..CadResult::default()
            };
            crate::keycap_package::files(merged, &groups)
        })
        .await
    }

    pub(super) fn firmware_bytes(
        &self,
        operation_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<Vec<u8>, String> {
        self.require_export_current(operation_id, snapshot, scope)?;
        let document = snapshot.document.as_ref();
        if !document
            .boards
            .iter()
            .any(|board| board.id == scope.board_id)
        {
            return Err("Select a board before export".into());
        }
        let hardware = document.hardware.as_ref();
        let instances = hardware
            .map(|hardware| hardware.instances.as_slice())
            .unwrap_or(&[]);
        let central = instances.iter().find(|instance| instance.role == "central");
        let peripheral = instances
            .iter()
            .find(|instance| instance.role == "peripheral");
        if hardware.is_some_and(|hardware| hardware.topology == HardwareTopology::Split)
            && (instances.len() != 2
                || central.is_none_or(|instance| instance.half != "left")
                || peripheral.is_none_or(|instance| instance.half != "right"))
        {
            return Err(
                "Split firmware requires a left central and a right peripheral assembly".into(),
            );
        }
        let primary_board_id = central.map_or(scope.board_id.as_str(), |instance| {
            instance.board_id.as_str()
        });
        let primary_instance_id = central.map_or(scope.instance_id.as_deref(), |instance| {
            Some(instance.id.as_str())
        });
        let primary =
            self.resolve_export_wiring(snapshot, primary_board_id, primary_instance_id)?;
        let secondary = peripheral
            .map(|instance| {
                self.resolve_export_wiring(snapshot, &instance.board_id, Some(&instance.id))
            })
            .transpose()?;
        let (request, _) = crate::firmware_request_adapter::firmware_request(
            document,
            &primary,
            secondary.as_ref(),
        )?;
        let mut files = boardstudio_core_engine::firmware::generate(&request)?.files;
        let mut plan_value = serde_json::Map::new();
        plan_value.insert(
            "central".into(),
            serde_json::to_value(&primary).map_err(|error| error.to_string())?,
        );
        if let Some(peripheral) = &secondary {
            plan_value.insert(
                "peripheral".into(),
                serde_json::to_value(peripheral).map_err(|error| error.to_string())?,
            );
        }
        files.insert(
            "electrical-plan.json".into(),
            serde_json::to_string_pretty(&serde_json::Value::Object(plan_value))
                .map_err(|error| format!("Could not serialize electrical plan: {error}"))?,
        );
        crate::portable_archive::pack_files(
            files
                .into_iter()
                .map(|(path, contents)| (path, contents.into_bytes())),
        )
    }

    pub(super) fn resolve_export_wiring(
        &self,
        snapshot: &AcceptedSnapshot,
        board_id: &str,
        instance_id: Option<&str>,
    ) -> Result<ElectricalPlan, String> {
        let configuration = snapshot.document.hardware.as_ref().and_then(|hardware| {
            hardware
                .boards
                .iter()
                .find(|configuration| configuration.board_id == board_id)
        });
        let controller_part_id = snapshot
            .document
            .hardware
            .as_ref()
            .and_then(|hardware| {
                hardware
                    .instances
                    .iter()
                    .find(|instance| Some(instance.id.as_str()) == instance_id)
            })
            .and_then(|instance| instance.controller_part_id.clone())
            .or_else(|| {
                configuration.and_then(|configuration| configuration.controller_part_id.clone())
            });
        let plan = boardstudio_core_electronics::electrical::resolve(ElectricalPlanRequest {
            document: (*snapshot.document).clone(),
            instance_id: instance_id.map(str::to_owned),
            mode: configuration.map_or(ElectricalMode::Matrix, |configuration| configuration.mode),
            locks: configuration.map_or_else(Default::default, |configuration| {
                configuration.locks.clone()
            }),
            controller_profile: None,
            board_id: Some(board_id.to_owned()),
            controller_part_id,
        });
        if plan.revision != snapshot.document.revision
            || plan.board_id.as_deref() != Some(board_id)
            || plan.instance_id.as_deref() != instance_id
        {
            return Err("Core resolved wiring for another board, instance, or revision.".into());
        }
        Ok(plan)
    }
}

pub(super) fn scoped_snapshot_identity(
    scope: &Scope,
    token: SnapshotToken,
    revision: u64,
) -> CadSnapshotIdentity {
    CadSnapshotIdentity {
        token: token.0,
        session_epoch: scope.session_epoch.0,
        document_id: scope.document_id.clone(),
        board_id: scope.board_id.clone(),
        instance_id: scope.instance_id.clone(),
        revision,
    }
}

pub(super) fn snapshot_identity(snapshot: &AcceptedSnapshot, scope: &Scope) -> CadSnapshotIdentity {
    scoped_snapshot_identity(scope, snapshot.token, snapshot.document.revision)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "export_bytes_tests.rs"]
mod tests;
