use super::*;

pub(super) fn drawing_controls(view: &BoardInspectorView) -> Element {
    let session = &view.outline.session;
    let versions = &view.outline.versions;
    let draft_serial = view.draft_serial;
    let mut perimeter_open = session.ui.editing_points;
    let enabled = session.enabled;
    let mut drawing_operation = session.ui.drawing_operation;
    let mut canvas_ui = session.ui.canvas_ui;
    let mut draft_serial = draft_serial;
    rsx! {
        if let Some(tool) = drawing_operation() {
            div { role: "status",  Callout {  variant: CalloutVariant::Info,
                "Click the canvas to add points. Enter finishes; Escape cancels."
             } }
            p { "{canvas_ui.read().drawing_points.len()} points" }
            div { class: "mt-3 flex flex-wrap gap-2 [&_button]:min-h-9",
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: canvas_ui.read().drawing_points.is_empty(),
    onclick: move |_| { canvas_ui.write().drawing_points.pop(); },

                    "Undo point"

                 }
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    onclick: move |_| { drawing_operation.set(None); canvas_ui.write().drawing_points.clear(); },
                    "Cancel drawing"
                 }
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled
                        || canvas_ui.read().drawing_points.len()
                            < if tool == OutlineDrawTool::Connect { 2 } else { 3 }
                        || matches!(tool, OutlineDrawTool::Polygon(_))
                            && polygon_signed_area(&canvas_ui.read().drawing_points).abs() < 1e-6,
    onclick: {
                let session = session.clone();
                let board_id = session.board_id.clone();
                let revision = session.revision;
                move |_| {
                    let minimum_points = if tool == OutlineDrawTool::Connect { 2 } else { 3 };
                    let points = canvas_ui.read().drawing_points.clone();
                    if points.len() < minimum_points { return; }
                    match tool {
                        OutlineDrawTool::Polygon(operation) => {
                            if polygon_signed_area(&points).abs() < 1e-6 { return; }
                            let serial = draft_serial() + 1;
                            draft_serial.set(serial);
                            let feature = OutlineFeature::Polygon {
                                id: format!("outline-manual-{board_id}-{}-{serial}", revision),
                                points,
                                anchor_part_id: None,
                                operation,
                            };
                            session.dispatch(OutlineActionKind::AddFeature {
                                context: session.selection_context.clone(),
                                feature,
                            });
                        }
                        OutlineDrawTool::Connect => {
                            session.dispatch(OutlineActionKind::AddConnection { points });
                        }
                    }
                    drawing_operation.set(None);
                    canvas_ui.write().drawing_points.clear();
                }
            },

                    "Finish drawing"

                 }
            }
        } else {
            div { class: "mt-3 flex flex-wrap gap-2 [&_button]:min-h-9",
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled,
    onclick: move |_| { perimeter_open.set(false); canvas_ui.write().drawing_points.clear(); drawing_operation.set(Some(OutlineDrawTool::Polygon(Operation::Add))); },

                    "Draw addition"

                 }
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled,
    onclick: move |_| { perimeter_open.set(false); canvas_ui.write().drawing_points.clear(); drawing_operation.set(Some(OutlineDrawTool::Polygon(Operation::Subtract))); },

                    "Draw cutout"

                 }
                Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled || versions.active_version_id.is_some()
                        || !versions.has_generated,
    onclick: move |_| { perimeter_open.set(false); canvas_ui.write().drawing_points.clear(); drawing_operation.set(Some(OutlineDrawTool::Connect)); },

                    "Connect points"

                 }
            }
        }
    }
}
