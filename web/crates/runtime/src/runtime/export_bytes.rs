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
        let plan = boardstudio_core_mechanical::electrical::resolve(ElectricalPlanRequest {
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
mod tests {
    use super::*;
    use crate::test_support::TestDoc;
    use boardstudio_model::model::{KeycapConfiguration, KeycapKeySettings};
    use boardstudio_web_host::cad_jobs::CadBodyMesh;
    use futures_channel::oneshot;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    fn synthetic_spec(
        id: &str,
        row: u8,
        size: Vec2,
        mount: KeycapMount,
        legend: &str,
    ) -> KeycapSpec {
        KeycapSpec {
            id: id.into(),
            reference: id.to_ascii_uppercase(),
            profile: KeycapProfile::Cherry,
            mount,
            row,
            size,
            top_size: Vec2 {
                x: size.x - 5.0,
                y: size.y - 5.0,
            },
            height: 8.0 + f64::from(row) * 0.7,
            tilt: (f64::from(row) - 3.0) * 3.0,
            dish_depth: 0.55,
            spherical: false,
            wall_thickness: 1.2,
            pose: Pose2 {
                at: Vec2 { x: 0.0, y: 0.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            z: 10.0,
            travel: 4.0,
            legend: legend.into(),
            color: "#e8e4dc".into(),
            legend_color: "#202630".into(),
        }
    }

    fn keycap_mesh(spec: &KeycapSpec) -> CadBodyMesh {
        // Closed, outward-oriented tetrahedron shifted deterministically by spec id and legend.
        let dx = spec.id.bytes().fold(0u32, |acc, b| {
            acc.wrapping_mul(31).wrapping_add(u32::from(b))
        }) % 100;
        let dy = spec.legend.bytes().fold(0u32, |acc, b| {
            acc.wrapping_mul(17).wrapping_add(u32::from(b))
        }) % 100;
        let ox = dx as f32 * 0.25;
        let oy = dy as f32 * 0.25;
        let base_positions = [
            0., 0., 0., 0., 1., 0., 1., 0., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0.,
            0., 1., 0., 1., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.,
        ];
        let positions: Vec<f32> = base_positions
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0] + ox, p[1] + oy, p[2]])
            .collect();
        let normals = vec![
            0., 0., -1., 0., 0., -1., 0., 0., -1., 0., -1., 0., 0., -1., 0., 0., -1., 0., -1., 0.,
            0., -1., 0., 0., -1., 0., 0., 0.57735026, 0.57735026, 0.57735026, 0.57735026,
            0.57735026, 0.57735026, 0.57735026, 0.57735026, 0.57735026,
        ];
        CadBodyMesh {
            id: format!("keycap:{}", spec.id),
            name: spec.reference.clone(),
            positions: positions.into(),
            normals: normals.into(),
            edge_starts: None,
            edge_ends: None,
        }
    }

    fn keycap_doc(id: &str, rows: usize, cols: usize, distinct_widths: bool) -> ProjectDoc {
        let mut part_ids = Vec::with_capacity(rows * cols);
        let mut keys = BTreeMap::new();
        for r in 0..rows {
            for c in 0..cols {
                let part_id = format!("matrix/r{r}c{c}");
                let units = distinct_widths.then_some(Vec2 {
                    x: 1.0 + 0.25 * (c as f64),
                    y: 1.0,
                });
                keys.insert(
                    part_id.clone(),
                    KeycapKeySettings {
                        profile: Some(KeycapProfile::Cherry),
                        mount: Some(KeycapMount::Mx),
                        row: Some((r as u8 % 5) + 1),
                        units,
                        legend: Some(format!("K{r}_{c}")),
                        ..KeycapKeySettings::default()
                    },
                );
                part_ids.push(part_id);
            }
        }
        let refs: Vec<&str> = part_ids.iter().map(String::as_str).collect();
        let x_step = if distinct_widths { 45.0 } else { 19.05 };
        let y_step = if distinct_widths { 25.0 } else { 19.05 };
        let mut doc = TestDoc::new(id).board("board", &refs).rect_outline(
            "board",
            Vec2 { x: 120.0, y: 40.0 },
            Vec2 { x: 340.0, y: 140.0 },
        );
        for r in 0..rows {
            for c in 0..cols {
                let part_id = format!("matrix/r{r}c{c}");
                doc = doc.part(&part_id, (c as f64) * x_step, (r as f64) * y_step);
            }
        }
        doc.with(|doc| {
            doc.keycaps = Some(KeycapConfiguration {
                keys,
                ..KeycapConfiguration::default()
            });
        })
        .build()
    }

    fn zip_entry_names(bytes: &[u8]) -> Vec<String> {
        let mut names = Vec::new();
        let mut offset = 0usize;
        while offset + 46 <= bytes.len() {
            if &bytes[offset..offset + 4] == b"PK\x01\x02" {
                let name_len =
                    u16::from_le_bytes([bytes[offset + 28], bytes[offset + 29]]) as usize;
                let extra_len =
                    u16::from_le_bytes([bytes[offset + 30], bytes[offset + 31]]) as usize;
                let comment_len =
                    u16::from_le_bytes([bytes[offset + 32], bytes[offset + 33]]) as usize;
                let start = offset + 46;
                let end = start + name_len;
                if end <= bytes.len() {
                    names.push(String::from_utf8_lossy(&bytes[start..end]).into_owned());
                }
                offset = end + extra_len + comment_len;
            } else {
                offset += 1;
            }
        }
        names
    }

    fn recording_keycaps_worker(dispatched: Rc<RefCell<Vec<Vec<String>>>>) -> Rc<CadWorker> {
        Rc::new(CadWorker::mock_keycaps_print(
            move |_req_id, _job_id, identity, specs| {
                dispatched
                    .borrow_mut()
                    .push(specs.iter().map(|spec| spec.id.clone()).collect());
                Ok(CadResult {
                    revision: identity.revision,
                    bodies: specs.iter().map(keycap_mesh).collect(),
                    ..CadResult::default()
                })
            },
        ))
    }

    #[test]
    fn partition_keycaps_print_batches_keeps_single_worker_below_threshold() {
        let specs: Vec<_> = (0..15)
            .map(|i| {
                synthetic_spec(
                    &format!("k{i}"),
                    (i % 4) as u8 + 1,
                    Vec2 {
                        x: 18.0 + (i % 3) as f64,
                        y: 18.0,
                    },
                    KeycapMount::Mx,
                    &format!("L{i}"),
                )
            })
            .collect();
        let batches = partition_keycaps_print_batches(&specs, 3);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0], (0..15).collect::<Vec<_>>());
    }

    #[test]
    fn partition_keycaps_print_batches_groups_by_geometry_key_and_balances_longest_first() {
        let mut specs = Vec::new();
        // Group A (row 1): 8 caps with long legends -> heaviest group.
        for i in 0..8 {
            specs.push(synthetic_spec(
                &format!("a{i}"),
                1,
                Vec2 { x: 18.0, y: 18.0 },
                KeycapMount::Mx,
                "ENTER_LONG",
            ));
        }
        // Group B (row 2): 5 caps.
        for i in 0..5 {
            specs.push(synthetic_spec(
                &format!("b{i}"),
                2,
                Vec2 { x: 18.0, y: 18.0 },
                KeycapMount::Mx,
                "ABC",
            ));
        }
        // Group C (row 3): 4 caps.
        for i in 0..4 {
            specs.push(synthetic_spec(
                &format!("c{i}"),
                3,
                Vec2 { x: 18.0, y: 18.0 },
                KeycapMount::Mx,
                "XY",
            ));
        }
        // Group D (row 4, ChocV1): 2 caps.
        for i in 0..2 {
            specs.push(synthetic_spec(
                &format!("d{i}"),
                4,
                Vec2 { x: 18.0, y: 18.0 },
                KeycapMount::ChocV1,
                "Z",
            ));
        }
        // Interleave specs so original order mixes geometry groups.
        let interleaved = vec![
            specs[17].clone(), // D
            specs[8].clone(),  // B
            specs[0].clone(),  // A
            specs[13].clone(), // C
            specs[18].clone(), // D
            specs[1].clone(),  // A
            specs[9].clone(),  // B
            specs[14].clone(), // C
            specs[2].clone(),  // A
            specs[3].clone(),  // A
            specs[10].clone(), // B
            specs[15].clone(), // C
            specs[4].clone(),  // A
            specs[11].clone(), // B
            specs[16].clone(), // C
            specs[5].clone(),  // A
            specs[12].clone(), // B
            specs[6].clone(),  // A
            specs[7].clone(),  // A
        ];

        let batches = partition_keycaps_print_batches(&interleaved, 3);
        assert_eq!(batches.len(), 3);

        // No two batches share a shell-stem geometry key, and each batch preserves spec order.
        let mut seen_keys = BTreeSet::new();
        let mut covered = Vec::new();
        for batch in &batches {
            assert!(!batch.is_empty());
            assert!(batch.windows(2).all(|w| w[0] < w[1]));
            let batch_keys: BTreeSet<_> = batch
                .iter()
                .map(|&idx| KeycapGeometryKey::from_spec(&interleaved[idx]))
                .collect();
            for key in batch_keys {
                assert!(
                    seen_keys.insert(key),
                    "geometry key split across multiple workers"
                );
            }
            covered.extend(batch.iter().copied());
        }
        covered.sort_unstable();
        assert_eq!(covered, (0..interleaved.len()).collect::<Vec<_>>());

        // Group A (heaviest) goes alone to worker 0; Group B to worker 1; Group C + D to worker 2.
        let batch0_ids: Vec<_> = batches[0]
            .iter()
            .map(|&i| interleaved[i].id.as_str())
            .collect();
        assert!(batch0_ids.iter().all(|id| id.starts_with('a')));
        assert_eq!(batch0_ids.len(), 8);

        // Homogeneous >= 16 caps with one shared geometry key stays on one worker.
        let homogeneous: Vec<_> = (0..20)
            .map(|i| {
                synthetic_spec(
                    &format!("h{i}"),
                    3,
                    Vec2 { x: 18.0, y: 18.0 },
                    KeycapMount::Mx,
                    &format!("L{i}"),
                )
            })
            .collect();
        let homo_batches = partition_keycaps_print_batches(&homogeneous, 3);
        assert_eq!(homo_batches.len(), 1);
    }

    #[test]
    fn parallel_keycaps_print_merges_out_of_order_worker_replies_into_deterministic_zip() {
        let doc = keycap_doc("keycaps-parallel", 3, 6, true); // 18 distinct geometries (>= 16).

        // Baseline: single worker.
        let single_runtime = Runtime::new().unwrap();
        single_runtime.open_project(doc.clone()).unwrap();
        single_runtime.test.export_pool_size.set(Some(1));
        let single_dispatched = Rc::new(RefCell::new(Vec::new()));
        *single_runtime.test.export_worker.borrow_mut() =
            Some(recording_keycaps_worker(single_dispatched.clone()));
        single_runtime.export_keycaps_stl();
        let [baseline_dl]: [_; 1] = single_runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| {
                panic!(
                    "expected 1 download, got {d:?}: {}",
                    single_runtime.status()
                )
            });
        assert_eq!(single_dispatched.borrow().len(), 1);
        assert_eq!(single_dispatched.borrow()[0].len(), 18);

        // Parallel: 1 primary + 2 helpers, where primary resolves LAST after both helpers finish.
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        let (gate_tx, gate_rx) = oneshot::channel::<()>();
        let gate_rx = Rc::new(RefCell::new(Some(gate_rx)));
        let primary_batches = Rc::new(RefCell::new(Vec::<Vec<String>>::new()));
        let primary = Rc::new(CadWorker::mock_keycaps_print_async({
            let gate_rx = gate_rx.clone();
            let primary_batches = primary_batches.clone();
            move |_req_id, _job_id, identity, specs| {
                let specs = specs.to_vec();
                primary_batches
                    .borrow_mut()
                    .push(specs.iter().map(|s| s.id.clone()).collect());
                let rx = gate_rx.borrow_mut().take();
                let revision = identity.revision;
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(CadResult {
                        revision,
                        bodies: specs.iter().map(keycap_mesh).collect(),
                        ..CadResult::default()
                    })
                }
            }
        }));
        let helper1_batches = Rc::new(RefCell::new(Vec::new()));
        let helper2_batches = Rc::new(RefCell::new(Vec::new()));
        let helper1 = recording_keycaps_worker(helper1_batches.clone());
        let helper2 = recording_keycaps_worker(helper2_batches.clone());
        *runtime.test.export_worker.borrow_mut() = Some(primary.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper1.clone(), helper2.clone()]);

        runtime.export_keycaps_stl();
        assert!(runtime.files.take_downloads().is_empty());
        // Helpers finished immediately while primary is still gated.
        assert_eq!(helper1_batches.borrow().len(), 1);
        assert_eq!(helper2_batches.borrow().len(), 1);
        assert_eq!(primary_batches.borrow().len(), 1);

        gate_tx.send(()).unwrap();
        runtime.scheduler.pump();

        let [parallel_dl]: [_; 1] = runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| panic!("expected 1 download, got {d:?}: {}", runtime.status()));
        assert_eq!(
            parallel_dl.bytes, baseline_dl.bytes,
            "parallel ZIP bytes must be 100% deterministic and identical to single-worker output"
        );
        assert_eq!(runtime.workers.retained_export_helpers().len(), 2);
        assert!(!primary.is_closed());
        assert!(!helper1.is_closed());
        assert!(!helper2.is_closed());

        // Second export reuses the retained primary + helper workers.
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);
        assert_eq!(primary_batches.borrow().len(), 2);
        assert_eq!(helper1_batches.borrow().len(), 2);
        assert_eq!(helper2_batches.borrow().len(), 2);
    }

    #[test]
    fn below_threshold_keycaps_export_uses_only_primary_worker() {
        let doc = keycap_doc("keycaps-small", 3, 4, false); // 12 caps across 3 unique geometries (< 16).
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        runtime.test.export_pool_size.set(Some(3));

        let primary_batches = Rc::new(RefCell::new(Vec::new()));
        let helper_batches = Rc::new(RefCell::new(Vec::new()));
        let primary = recording_keycaps_worker(primary_batches.clone());
        let helper1 = recording_keycaps_worker(helper_batches.clone());
        let helper2 = recording_keycaps_worker(helper_batches.clone());

        *runtime.test.export_worker.borrow_mut() = Some(primary);
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper1, helper2]);

        runtime.export_keycaps_stl();
        let downloads = runtime.files.take_downloads();
        assert_eq!(downloads.len(), 1, "{}", runtime.status());
        assert_eq!(primary_batches.borrow().len(), 1);
        assert_eq!(primary_batches.borrow()[0].len(), 3);
        assert!(helper_batches.borrow().is_empty());
        assert_eq!(runtime.test.export_helper_workers.borrow().len(), 2);
        assert!(runtime.workers.retained_export_helpers().is_empty());
    }

    #[test]
    fn identical_keycaps_with_different_legends_export_single_deduplicated_stl_and_manifest() {
        let mut part_ids = Vec::with_capacity(40);
        let mut keys = BTreeMap::new();
        for i in 0..40 {
            let part_id = format!("matrix/k{i:02}");
            keys.insert(
                part_id.clone(),
                KeycapKeySettings {
                    profile: Some(KeycapProfile::Cherry),
                    mount: Some(KeycapMount::Mx),
                    row: Some(1),
                    legend: Some(format!("L{i}")),
                    ..KeycapKeySettings::default()
                },
            );
            part_ids.push(part_id);
        }
        let refs: Vec<&str> = part_ids.iter().map(String::as_str).collect();
        let mut builder = TestDoc::new("keycaps-dedupe-40")
            .board("board", &refs)
            .rect_outline(
                "board",
                Vec2 { x: 100.0, y: 40.0 },
                Vec2 { x: 240.0, y: 120.0 },
            );
        for (i, part_id) in part_ids.iter().enumerate() {
            builder = builder.part(part_id, (i % 10) as f64 * 19.05, (i / 10) as f64 * 19.05);
        }
        let doc = builder
            .with(|doc| {
                doc.keycaps = Some(KeycapConfiguration {
                    keys,
                    ..KeycapConfiguration::default()
                });
            })
            .build();

        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        runtime.test.export_pool_size.set(Some(3));

        let dispatched_specs = Rc::new(RefCell::new(Vec::<Vec<KeycapSpec>>::new()));
        let helper_batches = Rc::new(RefCell::new(Vec::new()));
        let primary = Rc::new(CadWorker::mock_keycaps_print({
            let dispatched_specs = dispatched_specs.clone();
            move |_req_id, _job_id, identity, specs| {
                dispatched_specs.borrow_mut().push(specs.to_vec());
                Ok(CadResult {
                    revision: identity.revision,
                    bodies: specs.iter().map(keycap_mesh).collect(),
                    ..CadResult::default()
                })
            }
        }));
        *runtime.test.export_worker.borrow_mut() = Some(primary);
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .push_back(recording_keycaps_worker(helper_batches.clone()));

        runtime.export_keycaps_stl();
        let [download]: [_; 1] = runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| panic!("expected 1 download, got {d:?}: {}", runtime.status()));
        assert!(helper_batches.borrow().is_empty());
        assert_eq!(dispatched_specs.borrow().len(), 1);
        assert_eq!(dispatched_specs.borrow()[0].len(), 1);
        let rep = &dispatched_specs.borrow()[0][0];
        assert_eq!(rep.pose.at.x, 0.0);
        assert_eq!(rep.pose.at.y, 0.0);
        assert_eq!(rep.pose.rotation, 0.0);
        assert_eq!(rep.side, Side::Front);
        assert_eq!(rep.z, 0.0);
        assert!(rep.legend.is_empty());

        let entries = zip_entry_names(&download.bytes);
        assert_eq!(
            entries,
            vec![
                "keycaps/0001-cherry-mx-r1-18-2x18-2mm-x40.stl".to_owned(),
                "keycaps.json".to_owned(),
            ]
        );

        let snapshot = runtime.accepted_snapshot().unwrap();
        let scope = runtime.scope().unwrap();
        let resolution = runtime
            .resolve_case_keycaps_preview(scope.clone(), snapshot.token, snapshot.document.revision)
            .unwrap();
        let groups = deduplicate_keycaps_for_print(resolution.specs);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].keys.len(), 40);
        let cad_result = CadResult {
            revision: snapshot.document.revision,
            bodies: vec![keycap_mesh(&groups[0].representative)],
            ..CadResult::default()
        };
        let files = crate::keycap_package::files(cad_result, &groups).unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&files[1].1).unwrap();
        assert_eq!(manifest["totalKeys"], 40);
        assert_eq!(manifest["keycaps"].as_array().unwrap().len(), 1);
        assert_eq!(manifest["keycaps"][0]["count"], 40);
        assert_eq!(manifest["keycaps"][0]["keys"].as_array().unwrap().len(), 40);
        assert_eq!(manifest["keycaps"][0]["keys"][0]["id"], "matrix/k00");
        assert_eq!(manifest["keycaps"][0]["keys"][39]["id"], "matrix/k39");
    }

    #[test]
    fn mixed_keycap_geometries_export_one_stl_per_unique_type_with_exact_counts() {
        let mut specs = Vec::new();
        for i in 0..10 {
            specs.push(synthetic_spec(
                &format!("r1-{i}"),
                1,
                Vec2 { x: 18.2, y: 18.2 },
                KeycapMount::Mx,
                &format!("A{i}"),
            ));
        }
        for i in 0..8 {
            specs.push(synthetic_spec(
                &format!("r2-{i}"),
                2,
                Vec2 { x: 18.2, y: 18.2 },
                KeycapMount::Mx,
                &format!("B{i}"),
            ));
        }
        for i in 0..2 {
            specs.push(synthetic_spec(
                &format!("r4-{i}"),
                4,
                Vec2 { x: 37.25, y: 18.2 },
                KeycapMount::Mx,
                &format!("C{i}"),
            ));
        }

        let groups = deduplicate_keycaps_for_print(specs);
        assert_eq!(groups.len(), 3);
        let cad_result = CadResult {
            revision: 42,
            bodies: groups
                .iter()
                .map(|group| keycap_mesh(&group.representative))
                .collect(),
            ..CadResult::default()
        };
        let files = crate::keycap_package::files(cad_result, &groups).unwrap();
        assert_eq!(files.len(), 4);
        assert_eq!(files[0].0, "keycaps/0001-cherry-mx-r1-18-2x18-2mm-x10.stl");
        assert_eq!(files[1].0, "keycaps/0002-cherry-mx-r2-18-2x18-2mm-x8.stl");
        assert_eq!(files[2].0, "keycaps/0003-cherry-mx-r4-37-25x18-2mm-x2.stl");
        assert_eq!(files[3].0, "keycaps.json");

        let manifest: serde_json::Value = serde_json::from_slice(&files[3].1).unwrap();
        assert_eq!(manifest["revision"], 42);
        assert_eq!(manifest["totalKeys"], 20);
        let entries = manifest["keycaps"].as_array().unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0]["count"], 10);
        assert_eq!(entries[0]["row"], 1);
        assert_eq!(entries[0]["keys"].as_array().unwrap().len(), 10);
        assert_eq!(entries[1]["count"], 8);
        assert_eq!(entries[1]["row"], 2);
        assert_eq!(entries[1]["keys"].as_array().unwrap().len(), 8);
        assert_eq!(entries[2]["count"], 2);
        assert_eq!(entries[2]["row"], 4);
        assert_eq!(entries[2]["keys"].as_array().unwrap().len(), 2);
        let sum: u64 = entries.iter().map(|e| e["count"].as_u64().unwrap()).sum();
        assert_eq!(sum, 20);
    }

    #[test]
    fn keycaps_export_cancellation_error_and_lifecycle_tears_down_helper_workers() {
        let doc = keycap_doc("keycaps-lifecycle", 3, 6, true); // 18 distinct geometries.

        // 1. Cancellation closes primary and all helper workers cleanly.
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc.clone()).unwrap();
        let (gate_tx, gate_rx) = oneshot::channel::<()>();
        let gate_rx = Rc::new(RefCell::new(Some(gate_rx)));
        let primary = Rc::new(CadWorker::mock_keycaps_print_async({
            let gate_rx = gate_rx.clone();
            move |_req_id, _job_id, identity, specs| {
                let specs = specs.to_vec();
                let rx = gate_rx.borrow_mut().take();
                let revision = identity.revision;
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(CadResult {
                        revision,
                        bodies: specs.iter().map(keycap_mesh).collect(),
                        ..CadResult::default()
                    })
                }
            }
        }));
        let helper1 = recording_keycaps_worker(Rc::default());
        let helper2 = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper1.clone(), helper2.clone()]);

        runtime.export_keycaps_stl();
        assert!(runtime.files.take_downloads().is_empty());
        assert!(!primary.is_closed());
        assert!(!helper1.is_closed());
        assert!(!helper2.is_closed());
        let op = *runtime
            .workers
            .exports
            .borrow()
            .keys()
            .next()
            .expect("active keycaps export operation");

        runtime.workers.cancel_export(op);
        assert!(primary.is_closed());
        assert!(helper1.is_closed());
        assert!(helper2.is_closed());
        assert!(runtime.workers.retained_export_worker().is_none());
        assert!(runtime.workers.retained_export_helpers().is_empty());

        let _ = gate_tx.send(());
        runtime.scheduler.pump();
        assert!(runtime.files.take_downloads().is_empty());
        assert!(
            runtime.status().to_ascii_lowercase().contains("retry"),
            "{}",
            runtime.status()
        );

        // 2. Worker error closes primary and all helper workers cleanly.
        let primary2 = recording_keycaps_worker(Rc::default());
        let failing_helper = Rc::new(CadWorker::mock_keycaps_print(|_, _, _, _| {
            Err("simulated keycap print failure".into())
        }));
        let helper2_ok = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary2.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([failing_helper.clone(), helper2_ok.clone()]);

        runtime.export_keycaps_stl();
        assert!(runtime.files.take_downloads().is_empty());
        assert!(primary2.is_closed());
        assert!(failing_helper.is_closed());
        assert!(helper2_ok.is_closed());
        assert!(runtime.workers.retained_export_worker().is_none());
        assert!(runtime.workers.retained_export_helpers().is_empty());

        // 3. Idle timer and session_epoch close tear down primary + helper workers cleanly.
        let primary3 = recording_keycaps_worker(Rc::default());
        let helper3a = recording_keycaps_worker(Rc::default());
        let helper3b = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary3.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper3a.clone(), helper3b.clone()]);
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);
        assert!(!primary3.is_closed());
        assert!(!helper3a.is_closed());
        assert!(!helper3b.is_closed());

        let idle_gen = runtime.workers.export_idle_generation_for_test();
        runtime
            .workers
            .trigger_export_idle_timer_for_test(idle_gen.wrapping_sub(1));
        assert!(!primary3.is_closed());
        assert!(!helper3a.is_closed());
        runtime.workers.trigger_export_idle_timer_for_test(idle_gen);
        assert!(primary3.is_closed());
        assert!(helper3a.is_closed());
        assert!(helper3b.is_closed());
        assert!(runtime.workers.retained_export_worker().is_none());
        assert!(runtime.workers.retained_export_helpers().is_empty());

        // 4. Primary ready() failure closes all active export workers cleanly.
        let primary_ready_test = recording_keycaps_worker(Rc::default());
        primary_ready_test.fail_ready();
        let helper_ready_a = recording_keycaps_worker(Rc::default());
        let helper_ready_b = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary_ready_test.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper_ready_a.clone(), helper_ready_b.clone()]);
        runtime.export_keycaps_stl();
        assert!(runtime.files.take_downloads().is_empty());
        assert!(primary_ready_test.is_closed());
        assert!(helper_ready_a.is_closed());
        assert!(helper_ready_b.is_closed());
        assert!(runtime.workers.retained_export_worker().is_none());
        assert!(runtime.workers.retained_export_helpers().is_empty());

        // 5. Mid-flight guard() staleness (document revision changes while workers run)
        // cancels and closes all active export workers cleanly.
        let (stale_tx, stale_rx) = oneshot::channel::<()>();
        let stale_rx = Rc::new(RefCell::new(Some(stale_rx)));
        let primary_stale = Rc::new(CadWorker::mock_keycaps_print_async({
            let stale_rx = stale_rx.clone();
            move |_req_id, _job_id, identity, specs| {
                let specs = specs.to_vec();
                let rx = stale_rx.borrow_mut().take();
                let revision = identity.revision;
                async move {
                    if let Some(rx) = rx {
                        let _ = rx.await;
                    }
                    Ok(CadResult {
                        revision,
                        bodies: specs.iter().map(keycap_mesh).collect(),
                        ..CadResult::default()
                    })
                }
            }
        }));
        let helper_stale_a = recording_keycaps_worker(Rc::default());
        let helper_stale_b = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary_stale.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper_stale_a.clone(), helper_stale_b.clone()]);
        runtime.export_keycaps_stl();
        assert!(!primary_stale.is_closed());

        runtime
            .commit_with("Advance revision mid-export", |_| {
                boardstudio_application::Resolution::submit(
                    vec![],
                    boardstudio_model::model::EditOperation::RenameProject {
                        name: "Renamed mid-export".into(),
                    },
                )
            })
            .unwrap();
        let _ = stale_tx.send(());
        runtime.scheduler.pump();
        assert!(runtime.files.take_downloads().is_empty());
        assert!(primary_stale.is_closed());
        assert!(helper_stale_a.is_closed());
        assert!(helper_stale_b.is_closed());
        assert!(runtime.workers.retained_export_worker().is_none());
        assert!(runtime.workers.retained_export_helpers().is_empty());

        // 4. Visibility hidden & session_epoch close tear down primary + helper workers cleanly.
        let primary4 = recording_keycaps_worker(Rc::default());
        let helper4a = recording_keycaps_worker(Rc::default());
        let helper4b = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary4.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper4a.clone(), helper4b.clone()]);
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);

        runtime.workers.trigger_export_visibility_hidden_for_test();
        assert!(primary4.is_closed());
        assert!(helper4a.is_closed());
        assert!(helper4b.is_closed());

        let primary5 = recording_keycaps_worker(Rc::default());
        let helper5a = recording_keycaps_worker(Rc::default());
        let helper5b = recording_keycaps_worker(Rc::default());
        *runtime.test.export_worker.borrow_mut() = Some(primary5.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([helper5a.clone(), helper5b.clone()]);
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);

        runtime.open_project(doc).expect("epoch change opens");
        assert!(primary5.is_closed());
        assert!(helper5a.is_closed());
        assert!(helper5b.is_closed());
        assert!(runtime.workers.retained_export_worker().is_none());
        assert!(runtime.workers.retained_export_helpers().is_empty());
    }

    #[test]
    fn helper_ready_failure_falls_back_to_live_workers_with_deterministic_bytes() {
        let doc = keycap_doc("keycaps-fallback", 3, 6, true); // 18 distinct geometries.

        let single_runtime = Runtime::new().unwrap();
        single_runtime.open_project(doc.clone()).unwrap();
        single_runtime.test.export_pool_size.set(Some(1));
        *single_runtime.test.export_worker.borrow_mut() =
            Some(recording_keycaps_worker(Rc::default()));
        single_runtime.export_keycaps_stl();
        let [baseline_dl]: [_; 1] = single_runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| panic!("expected 1 download, got {d:?}"));

        // 1. One helper fails ready(), leaving primary + 1 live helper.
        let _ = platform::take_warnings();
        let partial_runtime = Runtime::new().unwrap();
        partial_runtime.open_project(doc.clone()).unwrap();
        let primary_batches = Rc::new(RefCell::new(Vec::new()));
        let healthy_helper_batches = Rc::new(RefCell::new(Vec::new()));
        let primary = recording_keycaps_worker(primary_batches.clone());
        let failed_helper = recording_keycaps_worker(Rc::default());
        failed_helper.fail_ready();
        let healthy_helper = recording_keycaps_worker(healthy_helper_batches.clone());
        *partial_runtime.test.export_worker.borrow_mut() = Some(primary.clone());
        partial_runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([failed_helper.clone(), healthy_helper.clone()]);
        partial_runtime.export_keycaps_stl();

        let [partial_dl]: [_; 1] = partial_runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| {
                panic!(
                    "expected 1 download, got {d:?}: {}",
                    partial_runtime.status()
                )
            });
        assert_eq!(partial_dl.bytes, baseline_dl.bytes);
        assert!(failed_helper.is_closed());
        assert!(!primary.is_closed());
        assert!(!healthy_helper.is_closed());
        assert_eq!(primary_batches.borrow().len(), 1);
        assert_eq!(healthy_helper_batches.borrow().len(), 1);
        assert_eq!(partial_runtime.workers.retained_export_helper_count(), 1);
        assert_eq!(platform::take_warnings().len(), 1);

        // 2. Both helpers fail ready(), falling back to the single-worker primary path.
        let single_fallback_runtime = Runtime::new().unwrap();
        single_fallback_runtime.open_project(doc).unwrap();
        let solo_primary_batches = Rc::new(RefCell::new(Vec::new()));
        let solo_primary = recording_keycaps_worker(solo_primary_batches.clone());
        let failed_helper_a = recording_keycaps_worker(Rc::default());
        failed_helper_a.fail_ready();
        let failed_helper_b = recording_keycaps_worker(Rc::default());
        failed_helper_b.fail_ready();
        *single_fallback_runtime.test.export_worker.borrow_mut() = Some(solo_primary.clone());
        single_fallback_runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .extend([failed_helper_a.clone(), failed_helper_b.clone()]);
        single_fallback_runtime.export_keycaps_stl();

        let [solo_dl]: [_; 1] = single_fallback_runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| {
                panic!(
                    "expected 1 download, got {d:?}: {}",
                    single_fallback_runtime.status()
                )
            });
        assert_eq!(solo_dl.bytes, baseline_dl.bytes);
        assert!(failed_helper_a.is_closed());
        assert!(failed_helper_b.is_closed());
        assert!(!solo_primary.is_closed());
        assert_eq!(solo_primary_batches.borrow().len(), 1);
        assert_eq!(solo_primary_batches.borrow()[0].len(), 18);
        assert_eq!(
            single_fallback_runtime
                .workers
                .retained_export_helper_count(),
            0
        );
        assert_eq!(platform::take_warnings().len(), 1);
    }

    #[test]
    fn hanging_helper_is_closed_after_grace_period_and_backed_off_on_next_export() {
        let doc = keycap_doc("keycaps-hang", 3, 6, true);

        let single_runtime = Runtime::new().unwrap();
        single_runtime.open_project(doc.clone()).unwrap();
        single_runtime.test.export_pool_size.set(Some(1));
        *single_runtime.test.export_worker.borrow_mut() =
            Some(recording_keycaps_worker(Rc::default()));
        single_runtime.export_keycaps_stl();
        let [baseline_dl]: [_; 1] = single_runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| panic!("expected 1 download, got {d:?}"));

        let _ = platform::take_warnings();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        runtime.test.export_pool_size.set(Some(2));
        let primary_batches = Rc::new(RefCell::new(Vec::new()));
        let primary = recording_keycaps_worker(primary_batches.clone());
        let hung_helper = recording_keycaps_worker(Rc::default());
        hung_helper.hang_ready();
        *runtime.test.export_worker.borrow_mut() = Some(primary.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .push_back(hung_helper.clone());
        runtime.export_keycaps_stl();

        let [first_dl]: [_; 1] = runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| panic!("expected 1 download, got {d:?}: {}", runtime.status()));
        assert_eq!(first_dl.bytes, baseline_dl.bytes);
        assert!(hung_helper.is_closed());
        assert!(!primary.is_closed());
        assert_eq!(primary_batches.borrow().len(), 1);
        assert_eq!(runtime.workers.retained_export_helper_count(), 0);
        assert_eq!(platform::take_warnings().len(), 1);

        // Second export reuses primary without spawning or waiting on a new helper.
        let unspawned_helper = recording_keycaps_worker(Rc::default());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .push_back(unspawned_helper.clone());
        runtime.export_keycaps_stl();

        let [second_dl]: [_; 1] = runtime
            .files
            .take_downloads()
            .try_into()
            .unwrap_or_else(|d| panic!("expected 1 download, got {d:?}: {}", runtime.status()));
        assert_eq!(second_dl.bytes, baseline_dl.bytes);
        assert_eq!(runtime.test.export_helper_workers.borrow().len(), 1);
        assert!(!unspawned_helper.is_closed());
        assert_eq!(runtime.workers.retained_export_helper_count(), 0);
        assert!(platform::take_warnings().is_empty());
    }

    #[test]
    fn failed_helper_backs_off_until_close_export_worker_resets_session() {
        let doc = keycap_doc("keycaps-backoff-reset", 3, 6, true);
        let _ = platform::take_warnings();
        let runtime = Runtime::new().unwrap();
        runtime.open_project(doc).unwrap();
        runtime.test.export_pool_size.set(Some(2));

        let primary = recording_keycaps_worker(Rc::default());
        let failed_helper = recording_keycaps_worker(Rc::default());
        failed_helper.fail_ready();
        *runtime.test.export_worker.borrow_mut() = Some(primary);
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .push_back(failed_helper.clone());
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);
        assert!(failed_helper.is_closed());
        assert_eq!(platform::take_warnings().len(), 1);

        // Next export skips spawning a new helper while back-off is active.
        let queued_helper_batches = Rc::new(RefCell::new(Vec::new()));
        let queued_helper = recording_keycaps_worker(queued_helper_batches.clone());
        runtime
            .test
            .export_helper_workers
            .borrow_mut()
            .push_back(queued_helper);
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);
        assert_eq!(runtime.test.export_helper_workers.borrow().len(), 1);
        assert!(queued_helper_batches.borrow().is_empty());
        assert!(platform::take_warnings().is_empty());

        // close_export_worker resets back-off so the next export spawns helpers again.
        runtime.workers.close_export_worker();
        *runtime.test.export_worker.borrow_mut() = Some(recording_keycaps_worker(Rc::default()));
        runtime.export_keycaps_stl();
        assert_eq!(runtime.files.take_downloads().len(), 1);
        assert!(runtime.test.export_helper_workers.borrow().is_empty());
        assert_eq!(queued_helper_batches.borrow().len(), 1);
        assert_eq!(runtime.workers.retained_export_helper_count(), 1);
    }

    #[test]
    fn retain_ready_workers_pointer_filter_keeps_primary_at_index_zero() {
        let primary = recording_keycaps_worker(Rc::default());
        primary.close();
        let failed_helper = recording_keycaps_worker(Rc::default());
        let unready_helper = recording_keycaps_worker(Rc::default());
        let live_helper = recording_keycaps_worker(Rc::default());
        let mut workers = vec![
            primary.clone(),
            failed_helper.clone(),
            unready_helper.clone(),
            live_helper.clone(),
        ];

        retain_ready_workers(&mut workers, &[failed_helper], &[unready_helper]);

        assert_eq!(workers.len(), 2);
        assert!(Rc::ptr_eq(&workers[0], &primary));
        assert!(Rc::ptr_eq(&workers[1], &live_helper));
    }

    #[test]
    fn get_or_create_export_workers_falls_back_when_helper_creation_fails() {
        let runtime = Runtime::new().unwrap();
        let primary = recording_keycaps_worker(Rc::default());
        let mut attempts = 0usize;
        let workers = runtime
            .workers
            .get_or_create_export_workers(3, || {
                attempts += 1;
                match attempts {
                    1 => Ok(primary.clone()),
                    2 => Err("low memory".into()),
                    _ => Ok(recording_keycaps_worker(Rc::default())),
                }
            })
            .expect("primary succeeds even when a helper fails to spawn");
        assert_eq!(workers.len(), 2);
        assert!(Rc::ptr_eq(&workers[0], &primary));
        assert!(!primary.is_closed());
        assert_eq!(runtime.workers.retained_export_helper_count(), 1);
    }
}
