//! STEP model reads, collision subject queries and generated-body analysis.
use super::*;
use crate::model_delivery::{
    CadCollisionAssessment, IDENTITY_ROW_TRANSFORM_F64, assess_subject_collision_observation,
};
use boardstudio_web_host::cad_jobs::{
    CadCollisionMeshPair, CadReply, MAX_COLLISION_QUERY_BYTES, generated_geometry_identity,
    validate_collision_reply, validate_generated_analysis, validate_generated_analysis_request,
};
use boardstudio_web_host::cad_qualification::MeshDistance;

impl Runtime {
    fn require_collision_current(
        &self,
        current: &dyn Fn() -> bool,
        token: SnapshotToken,
        scope: &Scope,
        message: &str,
    ) -> Result<(), String> {
        (current() && self.snapshot_current(token, scope))
            .then_some(())
            .ok_or_else(|| message.into())
    }

    async fn model_worker(&self, scope: &Scope) -> Result<Rc<CadWorker>, String> {
        let worker = self.workers.model_worker(scope)?;
        worker.ready().await.map_err(|error| error.to_string())?;
        if let Some((start, duration_ms)) = worker.take_ready_timing() {
            crate::perf::record_duration("bs:cad_model_ready", start, duration_ms);
        }
        Ok(worker)
    }

    fn model_request(
        &self,
        prefix: &str,
        identity: &CadSnapshotIdentity,
        operation: CadOperation,
    ) -> CadRequest {
        let id = format!("{prefix}-{}-{}", identity.revision, self.operation().0);
        cad_request(id.clone(), id, identity, operation)
    }

    async fn run_tracked_cad_job(
        &self,
        worker: &CadWorker,
        request: &CadRequest,
        packaged_step: bool,
        cancel_on_stale: bool,
        stale_error: &str,
        is_still_current: impl FnOnce() -> bool,
    ) -> Result<CadReply, String> {
        self.previews
            .native_model_jobs
            .borrow_mut()
            .insert(request.job_id.clone());
        let reply = if packaged_step {
            worker.request_packaged_step(request.clone()).await
        } else {
            worker.request(request).await
        };
        let active = self
            .previews
            .native_model_jobs
            .borrow_mut()
            .remove(&request.job_id);
        let reply = reply.map_err(|error| error.to_string())?;
        if !active || !is_still_current() {
            if cancel_on_stale {
                let _ = worker.cancel(&request.job_id);
            }
            return Err(stale_error.into());
        }
        Ok(reply)
    }

    pub(super) async fn read_step_model(
        &self,
        bytes: VerifiedModelBytes,
        import_options: CadStepImportOptions,
        context: StepReadContext,
    ) -> Result<MeshArrays, String> {
        let StepReadContext {
            scope,
            token,
            revision,
            is_current,
            collision,
        } = context;
        if !is_current() || self.scope().as_ref() != Some(&scope) {
            return Err("STEP model request became stale before worker setup".into());
        }
        let worker = self.model_worker(&scope).await?;
        if !is_current() || self.scope().as_ref() != Some(&scope) {
            return Err("STEP model request became stale before dispatch".into());
        }
        let identity = super::export_bytes::scoped_snapshot_identity(&scope, token, revision);
        let prefix = if collision {
            "case-model-evidence-step"
        } else if import_options.target_deflection_mm.is_some() {
            "case-model-refine-step"
        } else {
            "case-model-step"
        };
        let request = CadRequest {
            source_sha256: Some(bytes.sha256().to_owned()),
            step_import_options: Some(import_options),
            input_bytes: bytes.bytes().to_vec(),
            ..self.model_request(prefix, &identity, CadOperation::ReadStep)
        };
        let rtt_start = crate::perf::now();
        let reply = self
            .run_tracked_cad_job(
                &worker,
                &request,
                bytes.is_packaged(),
                true,
                "STEP model request became stale after parsing",
                || is_current() && self.scope().as_ref() == Some(&scope),
            )
            .await?;
        let rtt_end = crate::perf::now();
        if rtt_start >= 0.0 && rtt_end >= rtt_start {
            let dur = reply
                .timings
                .as_ref()
                .map(|t| t.operation_ms)
                .filter(|&d| d > 0.0)
                .unwrap_or(rtt_end - rtt_start)
                .min(rtt_end - rtt_start);
            crate::perf::record_duration("bs:cad_read_step", rtt_start, dur);
        }
        let result = validate_reply(&request, reply, &identity).map_err(|error| {
            let _ = worker.cancel(&request.job_id);
            error.to_string()
        })?;
        let mesh = result
            .mesh
            .ok_or_else(|| "STEP model reader returned no mesh".to_owned())?;
        Ok(MeshArrays {
            positions: mesh.positions,
            normals: mesh.normals,
            colors: None,
            step_bounds: result.bounds,
            vendor_step: result.vendor_step.map(Rc::new),
        })
    }
}

pub struct CollisionQueryContext {
    pub scope: Scope,
    pub token: SnapshotToken,
    pub revision: u64,
    pub is_current: Rc<dyn Fn() -> bool>,
}

impl Runtime {
    pub async fn query_collision_subjects(
        &self,
        left: &CadCollisionSubject,
        right: &CadCollisionSubject,
        clearance_threshold_mm: f64,
        requested_accuracy_mm: Option<f64>,
        context: CollisionQueryContext,
    ) -> Result<CadCollisionResult, String> {
        let CollisionQueryContext {
            scope,
            token,
            revision,
            is_current,
        } = context;
        let batch = self.collision.batch.get();
        let identity = super::export_bytes::scoped_snapshot_identity(&scope, token, revision);
        let mut subjects = [left.clone(), right.clone()];
        for attempt in 0..2 {
            if batch != self.collision.batch.get()
                || !is_current()
                || !self.snapshot_current(token, &scope)
            {
                return Err("collision request became stale before dispatch".into());
            }
            let operands = subjects[0]
                .operand()
                .and_then(|left| subjects[1].operand().map(|right| (left, right)));
            let (left, right) = match operands {
                Ok(operands) => operands,
                Err(reason) => {
                    return Ok(CadCollisionResult {
                        source_interval_mm: None,
                        query_qualification: None,
                        observation: None,
                        left_provenance: None,
                        right_provenance: None,
                        assessment: CadCollisionAssessment::Unknown {
                            reasons: vec![reason],
                            refinement_requested: requested_accuracy_mm.is_some(),
                        },
                    });
                }
            };
            let query = CadCollisionQuery {
                left,
                right,
                clearance_threshold_mm,
                requested_accuracy_mm,
                qualification_limits: Default::default(),
            };
            let mut result = self
                .dispatch_collision_subjects(
                    [&subjects[0], &subjects[1]],
                    query,
                    scope.clone(),
                    identity.clone(),
                    is_current.clone(),
                )
                .await?;
            let unavailable = result.query_qualification.as_ref().is_some_and(|r| matches!(&r.mesh_distance, MeshDistance::Unknown { reasons } if reasons == &["evidence-unavailable"]));
            if attempt == 1 || !unavailable {
                return Ok(result);
            }
            for subject in &mut subjects {
                match self
                    .refresh_collision_subject(subject, &scope, token, revision, is_current.clone())
                    .await
                {
                    Ok(refreshed) => *subject = refreshed,
                    Err(error) => {
                        if let CadCollisionAssessment::Unknown { reasons, .. } =
                            &mut result.assessment
                        {
                            reasons.push(error);
                        }
                        if batch != self.collision.batch.get() || !is_current() {
                            return Err("collision preparation became stale".into());
                        }
                        return Ok(result);
                    }
                }
            }
        }
        unreachable!("bounded collision evidence recovery")
    }

    pub(super) async fn dispatch_collision_subjects(
        &self,
        subjects: [&CadCollisionSubject; 2],
        query: CadCollisionQuery,
        scope: Scope,
        identity: CadSnapshotIdentity,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<CadCollisionResult, String> {
        let [left, right] = subjects;
        let token = SnapshotToken(identity.token);
        let clearance_threshold_mm = query.clearance_threshold_mm;
        let requested_accuracy_mm = query.requested_accuracy_mm;
        let batch = self.collision.batch.get();
        if batch != self.collision.batch.get() {
            return Err("collision request became stale before dispatch".into());
        }
        self.require_collision_current(
            is_current.as_ref(),
            token,
            &scope,
            "collision request became stale before worker setup",
        )?;
        let (left_positions, left_tags) = left.mesh().ok_or("left analysis mesh is unavailable")?;
        let (right_positions, right_tags) =
            right.mesh().ok_or("right analysis mesh is unavailable")?;
        let pair_bytes = left_positions
            .len()
            .saturating_mul(8)
            .saturating_add(left_tags.len().saturating_mul(4))
            .saturating_add(right_positions.len().saturating_mul(8))
            .saturating_add(right_tags.len().saturating_mul(4));
        if pair_bytes > MAX_COLLISION_QUERY_BYTES {
            return Err("collision pair exceeds the 64 MiB limit before copying".into());
        }
        let worker = self.model_worker(&scope).await?;
        if self.collision.batch.get() != batch {
            return Err("collision request became stale before dispatch".into());
        }
        self.require_collision_current(
            is_current.as_ref(),
            token,
            &scope,
            "collision request became stale before dispatch",
        )?;
        let request = CadRequest {
            collision_query: Some(query),
            collision_meshes: Some(CadCollisionMeshPair {
                left_positions_mm_f64: left_positions.to_vec(),
                left_triangle_face_occurrence_indices: left_tags.to_vec(),
                right_positions_mm_f64: right_positions.to_vec(),
                right_triangle_face_occurrence_indices: right_tags.to_vec(),
            }),
            ..self.model_request(
                "case-model-collision",
                &identity,
                CadOperation::CollisionQuery,
            )
        };
        let rtt_start = crate::perf::now();
        let reply = self
            .run_tracked_cad_job(
                &worker,
                &request,
                false,
                false,
                "collision request became stale after parsing",
                || {
                    self.collision.batch.get() == batch
                        && is_current()
                        && self.snapshot_current(token, &scope)
                },
            )
            .await?;
        let rtt_end = crate::perf::now();
        if rtt_start >= 0.0 && rtt_end >= rtt_start {
            let dur = reply
                .timings
                .as_ref()
                .map(|t| t.operation_ms)
                .filter(|&d| d > 0.0)
                .unwrap_or(rtt_end - rtt_start)
                .min(rtt_end - rtt_start);
            crate::perf::record_duration("bs:cad_collision_query", rtt_start, dur);
        }
        let (result, validated) = validate_collision_reply(
            &request,
            reply,
            &identity,
            left.source_qualification()
                .zip(right.source_qualification())
                .map(|(left, right)| [left, right]),
        )
        .map_err(|error| format!("{error:?}"))?;
        Ok(assess_subject_collision_observation(
            left,
            right,
            clearance_threshold_mm,
            requested_accuracy_mm,
            Some((&validated, &validated.report().binding)),
            result
                .collision
                .ok_or("collision query returned no observation")?,
        ))
    }

    pub fn cancel_collision_checks(&self) {
        self.collision.cancel(&self.previews, &self.workers);
    }

    pub(super) async fn verified_collision_step_bytes(
        &self,
        sha: &str,
    ) -> Result<VerifiedModelBytes, String> {
        let bytes = self
            .load_document_asset(sha)
            .await?
            .ok_or("original vendor STEP bytes are unavailable")?;
        VerifiedModelBytes::verify_async(bytes, sha).await
    }

    async fn load_collision_evidence(
        &self,
        cache: &ModelDeliveryAdapter,
        sha: &str,
        options: CadStepImportOptions,
        context: StepReadContext,
    ) -> Result<Rc<CadVendorStep>, String> {
        let batch = format!(
            "{:?}/{}/{}/{}",
            context.scope,
            context.token.0,
            context.revision,
            self.collision.batch.get()
        );
        let current = context.is_current.clone();
        let load = async {
            let bytes = self.verified_collision_step_bytes(sha).await?;
            self.read_step_model(bytes, options, context).await
        };
        cache
            .refresh_step_evidence(sha, options, &batch, current, load)
            .await?
            .vendor_step
            .clone()
            .ok_or_else(|| "STEP evidence omitted its source asset".into())
    }

    pub(super) async fn refresh_collision_subject(
        &self,
        subject: &CadCollisionSubject,
        scope: &Scope,
        token: SnapshotToken,
        revision: u64,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<CadCollisionSubject, String> {
        let current = self.collision.current_guard(is_current);
        self.require_collision_current(
            current.as_ref(),
            token,
            scope,
            "evidence preparation became stale",
        )?;
        let mut refreshed = subject.clone();
        match &mut refreshed {
            CadCollisionSubject::VendorModel {
                vendor_step: Some(asset),
                ..
            } => {
                *asset = self
                    .load_collision_evidence(
                        &self.previews.case_model_delivery,
                        &asset.source_sha256,
                        asset.import_options,
                        StepReadContext {
                            scope: scope.clone(),
                            token,
                            revision,
                            is_current: current.clone(),
                            collision: true,
                        },
                    )
                    .await?;
            }
            CadCollisionSubject::GeneratedCaseBody {
                analysis: Some(asset),
                ..
            } => {
                let scene = self
                    .cad_scene()
                    .filter(|s| {
                        s.scope == *scope
                            && s.token == token
                            && s.snapshot.document.revision == revision
                    })
                    .ok_or("generated evidence has no current exact scene")?;
                let target = asset
                    .analysis_mesh
                    .as_ref()
                    .ok_or("generated evidence omitted descriptor")?
                    .settings
                    .target_deflection_mm;
                let key = generated_analysis_cache_key(&scene, &asset.geometry_identity, target);
                self.collision.prepare_generated_retry(&key)?;
                let prepared = self
                    .collision
                    .generated_analysis_prepared
                    .borrow()
                    .get(&asset.geometry_identity)
                    .cloned()
                    .ok_or("complete prepared source for generated evidence is unavailable")?;
                *asset = self
                    .analyze_prepared_generated_body(
                        &scene,
                        &prepared,
                        &asset.body_id,
                        target,
                        current.clone(),
                    )
                    .await?;
            }
            _ => return Err("source evidence cannot be prepared".into()),
        }
        self.require_collision_current(
            current.as_ref(),
            token,
            scope,
            "evidence preparation became stale after settlement",
        )?;
        Ok(refreshed)
    }

    pub async fn refine_collision_vendor(
        &self,
        scene: &CadScene,
        subject: &CadCollisionSubject,
        target_deflection_mm: f64,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<CadCollisionSubject, String> {
        let CadCollisionSubject::VendorModel {
            id,
            reference,
            row_transform_f64,
            vendor_step: Some(asset),
        } = subject
        else {
            return Err(format!(
                "{} has no retained vendor STEP source for refinement",
                subject.label()
            ));
        };
        self.require_collision_current(
            is_current.as_ref(),
            scene.token,
            &scene.scope,
            "vendor refinement became stale",
        )?;
        let is_current = self.collision.current_guard(is_current);
        let options = CadStepImportOptions {
            target_deflection_mm: Some(target_deflection_mm),
            ..asset.import_options
        };
        options.validate()?;
        let evidence = self
            .load_collision_evidence(
                &self.collision.vendor_refinement,
                &asset.source_sha256,
                options,
                StepReadContext {
                    scope: scene.scope.clone(),
                    token: scene.token,
                    revision: scene.snapshot.document.revision,
                    is_current,
                    collision: true,
                },
            )
            .await?;
        Ok(CadCollisionSubject::VendorModel {
            id: id.clone(),
            reference: reference.clone(),
            row_transform_f64: *row_transform_f64,
            vendor_step: Some(evidence),
        })
    }

    pub async fn generated_collision_subjects(
        self: &Rc<Self>,
        scene: &CadScene,
        accuracy: Option<f64>,
        current: Rc<dyn Fn() -> bool>,
    ) -> (Vec<CadCollisionSubject>, Vec<String>) {
        let (mut subjects, mut errors) = (Vec::new(), Vec::new());
        let mut push_body =
            |id: String, name: String, res: Result<Rc<CadGeneratedAnalysis>, String>| {
                let analysis = res.map_err(|e| errors.push(format!("{name}: {e}"))).ok();
                subjects.push(CadCollisionSubject::GeneratedCaseBody {
                    id,
                    name,
                    row_transform_f64: IDENTITY_ROW_TRANSFORM_F64,
                    analysis,
                });
            };
        for body in scene
            .prepared
            .bodies
            .iter()
            .filter(|b| b.body.id != "pcb-reference")
        {
            let res = self
                .analyze_generated_case_body(scene, &body.body.id, accuracy, current.clone())
                .await;
            push_body(body.body.id.clone(), body.body.name.clone(), res);
            if !current() {
                return (Vec::new(), Vec::new());
            }
        }
        let scene_identity = scene as *const CadScene as usize;
        let guard = current.clone();
        let pcb_current = self.weak_guard(move |runtime| {
            guard()
                && runtime
                    .cad_scene()
                    .is_some_and(|scene| Rc::as_ptr(&scene) as usize == scene_identity)
        });
        let pcb = async {
            let physical;
            let prepared = if scene
                .prepared
                .bodies
                .iter()
                .any(|body| body.body.id == "pcb-reference")
            {
                &scene.prepared
            } else {
                physical = self
                    .prepare_physical_step_assembly(
                        &format!("collision-pcb-{}", self.operation().0),
                        &scene.snapshot,
                        &scene.scope,
                        pcb_current.clone(),
                    )
                    .await?;
                &physical.prepared.prepared
            };
            self.analyze_prepared_generated_body(
                scene,
                prepared,
                "pcb-reference",
                accuracy,
                pcb_current.clone(),
            )
            .await
        }
        .await;
        let pcb_res = match pcb {
            Ok(analysis) if pcb_current() => Ok(analysis),
            Ok(_) => Err("unavailable: physical source preparation became stale".into()),
            Err(error) => Err(format!("unavailable: {error}")),
        };
        if !current() {
            return (Vec::new(), Vec::new());
        }
        push_body("pcb-reference".into(), "PCB".into(), pcb_res);
        (subjects, errors)
    }

    pub async fn analyze_generated_case_body(
        &self,
        scene: &CadScene,
        body_id: &str,
        target_deflection_mm: Option<f64>,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<Rc<CadGeneratedAnalysis>, String> {
        self.analyze_prepared_generated_body(
            scene,
            &scene.prepared,
            body_id,
            target_deflection_mm,
            is_current,
        )
        .await
    }

    pub(super) async fn analyze_prepared_generated_body(
        &self,
        scene: &CadScene,
        prepared: &PreparedCaseAssemblyIR,
        body_id: &str,
        target_deflection_mm: Option<f64>,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<Rc<CadGeneratedAnalysis>, String> {
        let is_current = self.collision.current_guard(is_current);
        let revision = scene.snapshot.document.revision;
        if !scene.is_exact()
            || !self
                .cad_scene()
                .is_some_and(|current| std::ptr::eq(current.as_ref(), scene))
        {
            return Err("generated analysis requires the current exact scene".into());
        }
        self.require_collision_current(
            is_current.as_ref(),
            scene.token,
            &scene.scope,
            "generated analysis requires the current exact scene",
        )?;
        let body = prepared
            .bodies
            .iter()
            .find(|body| body.body.id == body_id)
            .ok_or("generated analysis body is not in the prepared scene")?;
        let metadata = CadGeneratedAnalysisRequest {
            body_id: body_id.into(),
            geometry_identity: generated_geometry_identity(body)?,
            target_deflection_mm,
        };
        validate_generated_analysis_request(Some(prepared), revision, &metadata)?;
        let cache_key =
            generated_analysis_cache_key(scene, &metadata.geometry_identity, target_deflection_mm);
        if let Some(cached) = self
            .collision
            .generated_analysis_cache
            .borrow()
            .get(&cache_key)
        {
            validate_generated_analysis(&metadata, revision, cached)?;
            return Ok(cached.clone());
        }
        let worker = self.model_worker(&scene.scope).await?;
        self.require_collision_current(
            is_current.as_ref(),
            scene.token,
            &scene.scope,
            "generated analysis became stale before dispatch",
        )?;
        if let Some(receiver) = self.collision.join_or_retire_pending(&cache_key) {
            let result = receiver
                .await
                .map_err(|_| "generated analysis task was abandoned")?;
            self.require_collision_current(
                is_current.as_ref(),
                scene.token,
                &scene.scope,
                "joined generated analysis became stale",
            )?;
            return result;
        }
        let identity = super::export_bytes::snapshot_identity(&scene.snapshot, &scene.scope);
        let request = CadRequest {
            prepared: Some(PreparedCaseAssemblyIR {
                revision,
                bodies: vec![body.clone()],
            }),
            generated_analysis_request: Some(metadata),
            ..self.model_request(
                "case-model-analysis",
                &identity,
                CadOperation::AnalyzeGeneratedBody,
            )
        };
        self.collision
            .generated_analysis_pending
            .borrow_mut()
            .insert(
                cache_key.clone(),
                PendingGeneratedAnalysis {
                    task: request.job_id.clone(),
                    batch: self.collision.batch.get(),
                    waiters: Vec::new(),
                },
            );
        let result: GeneratedAnalysisResult = async {
            let reply = self
                .run_tracked_cad_job(
                    &worker,
                    &request,
                    false,
                    false,
                    "generated analysis became stale after dispatch",
                    || {
                        is_current()
                            && self.snapshot_current(scene.token, &scene.scope)
                            && self
                                .cad_scene()
                                .is_some_and(|current| std::ptr::eq(current.as_ref(), scene))
                    },
                )
                .await?;
            let result =
                validate_reply(&request, reply, &identity).map_err(|error| error.to_string())?;
            Ok(Rc::new(
                result
                    .generated_analysis
                    .ok_or("generated analysis returned no payload")?,
            ))
        }
        .await;
        if result.is_err() {
            let _ = worker.cancel(&request.job_id);
        }
        let analysis = self
            .collision
            .settle_pending(cache_key.clone(), &request.job_id, result)?;
        self.collision
            .store_analysis(cache_key, revision, body, analysis.clone());
        Ok(analysis)
    }
}
