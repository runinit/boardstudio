//! Host-compatible admission and panel-transition helpers for the Parts workspace.
use boardstudio_application::{ReadModel, Scope, SnapshotToken};
use boardstudio_web_ui_model::{
    Workspace, state::InstanceSelection, tree::active_board_scope_matches,
};
use dioxus::prelude::{Signal, WritableExt};

/// Verify whether a mounted module may be admitted into the PCB workspace.
pub fn can_admit_mounted_module_to_pcb(
    instance_selection: &InstanceSelection,
    model: &ReadModel,
    scope: &Scope,
    module_id: &str,
    definition_id: &str,
    token: SnapshotToken,
    revision: u64,
) -> bool {
    if !active_board_scope_matches(model, scope) || !instance_selection.is_current(model) {
        return false;
    }
    let Some(accepted) = model
        .accepted
        .as_ref()
        .filter(|snapshot| snapshot.token == token && snapshot.document.revision == revision)
    else {
        return false;
    };
    accepted.document.modules.iter().any(|module| {
        module.id == module_id
            && module.definition_id == definition_id
            && module.host_board_id == scope.board_id
    })
}

/// Switch from Parts to PCB with Objects collapsed and Inspector revealed.
pub fn open_pcb_inspector(
    mut workspace: Signal<Workspace>,
    mut objects_open: Signal<bool>,
    mut inspect_open: Signal<bool>,
) {
    workspace.set(Workspace::Pcb);
    objects_open.set(false);
    inspect_open.set(true);
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::{AcceptedSnapshot, SessionEpoch};
    use boardstudio_model::model::{
        Board, ModuleAttachment, MountedModule, ProjectDoc, Readiness, SceneDelta, Side, Vec2,
    };
    use boardstudio_web_ui_model::instance_selection::Preference;
    use dioxus::prelude::*;
    use std::{
        cell::Cell,
        rc::Rc,
        sync::Arc,
        task::{Context, Waker},
    };

    type Probe = Rc<
        Cell<
            Option<(
                InstanceSelection,
                Signal<Workspace>,
                Signal<bool>,
                Signal<bool>,
            )>,
        >,
    >;

    fn host() -> Element {
        let probe = use_context::<Probe>();
        let instance_selection = InstanceSelection(use_signal(|| None));
        let workspace = use_signal(|| Workspace::Parts);
        let objects_open = use_signal(|| true);
        let inspect_open = use_signal(|| false);
        probe.set(Some((
            instance_selection,
            workspace,
            objects_open,
            inspect_open,
        )));
        rsx! {}
    }

    fn flush(dom: &mut VirtualDom) {
        for _ in 0..4 {
            let work = {
                let mut pending = std::pin::pin!(dom.wait_for_work());
                pending
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
            };
            if work.is_pending() {
                return;
            }
            dom.render_immediate_to_vec();
        }
    }

    fn sample_model() -> (ReadModel, Scope, SnapshotToken, u64) {
        let mut doc = ProjectDoc::empty("proj-1", "Parts test");
        doc.revision = 7;
        doc.boards.push(Board {
            id: "board-1".into(),
            name: "Main".into(),
            outline_ids: vec![],
            part_ids: vec![],
            net_ids: vec![],
            thickness: 1.6,
            traces: vec![],
            vias: vec![],
        });
        doc.modules.push(MountedModule {
            id: "mod-1".into(),
            definition_id: "module/test".into(),
            host_board_id: "board-1".into(),
            host_instance_id: None,
            host_face: Side::Front,
            facing_face: Side::Front,
            at: Vec2 { x: 0.0, y: 0.0 },
            rotation: 0.0,
            gap: 0.0,
            attachment: ModuleAttachment::Board,
            detached: false,
            connection: None,
            service_clearance: 0.0,
            mount_supports: vec![],
        });
        let token = SnapshotToken(42);
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "proj-1".into(),
            board_id: "board-1".into(),
            instance_id: None,
        };
        let scene = SceneDelta {
            module_scenes: vec![],
            revision: 7,
            transaction_id: String::new(),
            changed_ids: vec![],
            transforms: vec![],
            matrix_scenes: vec![],
            contours: vec![],
            board_contours: vec![],
            board_readiness: vec![],
            board_outline_scenes: vec![],
            finding_markers: vec![],
            findings: vec![],
            readiness: Readiness {
                layout: false,
                outline: false,
                pcb: false,
                case_ready: false,
            },
        };
        let model = ReadModel {
            accepted: Some(AcceptedSnapshot {
                token,
                session_epoch: SessionEpoch(1),
                document: Arc::new(doc),
                scene: Arc::new(scene),
            }),
            active_board_id: "board-1".into(),
            ..ReadModel::default()
        };
        (model, scope, token, 7)
    }

    #[test]
    fn mounted_module_admission_requires_matching_scope_snapshot_and_module() {
        let probe = Probe::default();
        let mut dom = VirtualDom::new(host);
        dom.provide_root_context(probe.clone());
        dom.rebuild_in_place();
        flush(&mut dom);
        let (mut instance_selection, workspace, objects_open, inspect_open) = probe.get().unwrap();
        let (mut model, scope, token, revision) = sample_model();

        assert!(can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            "mod-1",
            "module/test",
            token,
            revision,
        ));
        assert!(!can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            "mod-1",
            "module/test",
            SnapshotToken(99),
            revision,
        ));
        assert!(!can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            "mod-1",
            "module/test",
            token,
            revision + 1,
        ));
        assert!(!can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            "mod-other",
            "module/test",
            token,
            revision,
        ));
        assert!(!can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            "mod-1",
            "module/other",
            token,
            revision,
        ));

        let wrong_board_scope = Scope {
            board_id: "board-2".into(),
            ..scope.clone()
        };
        assert!(!can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &wrong_board_scope,
            "mod-1",
            "module/test",
            token,
            revision,
        ));

        instance_selection.0.set(Some(Preference {
            session_epoch: SessionEpoch(1),
            document_id: "proj-1".into(),
            explicit_id: "inst-1".into(),
        }));
        model.active_instance_id = Some("inst-other".into());
        assert!(!can_admit_mounted_module_to_pcb(
            &instance_selection,
            &model,
            &scope,
            "mod-1",
            "module/test",
            token,
            revision,
        ));

        open_pcb_inspector(workspace, objects_open, inspect_open);
        assert_eq!(*workspace.peek(), Workspace::Pcb);
        assert!(!*objects_open.peek());
        assert!(*inspect_open.peek());
    }
}
