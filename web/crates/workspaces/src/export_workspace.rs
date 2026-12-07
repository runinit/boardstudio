//! Export vertical-slice workspace root and direct `WorkspaceChrome` composition.
use crate::runtime::{MechanicalPackageBlocker, MechanicalPackageScope, Runtime};
use crate::zmk_firmware_export::{
    ZmkFirmwareExportPanelInput, ZmkFirmwareExportRow, use_export_panel_input,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SelectionMode};
use boardstudio_model::model::OutlineExportFormat;
use boardstudio_web_ui_model::handoffs::{ExportBlockerOwner, ExportReturnRow};
use boardstudio_web_ui_model::mechanical_export::{
    MechanicalExportReadiness, mechanical_export_options_if_cached,
};
use boardstudio_web_ui_model::{
    AppStore, Workspace, selection::SelectionAdapter, store::SnapshotMeta, use_app_store,
    wiring::PcbWiringSource,
};
use boardstudio_web_ui_shared::{
    dom,
    inspector_fields::ToggleField,
    notifications::RuntimeReportBanner,
    panels::{PanelSide, select_panel},
    pcb_wiring::SharedPcbWiring,
    project_menu::durability_label,
    ui::{
        badge::{Badge, BadgeVariant},
        button::{Button, ButtonSize, ButtonVariant},
        callout::{Callout, CalloutVariant},
        item::{Item, ItemContent, ItemDescription},
    },
    workspace_chrome::{ChromeGuideSlots, WorkspaceChrome},
};
use dioxus::prelude::*;
use std::rc::Rc;

#[derive(Clone, Copy)]
struct ExportCallbacks {
    kicad: Callback<()>,
    draft_kicad: Callback<()>,
    keycaps_stl: Callback<()>,
    footprints: Callback<()>,
    svg: Callback<()>,
    dxf: Callback<()>,
    mechanical: Callback<()>,
    jlc3dp: Callback<()>,
    jlccnc: Callback<()>,
}

fn use_guarded_export_callback(
    store: AppStore,
    scope: Option<Scope>,
    meta: Option<SnapshotMeta>,
    action: fn(&Rc<Runtime>),
) -> Callback<()> {
    use_callback(move |()| {
        let Some(meta) = meta else {
            return;
        };
        let rt = store.runtime();
        if rt.scope() == scope
            && rt.with_model(|m| {
                m.accepted
                    .as_ref()
                    .is_some_and(|a| a.token == meta.token && a.session_epoch == meta.session_epoch)
            })
        {
            action(&rt);
        }
    })
}

#[component]
pub fn ExportWorkspace(
    #[props(default)] objects: Option<Element>,
    #[props(default)] guide: ChromeGuideSlots,
) -> Element {
    let store = use_app_store();
    let selection = use_context::<SelectionAdapter>();
    let wiring = use_context::<SharedPcbWiring>();
    let runtime = store.runtime();
    let snap = store.accepted_snapshot();
    let snap_meta = *store.snapshot_meta.read();
    let scope = store.scope.read().clone();
    let _ = store.instance_selection.0.read();
    let source = snap.as_ref().and_then(|snapshot| {
        let model = runtime.model();
        PcbWiringSource::for_current_board(
            &model,
            scope.as_ref(),
            snapshot,
            store.instance_selection,
        )
    });
    let zmk_firmware = use_export_panel_input(
        runtime,
        store.workspace,
        source,
        wiring.resolution_signal,
        store.instance_selection,
    );

    let active_board_id = scope
        .as_ref()
        .map(|s| s.board_id.as_str())
        .unwrap_or_default();
    let callbacks = ExportCallbacks {
        kicad: use_callback(move |()| store.runtime().export_kicad_board(false)),
        draft_kicad: use_callback(move |()| store.runtime().export_kicad_board(true)),
        keycaps_stl: use_guarded_export_callback(
            store,
            scope.clone(),
            snap_meta,
            Runtime::export_keycaps_stl,
        ),
        footprints: use_callback(move |()| store.runtime().export_footprints()),
        svg: use_callback(move |()| {
            store
                .runtime()
                .export_board_outline(OutlineExportFormat::Svg)
        }),
        dxf: use_callback(move |()| {
            store
                .runtime()
                .export_board_outline(OutlineExportFormat::Dxf)
        }),
        mechanical: use_guarded_export_callback(
            store,
            scope.clone(),
            snap_meta,
            Runtime::export_mechanical,
        ),
        jlc3dp: use_guarded_export_callback(store, scope.clone(), snap_meta, |runtime| {
            runtime.export_mechanical_package(MechanicalPackageScope::Jlc3dpStl);
        }),
        jlccnc: use_guarded_export_callback(store, scope.clone(), snap_meta, |runtime| {
            runtime.export_mechanical_package(MechanicalPackageScope::JlcCncStep);
        }),
    };

    let board_name = snap
        .as_ref()
        .and_then(|s| s.document.boards.iter().find(|b| b.id == active_board_id))
        .map_or_else(|| "this board".into(), |b| b.name.clone());
    // Export uses the same accepted worker result as Case. Key the request on
    // identity so the effect never deep-compares the document and scene.
    let mut mechanical_tick = use_signal(|| 0u64);
    let _ = mechanical_tick();
    let mechanical_task = use_hook(|| Rc::new(std::cell::Cell::new(None::<dioxus::core::Task>)));
    {
        let mechanical_task = mechanical_task.clone();
        use_drop(move || {
            if let Some(task) = mechanical_task.take() {
                task.cancel();
            }
        });
    }
    {
        let mechanical_snap = snap.clone();
        use_effect(use_reactive((&snap_meta, &scope), move |(_meta, scope)| {
            if let Some(task) = mechanical_task.take() {
                task.cancel();
            }
            let Some((snapshot, scope)) = mechanical_snap.clone().zip(scope) else {
                return;
            };
            let runtime = store.runtime();
            mechanical_task.set(Some(spawn(async move {
                boardstudio_web_runtime::platform::yield_for_paint().await;
                if boardstudio_model::case_readiness::case_outline_available(
                    &snapshot.document,
                    &snapshot.scene,
                    &scope.board_id,
                ) && mechanical_export_options_if_cached(&snapshot, &scope).is_none()
                {
                    let _ = runtime
                        .request_accepted_mechanical_settings(snapshot, scope)
                        .await;
                }
                let next = mechanical_tick.peek().wrapping_add(1);
                mechanical_tick.set(next);
            })));
        }));
    }
    let durability = durability_label(&store.durability.read());
    let embed_used_models = store.status.read().embed_used_models;
    let rows = export_rows(
        snap.as_ref(),
        scope.as_ref(),
        active_board_id,
        zmk_firmware.ready,
        zmk_firmware.wiring_ready,
        callbacks,
    );
    let (project_name, revision) = snap.as_ref().map_or_else(
        || (String::new(), 0),
        |s| (s.document.name.clone(), s.document.revision),
    );
    let has_accepted = snap.is_some();
    let mut workspace = store.workspace;
    let return_workspace = store.return_workspace;
    let panels = store.panels;
    let back = return_workspace();
    let open_review = use_callback(move |target: Workspace| {
        if target == Workspace::Pcb {
            let (mut context, mut anchor) = (selection.selected_context, selection.anchor_scope);
            context.set(None);
            anchor.set(None);
            let runtime = store.runtime();
            let has_selection = runtime.with_model(|model| {
                !model.selected_part_ids.is_empty() || model.selection_anchor_id.is_some()
            });
            if has_selection {
                let _ = runtime.select_parts(vec![], vec![], SelectionMode::Replace);
            }
        }
        select_panel(panels, Some(PanelSide::Inspector));
        workspace.set(target);
    });
    // The project shell shares the request across workspace mounts. The owner marks the
    // workspace that successfully applied the fix before returning here.
    let handoff = try_use_context::<Signal<Option<(ExportReturnRow, Option<Workspace>)>>>();
    let request = handoff.and_then(|handoff| handoff());
    let row_ids: Vec<_> = rows.iter().map(|row| row.id).collect();
    use_effect(use_reactive(
        (&scope, &request, &row_ids),
        move |(scope, request, row_ids)| {
            if *workspace.peek() != Workspace::Export {
                return;
            }
            let Some((mut handoff, request)) = handoff.zip(request) else {
                return;
            };
            if handoff.peek().as_ref() != Some(&request) {
                return;
            }
            let (row, applied_in) = request;
            if let Some(applied_in) = applied_in {
                let row_id = scope
                    .as_ref()
                    .and_then(|scope| row.return_after_apply(applied_in, scope, row_ids));
                let target = row_id
                    .and_then(|id| dom::get_element_by_id(&export_row_dom_id(id)))
                    .or_else(|| dom::get_element_by_id("export-package-heading"));
                if let Some(target) = target {
                    dom::focus(&target);
                }
            }
            handoff.set(None);
        },
    ));
    let on_fix = use_callback(move |(id, blocker): (&'static str, ExportBlocker)| {
        let Some(scope) = scope.clone() else { return };
        if store.runtime().scope().as_ref() != Some(&scope) {
            return;
        }
        let row = blocker.return_row(scope, id);
        let target = row.target_workspace();
        if let Some(mut handoff) = handoff {
            handoff.set(Some((row, None)));
        }
        open_review.call(target);
    });
    let _escape_listener = use_hook(|| {
        let mut ws = workspace;
        Rc::new(dom::on_escape_key(move || {
            if *ws.peek() == Workspace::Export {
                ws.set(*return_workspace.peek());
            }
        }))
    });

    let canvas = rsx! {
        section {
            class: "grid w-full grid-cols-[minmax(0,1fr)_minmax(320px,34%)] content-start gap-x-8 gap-y-4 bg-card p-[clamp(24px,3vw,48px)] text-foreground max-[760px]:flex max-[760px]:flex-col",
            "aria-label": "Export package",
            header { class: "col-start-1",
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| workspace.set(back), "Back to {back}" }
                h1 { id: "export-package-heading", tabindex: "-1", class: "display-font mt-2 mb-3 text-[30px] font-normal leading-tight max-[520px]:text-[23px]", "Export package" }
                p { class: "m-0 text-base text-muted-foreground", "Choose a handoff for {board_name}. Downloads use the current committed design." }
            }
            div { class: "col-start-2 row-start-1 row-span-6 flex min-w-0 flex-col gap-4",
                aside { class: "grid gap-3 rounded-xl bg-card p-5", aria_label: "Current design",
                    h2 { class: "m-0 text-xl", "Current design" }
                    dl { class: "m-0 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-2",
                        dt { "Project" } dd { "{project_name}" }
                        dt { "Active board" } dd { "{board_name}" }
                        dt { "Revision" } dd { "{revision}" }
                        dt { "Local save" } dd { "{durability}" }
                    }
                }
                section { class: "grid gap-3 rounded-xl bg-card p-5", "aria-label": "Portable project",
                    h2 { class: "m-0 text-xl", "Portable project" }
                    ToggleField {
                        label: "Embed used models".to_owned(), aria_label: "Embed used models",
                        description: "Include attached 3D model files used in this project.",
                        checked: embed_used_models,
                        on_commit: move |v: bool| store.runtime().set_embed_used_models(v),
                    }
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "min-h-12 w-full",
                        button_type: "button",
                        disabled: !has_accepted,
                        onclick: move |_| store.runtime().export_project_copy(),
                        "Download .boardstudio project"
                    }
                }
            }
            div { class: "col-start-1 grid gap-0",
                if !rows.is_empty() {
                    for (group, title) in ExportGroup::SECTIONS {
                        section { key: "{title}", class: "grid min-w-0", aria_label: title,
                            h2 { class: "mt-2 border-b border-border pb-2.5 text-lg", "{title}" }
                            for row in rows.iter().filter(|row| row.group == group) {
                                ExportRowView {
                                    key: "{row.id}",
                                    row: row.clone(),
                                    zmk_firmware: Some(zmk_firmware.clone()),
                                    on_fix,
                                }
                            }
                        }
                    }
                }
            }
            div { class: "col-start-1 flex flex-wrap gap-2.5",
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| open_review.call(Workspace::Pcb),
                    "Review wiring"
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| open_review.call(Workspace::Case),
                    "Review case"
                }
            }
            RuntimeReportBanner {}
        }
    };

    rsx! {
        WorkspaceChrome {
            workspace: Workspace::Export,
            objects,
            canvas,
            guide,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportGroup {
    Pcb,
    Firmware,
    Outline,
    Keycaps,
    Case,
}

impl ExportGroup {
    const SECTIONS: [(Self, &'static str); 5] = [
        (Self::Pcb, "PCB design"),
        (Self::Firmware, "Firmware"),
        (Self::Outline, "Board outlines"),
        (Self::Keycaps, "Keycaps"),
        (Self::Case, "Case fabrication"),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportBlocker {
    PcbMountingHoles,
    PcbControllerWiring,
    CaseAssembly,
    CaseDfm,
}

impl ExportBlocker {
    fn return_row(self, scope: Scope, row_id: &str) -> ExportReturnRow {
        use ExportBlockerOwner::{Case, Pcb};
        let (owner, key) = match self {
            Self::PcbMountingHoles => (Pcb, "pcb:mounting-holes"),
            Self::PcbControllerWiring => (Pcb, "pcb:controller-wiring"),
            Self::CaseAssembly => (Case, "case:assembly"),
            Self::CaseDfm => (Case, "case:manufacturing-dfm"),
        };
        ExportReturnRow {
            scope,
            row_id: row_id.to_owned(),
            owner,
            blocker_key: key.to_owned(),
        }
    }

    fn action(self) -> &'static str {
        match self {
            Self::PcbMountingHoles => "Review mounting holes in PCB",
            Self::PcbControllerWiring => "Review controller wiring in PCB",
            Self::CaseAssembly => "Review findings in Case",
            Self::CaseDfm => "Review manufacturing DFM in Case",
        }
    }
}

fn export_row_dom_id(id: &str) -> String {
    format!("export-row-{id}")
}

#[derive(Clone, PartialEq)]
struct ExportRow {
    group: ExportGroup,
    id: &'static str,
    label: &'static str,
    detail: &'static str,
    status: &'static str,
    action: &'static str,
    ready: bool,
    reason: Option<&'static str>,
    on_export: Option<EventHandler<()>>,
    blocker: Option<ExportBlocker>,
}

#[component]
fn ExportRowView(
    row: ExportRow,
    zmk_firmware: Option<ZmkFirmwareExportPanelInput>,
    on_fix: EventHandler<(&'static str, ExportBlocker)>,
) -> Element {
    let has_dedicated_firmware_row = row.group == ExportGroup::Firmware && zmk_firmware.is_some();
    rsx! {
        div { id: export_row_dom_id(row.id), tabindex: "-1", role: "group", aria_label: row.label, "data-export-row": row.id,
            "data-export-kind": (!has_dedicated_firmware_row).then_some(row.label),
            if let (ExportGroup::Firmware, Some(fw)) = (row.group, zmk_firmware) {
                ZmkFirmwareExportRow { ready: fw.ready, on_export: fw.on_export }
                if let Some(blocker) = row.blocker {
                    Button { variant: ButtonVariant::Outline, class: "mx-4 mb-2", onclick: move |_| on_fix.call((row.id, blocker)), {blocker.action()} }
                }
            } else {
            Item { class: "grid grid-cols-[minmax(0,1fr)_auto] gap-3 bg-card p-4 max-[760px]:grid-cols-1",
                ItemContent { class: "flex min-w-0 flex-wrap items-start gap-x-3 gap-y-1",
                    strong { "{row.label}" }
                    Badge { variant: if row.ready && row.reason.is_none() { BadgeVariant::Success } else { BadgeVariant::Warning }, "{row.status}" }
                    ItemDescription { "{row.detail}" }
                    if let Some(reason) = row.reason { Callout { variant: CalloutVariant::Warning, "{reason}" } }
                }
                div { class: "grid content-start justify-items-end gap-2",
                    Button {
                        variant: ButtonVariant::Secondary,
                        class: "min-h-9 min-w-[104px]",
                        button_type: "button",
                        aria_label: format!("Export {}", row.label),
                        disabled: !row.ready,
                        onclick: move |_| if let Some(cb) = row.on_export { cb.call(()); },
                        "{row.action}"
                    }
                    if let Some(blocker) = row.blocker {
                        Button { variant: ButtonVariant::Outline, onclick: move |_| on_fix.call((row.id, blocker)),
                            {blocker.action()}
                        }
                    }
                }
            }
            }
        }
    }
}

impl ExportRow {
    fn new(
        (group, id, label): (ExportGroup, &'static str, &'static str),
        detail: &'static str,
        action: &'static str,
        ready: bool,
        blocked_status: &'static str,
        blocked_reason: &'static str,
        on_export: Option<EventHandler<()>>,
    ) -> Self {
        Self {
            group,
            id,
            label,
            detail,
            status: if ready { "Available" } else { blocked_status },
            action,
            ready,
            reason: (!ready).then_some(blocked_reason),
            on_export,
            blocker: None,
        }
    }

    fn with_blocker(mut self, blocker: Option<ExportBlocker>) -> Self {
        self.blocker = blocker;
        self
    }
}

fn export_rows(
    snap: Option<&AcceptedSnapshot>,
    scope: Option<&Scope>,
    bid: &str,
    firmware_ready: bool,
    wiring_ready: bool,
    callbacks: ExportCallbacks,
) -> Vec<ExportRow> {
    let Some(snap) = snap else {
        return vec![];
    };
    let (doc, scene) = (&snap.document, &snap.scene);
    let sel = scene.board_readiness.iter().find(|r| r.board_id == bid);
    let pcb_ready = sel.map_or(doc.boards.len() <= 1 && scene.readiness.pcb, |r| r.pcb);
    let outline_ready = sel.map_or(scene.readiness.outline, |r| r.outline);
    let outline_msg = "Review the board outline and layout findings.";
    let wire_msg = "Review the layout and resolve controller wiring in PCB.";
    let mechanical = scope.and_then(|scope| mechanical_export_options_if_cached(snap, scope));
    let needs_pcb_holes = mechanical.is_some_and(|options| options.needs_pcb_holes());
    let holes_msg = "Review and save the proposed mounting-hole locations in PCB.";
    let keycaps_ready = scene.revision == doc.revision && doc.boards.iter().any(|b| b.id == bid);
    let mut rows = vec![
        ExportRow::new(
            (ExportGroup::Pcb, "kicad-board", "KiCad board"),
            "Placements, resolved wiring, and board edges for KiCad",
            "Export KiCad",
            pcb_ready && wiring_ready && !needs_pcb_holes,
            if needs_pcb_holes {
                "Needs mounting holes"
            } else if !wiring_ready {
                "Needs controller wiring"
            } else {
                "Needs board review"
            },
            if needs_pcb_holes {
                holes_msg
            } else if wiring_ready {
                outline_msg
            } else {
                wire_msg
            },
            Some(callbacks.kicad),
        )
        .with_blocker(if needs_pcb_holes {
            Some(ExportBlocker::PcbMountingHoles)
        } else if !wiring_ready {
            Some(ExportBlocker::PcbControllerWiring)
        } else {
            None
        }),
        ExportRow::new(
            (ExportGroup::Pcb, "draft-kicad-board", "Draft KiCad board"),
            "Incomplete wiring with a findings report",
            "Export draft",
            pcb_ready,
            "Needs board review",
            outline_msg,
            Some(callbacks.draft_kicad),
        ),
        ExportRow::new(
            (ExportGroup::Keycaps, "keycap-stls", "Keycap STLs"),
            "One fused mesh per keycap, with a millimetre manifest in a ZIP",
            "Export keycap STLs",
            keycaps_ready,
            "Needs board",
            "Select a board with a current design before exporting keycaps.",
            Some(callbacks.keycaps_stl),
        ),
        ExportRow::new(
            (ExportGroup::Firmware, "zmk-firmware", "ZMK firmware"),
            "ZMK v0.3.0 configuration and editable starter keymap",
            "Export firmware",
            firmware_ready,
            "Needs controller wiring",
            wire_msg,
            None,
        )
        .with_blocker((!firmware_ready).then_some(ExportBlocker::PcbControllerWiring)),
        ExportRow::new(
            (ExportGroup::Pcb, "kicad-footprints", "KiCad footprints"),
            "Component footprint library",
            "Export footprints",
            !doc.definitions.is_empty(),
            "Needs component definition",
            "Add a component definition before exporting footprints.",
            Some(callbacks.footprints),
        ),
        ExportRow::new(
            (
                ExportGroup::Outline,
                "svg-board-outline",
                "SVG board outline",
            ),
            "Resolved board contour",
            "Export SVG",
            outline_ready,
            "Needs outline review",
            outline_msg,
            Some(callbacks.svg),
        ),
        ExportRow::new(
            (
                ExportGroup::Outline,
                "dxf-board-outline",
                "DXF board outline",
            ),
            "Resolved board contour",
            "Export DXF",
            outline_ready,
            "Needs outline review",
            outline_msg,
            Some(callbacks.dxf),
        ),
    ];
    {
        use MechanicalExportReadiness::*;
        use MechanicalPackageBlocker::*;
        use MechanicalPackageScope::*;
        rows.extend(
            [
                (
                    Jlc3dpStl,
                    "jlc3dp-stl",
                    "3D Print STLs (JLC3DP)",
                    "Verified binary STLs and a DFM report",
                    "Export STLs",
                    callbacks.jlc3dp,
                ),
                (
                    JlcCncStep,
                    "jlccnc-step",
                    "CNC STEPs (JLCCNC)",
                    "STEP geometry and a DFM report",
                    "Export STEPs",
                    callbacks.jlccnc,
                ),
                (
                    Full,
                    "full-mechanical-package",
                    "Full Mechanical Package",
                    "STEP and STL parts, outlines, specifications and any FR-4 plate project",
                    "Export package",
                    callbacks.mechanical,
                ),
            ]
            .map(|(scope, id, label, detail, action, callback)| {
                let readiness = mechanical.map(|options| options.readiness(scope));
                let (status, blocker) = match readiness {
                    Some(Blocked(UnsavedPcbHoles)) => (
                        "Needs mounting holes",
                        Some(ExportBlocker::PcbMountingHoles),
                    ),
                    Some(Blocked(NoParts)) => ("No matching parts", None),
                    Some(Blocked(Assembly)) => {
                        ("Needs case review", Some(ExportBlocker::CaseAssembly))
                    }
                    Some(Blocked(Dfm)) => ("DFM blocked", Some(ExportBlocker::CaseDfm)),
                    Some(ReadyWithWarnings) => ("Available with warnings", None),
                    Some(Ready) => ("Available", None),
                    None => ("Waiting for Case", None),
                };
                let reason = match readiness {
                    Some(Blocked(UnsavedPcbHoles)) => Some(holes_msg),
                    Some(readiness) => readiness.reason(scope),
                    None => Some("Mechanical exports require a current Case design."),
                };
                ExportRow {
                    group: ExportGroup::Case,
                    id,
                    label,
                    detail,
                    action,
                    status,
                    reason,
                    ready: readiness.is_some_and(MechanicalExportReadiness::ready),
                    on_export: Some(callback),
                    blocker,
                }
            }),
        );
    }
    rows
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use boardstudio_core_mechanical_compilers::mechanical::default_layer_process;
    use boardstudio_model::model::{PlateMethod, Vec2};
    use boardstudio_web_runtime::test_support::{TestDoc, default_mech_config};

    #[test]
    fn mechanical_export_rows_track_process_presence_and_errors_without_case_preview() {
        let runtime = Runtime::new().unwrap();
        let document = TestDoc::new("direct-exports")
            .board("board", &["switch"])
            .part("switch", 20., 20.)
            .with(|document| {
                document.definitions[0].courtyard = vec![
                    Vec2 { x: -8., y: -8. },
                    Vec2 { x: 8., y: -8. },
                    Vec2 { x: 8., y: 8. },
                    Vec2 { x: -8., y: 8. },
                ];
            })
            .build();
        for (unsaved, bottom_cnc, bottom_error) in [
            (true, false, false),
            (false, false, false),
            (false, true, false),
            (false, true, true),
        ] {
            let mut document = document.clone();
            if !unsaved {
                let mut configuration = default_mech_config("board");
                configuration.closure_mounts = Some(Vec::new());
                if bottom_cnc {
                    if bottom_error {
                        configuration.bottom_thickness = 0.5;
                    }
                    let mut process = default_layer_process(
                        "bottom",
                        PlateMethod::Cnc,
                        configuration.bottom_thickness,
                    );
                    if bottom_error {
                        process.profile =
                            boardstudio_model::model::ManufacturingProcessProfile::from_material(
                                &process.method,
                                &process.material,
                            );
                    }
                    let processes = configuration.part_processes.as_mut().unwrap();
                    processes.retain(|entry| entry.part_id != "bottom");
                    processes.push(process);
                }
                document.mechanical = Some(configuration);
            }
            runtime.open_project(document).unwrap();
            let snapshot = runtime.model().accepted.unwrap();
            let scope = runtime.scope().unwrap();
            assert!(!snapshot.scene.readiness.pcb);
            assert!(runtime.cad_scene().is_none());

            fn export_host() -> Element {
                let exports = use_context::<ExportFixture>();
                let noop = use_callback(|()| {});
                let rows = export_rows(
                    Some(&exports.snapshot),
                    Some(&exports.scope),
                    "board",
                    false,
                    false,
                    ExportCallbacks {
                        kicad: noop,
                        draft_kicad: noop,
                        keycaps_stl: noop,
                        footprints: noop,
                        svg: noop,
                        dxf: noop,
                        mechanical: noop,
                        jlc3dp: noop,
                        jlccnc: noop,
                    },
                );
                let mechanical: Vec<_> = rows
                    .iter()
                    .rev()
                    .take(3)
                    .rev()
                    .map(|row| (row.label, row.ready))
                    .collect();
                assert_eq!(
                    mechanical,
                    [
                        ("3D Print STLs (JLC3DP)", !exports.unsaved),
                        (
                            "CNC STEPs (JLCCNC)",
                            exports.bottom_cnc && !exports.bottom_error
                        ),
                        (
                            "Full Mechanical Package",
                            !exports.unsaved && !exports.bottom_error
                        ),
                    ]
                );
                let cnc = rows
                    .iter()
                    .find(|row| row.label == "CNC STEPs (JLCCNC)")
                    .unwrap();
                if exports.unsaved {
                    assert_eq!(cnc.blocker, Some(ExportBlocker::PcbMountingHoles));
                    let pcb = rows.iter().find(|row| row.label == "KiCad board").unwrap();
                    assert_eq!(pcb.blocker, Some(ExportBlocker::PcbMountingHoles));
                    let draft = rows
                        .iter()
                        .find(|row| row.label == "Draft KiCad board")
                        .unwrap();
                    assert_eq!(draft.blocker, None);
                    let handoff = cnc
                        .blocker
                        .unwrap()
                        .return_row(exports.scope.clone(), cnc.id);
                    assert_eq!(handoff.target_workspace(), Workspace::Pcb);
                    assert_eq!(handoff.blocker_key, "pcb:mounting-holes");
                    assert_eq!(
                        handoff.return_after_apply(
                            Workspace::Pcb,
                            &exports.scope,
                            rows.iter().map(|row| row.id)
                        ),
                        Some("jlccnc-step")
                    );
                } else if exports.bottom_error {
                    assert_eq!(cnc.status, "DFM blocked");
                    assert_eq!(cnc.blocker, Some(ExportBlocker::CaseDfm));
                } else if !exports.bottom_cnc {
                    assert!(cnc.reason.unwrap().contains("No CNC parts"));
                }
                rsx! {
                    for row in rows { ExportRowView { row, zmk_firmware: None, on_fix: |_| {} } }
                }
            }

            #[derive(Clone)]
            struct ExportFixture {
                snapshot: AcceptedSnapshot,
                scope: Scope,
                unsaved: bool,
                bottom_cnc: bool,
                bottom_error: bool,
            }

            let mut dom = VirtualDom::new(export_host);
            dom.provide_root_context(ExportFixture {
                snapshot,
                scope,
                unsaved,
                bottom_cnc,
                bottom_error,
            });
            dom.rebuild_to_vec();
            assert!(runtime.cad_scene().is_none());
        }
    }
}
