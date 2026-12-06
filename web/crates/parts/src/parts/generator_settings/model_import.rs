//! Guarded generator 3D-model upload for one `GeneratorForm` owner.
use super::preview::GeneratorPreview;
use super::{GeneratorFormContext, generator_model_upload_resolver, parameter_label};
use crate::presentation::model_asset_import::read_model_file;
use boardstudio_model::model::Asset;
use boardstudio_web_ui_shared::scoped_commit::LiveOwner;
use dioxus::html::FileData;
use dioxus::prelude::*;

/// Returns the upload entry point and its busy flag. Reads, stores and attaches a model file to a `*3dmodel_filename` parameter.
/// Every await re-checks the captured owner; the follow-up preview is admitted
/// only while the form is still alive.
pub(super) fn use_generator_model_import(
    ctx: &GeneratorFormContext,
    preview: &GeneratorPreview,
) -> (Callback<(String, FileData)>, Signal<bool>) {
    let mut uploading = use_signal(|| false);
    let ctx = ctx.clone();
    let preview = preview.clone();
    let import = use_callback(move |(parameter, file): (String, FileData)| {
        if uploading() || !parameter.ends_with("3dmodel_filename") || !ctx.is_current() {
            return;
        }
        ctx.commit.clear_error();
        uploading.set(true);
        let error_prefix = parameter_label(&parameter).to_ascii_lowercase();
        let ctx = ctx.clone();
        let preview = preview.clone();
        spawn(async move {
            let runtime = &ctx.runtime;
            let owner = &ctx.owner;
            let result = async {
                let imported = read_model_file(file).await?;
                if !ctx.is_current() {
                    return Err(
                        "The selected generator changed while reading the model.".to_owned()
                    );
                }
                imported.store(&runtime.store).await?;
                if !ctx.is_current() {
                    return Err(
                        "The selected generator changed before attaching the model.".to_owned()
                    );
                }
                let snapshot = runtime
                    .model()
                    .accepted
                    .ok_or("The accepted project is unavailable.")?;
                let definition = snapshot
                    .document
                    .definitions
                    .iter()
                    .find(|definition| definition.id == owner.definition_id)
                    .cloned()
                    .unwrap_or_else(|| owner.base_definition.clone());
                Ok((imported, definition))
            }
            .await;
            uploading.set(false);
            let (imported, latest_definition) = match result {
                Ok(imported) => imported,
                Err(message) => {
                    if ctx.context_is_current() {
                        ctx.commit.set_error(
                            Some(&owner.definition_id),
                            format!("{error_prefix}: {message}"),
                        );
                    }
                    return;
                }
            };
            // The bytes are already stored by hash; the resolver chooses the asset
            // identity against the accepted assets and adds only the Asset metadata.
            let asset = Asset {
                id: String::new(),
                name: imported.filename.clone(),
                media_type: imported.media_type.clone(),
                sha256: imported.sha256.clone(),
                license: None,
                source: Some("local file".into()),
            };
            let asset_seed = runtime.operation().0;
            // ADR-0005 document-scoped commit: the model upload resolves against
            // whatever document is accepted when it runs; a moved-on project
            // rejects silently before landing blindly.
            let definition_id = owner.definition_id.clone();
            let outcome = ctx.commit.commit_for(
                &ctx.commit_owner(),
                LiveOwner::document(runtime.scope().as_ref()).with_workspace((ctx.workspace)()),
                "parts-generator-settings",
                Some(&definition_id),
                || {
                    generator_model_upload_resolver(
                        owner.clone(),
                        latest_definition,
                        parameter.clone(),
                        asset,
                        asset_seed,
                    )
                },
            );
            if outcome.is_some_and(|result| result.is_ok())
                && preview.is_alive()
                && ctx.is_current()
            {
                let mut edits = preview.edits;
                let mut changed_parameters = preview.changed_parameters;
                edits.write().remove(&parameter);
                changed_parameters.write().remove(&parameter);
                let remaining = edits.peek().clone();
                preview.request_preview.call(remaining);
            }
        });
    });
    (import, uploading)
}
