//! Export vertical-slice workspace root and direct `WorkspaceChrome` composition.
use crate::runtime::{
    MechanicalPackageBlocker, MechanicalPackageScope, Runtime, SAVE_PCB_HOLES_MESSAGE,
};
use crate::zmk_firmware_export::{
    ZmkFirmwareExportPanelInput, ZmkFirmwareExportRow, use_export_panel_input,
};
use boardstudio_application::{AcceptedSnapshot, Scope, SelectionMode};
use boardstudio_model::model::OutlineExportFormat;
use boardstudio_web_ui_model::mechanical_export::{
    MechanicalExportReadiness, mechanical_export_options, mechanical_export_options_if_cached,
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
    // Read mechanical options only from the already-cached resolution so
    // switching to Export never blocks first paint on a synchronous resolve;
    // a post-paint `request_frame` warms the cache and re-renders below.
    let mut mechanical_tick = use_signal(|| 0u64);
    let _ = mechanical_tick();
    {
        let mechanical_snap = snap.clone();
        // Key on snapshot identity + scope only: keying on the whole accepted
        // snapshot would deep-compare the document and scene on every render.
        use_effect(use_reactive((&snap_meta, &scope), move |(_meta, scope)| {
            let snap = mechanical_snap.clone();
            dom::request_frame(move || {
                // Export may have unmounted before this frame fires. A dropped
                // tick signal means no listener remains, so skip the uncached
                // resolve instead of panicking on a dead signal write.
                let Ok(current) = mechanical_tick.try_peek().map(|tick| *tick) else {
                    return;
                };
                if let (Some(snap), Some(scope)) = (snap.as_ref(), scope.as_ref())
                    && mechanical_export_options_if_cached(snap, scope).is_none()
                {
                    let _ = mechanical_export_options(snap, scope);
                }
                let next = current.wrapping_add(1);
                let _ = mechanical_tick.try_write().map(|mut tick| *tick = next);
            });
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
    let open_case = use_callback(move |()| {
        select_panel(panels, Some(PanelSide::Inspector));
        workspace.set(Workspace::Case);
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
                h1 { class: "display-font mt-2 mb-3 text-[30px] font-normal leading-tight max-[520px]:text-[23px]", "Export package" }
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
            h2 { class: "col-start-1 mt-2 border-b border-border pb-2.5 text-lg", "Design files" }
            div { class: "col-start-1 grid gap-0",
                for row in rows {
                    ExportRowView { row, zmk_firmware: Some(zmk_firmware.clone()), open_case }
                }
            }
            div { class: "col-start-1 flex flex-wrap gap-2.5",
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| {
                        let (mut sc, mut an) = (selection.selected_context, selection.anchor_scope);
                        sc.set(None);
                        an.set(None);
                        let rt = store.runtime();
                        let has_sel = rt.with_model(|m| {
                            !m.selected_part_ids.is_empty() || m.selection_anchor_id.is_some()
                        });
                        if has_sel {
                            let _ = rt.select_parts(vec![], vec![], SelectionMode::Replace);
                        }
                        select_panel(panels, Some(PanelSide::Inspector));
                        workspace.set(Workspace::Pcb);
                    },
                    "Review wiring"
                }
                Button {
                    variant: ButtonVariant::Secondary,
                    onclick: move |_| open_case.call(()),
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

#[derive(Clone, PartialEq)]
struct ExportRow {
    label: &'static str,
    detail: &'static str,
    status: &'static str,
    action: &'static str,
    ready: bool,
    reason: Option<&'static str>,
    on_export: Option<EventHandler<()>>,
    needs_pcb_holes: bool,
}

#[component]
fn ExportRowView(
    row: ExportRow,
    zmk_firmware: Option<ZmkFirmwareExportPanelInput>,
    open_case: Callback<()>,
) -> Element {
    if let (true, Some(fw)) = (row.label == "ZMK firmware", zmk_firmware) {
        return rsx! { ZmkFirmwareExportRow { ready: fw.ready, on_export: fw.on_export } };
    }
    rsx! {
        div { "data-export-kind": "{row.label}",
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
                    if row.needs_pcb_holes {
                        Button { variant: ButtonVariant::Secondary, onclick: move |_| open_case.call(()),
                            "Save mounting holes to PCB"
                        }
                    }
                }
            }
        }
    }
}

impl ExportRow {
    fn new(
        label: &'static str,
        detail: &'static str,
        action: &'static str,
        ready: bool,
        blocked_status: &'static str,
        blocked_reason: &'static str,
        on_export: Option<EventHandler<()>>,
    ) -> Self {
        Self {
            label,
            detail,
            status: if ready { "Available" } else { blocked_status },
            action,
            ready,
            reason: (!ready).then_some(blocked_reason),
            on_export,
            needs_pcb_holes: false,
        }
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
    let keycaps_ready = scene.revision == doc.revision && doc.boards.iter().any(|b| b.id == bid);
    let mut rows = vec![
        ExportRow::new(
            "KiCad board",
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
                SAVE_PCB_HOLES_MESSAGE
            } else if wiring_ready {
                outline_msg
            } else {
                wire_msg
            },
            Some(callbacks.kicad),
        ),
        ExportRow::new(
            "Draft KiCad board",
            "Incomplete wiring with a findings report",
            "Export draft",
            pcb_ready,
            "Needs board review",
            outline_msg,
            Some(callbacks.draft_kicad),
        ),
        ExportRow::new(
            "Keycap STLs",
            "One fused mesh per keycap, with a millimetre manifest in a ZIP",
            "Export keycap STLs",
            keycaps_ready,
            "Needs board",
            "Select a board with a current design before exporting keycaps.",
            Some(callbacks.keycaps_stl),
        ),
        ExportRow::new(
            "ZMK firmware",
            "ZMK v0.3.0 configuration and editable starter keymap",
            "Export firmware",
            firmware_ready,
            "Needs controller wiring",
            wire_msg,
            None,
        ),
        ExportRow::new(
            "KiCad footprints",
            "Component footprint library",
            "Export footprints",
            !doc.definitions.is_empty(),
            "Needs component definition",
            "Add a component definition before exporting footprints.",
            Some(callbacks.footprints),
        ),
        ExportRow::new(
            "SVG board outline",
            "Resolved board contour",
            "Export SVG",
            outline_ready,
            "Needs outline review",
            outline_msg,
            Some(callbacks.svg),
        ),
        ExportRow::new(
            "DXF board outline",
            "Resolved board contour",
            "Export DXF",
            outline_ready,
            "Needs outline review",
            outline_msg,
            Some(callbacks.dxf),
        ),
    ];
    rows[0].needs_pcb_holes = needs_pcb_holes;
    if let Some(options) = mechanical {
        use MechanicalExportReadiness::*;
        use MechanicalPackageBlocker::*;
        use MechanicalPackageScope::*;
        rows.extend(
            [
                (
                    Jlc3dpStl,
                    "3D Print STLs (JLC3DP)",
                    "Verified binary STLs and a DFM report",
                    "Export STLs",
                    callbacks.jlc3dp,
                ),
                (
                    JlcCncStep,
                    "CNC STEPs (JLCCNC)",
                    "STEP geometry and a DFM report",
                    "Export STEPs",
                    callbacks.jlccnc,
                ),
                (
                    Full,
                    "Full Mechanical Package",
                    "STEP and STL parts, outlines, specifications and any FR-4 plate project",
                    "Export package",
                    callbacks.mechanical,
                ),
            ]
            .map(|(scope, label, detail, action, callback)| {
                let readiness = options.readiness(scope);
                let status = match readiness {
                    Blocked(UnsavedPcbHoles) => "Needs mounting holes",
                    Blocked(NoParts) => "No matching parts",
                    Blocked(Assembly) => "Needs case review",
                    Blocked(Dfm) => "DFM blocked",
                    ReadyWithWarnings => "Available with warnings",
                    Ready => "Available",
                };
                ExportRow {
                    label,
                    detail,
                    action,
                    status,
                    reason: readiness.reason(scope),
                    ready: readiness.ready(),
                    on_export: Some(callback),
                    needs_pcb_holes,
                }
            }),
        );
    }
    rows
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use boardstudio_core_mechanical::mechanical::default_layer_process;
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
                    assert!(cnc.needs_pcb_holes);
                    let pcb = rows.iter().find(|row| row.label == "KiCad board").unwrap();
                    assert!(pcb.needs_pcb_holes);
                    let draft = rows
                        .iter()
                        .find(|row| row.label == "Draft KiCad board")
                        .unwrap();
                    assert!(!draft.needs_pcb_holes);
                } else if exports.bottom_error {
                    assert_eq!(cnc.status, "DFM blocked");
                } else if !exports.bottom_cnc {
                    assert!(cnc.reason.unwrap().contains("No CNC parts"));
                }
                rsx! {
                    for row in rows { ExportRowView { row, zmk_firmware: None, open_case: noop } }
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
