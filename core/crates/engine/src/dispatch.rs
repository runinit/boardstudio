use super::apply::{affects_outline, apply_with_ledger, validate_project_name};
use super::preview::{changed_ids, preview_electrical_loss_findings};
use super::scene_reuse::{
    SettledStagger, StaggerPreview, ValidatedBoardScene, is_column_stagger,
    replacement_keeps_scene, settled_outline_changes,
};
use super::*;
use boardstudio_model::case_readiness::case_outline_available;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[cfg(test)]
#[path = "scene_reuse/mirrored_outline_tests.rs"]
mod mirrored_outline_tests;
#[cfg(test)]
#[path = "scene_reuse/tests.rs"]
mod scene_reuse_tests;

/// Regenerate saved generator projections whose courtyard is not explicitly
/// authored, so the opened document agrees with what export renders from the
/// current generators (ADR-0003). The normalizer preserves authored
/// courtyard/keycap overrides and saved pad IDs and nets. A definition the
/// current generators cannot render keeps its saved projection: open stays
/// compatible with legacy data and export reports the render failure.
fn normalize_stale_generator_definitions(document: &mut ProjectDoc) {
    for definition in &mut document.definitions {
        let stale = definition.generator.is_some()
            && definition
                .envelope_source
                .as_ref()
                .and_then(|source| source.courtyard)
                != Some(EnvelopeOrigin::Authored);
        if stale && let Ok(normalized) = normalize_definition_cached(definition) {
            *definition = normalized;
        }
    }
}

/// Memoized [`generators::normalize_definition`].
///
/// Normalization re-renders the generator footprint from scratch, which costs
/// ~5 ms natively on Split 42's four generator-backed definitions and runs on
/// every `open`. Normalization is a pure function of the input definition
/// within one binary, so results are cached by the definition's serialized
/// bytes: a repeat open of an unchanged (already normalized) definition hits
/// the cache and returns a bit-identical clone. The cache is bounded and
/// shared across engine instances so reopening the same project pays the
/// render at most once.
const NORMALIZE_CACHE_MAX: usize = 64;

fn normalize_cache() -> &'static Mutex<HashMap<Vec<u8>, PartDefinition>> {
    static CACHE: OnceLock<Mutex<HashMap<Vec<u8>, PartDefinition>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn normalize_definition_cached(definition: &PartDefinition) -> Result<PartDefinition, String> {
    let key = serde_json::to_vec(definition).map_err(|error| error.to_string())?;
    if let Some(hit) = normalize_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
    {
        return Ok(hit.clone());
    }
    let normalized = generators::normalize_definition(definition.clone())?;
    let mut cache = normalize_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if cache.len() >= NORMALIZE_CACHE_MAX {
        cache.clear();
    }
    cache.insert(key, normalized.clone());
    Ok(normalized)
}

impl CoreEngine {
    /// Validate a typed Open candidate before retiring editor work, without changing Core.
    pub fn validate_open(document: &ProjectDoc) -> Result<(), String> {
        Self::prepare_open(document).map(|_| ())
    }

    /// Validate and canonicalize an Open candidate without committing it.
    /// Pair with [`CoreEngine::open_prepared`] to run validation once.
    pub fn prepare_open(document: &ProjectDoc) -> Result<PreparedOpen, String> {
        Self::prepare_open_document(document).map(|document| PreparedOpen { document })
    }

    fn prepare_open_document(document: &ProjectDoc) -> Result<ProjectDoc, String> {
        if document.format != "boardstudio/v2" {
            return Err("Unsupported document format".into());
        }
        document_format::require_current_version(document.format_version)?;
        if document.revision == u64::MAX {
            return Err("Document revision is exhausted".into());
        }
        if let Some(message) = validate::duplicate_top_level_identity(document) {
            return Err(message);
        }
        if document
            .layouts
            .iter()
            .any(|layout| layout.mirror_link.is_some())
        {
            return Err("Layout mirror links are unsupported; use a mirrored pair".into());
        }
        mirrored_half::validate_pairs(document)?;
        let mut canonical = document.clone();
        canonical.scripts.clear();
        layout::resolve(&mut canonical)?;
        constraints::resolve(&mut canonical)?;
        generators::document_error(&canonical)?;
        normalize_stale_generator_definitions(&mut canonical);
        if let Some(map) = &canonical.keymap {
            keymap::validate(map)?;
        }
        let resolved = mirrored_half::project_document(&canonical);
        if let Some(message) = validate::duplicate_top_level_identity(resolved.geometry()) {
            return Err(message);
        }
        let geometry = resolved.geometry();
        for profile in geometry
            .definitions
            .iter()
            .filter_map(|definition| definition.mechanical_profile.as_ref())
        {
            if let Some(layout) = &profile.socket_layout {
                layout.validate()?;
            }
            if let Some(socket) = &profile.socket {
                socket.validate()?;
            }
        }
        let instances = geometry
            .hardware
            .iter()
            .flat_map(|hardware| &hardware.instances);
        for config in geometry
            .mechanical
            .iter()
            .chain(instances.filter_map(|instance| instance.mechanical.as_ref()))
        {
            if let Some(battery) = &config.battery {
                battery.placement.validate_target(geometry)?;
            }
        }
        Ok(canonical)
    }

    pub fn open(&mut self, document: ProjectDoc) -> Result<CommittedScene, String> {
        self.move_preview = None;
        let prepared = Self::prepare_open(&document)?;
        self.open_prepared(prepared)
    }

    /// Commit a document already validated by [`CoreEngine::prepare_open`].
    /// Runs no validation itself; scene projection can still fail.
    pub fn open_prepared(&mut self, prepared: PreparedOpen) -> Result<CommittedScene, String> {
        self.move_preview = None;
        let document = prepared.document;
        self.clear_erosion_cache();
        self.identity_ledger = mechanical::edit::MechanicalIdentityLedger::seeded(&document);
        self.document = document;
        self.undo.clear();
        self.redo.clear();
        self.recompute();
        self.project_committed_scene("open", vec![], true, None)
    }

    pub fn undo(&mut self) -> Result<CommittedScene, String> {
        self.history(History::Undo)
    }

    pub fn redo(&mut self) -> Result<CommittedScene, String> {
        self.history(History::Redo)
    }

    pub fn snapshot(&self) -> Result<CommittedScene, String> {
        let scene = self.scene_with_unchanged_geometry("snapshot", vec![])?;
        Ok(self.committed(scene))
    }

    pub fn resolve_modules(
        document: &ProjectDoc,
        board_id: &str,
        preview_top_z: Option<f64>,
    ) -> Result<ModuleResolution, String> {
        let resolved = mirrored_half::project_document(document);
        let document = resolved.geometry();
        let mut result = modules::resolve_modules(document, board_id);
        modules::prepare_preview(
            document,
            board_id,
            &mut result,
            preview_top_z.unwrap_or(0.0),
        )?;
        Ok(result)
    }

    pub fn resolve_keycaps(
        document: &ProjectDoc,
        board_id: &str,
        cases: Option<&PreparedCaseAssemblyIR>,
    ) -> KeycapResolution {
        keycaps::resolve(
            mirrored_half::project_document(document).geometry(),
            board_id,
            cases,
        )
    }

    pub fn generate_firmware(
        request: &boardstudio_model::firmware::FirmwareRequest,
    ) -> Result<boardstudio_model::firmware::FirmwarePackage, String> {
        firmware::generate(request)
    }

    pub fn mechanical_profile(
        definition_id: String,
        source: MechanicalBuiltinProfile,
        plate_to_pcb: f64,
    ) -> Result<MechanicalPartProfile, String> {
        mechanical::builtin_profile(definition_id, source, plate_to_pcb)
    }

    pub fn resolve_mechanical(document: &ProjectDoc, contours: &[Contour]) -> MechanicalAssembly {
        mechanical::resolve(
            mirrored_half::project_document(document).geometry(),
            contours,
        )
    }

    pub fn prepare_case(ir: &CaseAssemblyIR) -> Result<PreparedCaseAssemblyIR, String> {
        case::prepare(ir)
    }

    pub fn resolve_electrical(
        mut request: electrical::ElectricalPlanRequest,
    ) -> electrical::ElectricalPlan {
        request.document = mirrored_half::project_document(&request.document)
            .geometry()
            .clone();
        electrical::resolve(request)
    }

    pub fn project_matrices(
        &self,
        base_revision: u64,
        matrices: Vec<Matrix>,
    ) -> Result<(u64, Vec<MatrixScene>), String> {
        if base_revision != self.document.revision {
            return Err("Stale base revision".into());
        }
        let mut projection_doc = self.document.clone();
        let mut seen = BTreeSet::new();
        for matrix in &matrices {
            if !seen.insert(&matrix.id) {
                return Err("Duplicate draft matrix identity".into());
            }
            if let Some(existing) = projection_doc
                .matrices
                .iter_mut()
                .find(|existing| existing.id == matrix.id)
            {
                *existing = matrix.clone();
            } else {
                projection_doc.matrices.push(matrix.clone());
            }
        }
        layout::refresh_existing(&mut projection_doc)?;
        let mut scenes = Vec::with_capacity(matrices.len());
        for matrix in matrices {
            matrix::valid_projection_matrix(&matrix)?;
            scenes.push(matrix::project_matrix(
                &matrix,
                &projection_doc,
                matrix::ProjectionMode::Draft,
            )?);
        }
        Ok((self.document.revision, scenes))
    }

    pub fn apply_electrical(
        &mut self,
        base_revision: u64,
        plan: electrical::ElectricalPlan,
        draft: bool,
    ) -> Result<CommittedScene, String> {
        if base_revision != self.document.revision {
            return Err("Stale base revision".into());
        }
        let reviewed = electrical::resolve(electrical::ElectricalPlanRequest {
            document: self.resolved.geometry().clone(),
            instance_id: plan.instance_id.clone(),
            mode: plan.mode,
            locks: Default::default(),
            controller_profile: plan.controller_profile.clone(),
            board_id: plan.board_id.clone(),
            controller_part_id: plan.controller_part_id.clone(),
        });
        if reviewed.fingerprint != plan.fingerprint {
            return Err("The wiring inputs changed; resolve again before applying".into());
        }
        let mut document = self.document.clone();
        electrical::materialize_reviewed(&mut document, &reviewed, draft)?;
        self.commit_edit(EditCommand {
            base_revision,
            transaction_id: "apply-wiring".into(),
            phase: EditPhase::Commit,
            target_ids: vec![],
            operation: EditOperation::ReplaceDocument {
                document: Box::new(document),
            },
        })
    }

    pub fn review_electrical_remap(
        &mut self,
        base_revision: u64,
        board_id: String,
        expected_fingerprint: String,
    ) -> Result<CommittedScene, String> {
        if base_revision != self.document.revision {
            return Err("Stale base revision".into());
        }
        let Some(revision) = self.document.revision.checked_add(1) else {
            return Err("Document revision is exhausted".into());
        };
        let Some(config) = self.document.hardware.as_mut().and_then(|hardware| {
            hardware
                .boards
                .iter_mut()
                .find(|board| board.board_id == board_id)
        }) else {
            return Err("PCB wiring configuration is missing".into());
        };
        if config
            .protected_handoff
            .as_ref()
            .map(|baseline| baseline.fingerprint.as_str())
            != Some(expected_fingerprint.as_str())
        {
            return Err("The PCB handoff changed; review it again".into());
        }
        config.protected_handoff = None;
        self.reusable_scene = None;
        self.stagger_preview = None;
        self.move_preview = None;
        self.document.revision = revision;
        self.refresh_resolved();
        let scene = self.scene_with_unchanged_geometry("review-remap", vec![])?;
        Ok(self.committed(scene))
    }

    pub fn protect_electrical_handoff(
        &mut self,
        base_revision: u64,
        board_id: String,
        plan: electrical::ElectricalPlan,
    ) -> Result<CommittedScene, String> {
        if base_revision != self.document.revision {
            return Err("Stale base revision".into());
        }
        if plan.revision != self.document.revision {
            return Err("Wiring plan is stale".into());
        }
        if plan.board_id.as_deref() != Some(&board_id) {
            return Err("The handoff belongs to a different PCB".into());
        }
        let reviewed = electrical::resolve(electrical::ElectricalPlanRequest {
            document: self.resolved.geometry().clone(),
            instance_id: None,
            mode: plan.mode,
            locks: Default::default(),
            controller_profile: plan.controller_profile.clone(),
            board_id: plan.board_id.clone(),
            controller_part_id: plan.controller_part_id.clone(),
        });
        if plan.instance_id.is_some() || reviewed.fingerprint != plan.fingerprint {
            return Err("The handoff no longer matches the PCB wiring".into());
        }
        let hw = self.document.hardware.get_or_insert_with(Default::default);
        let index = hw.boards.iter().position(|b| b.board_id == board_id);
        let index = index.unwrap_or_else(|| {
            hw.boards.push(ElectricalBoardConfiguration {
                board_id: board_id.clone(),
                ..Default::default()
            });
            hw.boards.len() - 1
        });
        let board = &mut hw.boards[index];
        let mut assignments = board
            .protected_handoff
            .as_ref()
            .map(|baseline| baseline.assignments.clone())
            .unwrap_or_default();
        assignments.extend(electrical::handoff_assignments(&plan));
        self.reusable_scene = None;
        self.stagger_preview = None;
        self.move_preview = None;
        board.protected_handoff = Some(ElectricalHandoffBaseline {
            fingerprint: plan.fingerprint.clone(),
            revision: self.document.revision,
            assignments,
        });
        self.refresh_resolved();
        let scene = self.scene_with_unchanged_geometry("protect-handoff", vec![])?;
        Ok(self.committed(scene))
    }

    pub fn commit_edit(&mut self, command: EditCommand) -> Result<CommittedScene, String> {
        if command.phase != EditPhase::Commit {
            return Err("Expected a commit command".into());
        }
        let EditOutcome::Committed(committed) = self.apply_edit(command)? else {
            unreachable!("a commit produces a committed scene");
        };
        Ok(committed)
    }

    pub fn apply_edit(&mut self, command: EditCommand) -> Result<EditOutcome, String> {
        self.apply_edit_inner(
            command,
            #[cfg(test)]
            true,
        )
    }

    fn apply_edit_inner(
        &mut self,
        command: EditCommand,
        #[cfg(test)] allow_mirrored_outline_reuse: bool,
    ) -> Result<EditOutcome, String> {
        let move_preview = self
            .move_preview
            .take()
            .filter(|preview| command.phase == EditPhase::Commit && preview.matches(&command));
        if command.base_revision != self.document.revision {
            return Err("Stale base revision".into());
        }
        if let EditOperation::RenameProject { name } = command.operation {
            return self.rename_project(command.transaction_id, command.phase, name);
        }
        if command.phase == EditPhase::Commit
            && let Some(settled) = self
                .stagger_preview
                .as_ref()
                .and_then(|preview| preview.settled.as_ref())
            && settled.matches(&command.operation)
            && settled.document != self.document
        {
            // The settled Preview already applied and validated this pose-only edit.
            // Commit additionally checks the keymap, and publishes through normal history.
            if let Some(map) = &settled.document.keymap
                && let Err(message) = keymap::validate(map)
            {
                return Err(message);
            }
            let Some(mut preview) = self.stagger_preview.take() else {
                return Err("Settled stagger preview is missing".into());
            };
            let Some(SettledStagger {
                document,
                mut scene,
                ..
            }) = preview.settled.take()
            else {
                return Err("Settled stagger preview is missing".into());
            };
            return self
                .publish_prepared_edit(PreparedEdit {
                    transaction: command.transaction_id,
                    document,
                    changed: std::mem::take(&mut scene.changed_ids),
                    outline: Some(preview.projection().0),
                    board_geometry: None,
                    preview_scene: Some(scene),
                    reuse_scene: false,
                    cacheable: true,
                })
                .map(EditOutcome::Committed);
        }
        // A wholesale replacement is validated before layout can normalize
        // the incoming identities; publication validates its generated result again.
        if let EditOperation::ReplaceDocument { document } = &command.operation
            && let Some(message) = validate::duplicate_top_level_identity(document)
        {
            return Err(message);
        }
        if let Err(refusal) = mirrored_half::admit_edit(&self.document, &command.operation) {
            return Err(refusal.to_string());
        }
        if command.phase == EditPhase::Preview
            && matches!(
                &command.operation,
                EditOperation::MoveParts { .. }
                    | EditOperation::SetKeycapSize { .. }
                    | EditOperation::SetMatrix { .. }
                    | EditOperation::SetMatrixSplay { .. }
                    | EditOperation::SetMatrixPlacement { .. }
            )
        {
            return self.preview_edit(command).map(EditOutcome::Preview);
        }
        let (mut next, mut changed, layout_settled) =
            self.settle_edit_draft(&command.operation, false)?;
        // Ticket 10: every committed edit that changed the document re-runs the
        // adaptive spacing pass. It runs after resolve so the minimum sees the
        // final geometry, and before the no-op check so a genuine edit that
        // only moves the halves still publishes. Skipped when the edit changed
        // nothing, so no-op commits stay no-ops. Same Undo entry: the spacing
        // lands in `next` before the undo snapshot is pushed. Creation owns
        // its own gap (ticket 11). The settled stagger route excludes linked
        // layouts, so there is no half-frame or spacing adjustment to run.
        let mut spacing_changed = false;
        if command.phase == EditPhase::Commit
            && !layout_settled
            && next != self.document
            && !matches!(
                command.operation,
                EditOperation::CreateMirroredPair { .. } | EditOperation::CreateMirroredHalf { .. }
            )
        {
            let mut adapted = layout::adapt_spacing(&mut next, &self.document)?;
            spacing_changed = !adapted.is_empty();
            if spacing_changed {
                layout::resolve(&mut next)?;
                changed.append(&mut adapted);
                changed.sort();
                changed.dedup();
            }
        }
        if command.phase == EditPhase::Commit
            && next == self.document
            && !matches!(command.operation, EditOperation::ReplaceDocument { .. })
        {
            let scene = self.scene_with_board_geometry(
                self.accepted_scene_input(&command.transaction_id, changed),
                None,
            )?;
            return Ok(EditOutcome::Committed(self.committed(scene)));
        }
        let reuse_scene = command.phase == EditPhase::Commit
            && self.reusable_scene.is_some()
            && matches!(command.operation, EditOperation::ReplaceDocument { .. })
            && replacement_keeps_scene(&self.document, &mut next);
        mirrored_half::validate_pairs(&next)?;
        let resolved = self.project_settled_draft(&next, &mut changed)?;
        let move_preview = move_preview.filter(|_| {
            !spacing_changed
                && self.document.mirrored_pairs.is_empty()
                && move_scene_can_publish(&next)
        });
        let mirrored = !next.mirrored_pairs.is_empty() || !self.document.mirrored_pairs.is_empty();
        #[cfg(not(test))]
        let allow_mirrored_outline_reuse = true;
        let mirrored_outline_reused = mirrored
            && allow_mirrored_outline_reuse
            && can_reuse_mirrored_outline(&command, self.resolved.geometry(), resolved.geometry());
        let (outline, board_geometry, preview_scene) = if let Some(preview) = move_preview {
            (Some(preview.outline), None, Some(preview.scene))
        } else if mirrored {
            let outline =
                (!mirrored_outline_reused).then(|| outlines(resolved.geometry(), None, &[]));
            (outline, None, None)
        } else if reuse_scene || !affects_outline(&command.operation) {
            (None, None, None)
        } else {
            let (outline, board_geometry) = self.edited_outlines(&next, &command, layout_settled);
            (Some(outline), board_geometry, None)
        };
        if command.phase == EditPhase::Preview {
            let accepted = (&self.outline_cache, &self.contours, &self.findings);
            let (cache, contours, findings) = outline
                .as_ref()
                .map_or(accepted, |(cache, contours, findings)| {
                    (cache, contours, findings)
                });
            let mut findings = findings.clone();
            findings.extend(preview_electrical_loss_findings(
                self.resolved.geometry(),
                resolved.geometry(),
            ));
            return self
                .scene_with_board_geometry(
                    SceneInput {
                        transaction: &command.transaction_id,
                        changed,
                        document: resolved.geometry(),
                        contours,
                        geom_findings: &findings,
                        cache,
                    },
                    board_geometry,
                )
                .map(EditOutcome::Preview);
        }
        let cacheable = (outline.is_some() || mirrored_outline_reused)
            && !matches!(command.operation, EditOperation::MoveParts { .. });
        self.publish_prepared_edit(PreparedEdit {
            transaction: command.transaction_id,
            document: next,
            changed,
            outline,
            board_geometry,
            preview_scene,
            reuse_scene,
            cacheable,
        })
        .map(EditOutcome::Committed)
    }

    fn rename_project(
        &mut self,
        transaction: String,
        phase: EditPhase,
        name: String,
    ) -> Result<EditOutcome, String> {
        validate_project_name(&name)?;
        let name_changed = self.document.name != name;
        let changed = if name_changed && self.document.mirrored_pairs.is_empty() {
            // Non-prepared replacements report every Part and Outline ID. The
            // native-pair path diffs individual entities, so a rename reports none.
            changed_ids(&self.document, &self.document)
        } else {
            vec![]
        };
        if phase == EditPhase::Commit && name_changed {
            let revision = self
                .document
                .revision
                .checked_add(1)
                .ok_or("Document revision is exhausted")?;
            self.record_undo(self.document.clone());
            self.document.name = name;
            self.document.revision = revision;
            self.refresh_resolved();
        }
        // The accepted geometry, findings and identity ledger have no project-name dependency.
        let scene = self.scene_with_unchanged_geometry(&transaction, changed)?;
        Ok(match phase {
            EditPhase::Preview => EditOutcome::Preview(scene),
            EditPhase::Commit => EditOutcome::Committed(self.committed(scene)),
        })
    }

    fn accepted_scene_input<'a>(
        &'a self,
        transaction: &'a str,
        changed: Vec<String>,
    ) -> SceneInput<'a> {
        SceneInput {
            transaction,
            changed,
            document: self.resolved.geometry(),
            contours: &self.contours,
            geom_findings: &self.findings,
            cache: &self.outline_cache,
        }
    }

    fn scene_with_unchanged_geometry(
        &self,
        transaction: &str,
        changed: Vec<String>,
    ) -> Result<SceneDelta, String> {
        if let Some(mut scene) = self.reusable_scene.clone() {
            scene.revision = self.document.revision;
            transaction.clone_into(&mut scene.transaction_id);
            scene.changed_ids = changed;
            return Ok(scene);
        }
        self.scene_with_board_geometry(self.accepted_scene_input(transaction, changed), None)
    }

    fn committed(&self, scene: SceneDelta) -> CommittedScene {
        CommittedScene {
            scene,
            document: self.document.clone(),
        }
    }

    fn record_undo(&mut self, previous: ProjectDoc) {
        self.stagger_preview = None;
        self.move_preview = None;
        // Keep the latest 100 committed edits without retaining an unbounded document history.
        if self.undo.len() == 100 {
            self.undo.remove(0);
        }
        self.undo.push(previous);
        self.redo.clear();
    }

    fn publish_prepared_edit(&mut self, prepared: PreparedEdit) -> Result<CommittedScene, String> {
        let PreparedEdit {
            transaction,
            document: mut next,
            changed,
            outline,
            board_geometry,
            preview_scene,
            reuse_scene,
            cacheable,
        } = prepared;
        if let Some(message) = validate::duplicate_top_level_identity(&next) {
            return Err(message);
        }
        let Some(revision) = self.document.revision.checked_add(1) else {
            return Err("Document revision is exhausted".into());
        };
        next.revision = revision;
        if !reuse_scene {
            let cache = outline
                .as_ref()
                .map_or(&self.outline_cache, |(cache, _, _)| cache);
            outline_versions::refresh_recovery(&mut next, cache);
        }
        if self.document.id != next.id {
            self.clear_erosion_cache();
        }
        let previous = std::mem::replace(&mut self.document, next);
        self.record_undo(previous);
        self.refresh_resolved();
        self.identity_ledger.capture(&self.document);
        if reuse_scene {
            let scene = self.scene_with_unchanged_geometry(&transaction, changed)?;
            return Ok(self.committed(scene));
        }
        if let Some((cache, contours, findings)) = outline {
            self.outline_cache = cache;
            self.contours = contours;
            self.findings = findings;
        }
        if let Some(mut scene) = preview_scene {
            scene.revision = revision;
            scene.transaction_id = transaction;
            scene.changed_ids = changed;
            self.reusable_scene = cacheable.then(|| scene.clone());
            return Ok(self.committed(scene));
        }
        self.project_committed_scene(&transaction, changed, cacheable, board_geometry)
    }

    fn apply_layout_edit(
        &self,
        draft: &mut ProjectDoc,
        board_contours: &[BoardContours],
        operation: &EditOperation,
    ) -> Result<(Vec<String>, bool), String> {
        if let EditOperation::SetMatrixPlacement {
            matrix_id,
            change: MatrixPlacementChange::ColumnStagger { column, value },
        } = operation
            && self.reusable_scene.as_ref().is_some_and(|scene| {
                scene.matrix_scenes.len() == draft.matrices.len()
                    && scene
                        .matrix_scenes
                        .iter()
                        .any(|matrix| matrix.matrix_id == *matrix_id)
            })
            && let Some(changed) = matrix::placement::try_settled_column_stagger(
                draft,
                &self.document.parts,
                matrix_id,
                *column,
                *value,
            )
        {
            return Ok((changed, true));
        }
        apply_with_ledger(draft, board_contours, operation, &self.identity_ledger)
            .map(|changed| (changed, false))
    }

    /// Apply an operation to a fresh draft and settle layout dependents.
    ///
    /// Both commit (`edit`) and drag-preview (`preview_edit`) settlement flow
    /// through here. Previews skip keymap validation since they never publish,
    /// and preserve the electrical handoff only for part moves — other previews
    /// still materialize the same dependant poses the commit path publishes:
    /// anchored matrices follow from the anchor key's edited pose, and
    /// `resolve` (which starts with `validate`) refreshes every dependant
    /// without carrying handoff state. Generator checks run on every preview,
    /// even settled ones, while commits skip them for settled or wholesale
    /// replacements (`ReplaceDocument` is judged by its own arm in `apply`,
    /// which allows warnings).
    fn settle_edit_draft(
        &self,
        operation: &EditOperation,
        preview: bool,
    ) -> Result<(ProjectDoc, Vec<String>, bool), String> {
        let mut draft = self.document.clone();
        // Mechanical edits resolve against the accepted outline projection the user
        // sees, not a stale or re-derived one, so the accepted cache supplies it.
        let accepted_contours;
        let board_contours: &[BoardContours] = if matches!(
            operation,
            EditOperation::ApplyMechanicalEdit { .. } | EditOperation::ApplyMechanicalEdits { .. }
        ) {
            accepted_contours = geometry::board_contours(&self.document, &self.outline_cache).0;
            &accepted_contours
        } else {
            &[]
        };
        let (mut changed, layout_settled) =
            self.apply_layout_edit(&mut draft, board_contours, operation)?;
        if !preview
            && let Some(map) = &draft.keymap
            && let Err(message) = keymap::validate(map)
        {
            return Err(message);
        }
        if !preview || matches!(operation, EditOperation::MoveParts { .. }) {
            electrical::preserve_handoff(&self.document, &mut draft);
        }
        if !layout_settled {
            layout::resolve(&mut draft)?;
            settle_layout_dependents(
                &mut draft,
                operation,
                &mut changed,
                self.reusable_scene.is_some(),
            )?;
            // The settled stagger path preserves part identities.
            outline_controls::detach_removed(&self.document.parts, &mut draft);
            changed.extend(outline_versions::prune_removed_components(
                &self.document.parts,
                &mut draft,
            ));
        }
        changed.sort();
        changed.dedup();
        if preview
            || (!layout_settled && !matches!(operation, EditOperation::ReplaceDocument { .. }))
        {
            generators::introduced_error(&generators::parameter_problems(&self.document), &draft)?;
        }
        matrix::placement::validate_translation(&self.document.parts, &draft, operation)?;
        Ok((draft, changed, layout_settled))
    }

    /// Project a settled draft and extend the change list with affected mirror targets.
    fn project_settled_draft(
        &self,
        draft: &ProjectDoc,
        changed: &mut Vec<String>,
    ) -> Result<mirrored_half::ResolvedDoc, String> {
        let resolved = mirrored_half::project_document(draft);
        let affected: Vec<_> = self
            .resolved
            .affected_targets(changed)
            .chain(resolved.affected_targets(changed))
            .cloned()
            .collect();
        changed.extend(affected);
        changed.sort();
        changed.dedup();
        if let Some(message) = validate::duplicate_top_level_identity(resolved.geometry()) {
            return Err(message);
        }
        Ok(resolved)
    }

    fn preview_edit(&mut self, command: EditCommand) -> Result<SceneDelta, String> {
        // Layout and constraint settlement may rewrite anchors, change
        // membership, and prune outline versions, even for a single drag.
        let (draft, mut changed, layout_settled) =
            self.settle_edit_draft(&command.operation, true)?;
        let resolved_draft = self.project_settled_draft(&draft, &mut changed)?;
        let ((cache, contours, mut findings), board_geometry) =
            self.edited_outlines(resolved_draft.geometry(), &command, layout_settled);
        if !draft.mirrored_pairs.is_empty() {
            findings.extend(preview_electrical_loss_findings(
                self.resolved.geometry(),
                resolved_draft.geometry(),
            ));
        }
        let scene = self.scene_with_board_geometry(
            SceneInput {
                transaction: &command.transaction_id,
                changed,
                document: resolved_draft.geometry(),
                contours: &contours,
                geom_findings: &findings,
                cache: &cache,
            },
            board_geometry,
        )?;
        if matches!(command.operation, EditOperation::MoveParts { .. })
            && self.document.mirrored_pairs.is_empty()
            && move_scene_can_publish(&draft)
        {
            self.move_preview = Some(MovePreview {
                command,
                scene: scene.clone(),
                outline: (cache, contours, findings),
            });
        } else if layout_settled
            && let Some(preview) = &mut self.stagger_preview
            && preview.matches(&draft)
        {
            preview.settled = SettledStagger::new(&command.operation, draft, &scene);
        }
        Ok(scene)
    }

    fn edited_outlines(
        &mut self,
        draft: &ProjectDoc,
        command: &EditCommand,
        layout_settled: bool,
    ) -> (geometry::OutlineProjection, Option<ValidatedBoardScene>) {
        if let Some(moved) = self
            .reusable_scene
            .as_ref()
            .and_then(|_| settled_outline_changes(&self.document, draft, &command.operation))
        {
            if layout_settled && is_column_stagger(&command.operation) {
                return self.settled_stagger_projection(draft, &moved, command.phase);
            }
            return (outlines(draft, Some(&self.outline_cache), &moved), None);
        }
        (outlines(draft, None, &[]), None)
    }

    fn settled_stagger_projection(
        &mut self,
        draft: &ProjectDoc,
        moved: &[String],
        phase: EditPhase,
    ) -> (geometry::OutlineProjection, Option<ValidatedBoardScene>) {
        let preview = phase == EditPhase::Preview;
        let previous = match self.stagger_preview.take() {
            Some(previous) if previous.matches(draft) => {
                if !preview {
                    return previous.projection();
                }
                let projection = previous.clone_projection();
                self.stagger_preview = Some(previous);
                return projection;
            }
            other => other,
        };
        #[cfg(test)]
        self.stagger_outline_projections
            .set(self.stagger_outline_projections.get() + 1);
        let mut envelopes = previous
            .map(|previous| previous.envelopes)
            .unwrap_or_default();
        let (outline, board) =
            geometry::outlines_with_board_reuse(draft, &self.outline_cache, moved, &mut envelopes);
        let board = board.map(|board| self.validate_board_scene(draft, board));
        // Shared board geometry rules out saved versions and generated
        // recovery from Keep gap, which publication could otherwise refresh.
        if preview && let Some(board) = &board {
            self.stagger_preview = Some(StaggerPreview::new(
                draft,
                outline.clone(),
                board.clone(),
                envelopes,
            ));
        }
        (outline, board)
    }

    fn history(&mut self, direction: History) -> Result<CommittedScene, String> {
        self.move_preview = None;
        let Some(revision) = self.document.revision.checked_add(1) else {
            return Err("Document revision is exhausted".into());
        };
        let Some(mut next) = match direction {
            History::Undo => self.undo.last(),
            History::Redo => self.redo.last(),
        }
        .cloned() else {
            return Err("History is empty".into());
        };
        let mut changed = changed_ids(&self.document, &next);
        electrical::preserve_handoff(&self.document, &mut next);
        let (from, to) = match direction {
            History::Undo => (&mut self.undo, &mut self.redo),
            History::Redo => (&mut self.redo, &mut self.undo),
        };
        from.pop();
        to.push(self.document.clone());
        next.revision = revision;
        if self.document.id != next.id {
            self.clear_erosion_cache();
        }
        self.document = next;
        self.identity_ledger.capture(&self.document);
        self.recompute();
        let targets: Vec<_> = self.resolved.affected_targets(&changed).cloned().collect();
        changed.extend(targets);
        changed.sort();
        changed.dedup();
        let transaction = match direction {
            History::Undo => "undo",
            History::Redo => "redo",
        };
        self.project_committed_scene(transaction, changed, true, None)
    }

    fn project_committed_scene(
        &mut self,
        transaction: &str,
        changed: Vec<String>,
        cacheable: bool,
        board_geometry: Option<ValidatedBoardScene>,
    ) -> Result<CommittedScene, String> {
        let scene = self.scene_with_board_geometry(
            self.accepted_scene_input(transaction, changed),
            board_geometry,
        );
        // Recovery and linked alternatives can select snapshots that differ from
        // the inputs used to build the outline cache. Keep those on the full path.
        self.reusable_scene = scene
            .as_ref()
            .ok()
            .filter(|_| cacheable && self.document.board_outlines.is_empty())
            .cloned();
        scene.map(|scene| self.committed(scene))
    }

    fn recompute(&mut self) {
        self.stagger_preview = None;
        self.refresh_resolved();
        (self.outline_cache, self.contours, self.findings) =
            outlines(self.resolved.geometry(), None, &[]);
        // `refresh_recovery` only writes per-board recovery snapshots. The
        // mirrored projection above already reflects `self.document`, so
        // re-project only when the snapshots actually changed.
        let outlines_before = self.document.board_outlines.clone();
        outline_versions::refresh_recovery(&mut self.document, &self.outline_cache);
        if self.document.board_outlines != outlines_before {
            self.refresh_resolved();
        }
    }

    fn clear_erosion_cache(&mut self) {
        self.erosion_cache
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.erosion_cache.clear_poison();
    }

    fn validate_board_scene(
        &self,
        doc: &ProjectDoc,
        geometry: geometry::BoardSceneGeometry,
    ) -> ValidatedBoardScene {
        // Snapshot can project an uncached scene through &self. If a native
        // caller unwound during validation, fall back to an uncached pass.
        let mut erosions = (doc.id == self.document.id)
            .then(|| self.erosion_cache.lock().ok())
            .flatten();
        ValidatedBoardScene::new(doc, geometry, erosions.as_deref_mut())
    }

    fn scene_with_board_geometry(
        &self,
        input: SceneInput<'_>,
        board_geometry: Option<ValidatedBoardScene>,
    ) -> Result<SceneDelta, String> {
        #[cfg(test)]
        self.full_scene_projections
            .set(self.full_scene_projections.get() + 1);
        let SceneInput {
            transaction,
            changed,
            document: doc,
            contours,
            geom_findings,
            cache,
        } = input;
        let matrix_order = matrix::evaluation::order(doc)?;
        let mut findings = geom_findings.to_vec();
        let definition_ids: BTreeSet<_> =
            doc.definitions.iter().map(|def| def.id.as_str()).collect();
        for part in &doc.parts {
            if !definition_ids.contains(part.definition_id.as_str()) {
                findings.push(Finding {
                    id: format!("part:{}:definition", part.id),
                    severity: Severity::Error,
                    scope: Scope::Layout,
                    message: "Part definition is missing".into(),
                    target_ids: vec![part.id.clone()],
                });
            }
        }
        let validate::SceneDiagnostics {
            findings: document_findings,
            hardware_markers,
            keycaps,
            modules: module_scenes,
            matrices: mut matrix_scenes,
        } = validate::scene_diagnostics(doc);
        findings.extend(document_findings);
        let ValidatedBoardScene {
            geometry:
                geometry::BoardSceneGeometry {
                    contours: board_contours,
                    outlines: board_outline_scenes,
                    findings: board_findings,
                    markers: corner_markers,
                },
            findings: outline_findings,
            markers: mut finding_markers,
        } = board_geometry.unwrap_or_else(|| {
            #[cfg(test)]
            self.independent_board_projections
                .set(self.independent_board_projections.get() + 1);
            self.validate_board_scene(doc, geometry::board_scene_geometry(doc, cache))
        });
        let fitted_targets: BTreeSet<_> = board_findings
            .iter()
            .filter(|finding| finding.id.ends_with(":feature:outline:corners:fitted"))
            .flat_map(|finding| finding.target_ids.iter().cloned())
            .collect();
        findings.retain(|finding| {
            finding.id != "outline:corners:fitted"
                || !finding
                    .target_ids
                    .iter()
                    .all(|id| fitted_targets.contains(id))
        });
        findings.extend(board_findings);
        // Mechanical pair fit findings recomputed from accepted state, so readiness and
        // the selected export gates see them instead of only a transient assembly
        // diagnostic. A Case-scope finding blocks its affected assembly's output; a
        // fabricated-drill violation is Pcb scope and blocks only that board.
        findings.extend(crate::mechanical::inputs::pair_findings(
            doc,
            &board_contours,
        ));
        findings.extend(outline_findings);
        finding_markers.extend(inputs::finding_markers(doc, &findings));
        finding_markers.extend(hardware_markers);
        finding_markers.extend(modules::finding_markers(doc, &findings));
        let mut generic_markers: BTreeMap<(String, String), Vec<Contour>> = BTreeMap::new();
        for marker in outline_validation::feature_markers(doc, &findings, &finding_markers) {
            generic_markers
                .entry((marker.finding_id, marker.board_id))
                .or_default()
                .extend(marker.contours);
        }
        for ((finding_id, board_id), contours) in generic_markers {
            finding_markers.push(FindingMarker {
                finding_id,
                board_id,
                contours,
            });
        }
        finding_markers.extend(corner_markers);
        for (board, keycaps) in doc.boards.iter().zip(keycaps) {
            finding_markers.extend(keycaps.finding_markers(&board.id, &findings));
        }
        for board in &board_contours {
            if board.contours.is_empty() {
                findings.push(Finding {
                    id: format!("board:{}:empty-outline", board.board_id),
                    severity: Severity::Error,
                    scope: Scope::Pcb,
                    message: "Board outline resolves to no area".into(),
                    target_ids: vec![board.board_id.clone()],
                });
            }
        }
        let (readiness, board_readiness) =
            compute_readiness(doc, contours, &board_contours, &findings);
        let mut scene = SceneDelta {
            module_scenes,
            revision: doc.revision,
            transaction_id: transaction.into(),
            changed_ids: changed,
            transforms: doc
                .parts
                .iter()
                .map(|part| Transform {
                    id: part.id.clone(),
                    // Ticket 12: the canvas draws half-frame parts at their
                    // evaluated board poses; storage stays within-half.
                    pose: layout::evaluated_part_pose(doc, part),
                })
                .collect(),
            matrix_scenes: matrix_order
                .into_iter()
                .filter_map(|index| matrix_scenes[index].take())
                .collect(),
            contours: contours.to_vec(),
            board_contours,
            board_readiness,
            board_outline_scenes,
            finding_markers,
            findings,
            readiness,
        };
        compute_case_readiness(doc, &mut scene);
        Ok(scene)
    }

    // The golden boundary fixtures pin the JSON reply variants, IDs and error revisions.
    #[cfg(feature = "wire-json")]
    pub fn handle(&mut self, request: CoreRequest) -> CoreReply {
        use CoreRequest::*;
        let revision = self.document.revision;
        let (id, result) = match request {
            Open { id, document } => (id, self.open(document).map(EditOutcome::Committed)),
            Edit { id, command } => (id, self.apply_edit(command)),
            Undo { id } => (id, self.undo().map(EditOutcome::Committed)),
            Redo { id } => (id, self.redo().map(EditOutcome::Committed)),
            Snapshot { id } => (id, self.snapshot().map(EditOutcome::Committed)),
            ApplyElectrical {
                id,
                base_revision,
                plan,
                draft,
            } => (
                id,
                self.apply_electrical(base_revision, plan, draft)
                    .map(EditOutcome::Committed),
            ),
            ReviewElectricalRemap {
                id,
                base_revision,
                board_id,
                expected_fingerprint,
            } => (
                id,
                self.review_electrical_remap(base_revision, board_id, expected_fingerprint)
                    .map(EditOutcome::Committed),
            ),
            ProtectElectricalHandoff {
                id,
                base_revision,
                board_id,
                plan,
            } => (
                id,
                self.protect_electrical_handoff(base_revision, board_id, plan)
                    .map(EditOutcome::Committed),
            ),
            ResolveModules {
                id,
                document,
                board_id,
                preview_top_z,
            } => {
                return match Self::resolve_modules(&document, &board_id, preview_top_z) {
                    Ok(result) => CoreReply::ModulesResolved { id, result },
                    Err(message) => CoreReply::Error {
                        id,
                        revision: document.revision,
                        message,
                    },
                };
            }
            ResolveKeycaps {
                id,
                document,
                board_id,
                cases,
            } => {
                return CoreReply::KeycapsResolved {
                    id,
                    result: Self::resolve_keycaps(&document, &board_id, cases.as_ref()),
                };
            }
            GenerateFirmware { id, request } => {
                return match Self::generate_firmware(&request) {
                    Ok(package) => CoreReply::FirmwareGenerated { id, package },
                    Err(message) => CoreReply::Error {
                        id,
                        revision,
                        message,
                    },
                };
            }
            MechanicalProfile {
                id,
                definition_id,
                source,
                plate_to_pcb,
            } => {
                return match Self::mechanical_profile(definition_id, source, plate_to_pcb) {
                    Ok(profile) => CoreReply::MechanicalProfile { id, profile },
                    Err(message) => CoreReply::Error {
                        id,
                        revision,
                        message,
                    },
                };
            }
            ResolveMechanical {
                id,
                document,
                contours,
            } => {
                return CoreReply::MechanicalResolved {
                    id,
                    assembly: Self::resolve_mechanical(&document, &contours),
                };
            }
            PrepareCase { id, ir } => {
                return match Self::prepare_case(&ir) {
                    Ok(ir) => CoreReply::CasePrepared { id, ir },
                    Err(message) => CoreReply::Error {
                        id,
                        revision: ir.revision,
                        message,
                    },
                };
            }
            ProjectMatrices {
                id,
                base_revision,
                matrices,
            } => {
                return match self.project_matrices(base_revision, matrices) {
                    Ok((revision, matrix_scenes)) => CoreReply::MatrixProjections {
                        id,
                        revision,
                        matrix_scenes,
                    },
                    Err(message) => CoreReply::Error {
                        id,
                        revision,
                        message,
                    },
                };
            }
            ResolveElectrical { id, request } => {
                return CoreReply::ElectricalResolved {
                    id,
                    plan: Self::resolve_electrical(request),
                };
            }
        };
        match result {
            Ok(EditOutcome::Preview(scene)) => CoreReply::Preview { id, scene },
            Ok(EditOutcome::Committed(CommittedScene { scene, document })) => CoreReply::Scene {
                id,
                scene,
                document: Box::new(document),
            },
            Err(message) => CoreReply::Error {
                id,
                revision: self.document.revision,
                message,
            },
        }
    }
}

/// Pure export-readiness projection over the assembled scene findings.
fn compute_readiness(
    doc: &ProjectDoc,
    contours: &[Contour],
    board_contours: &[BoardContours],
    findings: &[Finding],
) -> (Readiness, Vec<BoardReadiness>) {
    // A finding attributed to a linked alternative the board has not selected is
    // visible but never blocks the selected outline or another board (ADR-0001/0002).
    let active =
        |finding: &Finding| !outline_versions::is_inactive_version_finding(doc, &finding.id);
    let layout = !findings
        .iter()
        .filter(|finding| active(finding))
        .any(|f| matches!(f.scope, Scope::Layout) && matches!(f.severity, Severity::Error));
    let outline = !contours.is_empty()
        && !findings
            .iter()
            .filter(|finding| active(finding))
            .any(|f| matches!(f.scope, Scope::Outline) && matches!(f.severity, Severity::Error));
    let pcb = layout
        && !doc.boards.is_empty()
        && !findings
            .iter()
            .filter(|finding| active(finding))
            .any(|f| matches!(f.scope, Scope::Pcb) && matches!(f.severity, Severity::Error));
    let board_readiness: Vec<BoardReadiness> = board_contours
        .iter()
        .filter_map(|board| {
            let owner = doc.boards.iter().find(|item| item.id == board.board_id)?;
            let relevant = |finding: &Finding| {
                finding.target_ids.is_empty()
                    || finding.target_ids.iter().any(|id| {
                        id == &board.board_id
                            || owner.outline_ids.contains(id)
                            || owner.part_ids.contains(id)
                            || owner.net_ids.contains(id)
                    })
            };
            let invalid_pcb = findings
                .iter()
                .filter(|finding| active(finding))
                .any(|finding| {
                    matches!(finding.severity, Severity::Error)
                        && matches!(finding.scope, Scope::Pcb)
                        && relevant(finding)
                });
            let invalid_outline =
                findings
                    .iter()
                    .filter(|finding| active(finding))
                    .any(|finding| {
                        matches!(finding.severity, Severity::Error)
                            && matches!(finding.scope, Scope::Pcb)
                            && finding
                                .id
                                .starts_with(&format!("board:{}:", board.board_id))
                            && (finding.id.contains(":outline")
                                || finding.id.contains(":feature:")
                                || finding.id.ends_with(":empty-outline"))
                    });
            let outline = !board.contours.is_empty() && !invalid_outline;
            let valid_layout = !findings
                .iter()
                .filter(|finding| active(finding))
                .any(|finding| {
                    finding.severity == Severity::Error
                        && finding.scope == Scope::Layout
                        && relevant(finding)
                });
            let pcb = valid_layout && outline && !invalid_pcb;
            Some(BoardReadiness {
                board_id: board.board_id.clone(),
                outline,
                pcb,
                case_ready: false,
            })
        })
        .collect();
    (
        Readiness {
            layout,
            outline,
            pcb,
            case_ready: false,
        },
        board_readiness,
    )
}

fn compute_case_readiness(doc: &ProjectDoc, scene: &mut SceneDelta) {
    let case_error =
        |finding: &Finding| finding.scope == Scope::Case && finding.severity == Severity::Error;
    for index in 0..scene.board_readiness.len() {
        let board_id = &scene.board_readiness[index].board_id;
        let owner = doc.boards.iter().find(|board| &board.id == board_id);
        let case_ready = case_outline_available(doc, scene, board_id)
            && !doc.mechanical_disabled
            && !scene.findings.iter().any(|finding| {
                case_error(finding)
                    && (finding.target_ids.is_empty()
                        || finding.target_ids.iter().any(|id| {
                            id == board_id
                                || owner.is_some_and(|board| board.part_ids.contains(id))
                                || doc.modules.iter().any(|module| {
                                    &module.host_board_id == board_id && &module.id == id
                                })
                        }))
            });
        scene.board_readiness[index].case_ready = case_ready;
    }
    scene.readiness.case_ready = scene.board_readiness.iter().any(|board| board.case_ready)
        && !scene.findings.iter().any(case_error);
}

fn settle_layout_dependents(
    doc: &mut ProjectDoc,
    operation: &EditOperation,
    changed: &mut Vec<String>,
    accepted_projection: bool,
) -> Result<(), String> {
    // Unlinked, unanchored parts with no constraint or assembly driver keep
    // their stored poses. The solver and link sync would have nothing to write.
    if accepted_projection
        && is_column_stagger(operation)
        && doc.constraints.is_empty()
        && doc.parts.iter().all(|part| part.anchor.is_none())
        && doc
            .matrices
            .iter()
            .all(|matrix| matrix.cells.iter().all(|cell| cell.assemblies.is_empty()))
    {
        return Ok(());
    }
    changed.extend(constraints::resolve_edit(doc, operation)?);
    Ok(())
}

enum History {
    Undo,
    Redo,
}

pub(super) struct MovePreview {
    command: EditCommand,
    scene: SceneDelta,
    outline: geometry::OutlineProjection,
}

impl MovePreview {
    fn matches(&self, commit: &EditCommand) -> bool {
        let (
            EditOperation::MoveParts { positions },
            EditOperation::MoveParts { positions: preview },
        ) = (&commit.operation, &self.command.operation)
        else {
            return false;
        };
        self.command.base_revision == commit.base_revision
            && self.command.transaction_id == commit.transaction_id
            && self.command.target_ids == commit.target_ids
            && positions
                .iter()
                .map(position_bits)
                .eq(preview.iter().map(position_bits))
    }
}

fn position_bits(position: &Position) -> (&str, u64, u64) {
    (
        &position.id,
        position.at.x.to_bits(),
        position.at.y.to_bits(),
    )
}

fn move_scene_can_publish(doc: &ProjectDoc) -> bool {
    // Linked electrical findings are preview-only. Protected gaps can refresh
    // saved recovery during publication and change the board projection.
    doc.mirrored_pairs.is_empty() && outline_has_no_recovery(doc)
}

fn outline_has_no_recovery(doc: &ProjectDoc) -> bool {
    doc.board_outlines.is_empty()
        && !doc.outline.iter().any(|feature| {
            matches!(feature, OutlineFeature::PartEnvelope { settings, .. }
                if settings.repair.as_ref().is_some_and(|repair| !repair.keep_gaps.is_empty()))
        })
}

fn can_reuse_mirrored_outline(
    command: &EditCommand,
    accepted: &ProjectDoc,
    next: &ProjectDoc,
) -> bool {
    use boardstudio_model::mechanical::change::{MechanicalChange, MechanicalDimension};
    if command.phase != EditPhase::Commit
        || !matches!(&command.operation, EditOperation::ApplyMechanicalEdit { edit }
        if matches!(edit.change, MechanicalChange::SetDimension {
            field: MechanicalDimension::WallThickness, ..
        }))
        || !outline_has_no_recovery(accepted)
        || !outline_has_no_recovery(next)
    {
        return false;
    }

    // With recovery excluded, open/history and mirrored commits establish the
    // accepted cache from these same resolved inputs. Composition reads the ordered
    // recipes, board ownership, flex slots, part/definition data (including tab
    // parameters), and the layout, anchor and mirror inputs to evaluated poses.
    macro_rules! inputs {
        ($doc:ident) => {
            (
                &$doc.outline,
                &$doc.boards,
                &$doc.flex_slots,
                &$doc.parts,
                &$doc.definitions,
                &$doc.layouts,
                &$doc.matrices,
                &$doc.constraints,
                &$doc.mirrored_pairs,
            )
        };
    }
    let before_inputs = inputs!(accepted);
    let after_inputs = inputs!(next);
    // Typed equality rejects changed geometry cheaply. Wire equality preserves
    // ordering and distinguishes equal floats with different bits, such as signed zero.
    before_inputs == after_inputs
        && serde_json::to_vec(&before_inputs)
            .ok()
            .zip(serde_json::to_vec(&after_inputs).ok())
            .is_some_and(|(accepted, next)| accepted == next)
        // Row and column layout omit zero values on the wire. Compare the
        // resulting pose bits of any independent part that reads them.
        && accepted.parts.iter().zip(&next.parts).all(|(before, after)| {
            before.anchor.is_none()
                || pose_bits(evaluated_part_pose(accepted, before))
                    == pose_bits(evaluated_part_pose(next, after))
        })
}

fn pose_bits(pose: Pose2) -> [u64; 3] {
    [
        pose.at.x.to_bits(),
        pose.at.y.to_bits(),
        pose.rotation.to_bits(),
    ]
}

struct PreparedEdit {
    transaction: String,
    document: ProjectDoc,
    changed: Vec<String>,
    outline: Option<geometry::OutlineProjection>,
    board_geometry: Option<ValidatedBoardScene>,
    preview_scene: Option<SceneDelta>,
    reuse_scene: bool,
    cacheable: bool,
}

struct SceneInput<'a> {
    transaction: &'a str,
    changed: Vec<String>,
    document: &'a ProjectDoc,
    contours: &'a [Contour],
    geom_findings: &'a [Finding],
    cache: &'a OutlineCache,
}

#[cfg(test)]
mod open_regression_tests {
    //! W2-C: `Library → Demo` open must stay bit-identical while the
    //! memoized generator normalization collapses the repeated per-open
    //! footprint re-renders (Split 42: 4 generator-backed definitions).
    use super::*;
    use boardstudio_model::mirrored_half::{MirrorDestination, MirroredPair};

    fn generator_def(id: &str) -> PartDefinition {
        generators::catalogue()
            .unwrap()
            .iter()
            .find(|def| def.id == id)
            .unwrap()
            .clone()
    }

    fn shell(name: &str, generator_backed: bool) -> ProjectDoc {
        let mut doc = ProjectDoc::empty("demo-template", name);
        if generator_backed {
            doc.definitions = vec![
                generator_def("generator:ceoloide/switch_mx"),
                generator_def("generator:ceoloide/mcu_nice_nano"),
                generator_def("generator:ceoloide/diode_tht_sod123"),
                generator_def("generator:ceoloide/reset_switch_smd_side"),
            ];
        } else {
            doc.definitions.push(
                serde_json::from_value(serde_json::json!({
                    "id": "demo-switch", "name": "Demo switch", "kind": "switch",
                    "keycap": {"x": 18.0, "y": 18.0},
                    "envelopeSource": {"courtyard": "authored", "keycap": "authored"},
                    "courtyard": [{"x": -7.0, "y": -7.0}, {"x": 7.0, "y": -7.0},
                                  {"x": 7.0, "y": 7.0}, {"x": -7.0, "y": 7.0}],
                    "pads": []
                }))
                .unwrap(),
            );
        }
        doc.outline.push(OutlineFeature::PartEnvelope {
            connections: vec![],
            settings: OutlineSettings::default(),
            id: "demo-outline".into(),
            part_ids: vec![],
            margin: 4.0,
            operation: Operation::Add,
        });
        doc.boards.push(Board {
            id: "demo-board".into(),
            name: "Main board".into(),
            outline_ids: vec!["demo-outline".into()],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        if generator_backed {
            let mut config: MechanicalConfiguration = serde_json::from_value(serde_json::json!({
                "boardId": "demo-board", "method": "printed",
                "architecture": {"kind": "rigid"},
                "plateThickness": 1.5, "plateFoamThickness": 0.5, "pcbThickness": 1.6,
                "bottomFoamThickness": 0.5,
                "bottomThickness": 2.0, "plateToPcb": 3.5,
                "wallThickness": 2.0, "clearance": 0.2, "profiles": []
            }))
            .unwrap();
            config.architecture = EnclosureArchitecture::floating_pcb_gasket_default();
            doc.mechanical = Some(config);
        }
        doc
    }

    fn commit_op(engine: &mut CoreEngine, rev: &mut u64, op: EditOperation) -> CommittedScene {
        let committed = engine
            .commit_edit(EditCommand {
                base_revision: *rev,
                transaction_id: format!("regression-{rev}"),
                phase: EditPhase::Commit,
                target_ids: vec![],
                operation: op,
            })
            .unwrap();
        *rev = committed.document.revision;
        committed
    }

    fn matrix(id: &str, rows: u32, columns: u32, origin: Vec2, definition_id: &str) -> Matrix {
        Matrix {
            id: id.into(),
            name: None,
            rows,
            columns,
            pitch: Vec2 { x: 19.05, y: 19.05 },
            origin,
            definition_id: definition_id.into(),
            part_ids: vec![],
            board_id: Some("demo-board".into()),
            mirror: None,
            rotation: None,
            edge_gap: Some(Vec2 { x: 1.05, y: 1.05 }),
            diode_direction: None,
            column_layout: vec![],
            row_layout: vec![],
            anchor: None,
            cells: vec![],
        }
    }

    /// Split 42 shape: one sourced half plus a mirrored pair, diodes, and an
    /// MCU, over generator-backed definitions.
    fn split42_like() -> ProjectDoc {
        const SWITCH: &str = "generator:ceoloide/switch_mx";
        let mut engine = CoreEngine::new();
        let opened = engine.open(shell("Split 42", true)).unwrap();
        let mut rev = opened.document.revision;
        let mut left = matrix(
            "left-main",
            3,
            6,
            Vec2 {
                x: -56.0,
                y: -19.05,
            },
            SWITCH,
        );
        left.mirror = Some(Mirror::X);
        left.column_layout = [0.0, 2.5, 3.0, -3.0, -5.0, 0.0]
            .into_iter()
            .map(|stagger| ColumnLayout {
                stagger,
                ..Default::default()
            })
            .collect();
        let committed = commit_op(
            &mut engine,
            &mut rev,
            EditOperation::SetMatrix {
                matrix: left,
                definitions: None,
            },
        );
        let mut doc = committed.document;
        let switch_poses: Vec<Pose2> = doc
            .parts
            .iter()
            .filter(|part| part.definition_id == SWITCH)
            .map(|part| part.pose)
            .collect();
        doc.parts.push(Part {
            id: "mcu-left".into(),
            reference: "U1".into(),
            definition_id: "generator:ceoloide/mcu_nice_nano".into(),
            pose: Pose2 {
                at: Vec2 { x: -34.5, y: 11.0 },
                rotation: 0.0,
            },
            side: Side::Front,
            keycap: None,
            outline: None,
            anchor: None,
            locked: None,
            generator_parameters: Default::default(),
            properties: Default::default(),
        });
        let mut extra = vec!["mcu-left".to_string()];
        for (index, pose) in switch_poses.iter().enumerate() {
            let id = format!("diode-left-{}", index + 1);
            doc.parts.push(Part {
                id: id.clone(),
                reference: format!("D{}", index + 1),
                definition_id: "generator:ceoloide/diode_tht_sod123".into(),
                pose: Pose2 {
                    at: Vec2 {
                        x: pose.at.x,
                        y: pose.at.y - 6.5,
                    },
                    rotation: pose.rotation,
                },
                side: Side::Front,
                keycap: None,
                outline: None,
                anchor: None,
                locked: None,
                generator_parameters: Default::default(),
                properties: Default::default(),
            });
            extra.push(id);
        }
        if let Some(board) = doc.boards.iter_mut().find(|board| board.id == "demo-board") {
            board.part_ids.extend(extra.iter().cloned());
        }
        doc.layouts.push(Layout {
            id: "left".into(),
            name: "Left".into(),
            board_id: "demo-board".into(),
            matrix_ids: vec!["left-main".into()],
            part_ids: extra,
            mirror_link: None,
        });
        doc.layouts.push(Layout {
            id: "right".into(),
            name: "Right".into(),
            board_id: "demo-board".into(),
            matrix_ids: vec![],
            part_ids: vec![],
            mirror_link: None,
        });
        doc.mirrored_pairs.push(MirroredPair {
            id: "right".into(),
            source: MirrorDestination::SameBoardLayout("left".into()),
            destination: MirrorDestination::SameBoardLayout("right".into()),
            mapping: Pose2 {
                at: Vec2::default(),
                rotation: 0.0,
            },
            overrides: vec![],
        });
        let committed = commit_op(
            &mut engine,
            &mut rev,
            EditOperation::ReplaceDocument {
                document: Box::new(doc),
            },
        );
        let mut doc = committed.document;
        doc.revision = 0;
        doc
    }

    #[test]
    fn stored_layout_links_cannot_enter_history() {
        let mut engine = CoreEngine::new();
        let accepted = engine.open(split42_like()).unwrap().document;
        let mut legacy = accepted.clone();
        legacy.layouts[1].mirror_link = Some(LayoutMirrorLink {
            source_id: "left".into(),
            axis_x: 0.0,
            split_gap: Some(40.0),
            spacing: Some(45.0),
            correspondences: vec![],
            exceptions: vec![],
        });
        assert!(engine.open(legacy.clone()).is_err());
        for operation in [
            EditOperation::SetLayout {
                layout: legacy.layouts[1].clone(),
            },
            EditOperation::ReplaceDocument {
                document: Box::new(legacy),
            },
        ] {
            assert!(
                engine
                    .commit_edit(EditCommand {
                        base_revision: accepted.revision,
                        transaction_id: "legacy".into(),
                        phase: EditPhase::Commit,
                        target_ids: vec![],
                        operation,
                    })
                    .is_err()
            );
        }
        assert_eq!(engine.snapshot().unwrap().document, accepted);
        assert!(engine.undo().is_err());
    }

    #[test]
    fn anchored_add_projects_one_counterpart_and_undo_removes_both() {
        let mut engine = CoreEngine::new();
        let before = engine.open(split42_like()).unwrap().document;
        let mut rev = before.revision;
        let added = commit_op(
            &mut engine,
            &mut rev,
            EditOperation::AddAnchoredMatrix {
                id: "thumb".into(),
                anchor: MatrixAnchor {
                    matrix_id: "left-main".into(),
                    row: 1,
                    column: 2,
                    follow: Follow::default(),
                    aggregate: None,
                },
            },
        )
        .document;
        assert_eq!(added.layouts[0].matrix_ids, ["left-main", "thumb"]);
        assert!(added.layouts[1].matrix_ids.is_empty());
        assert_eq!(added.matrices.len(), before.matrices.len() + 1);
        let projected = engine.resolved.geometry();
        let right = &projected.layouts[1].matrix_ids;
        assert_eq!(right.len(), 2);
        let thumb = projected
            .matrices
            .iter()
            .find(|m| m.id == right[1])
            .unwrap();
        let anchor = thumb.anchor.as_ref().unwrap();
        assert_eq!(
            (&anchor.matrix_id, anchor.row, anchor.column),
            (&right[0], 1, 2)
        );
        let mut undone = engine.undo().unwrap().document;
        undone.revision = before.revision;
        assert_eq!(undone, before);
        assert_eq!(engine.resolved.geometry().layouts[1].matrix_ids.len(), 1);
    }

    fn single_matrix_like(name: &str, rows: u32, columns: u32, origin: Vec2) -> ProjectDoc {
        let mut engine = CoreEngine::new();
        let opened = engine.open(shell(name, false)).unwrap();
        let mut rev = opened.document.revision;
        let committed = commit_op(
            &mut engine,
            &mut rev,
            EditOperation::SetMatrix {
                matrix: matrix("main", rows, columns, origin, "demo-switch"),
                definitions: None,
            },
        );
        let mut doc = committed.document;
        doc.layouts.push(Layout {
            id: "layout".into(),
            name: "Main".into(),
            board_id: "demo-board".into(),
            matrix_ids: vec!["main".into()],
            part_ids: vec![],
            mirror_link: None,
        });
        doc.revision = 0;
        doc
    }

    fn demo_like_documents() -> Vec<(&'static str, ProjectDoc)> {
        vec![
            ("split42", split42_like()),
            (
                "studio60",
                single_matrix_like(
                    "Studio 60",
                    5,
                    12,
                    Vec2 {
                        x: -104.775,
                        y: -38.1,
                    },
                ),
            ),
            (
                "macro12",
                single_matrix_like(
                    "Macro 12",
                    3,
                    4,
                    Vec2 {
                        x: -28.575,
                        y: -19.05,
                    },
                ),
            ),
        ]
    }

    #[test]
    fn open_rejects_an_empty_explicit_socket_layout() {
        let mut doc = shell("Imported", false);
        doc.definitions[0].mechanical_profile = Some(
            serde_json::from_value(serde_json::json!({
                "definitionId": "demo-switch", "source": "Imported", "cutouts": [],
                "plateToPcb": 0.0, "socketLayout": {"groups": []}
            }))
            .unwrap(),
        );
        assert!(
            CoreEngine::validate_open(&doc)
                .unwrap_err()
                .contains("Socket layout")
        );
    }

    #[test]
    fn repeated_demo_opens_agree_bit_for_bit() {
        for (name, doc) in demo_like_documents() {
            CoreEngine::validate_open(&doc)
                .unwrap_or_else(|message| panic!("{name} validate_open: {message}"));
            // The first open populates the normalization cache (cold path) and
            // the second reuses it (warm path); both must agree exactly.
            let first = CoreEngine::new()
                .open(doc.clone())
                .unwrap_or_else(|message| panic!("{name} first open: {message}"));
            let second = CoreEngine::new()
                .open(doc.clone())
                .unwrap_or_else(|message| panic!("{name} second open: {message}"));
            assert_eq!(first.scene, second.scene, "{name} scene");
            assert_eq!(first.document, second.document, "{name} document");
        }
    }

    #[test]
    fn open_prepared_matches_open_bit_for_bit() {
        for (name, doc) in demo_like_documents() {
            let direct = CoreEngine::new()
                .open(doc.clone())
                .unwrap_or_else(|message| panic!("{name} open: {message}"));
            let prepared = CoreEngine::prepare_open(&doc)
                .unwrap_or_else(|message| panic!("{name} prepare_open: {message}"));
            let single_pass = CoreEngine::new()
                .open_prepared(prepared)
                .unwrap_or_else(|message| panic!("{name} open_prepared: {message}"));
            assert_eq!(direct.scene, single_pass.scene, "{name} scene");
            assert_eq!(direct.document, single_pass.document, "{name} document");
        }
        // Validation failures surface identical errors through both spellings.
        let mut invalid = ProjectDoc::empty("bad", "Bad");
        invalid.format = "boardstudio/v1".into();
        assert_eq!(
            CoreEngine::new().open(invalid.clone()).unwrap_err(),
            CoreEngine::prepare_open(&invalid).unwrap_err(),
        );
        // A failed open leaves the engine untouched.
        let mut engine = CoreEngine::new();
        let before = engine.open(shell("Before", false)).unwrap().document;
        assert!(engine.open(invalid).is_err());
        assert_eq!(engine.document, before);
    }

    #[test]
    fn cached_normalize_matches_direct_normalize() {
        let mut checked = 0;
        for (name, doc) in demo_like_documents() {
            for definition in &doc.definitions {
                if definition.generator.is_none() {
                    continue;
                }
                let direct = generators::normalize_definition(definition.clone())
                    .unwrap_or_else(|message| panic!("{name} direct normalize: {message}"));
                let cached = normalize_definition_cached(definition)
                    .unwrap_or_else(|message| panic!("{name} cached normalize: {message}"));
                assert_eq!(direct, cached, "{name} {}", definition.id);
                checked += 1;
            }
        }
        assert!(
            checked >= 4,
            "expected generator-backed defs, got {checked}"
        );
    }
}
