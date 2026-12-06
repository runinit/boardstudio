use crate::connector_admission::{
    ConnectorAdmission, connector_admission, host_connector_is_on_board,
};
use boardstudio_application::AcceptedSnapshot;
use boardstudio_model::model::{EditOperation, MountedModule};
use boardstudio_web_catalogue::module_index::load_horizontal_host_connector_definition;
use dioxus::prelude::*;

use super::types::ModuleDraftCtx;

pub(super) fn save_mounted_module_placement(
    value: MountedModule,
    snapshot: &AcceptedSnapshot,
    ctx: ModuleDraftCtx,
    mut preparing: Signal<bool>,
    submit: impl Fn(&str, EditOperation) -> Result<AcceptedSnapshot, String> + Clone + 'static,
) {
    let mut changes = ctx.changes;
    let mut feedback = ctx.feedback;
    let automatic_id = format!("{}/vik-host-connector", value.id);
    let connector = value.connection.as_ref().map(|connection| {
        connector_admission(
            &connection.host_connector_part_id,
            &automatic_id,
            host_connector_is_on_board(
                &snapshot.document,
                &value.host_board_id,
                &connection.host_connector_part_id,
            ),
            snapshot
                .document
                .parts
                .iter()
                .any(|part| part.id == connection.host_connector_part_id),
        )
    });
    let needs_connector = matches!(connector, Some(ConnectorAdmission::CreateAutomatic));
    if matches!(connector, Some(ConnectorAdmission::Reject)) {
        feedback.set("Choose a VIK host connector on this board, or clear the connection.".into());
        return;
    }
    let mut finish = move |connector| match submit(
        "mounted-module-placement",
        EditOperation::SetMountedModule {
            instance: Box::new(value.clone()),
            definition: None,
            host_connector_definition: connector,
        },
    ) {
        Ok(_) => {
            let current_draft = changes().unwrap_or_else(|| value.clone());
            if current_draft == value {
                changes.set(None);
            }
            feedback.set(String::new());
        }
        Err(message) => feedback.set(message),
    };
    if needs_connector {
        preparing.set(true);
        spawn(async move {
            let result = load_horizontal_host_connector_definition().await;
            preparing.set(false);
            match result {
                Ok(definition) => finish(Some(Box::new(definition))),
                Err(message) => feedback.set(message),
            }
        });
    } else {
        finish(None);
    }
}
