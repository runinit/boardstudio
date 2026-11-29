use crate::model::{
    CaseBody, CaseKind, Finding, FindingMarker, HardwareOutput, MatrixScene, MountKind, ProjectDoc,
    ResolvedModule, Scope, Severity,
};
use std::collections::{BTreeMap, BTreeSet};

/// Rejects duplicate identities in each top-level identity collection.
///
/// Duplicates are compared within one collection, not across entity kinds. Admission runs
/// this before scripts or layout normalization, and publication runs it again on the
/// generated document, so a later stage cannot hide or introduce an ambiguous identity.
pub(crate) fn duplicate_top_level_identity(doc: &ProjectDoc) -> Option<String> {
    fn duplicate<'a>(kind: &str, ids: impl Iterator<Item = &'a str>) -> Option<String> {
        let mut seen = BTreeSet::new();
        for id in ids {
            if !seen.insert(id) {
                return Some(format!("Duplicate {kind} identity {id:?}"));
            }
        }
        None
    }
    duplicate("part", doc.parts.iter().map(|entry| entry.id.as_str()))
        .or_else(|| {
            duplicate(
                "definition",
                doc.definitions.iter().map(|entry| entry.id.as_str()),
            )
        })
        .or_else(|| duplicate("board", doc.boards.iter().map(|entry| entry.id.as_str())))
        .or_else(|| duplicate("matrix", doc.matrices.iter().map(|entry| entry.id.as_str())))
        .or_else(|| duplicate("net", doc.nets.iter().map(|entry| entry.id.as_str())))
        .or_else(|| duplicate("constraint", doc.constraints.iter().map(|entry| entry.id())))
}

fn push_err(
    findings: &mut Vec<Finding>,
    scope: Scope,
    id: impl Into<String>,
    message: &str,
    targets: &[&str],
) {
    findings.push(Finding {
        id: id.into(),
        severity: Severity::Error,
        scope,
        message: message.into(),
        target_ids: targets.iter().map(|t| (*t).to_owned()).collect(),
    });
}

pub(super) struct SceneDiagnostics {
    pub findings: Vec<Finding>,
    pub hardware_markers: Vec<FindingMarker>,
    pub keycaps: Vec<crate::keycaps::KeycapProjection>,
    pub modules: Vec<ResolvedModule>,
    pub matrices: Vec<Option<MatrixScene>>,
}

struct Validator<'a> {
    doc: &'a ProjectDoc,
    parts_by_id: BTreeMap<&'a str, &'a crate::model::Part>,
    definitions_by_id: BTreeMap<&'a str, &'a crate::model::PartDefinition>,
    parts_by_definition: BTreeMap<&'a str, Vec<&'a str>>,
    outline_ids: BTreeSet<&'a str>,
    net_ids: BTreeSet<&'a str>,
    board_ids: BTreeSet<&'a str>,
    material_ids: BTreeSet<&'a str>,
}

impl<'a> Validator<'a> {
    fn new(doc: &'a ProjectDoc) -> Self {
        let mut parts_by_definition: BTreeMap<&'a str, Vec<&'a str>> = BTreeMap::new();
        for part in &doc.parts {
            parts_by_definition
                .entry(part.definition_id.as_str())
                .or_default()
                .push(part.id.as_str());
        }
        Self {
            doc,
            parts_by_id: doc.parts.iter().map(|p| (p.id.as_str(), p)).collect(),
            definitions_by_id: doc.definitions.iter().map(|d| (d.id.as_str(), d)).collect(),
            parts_by_definition,
            outline_ids: doc.outline.iter().map(|f| f.id()).collect(),
            net_ids: doc.nets.iter().map(|n| n.id.as_str()).collect(),
            board_ids: doc.boards.iter().map(|b| b.id.as_str()).collect(),
            material_ids: doc.materials.iter().map(|m| m.id.as_str()).collect(),
        }
    }

    fn check_missing_refs(
        findings: &mut Vec<Finding>,
        scope: Scope,
        owner_id: &str,
        prefix: &str,
        ids: &[String],
        exists: impl Fn(&str) -> bool,
        message: &str,
    ) {
        for id in ids {
            if !exists(id.as_str()) {
                push_err(
                    findings,
                    scope.clone(),
                    format!("{prefix}:{id}"),
                    message,
                    &[owner_id, id],
                );
            }
        }
    }

    fn validate_part_hardware_gates(&self, findings: &mut Vec<Finding>) {
        for part in &self.doc.parts {
            let Some(def) = self.definitions_by_id.get(part.definition_id.as_str()) else {
                continue;
            };
            if crate::inputs::profile(def).rotary.is_some()
                && crate::inputs::matrix_member(self.doc, part)
            {
                findings.push(Finding {
                    id: format!("input/{}/assembly-fit", part.id),
                    scope: Scope::Layout,
                    severity: Severity::Warning,
                    message: "The encoder retains this key's bindings and companion parts. Review companion clearance and its own knob or wheel envelope; the former keycap is not a qualified encoder assembly.".into(),
                    target_ids: vec![part.id.clone()],
                });
            }
            for gate in def.hardware_profile.iter().flat_map(|p| &p.gates) {
                let (scope, severity) = match gate.output {
                    HardwareOutput::Footprint | HardwareOutput::Electrical => {
                        (Scope::Pcb, Severity::Error)
                    }
                    HardwareOutput::Mechanical => (Scope::Case, Severity::Error),
                    HardwareOutput::Model | HardwareOutput::Firmware => {
                        (Scope::Layout, Severity::Warning)
                    }
                };
                findings.push(Finding {
                    id: format!("hardware/{}/{}", part.id, gate.code),
                    scope,
                    severity,
                    message: gate.message.clone(),
                    target_ids: vec![part.id.clone()],
                });
            }
        }
    }

    fn validate_definitions(&self, findings: &mut Vec<Finding>) {
        for def in &self.doc.definitions {
            let Some(parts) = self.parts_by_definition.get(def.id.as_str()) else {
                continue;
            };
            let mut report = |suffix: &str, message: &str| {
                let targets: Vec<&str> = std::iter::once(def.id.as_str())
                    .chain(parts.iter().copied())
                    .collect();
                push_err(
                    findings,
                    Scope::Pcb,
                    format!("definition:{}:{suffix}", def.id),
                    message,
                    &targets,
                );
            };
            if def.id.trim().is_empty() {
                report("id", "Definition ID must not be empty");
            }
            if def
                .courtyard
                .iter()
                .any(|point| !point.x.is_finite() || !point.y.is_finite())
            {
                report("courtyard", "Courtyard points must be finite");
            }
            let mut pad_ids = BTreeSet::new();
            for (idx, pad) in def.pads.iter().enumerate() {
                let key = if pad.id.is_empty() {
                    idx.to_string()
                } else {
                    pad.id.clone()
                };
                if pad.id.trim().is_empty() {
                    report(&format!("pad:{key}:id"), "Pad ID must not be empty");
                }
                if !pad_ids.insert(&pad.id) {
                    report(&format!("pad:{key}:duplicate-id"), "Pad IDs must be unique");
                }
                if !pad.at.x.is_finite() || !pad.at.y.is_finite() {
                    report(
                        &format!("pad:{key}:position"),
                        "Pad position must be finite",
                    );
                }
                if !pad.size.x.is_finite()
                    || !pad.size.y.is_finite()
                    || pad.size.x <= 0.0
                    || pad.size.y <= 0.0
                {
                    report(
                        &format!("pad:{key}:size"),
                        "Pad size must be positive and finite",
                    );
                }
                if pad
                    .drill
                    .is_some_and(|drill| !drill.is_finite() || drill <= 0.0)
                {
                    report(
                        &format!("pad:{key}:drill"),
                        "Pad drill must be positive and finite",
                    );
                }
            }
            // Generated and imported footprints own their courtyards; an authored
            // one without a closed polygon falls back to the shared inferred
            // rectangle, which fabrication should know about.
            let fabricated: Vec<&str> = parts
                .iter()
                .copied()
                .filter(|id| {
                    self.parts_by_id
                        .get(id)
                        .is_some_and(|part| !part.is_visual_only())
                })
                .collect();
            if def.generator.is_none()
                && def.kicad_source.is_none()
                && def.courtyard.len() < 3
                && !fabricated.is_empty()
                && let Some(message) = def.effective_courtyard(None).warning(def)
            {
                findings.push(Finding {
                    id: format!("definition:{}:courtyard-inferred", def.id),
                    severity: Severity::Warning,
                    scope: Scope::Pcb,
                    message,
                    target_ids: std::iter::once(def.id.as_str())
                        .chain(fabricated)
                        .map(str::to_owned)
                        .collect(),
                });
            }
        }
    }

    fn validate_boards(&self, findings: &mut Vec<Finding>) {
        for board in &self.doc.boards {
            let mut err = |id, msg, t: &[&str]| push_err(findings, Scope::Pcb, id, msg, t);
            if let Some(state) = self
                .doc
                .board_outlines
                .iter()
                .find(|s| s.board_id == board.id)
                && let Some(id) = &state.active_version_id
            {
                if let Some(version) = state.versions.iter().find(|v| &v.id == id) {
                    // A linked refinement follows the board's components, so its authored
                    // attachments are legitimate; a fixed edited copy cannot contain one.
                    if version.ownership.is_fixed() {
                        for feature in &version.geometry.features {
                            let fixed = matches!(
                                feature,
                                crate::model::OutlineFeature::Polygon {
                                    anchor_part_id: None,
                                    ..
                                } | crate::model::OutlineFeature::Rect {
                                    anchor_part_id: None,
                                    ..
                                }
                            );
                            if !fixed {
                                let id = format!(
                                    "board:{}:outline:fixed-attachment:{}",
                                    board.id,
                                    feature.id()
                                );
                                err(
                                    id,
                                    "A fixed version cannot contain live component attachments",
                                    &[&board.id, feature.id()],
                                );
                            }
                        }
                    }
                } else {
                    err(
                        format!("board:{}:outline:version", board.id),
                        "The active outline version is missing; select Generated or another version",
                        &[&board.id],
                    );
                }
            }
            if !board.thickness.is_finite() || board.thickness <= 0.0 {
                err(
                    format!("board:{}:thickness", board.id),
                    "Board thickness must be positive",
                    &[&board.id],
                );
            }
            let has_snapshot =
                crate::outline_versions::active_snapshot(self.doc, &board.id).is_some();
            if board.outline_ids.is_empty() && !has_snapshot {
                err(
                    format!("board:{}:outline", board.id),
                    "Board has no outline feature",
                    &[&board.id],
                );
            }
            Self::check_missing_refs(
                findings,
                Scope::Pcb,
                &board.id,
                &format!("board:{}:outline", board.id),
                &board.outline_ids,
                |id| {
                    self.outline_ids.contains(id)
                        || crate::outline_versions::active_snapshot(self.doc, &board.id).is_some()
                },
                "Board outline feature is missing",
            );
            Self::check_missing_refs(
                findings,
                Scope::Pcb,
                &board.id,
                &format!("board:{}:part", board.id),
                &board.part_ids,
                |id| self.parts_by_id.contains_key(id),
                "Board part is missing",
            );
            Self::check_missing_refs(
                findings,
                Scope::Pcb,
                &board.id,
                &format!("board:{}:net", board.id),
                &board.net_ids,
                |id| self.net_ids.contains(id),
                "Board net is missing",
            );
        }
    }

    fn validate_matrices(&self, findings: &mut Vec<Finding>) -> Vec<Option<MatrixScene>> {
        let mut matrices = Vec::with_capacity(self.doc.matrices.len());
        for matrix in &self.doc.matrices {
            let scene = match crate::matrix::validated_matrix(matrix, self.doc) {
                Ok(validated) => validated.project().ok().map(|mut scene| {
                    scene.companions = crate::matrix::scene_companions(matrix, self.doc);
                    scene
                }),
                Err(message) => {
                    push_err(
                        findings,
                        Scope::Layout,
                        format!("matrix:{}:invalid", matrix.id),
                        &message,
                        &[&matrix.id],
                    );
                    None
                }
            };
            matrices.push(scene);
            if let Some(board_id) = &matrix.board_id
                && !self.board_ids.contains(board_id.as_str())
            {
                push_err(
                    findings,
                    Scope::Pcb,
                    format!("matrix:{}:board", matrix.id),
                    "Matrix board is missing",
                    &[&matrix.id, board_id],
                );
            }
            let mut err = |id, msg| push_err(findings, Scope::Layout, id, msg, &[&matrix.id]);
            if crate::matrix::valid_dimensions(matrix).is_err()
                || !matrix.pitch.x.is_finite()
                || !matrix.pitch.y.is_finite()
                || matrix.pitch.x <= 0.0
                || matrix.pitch.y <= 0.0
                || !matrix.origin.x.is_finite()
                || !matrix.origin.y.is_finite()
                || matrix.rotation.is_some_and(|value| !value.is_finite())
            {
                err(
                    format!("matrix:{}:dimensions", matrix.id),
                    "Matrix dimensions or transform are invalid",
                );
            }
            if !self
                .definitions_by_id
                .contains_key(matrix.definition_id.as_str())
            {
                err(
                    format!("matrix:{}:definition", matrix.id),
                    "Matrix definition is missing",
                );
            }
            let disabled = matrix
                .cells
                .iter()
                .filter(|c| !c.enabled || c.deleted)
                .count();
            let companions: usize = matrix
                .cells
                .iter()
                .filter(|c| c.enabled && !c.deleted)
                .map(|c| c.assemblies.len())
                .sum();
            if matrix
                .rows
                .checked_mul(matrix.columns)
                .is_some_and(|count| {
                    matrix.part_ids.len() != (count as usize).saturating_sub(disabled) + companions
                })
            {
                err(
                    format!("matrix:{}:members", matrix.id),
                    "Matrix member count does not match dimensions",
                );
            }
            Self::check_missing_refs(
                findings,
                Scope::Layout,
                &matrix.id,
                &format!("matrix:{}:part", matrix.id),
                &matrix.part_ids,
                |id| self.parts_by_id.contains_key(id),
                "Matrix part is missing",
            );
        }
        matrices
    }

    fn validate_nets(&self, findings: &mut Vec<Finding>) {
        let mut err = |id, msg, t: &[&str]| push_err(findings, Scope::Pcb, id, msg, t);
        let mut pad_nets: BTreeMap<(&str, &str), &str> = BTreeMap::new();
        let mut terminal_nets: BTreeMap<(&str, &str), &str> = BTreeMap::new();
        for net in &self.doc.nets {
            for pin in &net.pins {
                let Some(part) = self.parts_by_id.get(pin.part_id.as_str()) else {
                    err(
                        format!("net:{}:part:{}", net.id, pin.part_id),
                        "Net part is missing",
                        &[&net.id, &pin.part_id],
                    );
                    continue;
                };
                let Some(def) = self.definitions_by_id.get(part.definition_id.as_str()) else {
                    continue;
                };
                if !def.pads.iter().any(|pad| pad.id == pin.pad_id) {
                    err(
                        format!("net:{}:pad:{}:{}", net.id, pin.part_id, pin.pad_id),
                        "Net pad is missing",
                        &[&net.id, &pin.part_id],
                    );
                }
                if let Some(pad) = def
                    .pads
                    .iter()
                    .find(|pad| pad.id == pin.pad_id && !pad.number.is_empty())
                    && let Some(previous) =
                        terminal_nets.insert((pin.part_id.as_str(), pad.number.as_str()), &net.id)
                    && previous != net.id
                {
                    err(
                        format!("terminal:{}:{}:multiple-nets", pin.part_id, pad.number),
                        "Repeated physical pads of one logical contact must use the same net",
                        &[previous, &net.id, &pin.part_id],
                    );
                }
                if let Some(previous) =
                    pad_nets.insert((pin.part_id.as_str(), pin.pad_id.as_str()), &net.id)
                    && previous != net.id
                {
                    err(
                        format!("pad:{}:{}:multiple-nets", pin.part_id, pin.pad_id),
                        "Pad is assigned to multiple nets",
                        &[previous, &net.id, &pin.part_id],
                    );
                }
            }
        }
    }

    fn validate_case_body_mounts(
        body: &CaseBody,
        mounts: &[crate::model::Mount],
        findings: &mut Vec<Finding>,
    ) {
        let mut err = |id, msg, t: &[&str]| push_err(findings, Scope::Case, id, msg, t);
        let mut ids = BTreeSet::new();
        for mount in mounts {
            let targets = [body.id.as_str(), mount.id.as_str()];
            if !ids.insert(&mount.id) {
                err(
                    format!("case:{}:mount:{}:duplicate", body.id, mount.id),
                    "Mount IDs must be unique within a body",
                    &targets,
                );
            }
            if !mount.at.x.is_finite()
                || !mount.at.y.is_finite()
                || mount.at.x.abs() > crate::model::MAX_COORDINATE_MM
                || mount.at.y.abs() > crate::model::MAX_COORDINATE_MM
                || !mount.hole_diameter.is_finite()
                || mount.hole_diameter <= 0.0
            {
                err(
                    format!("case:{}:mount:{}:hole", body.id, mount.id),
                    "Mount position and hole diameter are invalid",
                    &targets,
                );
            }
            if matches!(mount.kind, MountKind::Boss)
                && (mount
                    .boss_diameter
                    .is_none_or(|v| !v.is_finite() || v <= mount.hole_diameter)
                    || mount.height.is_none_or(|v| !v.is_finite() || v <= 0.0))
            {
                err(
                    format!("case:{}:mount:{}:boss", body.id, mount.id),
                    "Boss diameter must exceed hole diameter and height must be positive",
                    &targets,
                );
            }
        }
    }

    fn validate_case_bodies(&self, findings: &mut Vec<Finding>) {
        let err =
            |f: &mut Vec<Finding>, id, msg: &str, t: &[&str]| push_err(f, Scope::Case, id, msg, t);
        for body in &self.doc.case_bodies {
            if !self.board_ids.contains(body.board_id.as_str()) {
                err(
                    findings,
                    format!("case:{}:board", body.id),
                    "Case board is missing",
                    &[&body.id, &body.board_id],
                );
            }
            if !body.thickness.is_finite()
                || body.thickness <= 0.0
                || !body.clearance.is_finite()
                || body.clearance < 0.0
            {
                err(
                    findings,
                    format!("case:{}:dimensions", body.id),
                    "Case thickness and clearance are invalid",
                    &[&body.id],
                );
            }
            if body.z.is_some_and(|z| !z.is_finite()) {
                err(
                    findings,
                    format!("case:{}:z", body.id),
                    "Case Z must be finite",
                    &[&body.id],
                );
            }
            if matches!(body.kind, CaseKind::Tray | CaseKind::Lid)
                && (body.wall_height.is_none() || body.wall_thickness.is_none())
            {
                err(
                    findings,
                    format!("case:{}:walls", body.id),
                    "Tray and lid require wall height and thickness",
                    &[&body.id],
                );
            }
            if body.wall_height.is_some_and(|v| !v.is_finite() || v <= 0.0)
                || body
                    .wall_thickness
                    .is_some_and(|v| !v.is_finite() || v <= 0.0)
            {
                err(
                    findings,
                    format!("case:{}:walls", body.id),
                    "Wall height and thickness must be positive",
                    &[&body.id],
                );
            }
            if let Some(mounts) = &body.mounts {
                Self::validate_case_body_mounts(body, mounts, findings);
            }
            if !matches!(body.kind, CaseKind::Plate)
                && let Some(gasket) = &body.gasket
                && (!gasket.inset.is_finite()
                    || gasket.inset < 0.0
                    || !gasket.width.is_finite()
                    || gasket.width <= 0.0
                    || !gasket.depth.is_finite()
                    || gasket.depth <= 0.0
                    || body
                        .wall_height
                        .is_some_and(|height| gasket.depth >= height)
                    || body
                        .wall_thickness
                        .is_some_and(|wall| gasket.inset + gasket.width >= wall))
            {
                err(
                    findings,
                    format!("case:{}:gasket", body.id),
                    "Gasket inset, width, or depth is invalid",
                    &[&body.id],
                );
            }
            if let Err(message) =
                boardstudio_core_kernel::case::validate_features_and_openings(body)
            {
                err(
                    findings,
                    format!("case:{}:geometry", body.id),
                    &message,
                    &[&body.id],
                );
            }
            if let Some(id) = &body.material_id
                && !self.material_ids.contains(id.as_str())
            {
                err(
                    findings,
                    boardstudio_model::case_readiness::case_material_finding_id(&body.id),
                    "Case material is missing",
                    &[&body.id, id],
                );
            }
        }
    }
}

pub(super) fn scene_diagnostics(doc: &ProjectDoc) -> SceneDiagnostics {
    let (mut findings, hardware_markers) = crate::hardware::nominal_fit(doc);
    findings.extend(crate::generators::parameter_findings(doc));
    let mut keycaps = vec![];
    let mut modules = vec![];
    for board in &doc.boards {
        if doc.keycaps.is_some() {
            let mut keycap_projection = crate::keycaps::project(doc, &board.id, None);
            findings.append(&mut keycap_projection.resolution.findings);
            keycaps.push(keycap_projection);
        }
        let module_projection = crate::modules::resolve(doc, &board.id);
        findings.extend(module_projection.findings);
        modules.extend(module_projection.modules);
        findings.extend(crate::modules::embedded_findings(doc, &board.id));
    }
    let validator = Validator::new(doc);
    validator.validate_part_hardware_gates(&mut findings);
    validator.validate_definitions(&mut findings);
    validator.validate_boards(&mut findings);
    let matrices = validator.validate_matrices(&mut findings);
    validator.validate_nets(&mut findings);
    validator.validate_case_bodies(&mut findings);
    SceneDiagnostics {
        findings,
        hardware_markers,
        keycaps,
        modules,
        matrices,
    }
}
