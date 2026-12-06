use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution};
use boardstudio_core_mechanical_base::electrical::materialize;
use boardstudio_model::model::{EditOperation, ProjectDoc};
use boardstudio_web_ui_model::{
    setup_guide::{SetupGuidePreferences, SetupGuideStage, stage_readiness},
    wiring::PcbWiringResolution,
};
use boardstudio_web_ui_shared::pcb_wiring::SharedPcbWiring;
use dioxus::prelude::*;
use std::rc::Rc;

pub(super) fn use_guide_wiring(
    runtime: &Rc<Runtime>,
    shared_wiring: Option<&SharedPcbWiring>,
    preferences: Signal<Option<SetupGuidePreferences>>,
    mut wiring_error: Signal<Option<String>>,
) -> PcbWiringResolution {
    let guide_wiring_active = preferences().as_ref().is_some_and(|guide| guide.open);
    // Read the shared solve only while the guide is open; a disabled read
    // never subscribes this session to wiring resolution changes.
    let resolution = shared_wiring.map_or(PcbWiringResolution::Idle, |wiring| {
        wiring.current_resolution(runtime, guide_wiring_active)
    });

    use_effect(use_reactive((&preferences(), &resolution), {
        let runtime = runtime.clone();
        move |(guide, resolution)| {
            if !guide
                .as_ref()
                .is_some_and(|guide| guide.open && guide.current_stage == SetupGuideStage::Wiring)
            {
                return;
            }
            let PcbWiringResolution::Current { identity, plan } = resolution else {
                return;
            };
            let Some(accepted) = runtime.model().accepted else {
                return;
            };
            if identity.token != accepted.token
                || plan.controller_part_id.is_none()
                || plan
                    .diagnostics
                    .iter()
                    .any(|finding| finding.severity == "error")
            {
                return;
            }
            let mut proposal = (*accepted.document).clone();
            if let Err(error) = materialize(&mut proposal, &plan) {
                wiring_error.set(Some(error));
                return;
            }
            wiring_error.set(None);
            if proposal == *accepted.document {
                return;
            }
            let _ = runtime.commit(
                "Setup wiring",
                EditResolver::new("setup-wiring", move |current| {
                    if current.token != identity.token {
                        return Resolution::Retire(
                            "The board changed while wiring was being prepared.".into(),
                        );
                    }
                    Resolution::submit(
                        vec![identity.scope.board_id.clone()],
                        EditOperation::ReplaceDocument {
                            document: Box::new(proposal.clone()),
                        },
                    )
                }),
            );
        }
    }));
    resolution
}

pub(super) fn guide_stage_readiness(
    snapshot: Option<&AcceptedSnapshot>,
    resolved_document: Option<&ProjectDoc>,
    board_id: &str,
    resolution: &PcbWiringResolution,
) -> [bool; 5] {
    snapshot.map_or([false; 5], |snap| {
        let doc = resolved_document.unwrap_or(&snap.document);
        let wiring = match resolution {
            PcbWiringResolution::Current { identity, plan }
                if identity.scope.document_id == doc.id
                    && identity.scope.board_id == board_id
                    && identity.scope.instance_id.is_none()
                    && identity.token == snap.token
                    && identity.revision == doc.revision =>
            {
                Some(plan.as_ref())
            }
            _ => None,
        };
        stage_readiness(doc, board_id, &snap.scene, wiring)
    })
}
