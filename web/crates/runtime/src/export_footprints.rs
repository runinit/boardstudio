//! Private standalone KiCad footprint ZIP adapter for the Export workspace.
//!
//! Rust Core plans, renders and serializes the footprints in one `ExportPcb`
//! request; Core packs the resulting files directly.

use crate::bundled_models::model_extension;
use crate::portable_archive::pack_files;
use boardstudio_application::{AcceptedSnapshot, OperationId};
use boardstudio_core_kernel::hash::sha256_hex;
use boardstudio_model::model::{ExportTarget, PrepareExportRequest};
use std::collections::BTreeMap;

pub struct ExportSource<'a> {
    pub operation_id: OperationId,
    pub snapshot: &'a AcceptedSnapshot,
    pub store: &'a crate::platform::DocumentStore,
}

pub async fn build_zip(
    source: ExportSource<'_>,
    is_current: impl Fn() -> Result<(), String>,
) -> Result<Vec<u8>, String> {
    let ExportSource {
        operation_id: _,
        snapshot,
        store,
    } = source;
    let document = snapshot.document.as_ref();
    is_current()?;
    if document.definitions.is_empty() {
        return Err("Add a component definition before exporting footprints.".into());
    }

    let model_ids = crate::bundled_models::footprint_export_model_ids(document).await;
    is_current()?;
    let model_ids = model_ids?;
    let model_files = load_model_files(document, store, &model_ids, &is_current).await;
    is_current()?;
    let (model_paths, mut files) = model_files?;

    let definition_ids = document
        .definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect::<Vec<_>>();
    let target = ExportTarget::StandaloneFootprints { definition_ids };
    is_current()?;
    let exported = boardstudio_core_artifact::artifact::export_pcb(PrepareExportRequest {
        snapshot_token: snapshot.token.0.to_string(),
        expected_revision: snapshot.document.revision,
        document: document.clone(),
        target,
        contours: vec![],
        model_paths,
    })
    .map_err(|error| {
        format!(
            "Core rejected footprint export: {}",
            error.format_with_diagnostics()
        )
    })?;
    is_current()?;
    if exported.snapshot_token != snapshot.token.0.to_string()
        || exported.revision != snapshot.document.revision
    {
        return Err("Core returned footprints for another accepted revision.".into());
    }

    for file in exported.files {
        push_file(
            &mut files,
            format!("BoardStudio.pretty/{}", file.filename),
            file.content.into_bytes(),
        )?;
    }
    push_file(
        &mut files,
        "fp-lib-table".into(),
        b"(fp_lib_table (lib (name \"BoardStudio\") (type \"KiCad\") (uri \"${KIPRJMOD}/BoardStudio.pretty\") (options \"\") (descr \"\")))\n".to_vec(),
    )?;
    push_file(
        &mut files,
        "BOARD-UTILITIES.txt".into(),
        utility_notice(&exported.skipped_utilities, &exported.diagnostics).into_bytes(),
    )?;

    is_current()?;
    pack_files(files)
}

async fn load_model_files(
    document: &boardstudio_model::model::ProjectDoc,
    store: &crate::platform::DocumentStore,
    model_ids: &[String],
    is_current: &impl Fn() -> Result<(), String>,
) -> Result<(BTreeMap<String, String>, Vec<(String, Vec<u8>)>), String> {
    let mut model_paths = BTreeMap::new();
    let mut files = Vec::<(String, Vec<u8>)>::new();
    for id in model_ids {
        is_current()?;
        let asset = document.assets.iter().find(|asset| asset.id == *id);
        let bundled = asset
            .is_none()
            .then(|| crate::bundled_models::bundled_model(id))
            .flatten();
        let filename = asset
            .map(|asset| asset.name.as_str())
            .or_else(|| bundled.map(|model| model.filename))
            .ok_or_else(|| format!("Model asset {id} needs a STEP, STP, STL, or WRL filename"))?;
        let extension = model_extension(filename).ok_or_else(|| {
            format!("Model asset {filename} needs a STEP, STP, STL, or WRL filename")
        })?;
        let (digest, bytes) = if let Some(asset) = asset {
            let result = store.load_asset(asset.sha256.clone()).await;
            is_current()?;
            let bytes = result
                .map_err(|error| format!("Could not load model asset {}: {error}", asset.name))?
                .ok_or_else(|| format!("Model asset {} is missing", asset.name))?
                .to_vec();
            (asset.sha256.clone(), bytes)
        } else {
            let model =
                bundled.ok_or_else(|| format!("Bundled model asset {id} is unavailable"))?;
            let bytes = crate::bundled_models::bundled_model_bytes(id).await;
            is_current()?;
            let bytes = bytes?;
            (model.sha256.to_owned(), bytes)
        };
        let actual_digest = sha256_hex(&bytes);
        if actual_digest != digest.to_ascii_lowercase() {
            return Err(format!(
                "Model asset {filename} failed its content hash check"
            ));
        }
        let path = format!("models/{digest}.{extension}");
        model_paths.insert(id.clone(), path.clone());
        if let Some((_, existing)) = files
            .iter()
            .find(|(existing_path, _)| existing_path == &path)
        {
            if existing != &bytes {
                return Err(format!("Conflicting model files resolve to {path}"));
            }
        } else {
            files.push((path, bytes));
        }
    }
    Ok((model_paths, files))
}

fn push_file(
    files: &mut Vec<(String, Vec<u8>)>,
    path: String,
    bytes: Vec<u8>,
) -> Result<(), String> {
    if files.iter().any(|(existing, _)| existing == &path) {
        return Err(format!("Footprint export path repeats: {path}"));
    }
    files.push((path, bytes));
    Ok(())
}

/// The library report: skipped generators plus Core's non-blocking export
/// notices, which never fail the download.
fn utility_notice(skipped_utilities: &[String], diagnostics: &[String]) -> String {
    let mut notice = vec![
        "Standalone footprint libraries contain footprints only.".to_owned(),
        "Generated board routing and graphics are included by placed board export.".to_owned(),
    ];
    if !skipped_utilities.is_empty() {
        notice.push(String::new());
        notice.push("Generators skipped from this standalone footprint library:".into());
        notice.extend(skipped_utilities.iter().map(|name| format!("- {name}")));
    }
    if !diagnostics.is_empty() {
        notice.push(String::new());
        notice.push("Core export notices:".into());
        notice.extend(diagnostics.iter().map(|message| format!("- {message}")));
    }
    notice.push(String::new());
    notice.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_report_carries_core_diagnostics_without_changing_quiet_exports() {
        assert_eq!(
            utility_notice(&[], &[]),
            "Standalone footprint libraries contain footprints only.\n\
             Generated board routing and graphics are included by placed board export.\n"
        );
        let report = utility_notice(
            &["skipped-gen".to_owned()],
            &["first notice".to_owned(), "second notice".to_owned()],
        );
        assert!(report.contains("- skipped-gen"));
        assert!(report.contains("Core export notices:\n- first notice\n- second notice\n"));
    }
}
