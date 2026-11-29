//! Port of `layout_key_selection_actions_tests.rs`: bulk enable/disable
//! eligibility and retained-target eviction, driven through the component's
//! real dispatcher with rendered-mutation assertions instead of DOM clicks.
use super::{flush, open_runtime, rendered};
use crate::layout_key_selection_actions::{Action, SelectedKeysActions, SelectedKeysActionsProbe};
use crate::objects::{ScopedTreeContext, TreeContext};
use crate::runtime::Runtime;
use boardstudio_application::SelectionMode;
use boardstudio_core::model::*;
use boardstudio_web_ui_model::Workspace;
use boardstudio_web_ui_model::selection::SelectionAdapter;
use boardstudio_web_ui_model::state::WorkspaceState;
use dioxus::prelude::*;
use std::cell::Cell;
use std::rc::Rc;

fn definition(id: &str, name: &str) -> PartDefinition {
    PartDefinition {
        hardware_profile: None,
        input_profile: None,
        id: id.into(),
        name: name.into(),
        kind: PartKind::Controller,
        keycap: None,
        envelope_source: None,
        kicad_source: None,
        terminals: Default::default(),
        matrix_terminals: None,
        envelope_notice: None,
        courtyard: vec![],
        pads: vec![],
        models: None,
        generator: None,
        mechanical_profile: None,
        port_interfaces: vec![],
        mounting_tabs: vec![],
        top_interfaces: vec![],
    }
}

/// A one-key matrix document. The test opens it through the real Session and Core, which
/// generate the scene the actions read.
fn fixture() -> ProjectDoc {
    let mut document = ProjectDoc::empty("matrix-transform-mounted", "Matrix transform fixture");
    document.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec!["matrix/matrix/r0c0".into()],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    document.definitions = vec![
        definition("key-definition", "Key"),
        definition("assembly-current/definition/led", "Current LED snapshot"),
        definition("assembly-other/definition/led", "Unrelated LED snapshot"),
        definition("replacement-definition", "Replacement LED"),
    ];
    document.parts.push(Part {
        keycap: None,
        outline: None,
        id: "matrix/matrix/r0c0".into(),
        definition_id: "key-definition".into(),
        reference: "K1".into(),
        pose: Pose2 {
            at: Vec2::default(),
            rotation: 0.0,
        },
        side: Side::Front,
        anchor: None,
        locked: Some(false),
        properties: None,
        generator_parameters: None,
    });
    document.matrices.push(Matrix {
        id: "matrix".into(),
        name: Some("Keys".into()),
        rows: 1,
        columns: 1,
        pitch: Vec2 { x: 19.0, y: 19.0 },
        origin: Vec2::default(),
        definition_id: "key-definition".into(),
        part_ids: vec!["matrix/matrix/r0c0".into()],
        board_id: Some("board".into()),
        mirror: None,
        rotation: None,
        edge_gap: None,
        diode_direction: None,
        row_layout: vec![],
        column_layout: vec![],
        anchor: None,
        cells: vec![MatrixCell {
            shift: None,
            bend: None,
            deleted: false,
            row: 0,
            column: 0,
            enabled: true,
            definition_id: Some("key-definition".into()),
            variant: None,
            offset: None,
            rotation: None,
            assemblies: vec![MatrixAssembly {
                id: "led".into(),
                definition_id: "assembly-current/definition/led".into(),
                offset: Vec2::default(),
                rotation: None,
                side: None,
            }],
            assemblies_local: None,
        }],
    });
    let mut led = document.parts[0].clone();
    led.id = "matrix/matrix/r0c0/led".into();
    led.definition_id = "assembly-current/definition/led".into();
    document.boards[0].part_ids.push(led.id.clone());
    document.matrices[0].part_ids.push(led.id.clone());
    document.parts.push(led);
    document
}

fn cross_matrix_document() -> ProjectDoc {
    let mut document = fixture();
    let mut other = document.matrices[0].clone();
    other.id = "other".into();
    other.part_ids = vec!["matrix/other/r0c0".into()];
    other.origin.x = 60.0;
    let mut other_part = document.parts[0].clone();
    other_part.id = "matrix/other/r0c0".into();
    other_part.pose.at.x = 60.0;
    document.parts.push(other_part);
    document.boards[0].part_ids.push("matrix/other/r0c0".into());
    document.matrices.push(other);
    document
}

pub(crate) fn open_cross_matrix_selection() -> Rc<Runtime> {
    let runtime = open_runtime(cross_matrix_document());
    runtime
        .select_parts(
            vec!["matrix/matrix/r0c0".into(), "matrix/other/r0c0".into()],
            vec![],
            SelectionMode::Replace,
        )
        .expect("fixture selects two real primary keys");
    assert_eq!(
        runtime.model().selected_part_ids.len(),
        2,
        "fixture selects two real primary keys"
    );
    runtime
}

type AdapterProbe = Rc<Cell<Option<SelectionAdapter>>>;
type WorkspaceProbe = Rc<Cell<Option<Signal<Workspace>>>>;

fn host() -> Element {
    let runtime = use_context::<Rc<Runtime>>();
    let adapter_probe = use_context::<AdapterProbe>();
    let workspace_probe = use_context::<WorkspaceProbe>();
    let actions_probe = use_context::<SelectedKeysActionsProbe>();
    // Production wiring: runtime commits/selects sync into the store, whose
    // signals dirty the component for incremental re-renders.
    let _store = boardstudio_web_ui_model::store::use_app_store_test_provider(runtime.clone());
    let selected = use_signal(|| {
        Some(ScopedTreeContext {
            scope: runtime.scope().expect("opened project scope"),
            context: TreeContext::Key {
                matrix_id: "matrix".into(),
                row: 0,
                column: 0,
            },
        })
    });
    let anchor = use_signal(|| None);
    let adapter = SelectionAdapter::new(selected, anchor);
    adapter_probe.set(Some(adapter.clone()));
    let workspace = use_signal(|| Workspace::Layout);
    workspace_probe.set(Some(workspace));
    use_context_provider(|| runtime.clone());
    use_context_provider(|| adapter);
    use_context_provider(|| WorkspaceState(workspace));
    use_context_provider(|| actions_probe.clone());
    rsx! { SelectedKeysActions {} }
}

struct Mount {
    runtime: Rc<Runtime>,
    actions: SelectedKeysActionsProbe,
    adapter: SelectionAdapter,
    workspace: Signal<Workspace>,
    dom: VirtualDom,
}

fn mount() -> Mount {
    let runtime = open_cross_matrix_selection();
    let adapter_probe = AdapterProbe::default();
    let workspace_probe = WorkspaceProbe::default();
    let actions = SelectedKeysActionsProbe::default();
    let mut dom = VirtualDom::new(host);
    dom.provide_root_context(runtime.clone());
    dom.provide_root_context(adapter_probe.clone());
    dom.provide_root_context(workspace_probe.clone());
    dom.provide_root_context(actions.clone());
    let first = rendered(&mut dom);
    assert!(
        first.contains("Disable selected keys"),
        "the selected key actions mount: {first}"
    );
    assert_eq!(
        actions.projected(),
        Some((2, 2)),
        "two primaries across two matrices project bulk actions"
    );
    Mount {
        runtime,
        actions,
        adapter: adapter_probe.take().expect("mounted adapter"),
        workspace: workspace_probe.take().expect("mounted workspace"),
        dom,
    }
}

impl Mount {
    /// Settle incremental renders after a commit/select/signal write, then
    /// read the probe the component stashed on its latest render.
    fn settle(&mut self) -> Option<(usize, usize)> {
        flush(&mut self.dom);
        self.actions.projected()
    }
}

fn cells_enabled(runtime: &Rc<Runtime>) -> Vec<bool> {
    runtime
        .model()
        .accepted
        .expect("accepted document")
        .document
        .matrices
        .iter()
        .map(|matrix| matrix.cells[0].enabled)
        .collect()
}

#[test]
fn mixed_primary_and_companion_selection_never_filters_into_bulk_keys() {
    let mut mounted = mount();
    let companion = mounted
        .runtime
        .model()
        .accepted
        .as_ref()
        .unwrap()
        .document
        .parts
        .iter()
        .find(|part| part.definition_id == "assembly-current/definition/led")
        .unwrap()
        .id
        .clone();
    mounted
        .runtime
        .select_parts(
            vec![
                "matrix/matrix/r0c0".into(),
                "matrix/other/r0c0".into(),
                companion,
            ],
            vec![],
            SelectionMode::Replace,
        )
        .expect("companion joins the selection");
    assert_eq!(
        mounted.settle(),
        None,
        "a companion in the selection removes every bulk action"
    );
}

#[test]
fn editor_cross_matrix_disable_reenable_survives_context_reconciliation() {
    let mut mounted = mount();
    assert_eq!(
        mounted.runtime.model().selected_part_ids.len(),
        2,
        "the real route selects keys in both matrices"
    );
    mounted.actions.act(Action::Disable);
    assert_eq!(
        cells_enabled(&mounted.runtime),
        vec![false, false],
        "Disable turns both cross-matrix cells off"
    );
    // Context reconciliation would clear a stale selection; the retained
    // cross-matrix context stays current, so the Enable action survives.
    let selected = mounted
        .adapter
        .selected_context
        .peek()
        .clone()
        .expect("selection context survives the disable");
    assert!(
        crate::selection::context_is_current(
            &mounted.runtime.model(),
            &selected.scope,
            &selected.context
        ),
        "reconciliation keeps the retained context"
    );
    assert_eq!(
        mounted.settle(),
        Some((2, 2)),
        "the retained disabled targets offer Enable across both matrices"
    );
    mounted.actions.act(Action::Enable);
    assert_eq!(
        cells_enabled(&mounted.runtime),
        vec![true, true],
        "Enable turns both cross-matrix cells back on"
    );
}

#[test]
fn disabled_cross_matrix_targets_end_at_explicit_same_context_reselection() {
    let mut mounted = mount();
    mounted.actions.act(Action::Disable);
    assert_eq!(
        mounted.settle(),
        Some((2, 2)),
        "the retained disabled targets offer Enable"
    );
    // An explicit same-context write bumps the context epoch and evicts the
    // retained group, even though the context value is unchanged.
    let context = mounted
        .adapter
        .selected_context
        .peek()
        .clone()
        .expect("mounted selection context");
    mounted.adapter.selected_context.set(Some(context));
    assert_eq!(
        mounted.settle(),
        None,
        "an explicit same-context ghost selection cannot revive the previous cross-matrix group"
    );

    let mut mounted = mount();
    mounted.actions.act(Action::Disable);
    assert_eq!(
        mounted.settle(),
        Some((2, 2)),
        "the retained disabled targets offer Enable"
    );
    mounted.workspace.set(Workspace::Parts);
    assert_eq!(
        mounted.settle(),
        None,
        "leaving Layout evicts the retained group"
    );
    mounted.workspace.set(Workspace::Layout);
    assert_eq!(
        mounted.settle(),
        None,
        "returning to Layout cannot revive the previous disabled selection"
    );
}
