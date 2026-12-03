use super::types::{OwnedAnalysis, WireRequest, same_scope, worker_message};
use crate::cad_jobs::{CadCollisionOperand, CadSnapshotIdentity, MAX_COLLISION_QUERY_BYTES};
use crate::cad_qualification as qualification;
use js_sys::Function;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;
use wasm_bindgen::JsValue;
use web_sys::DedicatedWorkerGlobalScope;

pub struct WorkerQueue {
    pub(super) fatal: Option<String>,
    pub(super) worker_scope: Option<DedicatedWorkerGlobalScope>,
    pub(super) load_baked_step: Option<Function>,
    pub pending: VecDeque<(WireRequest, Vec<u8>)>,
    pub cancelled: BTreeSet<String>,
    pub active: bool,
    pub active_job: Option<String>,
    pub active_request: Option<String>,
    pub generation: String,
    pub evidence: BTreeMap<String, Rc<OwnedAnalysis>>,
    pub(super) evidence_recency: VecDeque<String>,
    pub retained_bytes: usize,
    pub latest_snapshot: Option<CadSnapshotIdentity>,
}

impl Default for WorkerQueue {
    fn default() -> Self {
        let generation = Function::new_no_args("return crypto.randomUUID()")
            .call0(&JsValue::NULL)
            .ok()
            .and_then(|value| value.as_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("cad-worker-{:.0}", js_sys::Date::now()));
        Self {
            fatal: None,
            worker_scope: None,
            load_baked_step: None,
            pending: VecDeque::new(),
            cancelled: BTreeSet::new(),
            active: false,
            active_job: None,
            active_request: None,
            generation,
            evidence: BTreeMap::new(),
            evidence_recency: VecDeque::new(),
            retained_bytes: 0,
            latest_snapshot: None,
        }
    }
}

impl WorkerQueue {
    pub(super) fn notify_progress(&self, request_id: &str) {
        if let Some(scope) = &self.worker_scope {
            let _ = scope.post_message(&worker_message("progress", request_id));
        }
    }

    pub fn cancel_job(&mut self, job: &str) {
        if self.active_job.as_deref() == Some(job)
            || self
                .pending
                .iter()
                .any(|(request, _)| request.job_id == job)
        {
            self.cancelled.insert(job.into());
        }
        let keys = self
            .evidence
            .iter()
            .filter(|(_, entry)| entry.job == job)
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in keys {
            self.remove_evidence(&key);
        }
    }

    pub fn remove_evidence(&mut self, identity: &str) {
        if let Some(entry) = self.evidence.remove(identity) {
            self.retained_bytes -= entry.retained_bytes.unwrap_or(0);
        }
        self.evidence_recency.retain(|key| key != identity);
    }

    pub(super) fn remove_task_evidence(&mut self, task: &str) {
        let keys = self
            .evidence
            .iter()
            .filter(|(_, e)| e.task == task)
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in keys {
            self.remove_evidence(&key);
        }
    }

    pub(super) fn retain_analysis(&mut self, entry: Rc<OwnedAnalysis>) -> Result<(), String> {
        let Some(cost) = entry
            .retained_bytes
            .filter(|&n| n <= MAX_COLLISION_QUERY_BYTES)
        else {
            return Ok(());
        };
        let key = entry.reference.mesh_identity.clone();
        if self.evidence.contains_key(&key) {
            return Err("provider reused an owned mesh identity".into());
        }
        while self.evidence.len() >= 80
            || self.retained_bytes.saturating_add(cost) > MAX_COLLISION_QUERY_BYTES
        {
            let Some(victim) = self.evidence_recency.front().cloned() else {
                break;
            };
            self.remove_evidence(&victim);
        }
        self.retained_bytes += cost;
        self.evidence_recency.push_back(key.clone());
        self.evidence.insert(key, entry);
        Ok(())
    }

    pub fn lookup(
        &mut self,
        operand: &CadCollisionOperand,
        scope: &CadSnapshotIdentity,
        positions: &[f64],
        tags: &[u32],
    ) -> Result<Option<Rc<OwnedAnalysis>>, String> {
        qualification::validate_operand(operand)?;
        let reference = operand.analysis_ref.as_ref().ok_or("missing reference")?;
        if reference.worker_generation != self.generation {
            return Ok(None);
        }
        let Some(entry) = self.evidence.get(&reference.mesh_identity).cloned() else {
            return Ok(None);
        };
        if !same_scope(scope, &entry.scope)
            || &entry.reference != reference
            || operand.analysis_mesh.as_ref() != Some(&entry.descriptor)
            || entry.positions.len() != positions.len()
            || entry.tags != tags
            || entry
                .positions
                .iter()
                .zip(positions)
                .any(|(a, b)| a.to_bits() != b.to_bits())
        {
            return Err("known analysis reference has mismatched scope/source/descriptor".into());
        }
        self.evidence_recency
            .retain(|key| key != &reference.mesh_identity);
        self.evidence_recency
            .push_back(reference.mesh_identity.clone());
        Ok(Some(entry))
    }
}
