//! Private presentation and navigation for the reference Export workspace.
use super::{
    PanelSettings, RuntimeReportBanner, pin_inspector_on_desktop,
    selection::SelectionAdapter,
    zmk_firmware_export::{ZmkFirmwareExportPanelInput, ZmkFirmwareExportRow},
};
use crate::runtime::{CadScene, Runtime};
use boardstudio_application::{AcceptedSnapshot, GenerationStatus, Scope, SelectionMode};
use boardstudio_core::model::OutlineExportFormat;
use boardstudio_web_ui_model::{AppStore, PtrRc, Workspace, store::SnapshotMeta};
use boardstudio_web_ui_shared::inspector_fields::ToggleField;
use boardstudio_web_ui_shared::ui::{
    badge::{Badge, BadgeVariant},
    button::{Button, ButtonSize, ButtonVariant},
    callout::{Callout, CalloutVariant},
    command::{Command, use_commands},
    item::{Item, ItemContent, ItemDescription},
};
use dioxus::prelude::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, closure::Closure};

#[derive(Clone, Copy)]
struct ExportCallbacks {
    kicad: Callback<()>,
    draft_kicad: Callback<()>,
    keycaps_stl: Callback<()>,
    footprints: Callback<()>,
    svg: Callback<()>,
    dxf: Callback<()>,
    step: Callback<()>,
    mechanical: Callback<()>,
}

type ExportGuard = Rc<RefCell<Option<(Option<Scope>, Option<SnapshotMeta>)>>>;

fn use_guarded_export_callback(
    store: AppStore,
    guard: ExportGuard,
    action: fn(&Rc<Runtime>),
) -> Callback<()> {
    use_callback(move |()| {
        let Some((sc, meta)) = guard.borrow().clone() else {
            return;
        };
        let Some(meta) = meta else {
            return;
        };
        let rt = store.runtime();
        if rt.scope() == sc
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
pub(super) fn ExportWorkspace(
    zmk_firmware: Option<ZmkFirmwareExportPanelInput>,
    workspace: Signal<Workspace>,
    return_workspace: Signal<Workspace>,
    mut inspect_open: Signal<bool>,
    inspector_settings: Signal<PanelSettings>,
) -> Element {
    let store = boardstudio_web_ui_model::use_app_store();
    let selection = use_context::<SelectionAdapter>();
    let snap = store.accepted_snapshot();
    let snap_meta = *store.snapshot_meta.read();
    let scope = store.scope.read().clone();
    let active_board_id = scope
        .as_ref()
        .map(|s| s.board_id.as_str())
        .unwrap_or_default();
    let rendered_guard = use_hook(|| Rc::new(RefCell::new(None::<(Option<Scope>, Option<SnapshotMeta>)>)));
    *rendered_guard.borrow_mut() = Some((scope.clone(), snap_meta));

    let callbacks = ExportCallbacks {
        kicad: use_callback(move |()| store.runtime().export_kicad_board(false)),
        draft_kicad: use_callback(move |()| store.runtime().export_kicad_board(true)),
        keycaps_stl: use_guarded_export_callback(
            store,
            rendered_guard.clone(),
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
        step: use_guarded_export_callback(store, rendered_guard.clone(), Runtime::export_step),
        mechanical: use_guarded_export_callback(
            store,
            rendered_guard,
            Runtime::export_mechanical,
        ),
    };

    let board_name = snap
        .as_ref()
        .and_then(|s| s.document.boards.iter().find(|b| b.id == active_board_id))
        .map_or_else(|| "this board".into(), |b| b.name.clone());
    let durability =
        boardstudio_web_ui_shared::project_menu::durability_label(&store.durability.read());
    let embed_used_models = store.status.read().embed_used_models;
    let gen_exact = matches!(
        &*store.generation.read(),
        GenerationStatus::Ready { exact: true, .. }
    );
    let cad_scene = store.previews.cad_scene.read().clone();
    let rows = export_rows(
        snap.as_ref(),
        scope.as_ref(),
        active_board_id,
        cad_scene.as_ref(),
        gen_exact,
        zmk_firmware.as_ref().is_some_and(|f| f.ready),
        zmk_firmware.as_ref().is_some_and(|f| f.wiring_ready),
        callbacks,
    );
    let (project_name, revision) = snap.as_ref().map_or_else(
        || (String::new(), 0),
        |s| (s.document.name.clone(), s.document.revision),
    );
    let has_accepted = snap.is_some();
    let back = return_workspace();
    let listener = use_hook(|| {
        let slot = Rc::new(RefCell::new(
            None::<(
                web_sys::Document,
                Closure<dyn FnMut(web_sys::KeyboardEvent)>,
            )>,
        ));
        if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
            let mut ws = workspace;
            let cb = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(
                move |e: web_sys::KeyboardEvent| {
                    if e.key() == "Escape" && ws() == Workspace::Export {
                        e.prevent_default();
                        ws.set(return_workspace());
                    }
                },
            );
            let _ = doc.add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
            *slot.borrow_mut() = Some((doc, cb));
        }
        slot
    });
    use_drop(move || {
        if let Some((d, cb)) = listener.borrow_mut().take() {
            let _ = d.remove_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
        }
    });
    rsx! {
        section { class: "grid w-full grid-cols-[minmax(0,1fr)_minmax(320px,34%)] content-start gap-x-8 gap-y-4 bg-card p-[clamp(24px,3vw,48px)] text-foreground max-[760px]:flex max-[760px]:flex-col", "aria-label": "Export package",
            header { class: "col-start-1",
                Button { variant: ButtonVariant::Ghost, size: ButtonSize::Sm, onclick: move |_| workspace.set(back), "Back to {back}" }
                h1 { class: "mt-2 mb-3 text-[32px]", "Export package" }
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
                    Button { variant: ButtonVariant::Secondary, class: "min-h-12 w-full", button_type: "button", disabled: !has_accepted,
                        onclick: move |_| store.runtime().export_project_copy(), "Download .boardstudio project" }
                }
            }
            h2 { class: "col-start-1 mt-2 border-b border-border pb-2.5 text-lg", "Design files" }
            div { class: "col-start-1 grid gap-0",
                for row in rows { ExportRowView { row, zmk_firmware: zmk_firmware.clone() } }
            }
            div { class: "col-start-1 flex flex-wrap gap-2.5",
                Button { variant: ButtonVariant::Secondary, onclick: move |_| {
                    let (mut sc, mut an) = (selection.selected_context, selection.anchor_scope);
                    sc.set(None); an.set(None);
                    let rt = store.runtime();
                    let has_sel = rt.with_model(|m| {
                        !m.selected_part_ids.is_empty() || m.selection_anchor_id.is_some()
                    });
                    if has_sel {
                        let _ = rt.select_parts(vec![], vec![], SelectionMode::Replace);
                    }
                    pin_inspector_on_desktop(inspector_settings); inspect_open.set(true); workspace.set(Workspace::Pcb);
                }, "Review wiring" }
                Button { variant: ButtonVariant::Secondary, onclick: move |_| { pin_inspector_on_desktop(inspector_settings); inspect_open.set(true); workspace.set(Workspace::Case); }, "Review case" }
            }
            RuntimeReportBanner {}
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
}

#[component]
fn ExportRowView(row: ExportRow, zmk_firmware: Option<ZmkFirmwareExportPanelInput>) -> Element {
    let fw_owned = row.label == "ZMK firmware" && zmk_firmware.is_some();
    let on_export_slot = use_hook(|| Rc::new(Cell::new(row.on_export)));
    on_export_slot.set(row.on_export);
    let on_select = use_callback(move |()| {
        if let Some(cb) = on_export_slot.get() {
            cb.call(());
        }
    });
    use_commands(if fw_owned {
        vec![]
    } else {
        vec![Command {
            group: "Current Workspace",
            label: format!("Export {}", row.label),
            reason: (!row.ready).then(|| row.reason.unwrap_or(row.status).to_owned()),
            hint: None,
            on_select,
        }]
    });
    if let (true, Some(fw)) = (row.label == "ZMK firmware", zmk_firmware) {
        return rsx! { ZmkFirmwareExportRow { ready: fw.ready, on_export: fw.on_export } };
    }
    rsx! {
        div { "data-export-kind": "{row.label}",
            Item { class: "grid grid-cols-[minmax(0,1fr)_auto] gap-3 bg-card p-4 max-[760px]:grid-cols-1",
                ItemContent { class: "flex min-w-0 flex-wrap items-start gap-x-3 gap-y-1",
                    strong { "{row.label}" }
                    Badge { variant: if row.ready { BadgeVariant::Success } else { BadgeVariant::Warning }, "{row.status}" }
                    ItemDescription { "{row.detail}" }
                    if let Some(reason) = row.reason { Callout { variant: CalloutVariant::Warning, "{reason}" } }
                }
                Button { variant: ButtonVariant::Secondary, class: "min-h-9 min-w-[104px]", button_type: "button",
                    aria_label: format!("Export {}", row.label), disabled: !row.ready,
                    onclick: move |_| if let Some(cb) = row.on_export { cb.call(()); }, "{row.action}" }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn export_rows(
    snap: Option<&AcceptedSnapshot>,
    scope: Option<&Scope>,
    bid: &str,
    cad_scene: Option<&PtrRc<CadScene>>,
    gen_exact: bool,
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
    let pcb_blk = (!pcb_ready).then_some("Review the board outline and layout findings.");
    let out_blk = (!outline_ready).then_some("Review the board outline and layout findings.");
    let wire_blk =
        (!wiring_ready).then_some("Review the layout and resolve controller wiring in PCB.");
    let case_ready = boardstudio_core::authored_case_geometry_ready(doc, scene, bid);
    let gen_case = scope
        .and_then(|s| boardstudio_web_host::cad_jobs::captured_case_document(snap, s).ok())
        .and_then(|d| d.mechanical)
        .is_some_and(|c| c.board_id == bid);
    let token = snap.token;
    let keycaps_ready = scene.revision == doc.revision && doc.boards.iter().any(|b| b.id == bid);
    let mut rows = vec![
        ExportRow {
            label: "KiCad board",
            detail: "Placements, resolved wiring, and board edges for KiCad",
            status: if !wiring_ready {
                "Needs controller wiring"
            } else if !pcb_ready {
                "Needs board review"
            } else {
                "Available"
            },
            action: "Export KiCad",
            ready: pcb_ready && wiring_ready,
            reason: if pcb_ready && wiring_ready {
                None
            } else if wiring_ready {
                pcb_blk
            } else {
                wire_blk
            },
            on_export: Some(callbacks.kicad),
        },
        ExportRow {
            label: "Draft KiCad board",
            detail: "Incomplete wiring with a findings report",
            status: if pcb_ready {
                "Available"
            } else {
                "Needs board review"
            },
            action: "Export draft",
            ready: pcb_ready,
            reason: pcb_blk,
            on_export: Some(callbacks.draft_kicad),
        },
        ExportRow {
            label: "Keycap STLs",
            detail: "One fused mesh per keycap, with a millimetre manifest in a ZIP",
            status: if keycaps_ready {
                "Available"
            } else {
                "Needs board"
            },
            action: "Export keycap STLs",
            ready: keycaps_ready,
            reason: (!keycaps_ready)
                .then_some("Select a board with a current design before exporting keycaps."),
            on_export: Some(callbacks.keycaps_stl),
        },
        ExportRow {
            label: "ZMK firmware",
            detail: "ZMK v0.3.0 configuration and editable starter keymap",
            status: if firmware_ready {
                "Available"
            } else {
                "Needs controller wiring"
            },
            action: "Export firmware",
            ready: firmware_ready,
            reason: wire_blk,
            on_export: None,
        },
        ExportRow {
            label: "KiCad footprints",
            detail: "Component footprint library",
            status: if !doc.definitions.is_empty() {
                "Available"
            } else {
                "Needs component definition"
            },
            action: "Export footprints",
            ready: !doc.definitions.is_empty(),
            reason: doc
                .definitions
                .is_empty()
                .then_some("Add a component definition before exporting footprints."),
            on_export: Some(callbacks.footprints),
        },
        ExportRow {
            label: "SVG board outline",
            detail: "Resolved board contour",
            status: if outline_ready {
                "Available"
            } else {
                "Needs outline review"
            },
            action: "Export SVG",
            ready: outline_ready,
            reason: out_blk,
            on_export: Some(callbacks.svg),
        },
        ExportRow {
            label: "DXF board outline",
            detail: "Resolved board contour",
            status: if outline_ready {
                "Available"
            } else {
                "Needs outline review"
            },
            action: "Export DXF",
            ready: outline_ready,
            reason: out_blk,
            on_export: Some(callbacks.dxf),
        },
        ExportRow {
            label: if gen_case {
                "Authored Case STEP"
            } else {
                "Case STEP"
            },
            detail: "Saved authored case bodies",
            status: if case_ready {
                "Available"
            } else {
                "Needs case geometry"
            },
            action: "Export STEP",
            ready: case_ready,
            reason: (!case_ready).then_some("Add and generate case geometry in Case."),
            on_export: Some(callbacks.step),
        },
    ];
    if gen_case {
        let ready = outline_ready
            && cad_scene.is_some_and(|c| {
                Some(&c.scope) == scope
                    && c.token == token
                    && c.exact
                    && gen_exact
                    && c.mechanical.as_ref().is_some_and(|a| {
                        a.revision == doc.revision
                            && !a.generation_blocked
                            && !a
                                .diagnostics
                                .iter()
                                .any(|f| f.severity == boardstudio_core::model::Severity::Error)
                    })
            });
        rows.push(ExportRow {
            label: "Generated mechanical package",
            detail: "STEP/STL parts, outlines, specifications and FR4 plate project",
            status: if ready {
                "Available"
            } else {
                "Preview needs update"
            },
            action: "Export package",
            ready,
            reason: (!ready).then_some("Update the current mechanical preview before export."),
            on_export: Some(callbacks.mechanical),
        });
    }
    rows
}
