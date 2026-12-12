//! PCB handoff, physical STEP assembly and mechanical package exports.
use super::*;
use crate::captured_case::{captured_case_inputs_cached, resolved_mechanical_cached};
use crate::mechanical_package::{body_process_method, case_body_role};
use boardstudio_core_kernel::case::readers::body_mount_drills;
use boardstudio_model::model::{BodyRole, PlateMethod, Severity};

fn reject_plan_errors(plan: &ElectricalPlan, draft: bool) -> Result<(), String> {
    if draft {
        return Ok(());
    }
    let errs: Vec<_> = plan
        .diagnostics
        .iter()
        .filter(|f| f.severity == "error")
        .map(|f| f.message.as_str())
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("\n"))
    }
}

impl Runtime {
    pub(super) async fn pcb_handoff_bytes(
        self: &Rc<Self>,
        operation_id: OperationId,
        initial_snapshot: &AcceptedSnapshot,
        scope: &Scope,
        draft: bool,
    ) -> Result<(Vec<u8>, SnapshotToken), String> {
        let mut capture = self
            .workers
            .exports
            .borrow()
            .get(&operation_id)
            .cloned()
            .ok_or_else(|| "KiCad export owner was cancelled or superseded.".to_owned())?;
        if !matches!(&capture.kind, ExportKind::PcbHandoff { draft: captured_draft } if *captured_draft == draft)
            || &capture.scope != scope
            || capture.token != initial_snapshot.token
        {
            return Err("KiCad export no longer matches its captured board.".into());
        }
        let handoff_msg = "KiCad export was cancelled, superseded, or its accepted source changed.";
        let ensure = |c: &ExportState| {
            self.export_current(operation_id, c.token, &c.scope)
                .then_some(())
                .ok_or_else(|| handoff_msg.to_owned())
        };
        ensure(&capture)?;
        reject_unsaved_pcb_holes(initial_snapshot, scope, draft)?;
        let mut snapshot = initial_snapshot.clone();
        let mut plan =
            self.resolve_pcb_handoff_plan(operation_id, &snapshot, scope, None, &capture)?;
        reject_plan_errors(&plan, draft)?;
        if !pcb_wiring_is_applied(&snapshot.document, &plan) {
            capture = self.commit_pcb_handoff(
                operation_id,
                &capture,
                boardstudio_application::ExportCommitRequest::ApplyElectrical {
                    plan: plan.clone(),
                    draft,
                },
            )?;
            snapshot = self
                .accepted_snapshot()
                .ok_or_else(|| "Accepted board snapshot disappeared after wiring.".to_owned())?;
            reject_unsaved_pcb_holes(&snapshot, scope, draft)?;
            plan = self.resolve_pcb_handoff_plan(operation_id, &snapshot, scope, None, &capture)?;
            reject_plan_errors(&plan, draft)?;
        }
        ensure(&capture)?;
        let mut populations = Vec::new();
        for instance in snapshot
            .document
            .hardware
            .as_ref()
            .into_iter()
            .flat_map(|hardware| hardware.instances.iter())
            .filter(|instance| instance.board_id == scope.board_id)
        {
            let population = self.resolve_pcb_handoff_plan(
                operation_id,
                &snapshot,
                scope,
                Some(&instance.id),
                &capture,
            )?;
            if !draft && population.diagnostics.iter().any(|f| f.severity == "error") {
                return Err(format!(
                    "Resolve wiring findings for {} before export",
                    instance.name
                ));
            }
            populations.push((instance.name.clone(), population));
        }
        ensure(&capture)?;
        let archive = crate::pcb_handoff::build_handoff(
            crate::pcb_handoff::HandoffSource {
                operation_id,
                snapshot: &snapshot,
                scope,
                electrical_plan: plan.clone(),
                populations,
                draft,
            },
            crate::pcb_handoff::HandoffPorts { store: &self.store },
            || ensure(&capture),
        )
        .await?;
        capture = self.commit_pcb_handoff(
            operation_id,
            &capture,
            boardstudio_application::ExportCommitRequest::ProtectElectricalHandoff { plan },
        )?;
        ensure(&capture)?;
        Ok((archive, capture.token))
    }

    /// Share complete physical PCB preparation between export and collision.
    pub(super) async fn prepare_physical_step_assembly(
        &self,
        request_prefix: &str,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        is_current: Rc<dyn Fn() -> bool>,
    ) -> Result<PhysicalStepAssembly, String> {
        let ensure_current = || {
            is_current()
                .then_some(())
                .ok_or("Physical PCB preparation was cancelled or became stale.")
        };
        ensure_current()?;
        let mut prepared = prepare_captured_case(snapshot, scope, true)
            .map_err(|error| format!("Mechanical assembly resolution failed: {error:?}"))?;
        ensure_current()?;
        let pcb_source = captured_pcb_source(snapshot, scope)
            .map_err(|error| format!("Could not capture imported PCB source: {error:?}"))?;
        let mut pcb_source_thickness = None;
        if let Some(source) = &pcb_source {
            let bytes = self
                .load_preview_document_asset(&source.asset, is_current.clone())
                .await?;
            ensure_current()?;
            pcb_source_thickness =
                install_source_pcb(request_prefix, source, bytes, &mut prepared)?;
        }
        Ok(PhysicalStepAssembly {
            prepared,
            pcb_source,
            pcb_source_thickness,
        })
    }

    pub(super) async fn mechanical_package_bytes(
        self: &Rc<Self>,
        operation_id: OperationId,
        initial_snapshot: &AcceptedSnapshot,
        scope: &Scope,
        package_scope: MechanicalPackageScope,
    ) -> Result<Vec<u8>, String> {
        let ensure_current = || self.require_export_current(operation_id, initial_snapshot, scope);
        ensure_current()?;
        let (assembly, configuration) = resolved_mechanical_cached(initial_snapshot, scope)
            .map_err(|error| format!("Mechanical assembly resolution failed: {error:?}"))?;
        let revision = initial_snapshot.document.revision;
        if assembly.revision != revision || assembly.case.revision != revision {
            return Err("Mechanical assembly belongs to another revision.".into());
        }
        package_scope.check(&assembly, &configuration).map_err(|blocker| {
            match blocker {
                MechanicalPackageBlocker::UnsavedPcbHoles =>
                    "Save automatic closure locations in Case before exporting for manufacturing so mounting bosses receive PCB holes.".into(),
                MechanicalPackageBlocker::NoParts => package_scope.missing_parts_message().into(),
                MechanicalPackageBlocker::Assembly | MechanicalPackageBlocker::Dfm => {
                    let errors = package_scope.findings(&assembly, &configuration)
                        .filter(|finding| finding.severity == Severity::Error)
                        .map(|finding| finding.message.as_str())
                        .collect::<Vec<_>>();
                    if errors.is_empty() {
                        "Mechanical findings block fabrication. Review the Case diagnostics.".into()
                    } else {
                        errors.join("\n")
                    }
                }
            }
        })?;
        let selected = assembly
            .case
            .bodies
            .iter()
            .enumerate()
            .filter_map(|(index, body)| {
                let method = body_process_method(&configuration, &body.body.id);
                package_scope
                    .includes_body(method)
                    .then_some((index, body, method))
            })
            .collect::<Vec<_>>();
        let captured = captured_case_inputs_cached(initial_snapshot, scope)
            .map_err(|error| format!("Could not capture mechanical inputs: {error:?}"))?;
        let (document, scene) = &*captured;
        let full = package_scope == MechanicalPackageScope::Full;
        let (identity, prepared, pcb_source, pcb_source_thickness) = if full {
            let runtime = self.clone();
            let token = initial_snapshot.token;
            let captured_scope = scope.clone();
            let physical = self
                .prepare_physical_step_assembly(
                    &format!("mechanical-export-{}", operation_id.0),
                    initial_snapshot,
                    scope,
                    Rc::new(move || runtime.export_current(operation_id, token, &captured_scope)),
                )
                .await?;
            (
                physical.prepared.identity,
                physical.prepared.prepared,
                physical.pcb_source,
                physical.pcb_source_thickness,
            )
        } else {
            if !boardstudio_web_host::cad_jobs::revision_supported_by_cad_boundary(revision) {
                return Err(
                    "Case revision exceeds the exact integer range of the CAD boundary.".into(),
                );
            }
            // JLC single-process packages reuse the host's cached full-assembly
            // preparation when warm (populated by Case preview/generation or a
            // Full export), filtered to this package's bodies, instead of
            // re-running Core preparation on every export.
            let keep: BTreeSet<&str> = selected
                .iter()
                .map(|(_, body, _)| body.body.id.as_str())
                .collect();
            let prepared = match crate::captured_case::prepared_case_bodies_cached(
                initial_snapshot,
                scope,
                &keep,
            ) {
                Some(prepared) => prepared,
                None => CoreEngine::prepare_case(&CaseAssemblyIR {
                    revision,
                    bodies: selected
                        .iter()
                        .map(|(_, body, _)| (*body).clone())
                        .collect(),
                })?,
            };
            (
                super::export_bytes::snapshot_identity(initial_snapshot, scope),
                prepared,
                None,
                None,
            )
        };
        ensure_current()?;

        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut paths = BTreeSet::new();
        let mut verified_stls = Vec::new();
        let plate_id = assembly
            .case
            .bodies
            .iter()
            .find(|body| case_body_role(&assembly, body) == BodyRole::Plate)
            .map(|body| body.body.id.as_str());
        if full
            && plate_id
                .is_some_and(|id| *body_process_method(&configuration, id) == PlateMethod::PcbFr4)
        {
            let contours = scene
                .board_contours
                .iter()
                .find(|item| {
                    item.board_id == scope.board_id && item.contours.iter().any(|ring| !ring.hole)
                })
                .map(|item| item.contours.as_slice())
                .ok_or_else(|| "The selected board has no resolved outline contours.".to_owned())?;
            let result =
                boardstudio_core_artifact::artifact::export_mechanical_plate(document, contours)
                    .map_err(|error| error.format_with_diagnostics())?;
            if result.revision != initial_snapshot.document.revision {
                return Err("Core returned a mechanical plate for another revision.".into());
            }
            for file in result.files {
                push_mechanical_file(
                    &mut files,
                    &mut paths,
                    format!("plate-kicad/{}", file.filename),
                    file.content.into_bytes(),
                )?;
            }
        }

        self.with_export_worker(operation_id, async |worker| {
            ensure_current()?;
            if full || package_scope == MechanicalPackageScope::JlcCncStep {
                let assembled = request_mechanical_cad(
                    worker,
                    operation_id,
                    "assembly-step",
                    &identity,
                    CadOperation::ExportStep,
                    prepared.clone(),
                )
                .await?;
                ensure_current()?;
                push_mechanical_file(
                    &mut files,
                    &mut paths,
                    if full {
                        "parts/assembly.step"
                    } else {
                        "cnc-step/assembly.step"
                    }
                    .into(),
                    assembled.step,
                )?;
            }

            let board = document
                .boards
                .iter()
                .find(|board| board.id == scope.board_id)
                .ok_or_else(|| "The selected board is no longer available.".to_owned())?;
            for (index, source, method) in selected {
                ensure_current()?;
                let prepared_body = prepared
                    .bodies
                    .iter()
                    .find(|body| body.body.id == source.body.id)
                    .cloned()
                    .ok_or_else(|| format!("Prepared CAD body '{}' is missing.", source.body.id))?;
                let part_name = format!(
                    "{}-{}",
                    index + 1,
                    mechanical_filename_component(&source.body.name)
                );
                let part = PreparedCaseAssemblyIR {
                    revision,
                    bodies: vec![prepared_body],
                };
                if *method == PlateMethod::Printed {
                    let result = request_mechanical_cad(
                        worker,
                        operation_id,
                        &format!("part-{index}-stl"),
                        &identity,
                        CadOperation::ExportStl,
                        part,
                    )
                    .await?;
                    ensure_current()?;
                    let (Some(bytes), Some(report)) = (result.stl, result.stl_report) else {
                        return Err(format!("CAD returned no verified STL for {part_name}."));
                    };
                    let path = format!("3d-print-stl/{part_name}.stl");
                    push_mechanical_file(&mut files, &mut paths, path.clone(), bytes)?;
                    verified_stls.push(VerifiedStl {
                        part_id: source.body.id.clone(),
                        path,
                        report,
                    });
                    if !full {
                        continue;
                    }
                } else {
                    let result = request_mechanical_cad(
                        worker,
                        operation_id,
                        &format!("part-{index}-step"),
                        &identity,
                        CadOperation::ExportStep,
                        part,
                    )
                    .await?;
                    ensure_current()?;
                    let directory = if *method == PlateMethod::Cnc {
                        "cnc-step"
                    } else {
                        "parts"
                    };
                    push_mechanical_file(
                        &mut files,
                        &mut paths,
                        format!("{directory}/{part_name}.step"),
                        result.step,
                    )?;
                }

                let mut outline_contours = source.contours.clone();
                for mount in body_mount_drills(&source.body) {
                    outline_contours.push(boardstudio_model::model::Contour {
                        hole: true,
                        points: (0..96)
                            .map(|point| {
                                let angle = point as f64 * std::f64::consts::TAU / 96.0;
                                boardstudio_model::model::Vec2 {
                                    x: mount.at.x + mount.diameter / 2.0 * angle.cos(),
                                    y: mount.at.y + mount.diameter / 2.0 * angle.sin(),
                                }
                            })
                            .collect(),
                    });
                }
                let mut export_board = board.clone();
                export_board.id = source.body.id.clone();
                export_board.name = source.body.name.clone();
                export_board.outline_ids.clear();
                export_board.part_ids.clear();
                export_board.net_ids.clear();
                export_board.traces.clear();
                export_board.vias.clear();
                for (extension, format) in [
                    ("dxf", boardstudio_model::model::OutlineExportFormat::Dxf),
                    ("svg", boardstudio_model::model::OutlineExportFormat::Svg),
                ] {
                    let filename = format!("{part_name}.{extension}");
                    let file = boardstudio_core_artifact::artifact::export_outline(
                        boardstudio_model::model::OutlineExportRequest {
                            filename: filename.clone(),
                            board: export_board.clone(),
                            contours: outline_contours.clone(),
                            format,
                        },
                    )
                    .map_err(|error| error.format_with_diagnostics())?;
                    if file.filename != filename {
                        return Err("Core returned a mechanical outline under another name.".into());
                    }
                    push_mechanical_file(
                        &mut files,
                        &mut paths,
                        format!("outlines/{}", file.filename),
                        file.content.into_bytes(),
                    )?;
                }
            }
            Ok(())
        })
        .await?;
        ensure_current()?;

        push_mechanical_file(
            &mut files,
            &mut paths,
            "FABRICATION.md".into(),
            mechanical_fabrication_notes(document, &assembly, package_scope, &verified_stls)
                .into_bytes(),
        )?;
        push_mechanical_file(
            &mut files,
            &mut paths,
            "dfm-report.json".into(),
            dfm_report(&assembly, &configuration, package_scope, &verified_stls)?,
        )?;
        if full {
            push_mechanical_file(
                &mut files,
                &mut paths,
                "critical-fit.svg".into(),
                critical_fit_drawing(&assembly, &configuration)?.into_bytes(),
            )?;
            let assembly_json = serde_json::json!({
                "revision": initial_snapshot.document.revision,
                "pcbReference": if pcb_source.is_some() {
                    "Source-backed unpopulated PCB; component solids are not included"
                } else { "Nominal unpopulated PCB only; component solids are not included" },
                "pcbSource": pcb_source.as_ref().map(|source| serde_json::json!({
                    "referenceId": source.reference.id,
                    "assetId": source.asset.id,
                    "sha256": source.asset.sha256,
                    "declaredThicknessMm": pcb_source_thickness,
                })),
                "stack": assembly.stack,
                "diagnostics": assembly.diagnostics,
            });
            push_mechanical_file(
                &mut files,
                &mut paths,
                "assembly.json".into(),
                serde_json::to_vec_pretty(&assembly_json)
                    .map_err(|error| format!("Could not serialize mechanical assembly: {error}"))?,
            )?;
        }
        ensure_current()?;
        crate::portable_archive::pack_files(files)
    }

    pub(super) fn resolve_pcb_handoff_plan(
        &self,
        operation_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
        instance_id: Option<&str>,
        capture: &ExportState,
    ) -> Result<ElectricalPlan, String> {
        if !self.export_current(operation_id, capture.token, &capture.scope) {
            return Err("Accepted board changed before wiring resolution.".into());
        }
        let plan = self.resolve_export_wiring(snapshot, &scope.board_id, instance_id);
        self.export_current(operation_id, capture.token, &capture.scope)
            .then_some(())
            .ok_or_else(|| {
                "KiCad export was cancelled, superseded, or its accepted source changed.".to_owned()
            })?;
        plan
    }

    fn commit_pcb_handoff(
        self: &Rc<Self>,
        export_operation_id: OperationId,
        capture: &ExportState,
        commit: boardstudio_application::ExportCommitRequest,
    ) -> Result<ExportState, String> {
        if !self.export_current(export_operation_id, capture.token, &capture.scope) {
            return Err("KiCad export no longer owns the accepted wiring source.".into());
        }
        let outcome = self.apply_sync(|session| {
            session.export_commit(
                export_operation_id,
                capture.token,
                capture.scope.clone(),
                commit,
            )
        });
        let accepted = match outcome {
            Ok(boardstudio_application::ExportCommitOutcome::Committed(snapshot)) => snapshot,
            Ok(boardstudio_application::ExportCommitOutcome::Superseded) => {
                return Err("KiCad export no longer owns the accepted wiring source.".into());
            }
            Err(reason) => return Err(format!("Could not accept export wiring change: {reason}")),
        };
        let mut updated = capture.clone();
        updated.token = accepted.token;
        if !self.session.borrow().export_is_current(
            export_operation_id,
            updated.token,
            &updated.scope,
        ) {
            return Err("Export wiring changed the captured project or board.".into());
        }
        self.workers
            .exports
            .borrow_mut()
            .insert(export_operation_id, updated.clone());
        Ok(updated)
    }

    pub(super) async fn footprint_export_bytes(
        self: &Rc<Self>,
        operation_id: OperationId,
        snapshot: &AcceptedSnapshot,
        scope: &Scope,
    ) -> Result<Vec<u8>, String> {
        let ensure_current = || self.require_export_current(operation_id, snapshot, scope);
        crate::export_footprints::build_zip(
            crate::export_footprints::ExportSource {
                operation_id,
                snapshot,
                store: &self.store,
            },
            ensure_current,
        )
        .await
    }
}

fn reject_unsaved_pcb_holes(
    snapshot: &AcceptedSnapshot,
    scope: &Scope,
    draft: bool,
) -> Result<(), String> {
    if draft {
        return Ok(());
    }
    if resolved_mechanical_cached(snapshot, scope)
        .is_ok_and(|(assembly, _)| assembly.closure_holes_blocking_fabrication())
    {
        return Err(SAVE_PCB_HOLES_MESSAGE.into());
    }
    let shared_instance_blocked = snapshot
        .document
        .hardware
        .as_ref()
        .into_iter()
        .flat_map(|hardware| hardware.instances.iter())
        .filter(|instance| instance.board_id == scope.board_id)
        // The current scope was already resolved above; resolving it again
        // would duplicate the same check.
        .filter(|instance| Some(&instance.id) != scope.instance_id.as_ref())
        .any(|instance| {
            let mut instance_scope = scope.clone();
            instance_scope.instance_id = Some(instance.id.clone());
            resolved_mechanical_cached(snapshot, &instance_scope)
                .is_ok_and(|(assembly, _)| assembly.closure_holes_blocking_fabrication())
        });
    if shared_instance_blocked {
        return Err(SAVE_PCB_HOLES_MESSAGE.into());
    }
    Ok(())
}

async fn request_mechanical_cad(
    worker: &CadWorker,
    operation_id: OperationId,
    name: &str,
    identity: &CadSnapshotIdentity,
    operation: CadOperation,
    prepared: boardstudio_model::model::PreparedCaseAssemblyIR,
) -> Result<CadResult, String> {
    use boardstudio_web_host::cad_jobs::ExportMeshQuality;

    let request_id = format!("mechanical-{}-{name}", operation_id.0);
    let mut request = prepared_cad_request(
        request_id,
        format!("mechanical-job-{}-{name}", operation_id.0),
        identity,
        operation,
        prepared,
    );
    if operation == CadOperation::Exact {
        request.body_digests = request
            .prepared
            .as_ref()
            .map(|assembly| {
                assembly
                    .bodies
                    .iter()
                    .map(|body| {
                        boardstudio_web_host::cad_jobs::body_geometry_digest(body)
                            .ok_or_else(|| "body geometry is not fingerprintable".to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
    }
    if operation == CadOperation::ExportStl {
        request.stl_options = Some(ExportMeshQuality::StandardPrint.options());
    }
    let reply = worker
        .request(&request)
        .await
        .map_err(|error| format!("CAD mechanical geometry failed: {error}"))?;
    validate_reply(&request, reply, identity)
        .map_err(|error| format!("CAD mechanical geometry failed: {error:?}"))
}
