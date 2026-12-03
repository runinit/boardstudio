use crate::runtime::Runtime;
use boardstudio_application::{AcceptedSnapshot, EditResolver, Resolution, Scope};
use boardstudio_model::model::{EditOperation, MountedModule, PartDefinition, VikSignal};
use boardstudio_web_ui_model::{
    state::ComponentPlacementAction,
    tree::{ScopedTreeContext, TreeContext},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone)]
pub(super) struct RuntimeHandle(pub(super) Rc<Runtime>);

impl PartialEq for RuntimeHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

pub struct InspectorInput {
    pub runtime: Rc<Runtime>,
    pub snapshot: AcceptedSnapshot,
    pub scope: Scope,
    pub module_id: String,
    pub selected_context: Signal<Option<ScopedTreeContext>>,
    pub on_place_component: EventHandler<ComponentPlacementAction>,
}

#[derive(Clone, Default)]
pub(super) struct SupportDraft {
    pub(super) mount_id: String,
    pub(super) outer_diameter: Option<f64>,
    pub(super) hole_diameter: Option<f64>,
    pub(super) z: Option<f64>,
    pub(super) height: Option<f64>,
}

#[derive(Clone)]
pub(super) struct ConstituentAction {
    pub(super) index: usize,
    pub(super) reference: String,
    pub(super) name: String,
    pub(super) footprint: String,
    pub(super) purchased: bool,
    pub(super) module_definition_id: String,
    pub(super) source_definition: Option<PartDefinition>,
}

#[derive(Clone, Copy)]
pub(super) struct ModuleDraftCtx {
    pub(super) changes: Signal<Option<MountedModule>>,
    pub(super) accepted: Memo<MountedModule>,
    pub(super) feedback: Signal<String>,
    pub(super) editable: bool,
}

impl ModuleDraftCtx {
    pub(super) fn draft(self) -> MountedModule {
        (self.changes)().unwrap_or_else(|| self.accepted.read().clone())
    }

    pub(super) fn edit(self, edit: impl FnOnce(&mut MountedModule)) {
        edit_module_draft(self.changes, self.accepted, edit);
    }
}

/// Mark actual user changes independently of their value. Accepted projection and
/// helper settlement writes do not go through this path.
pub(super) fn edit_module_draft(
    mut changes: Signal<Option<MountedModule>>,
    accepted: Memo<MountedModule>,
    edit: impl FnOnce(&mut MountedModule),
) {
    let before = changes().unwrap_or_else(|| accepted.read().clone());
    let mut next = before.clone();
    edit(&mut next);
    if next != before {
        changes.set(Some(next));
    }
}

pub(super) fn vik_signals() -> [(VikSignal, &'static str); 12] {
    [
        (VikSignal::Sclk, "SPI clock"),
        (VikSignal::Miso, "SPI MISO"),
        (VikSignal::Cs, "Chip select"),
        (VikSignal::Gpio2, "GPIO 2"),
        (VikSignal::Mosi, "SPI MOSI"),
        (VikSignal::Gpio1, "GPIO 1"),
        (VikSignal::V5, "5V supply"),
        (VikSignal::Rgb, "RGB data"),
        (VikSignal::Scl, "I²C clock"),
        (VikSignal::Sda, "I²C data"),
        (VikSignal::Gnd, "Ground"),
        (VikSignal::V3v3, "3.3V supply"),
    ]
}

pub(super) fn mounted_owner_current(
    runtime: &Rc<Runtime>,
    selected_context: Signal<Option<ScopedTreeContext>>,
    owner: &boardstudio_web_ui_model::ScopedOwner,
    module_id: &str,
) -> Option<AcceptedSnapshot> {
    if !mounted_selection_current(runtime, selected_context, &owner.scope, module_id) {
        return None;
    }
    let snapshot = crate::pcb_wiring::ready_snapshot(runtime)?;
    owner.matches_snapshot(&snapshot).then_some(snapshot)
}

fn mounted_selection_current(
    runtime: &Rc<Runtime>,
    selected_context: Signal<Option<ScopedTreeContext>>,
    scope: &Scope,
    module_id: &str,
) -> bool {
    if runtime.scope().as_ref() != Some(scope) {
        return false;
    }
    let Some(selected) = selected_context.read().clone() else {
        return false;
    };
    if selected.scope != *scope
        || selected.context
            != (TreeContext::MountedModule {
                board_id: scope.board_id.clone(),
                module_id: module_id.to_owned(),
            })
    {
        return false;
    }
    let model = runtime.model();
    crate::selection::context_is_current(&model, scope, &selected.context)
        && model.accepted.as_ref().is_some_and(|snapshot| {
            snapshot.document.id == scope.document_id
                && snapshot.session_epoch == scope.session_epoch
        })
}

pub(super) fn module_resolver(
    scope: Scope,
    module_id: String,
    operation: EditOperation,
) -> EditResolver {
    EditResolver::new("pcb-module", move |accepted: &AcceptedSnapshot| {
        let Some(module) = accepted
            .document
            .modules
            .iter()
            .find(|module| module.id == module_id && module.host_board_id == scope.board_id)
        else {
            return Resolution::Retire(
                "The mounted module was deleted or moved to another board.".into(),
            );
        };
        match &operation {
            EditOperation::SetMountedModule { instance, .. } => {
                if module.definition_id != instance.definition_id
                    || !accepted
                        .document
                        .boards
                        .iter()
                        .any(|board| board.id == instance.host_board_id)
                {
                    return Resolution::Retire(
                        "The module source or destination PCB changed.".into(),
                    );
                }
                if module == instance.as_ref() {
                    return Resolution::Unchanged;
                }
            }
            EditOperation::EmbedModuleCircuit {
                definition,
                host_board_id,
                joins,
                ..
            } => {
                if module.definition_id != definition.id
                    || !accepted
                        .document
                        .module_definitions
                        .iter()
                        .any(|current| current == definition)
                    || !accepted.document.boards.iter().any(|board| {
                        &board.id == host_board_id
                            && joins.values().all(|net| board.net_ids.contains(net))
                    })
                {
                    return Resolution::Retire(
                        "The module circuit source or destination connections changed.".into(),
                    );
                }
            }
            EditOperation::RemoveEmbeddedCircuit { id }
                if !accepted.document.embedded_circuits.iter().any(|circuit| {
                    &circuit.id == id && circuit.host_board_id == scope.board_id
                }) =>
            {
                return Resolution::Retire("The circuit copy was deleted or moved.".into());
            }
            _ => {}
        }
        Resolution::submit(vec![module_id.clone()], operation.clone())
    })
}
