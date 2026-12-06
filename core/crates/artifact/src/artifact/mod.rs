pub mod compile;
mod format;
pub mod kicad;
mod mechanical_plate;
mod module_import;
pub mod outline;
mod source;

pub use kicad::{export as export_pcb, preview as preview_pcb};
pub use outline::export_outline;

pub use boardstudio_core_kicad_source::mechanical_extract;
use boardstudio_core_kicad_source::{footprint_geometry, parsed_board, preview, sexpr};

#[cfg(feature = "wire-json")]
use crate::model::{ArtifactDiagnostic, ArtifactDiagnosticKind, ArtifactReply, ArtifactRequest};
pub use crate::model::{ArtifactError, ArtifactErrorCode};
use crate::model::{
    CompiledFootprint, Contour, ExportArtifact, FootprintCompileJob, HardwareSource,
    MechanicalExtraction, MechanicalPurposeMapping, ModuleBoard, ModuleCircuitRepair,
    ModuleDefinition, PartDefinition, PcbPreview, Pose2, ProjectDoc, Vec2,
};

pub fn read_board_source(
    source: &str,
    placement: Pose2,
    flipped: bool,
) -> Result<ModuleBoard, ArtifactError> {
    if !placement.at.x.is_finite() || !placement.at.y.is_finite() || !placement.rotation.is_finite()
    {
        return Err(ArtifactError::new(
            ArtifactErrorCode::Validation,
            "PCB source placement must be finite",
        ));
    }
    let board = preview::parse_board(source)?;
    let (preview, thickness) = preview::board_parsed(&board, 0)?;
    let (profile, round_drills) =
        mechanical_extract::extract_board_source(&board, Vec2::default())?;
    Ok(crate::modules::placed(
        ModuleBoard {
            contours: preview.contours,
            holes: preview.holes,
            thickness,
            pcb_source: Some(profile),
            round_drills,
        },
        placement,
        flipped,
    ))
}

pub fn import_module_board(
    source: &str,
    definition_id: &str,
    name: &str,
    provenance: HardwareSource,
    family: String,
    variant: String,
    repair: Option<ModuleCircuitRepair>,
) -> Result<ModuleDefinition, ArtifactError> {
    module_import::import(
        source,
        definition_id,
        name,
        provenance,
        family,
        variant,
        repair,
    )
}

pub fn export_mechanical_plate(
    document: &ProjectDoc,
    contours: &[Contour],
) -> Result<ExportArtifact, ArtifactError> {
    mechanical_plate::export(document, contours)
}

pub fn extract_mechanical(
    source: &str,
    mappings: &[MechanicalPurposeMapping],
    max_deviation_mm: f64,
) -> Result<MechanicalExtraction, ArtifactError> {
    let geometry = mechanical_extract::extract(source, mappings)?;
    let plate_cutouts = mechanical_extract::plate_cutout_contours(&geometry, max_deviation_mm)?;
    let clearance_envelopes = mechanical_extract::clearance_envelopes(&geometry, max_deviation_mm)?;
    let pcb_holes = mechanical_extract::pcb_mounting_holes(&geometry)?;
    let source_geometry = mechanical_extract::profile_source(source, mappings)?;
    Ok(MechanicalExtraction {
        geometry,
        plate_cutouts,
        clearance_envelopes,
        pcb_holes,
        source_geometry,
    })
}

pub fn preview_board(source: &str, revision: u64) -> Result<PcbPreview, ArtifactError> {
    preview::board(source, revision)
}

pub fn compile_footprints(
    jobs: &[FootprintCompileJob],
) -> Result<Vec<CompiledFootprint>, ArtifactError> {
    jobs.iter().map(compile_job).collect()
}

pub fn import_footprint(
    source: &str,
    definition_id: &str,
) -> Result<CompiledFootprint, ArtifactError> {
    source::import_footprint(source, definition_id)
}

/// Handle a stateless artifact operation without touching CoreEngine history or the document.
///
/// JSON entry point for native tests and Python importers only; production callers use the typed functions above.
#[cfg(feature = "wire-json")]
pub fn request(json: &str) -> String {
    let reply = match boardstudio_model::wire::decode_artifact_request(json) {
        Ok(request) => handle(request),
        Err(error) => {
            let id = serde_json::from_str::<serde_json::Value>(json)
                .ok()
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            ArtifactReply::Error {
                id,
                error: ArtifactError {
                    code: ArtifactErrorCode::ParseError,
                    message: error.to_string(),
                    diagnostics: vec![ArtifactDiagnostic {
                        kind: ArtifactDiagnosticKind::ParseError,
                        message: error.to_string(),
                        target_id: None,
                        source_start: None,
                        source_end: None,
                    }],
                },
            }
        }
    };
    boardstudio_model::wire::encode_artifact_reply(&reply)
}

#[cfg(feature = "wire-json")]
pub fn handle(request: ArtifactRequest) -> ArtifactReply {
    match request {
        ArtifactRequest::ReadBoardSource {
            id,
            source,
            placement,
            flipped,
        } => match read_board_source(&source, placement, flipped) {
            Ok(result) => ArtifactReply::ReadBoardSource { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::ImportModuleBoard {
            id,
            definition_id,
            name,
            source,
            provenance,
            family,
            variant,
            repair,
        } => match import_module_board(
            &source,
            &definition_id,
            &name,
            provenance,
            family,
            variant,
            repair,
        ) {
            Ok(result) => ArtifactReply::ImportModuleBoard {
                id,
                result: Box::new(result),
            },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::ExportMechanicalPlate {
            id,
            document,
            contours,
        } => match export_mechanical_plate(&document, &contours) {
            Ok(result) => ArtifactReply::ExportMechanicalPlate { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::ExtractMechanical {
            id,
            source,
            mappings,
            max_deviation_mm,
        } => match extract_mechanical(&source, &mappings, max_deviation_mm) {
            Ok(result) => ArtifactReply::ExtractMechanical { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::PreviewBoard {
            id,
            source,
            revision,
        } => match preview_board(&source, revision) {
            Ok(result) => ArtifactReply::PreviewBoard { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::CompileFootprints { id, jobs } => match compile_footprints(&jobs) {
            Ok(result) => ArtifactReply::CompileFootprints { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::ImportFootprint {
            id,
            definition_id,
            source,
        } => match import_footprint(&source, &definition_id) {
            Ok(result) => ArtifactReply::ImportFootprint {
                id,
                result: Box::new(result),
            },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::PreviewPcb { id, request } => match preview_pcb(request) {
            Ok(result) => ArtifactReply::PreviewBoard { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::ExportPcb { id, request } => match export_pcb(request) {
            Ok(result) => ArtifactReply::ExportPcb { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
        ArtifactRequest::ExportOutline { id, request } => match export_outline(request) {
            Ok(result) => ArtifactReply::ExportOutline { id, result },
            Err(error) => ArtifactReply::Error { id, error },
        },
    }
}

fn compile_job(job: &FootprintCompileJob) -> Result<CompiledFootprint, ArtifactError> {
    if let Some(source) = job.definition.kicad_source.as_ref() {
        validate_source_version(&job.definition)?;
        let mut compiled = source::import_footprint(&source.source, &job.definition.id)?;
        compiled.definition = job.definition.clone();
        compiled.geometry.side = job.side.clone();
        if job
            .definition
            .envelope_source
            .as_ref()
            .and_then(|source| source.courtyard.as_ref())
            == Some(&crate::model::EnvelopeOrigin::Authored)
            && job.definition.courtyard.len() >= 3
        {
            compiled.geometry.courtyard = job.definition.courtyard.clone();
            compiled.diagnostics.retain(|diagnostic| {
                !footprint_geometry::is_courtyard_fallback_diagnostic(diagnostic)
            });
        }
        return Ok(compiled);
    }
    compile::compile_authored(&job.definition, job.side.clone())
        .map_err(|message| ArtifactError::new(ArtifactErrorCode::Validation, message))
}

pub(super) fn validate_source_version(definition: &PartDefinition) -> Result<(), ArtifactError> {
    if let Some(source) = &definition.kicad_source
        && source.format_version != 1
    {
        return Err(ArtifactError::new(
            ArtifactErrorCode::Unsupported,
            format!(
                "Unsupported KiCad source format version: {}",
                source.format_version
            ),
        ));
    }
    Ok(())
}

// Keep object identities stable and byte-compatible with the TS FNV-style UUID.
pub(crate) fn deterministic_uuid(value: &str) -> String {
    let mut words = [0x811c9dc5_u32, 0x91f832ec, 0xd1f5ab43, 0x67ed3a21];
    for character in value.chars() {
        let code = character as u32;
        for (index, word) in words.iter_mut().enumerate() {
            *word = (*word ^ code.wrapping_add(index as u32)).wrapping_mul(0x01000193);
        }
    }
    let hex = words
        .iter()
        .map(|word| format!("{word:08x}"))
        .collect::<String>();
    format!(
        "{}-{}-5{}-a{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ArtifactDiagnosticKind, EnvelopeOrigin, Side};

    #[test]
    fn compiling_with_an_authored_courtyard_drops_only_fallback_diagnostics() {
        for pad in [
            "",
            r#"(pad "1" thru_hole oval (at 0 0) (size 2 3) (drill oval 1 2) (layers "*.Cu" "*.Mask"))"#,
        ] {
            let source =
                format!(r#"(footprint "test" (layer "F.Cu") {pad} (model "missing.step"))"#);
            let imported = import_footprint(&source, "test").unwrap();
            let mut definition = imported.definition;
            definition.envelope_source.as_mut().unwrap().courtyard = Some(EnvelopeOrigin::Authored);
            definition.envelope_notice = None;
            definition.courtyard = vec![
                Vec2 { x: -2.0, y: -2.0 },
                Vec2 { x: 2.0, y: -2.0 },
                Vec2 { x: 0.0, y: 2.0 },
            ];
            let compiled = compile_footprints(&[FootprintCompileJob {
                id: "test".into(),
                definition: definition.clone(),
                side: Side::Front,
            }])
            .unwrap();

            assert_eq!(compiled[0].geometry.courtyard, definition.courtyard);
            let unrelated_diagnostics: Vec<_> = imported
                .diagnostics
                .into_iter()
                .filter(|diagnostic| {
                    diagnostic.kind == ArtifactDiagnosticKind::UnavailableModel
                        || diagnostic.target_id.is_some()
                })
                .collect();
            assert_eq!(
                unrelated_diagnostics.len(),
                if pad.is_empty() { 1 } else { 2 }
            );
            assert_eq!(compiled[0].diagnostics, unrelated_diagnostics);
        }
    }
}
