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
fn deterministic_uuid(value: &str) -> String {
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
