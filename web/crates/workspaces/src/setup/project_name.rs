//! Inline project-name draft & commit state for the Setup Guide.
use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, Resolution, SessionEpoch};
use boardstudio_web_ui_model::use_app_store;
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub struct SetupProjectNameEdit {
    draft: Signal<Option<(SessionEpoch, String, String)>>,
    failure: Signal<Option<(SessionEpoch, String, String)>>,
    pub on_change: Callback<String>,
    pub on_commit: Callback<()>,
}

impl SetupProjectNameEdit {
    pub fn name_value(&self, epoch: SessionEpoch, project_id: &str, accepted_name: &str) -> String {
        self.draft
            .read()
            .as_ref()
            .filter(|(e, id, _)| *e == epoch && id == project_id)
            .map(|(_, _, name)| name.clone())
            .unwrap_or_else(|| accepted_name.to_owned())
    }

    pub fn failure_message(&self, epoch: SessionEpoch, project_id: &str) -> Option<String> {
        self.failure
            .read()
            .as_ref()
            .filter(|(e, id, _)| *e == epoch && id == project_id)
            .map(|(_, _, msg)| msg.clone())
    }
}

pub fn use_setup_project_name(runtime: Rc<Runtime>) -> SetupProjectNameEdit {
    let store = use_app_store();
    let mut draft = use_signal(|| None::<(SessionEpoch, String, String)>);
    let mut failure = use_signal(|| None::<(SessionEpoch, String, String)>);
    let current_owner = move || {
        let meta = *store.snapshot_meta.peek();
        let doc_id = store.document.peek().as_ref().map(|d| d.id.clone());
        meta.zip(doc_id).map(|(m, id)| (m.session_epoch, id))
    };
    let on_change = use_callback(move |name: String| {
        if let Some((epoch, id)) = current_owner() {
            failure.set(None);
            draft.set(Some((epoch, id, name)));
        }
    });
    let on_commit = use_callback(move |_| {
        let Some((epoch, id, raw)) = draft.peek().clone() else {
            return;
        };
        let Some((cur_epoch, cur_id, cur_name)) = runtime.with_model(|m| {
            m.accepted.as_ref().map(|a| {
                (
                    a.session_epoch,
                    a.document.id.clone(),
                    a.document.name.clone(),
                )
            })
        }) else {
            draft.set(None);
            return;
        };
        if cur_epoch != epoch || cur_id != id {
            draft.set(None);
            return;
        }
        let proposed = raw.trim().to_owned();
        if proposed.is_empty() || proposed == cur_name {
            draft.set(None);
            return;
        }
        let res = runtime.commit("setup-project-name", move |accepted: &AcceptedSnapshot| {
            Resolution::rename_project(accepted, proposed)
        });
        draft.set(None);
        failure.set(res.err().map(|msg| (epoch, id, msg)));
    });
    SetupProjectNameEdit {
        draft,
        failure,
        on_change,
        on_commit,
    }
}
