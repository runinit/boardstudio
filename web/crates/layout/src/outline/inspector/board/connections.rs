use super::*;
use boardstudio_web_ui_shared::inspector_fields::SelectField;

fn set_connection_feature(
    session: &OutlineSession,
    version_id: Option<String>,
    before: OutlineFeature,
    after: OutlineFeature,
) {
    session.dispatch(OutlineActionKind::SetFeature {
        version_id,
        before,
        after,
    });
}

pub(super) fn connection_controls(view: &BoardInspectorView) -> Element {
    let session = &view.outline.session;
    let geometry = &view.outline.geometry;
    let point_attachment = view.point_attachment;
    let active_version = view.outline.versions.active_version_id.clone();
    let enabled = session.enabled;
    let mut canvas_ui = session.ui.canvas_ui;
    let selected_conn = canvas_ui.read().selected_connection_id.clone();
    let selected_pt = canvas_ui.read().selected_point;
    rsx! {
        if !geometry.connections.is_empty() {
            SubSection { title: "Connections".to_owned(),
                div {
                    class: "grid gap-1.5",
                    role: "group",
                    aria_label: "Outline connections",
                    for (index, connection) in geometry.connections.iter().enumerate() {
                    {
                        let selected = selected_conn.as_deref() == Some(connection.id.as_str());
                        rsx! {
                            div {
                                class: "flex items-center gap-1.5 min-w-0",
                                key: "outline-connection-{connection.id}",
                                button {
                                    r#type: "button",
                                    class: if selected {
                                        "objects-tree-item is-selected flex-1 min-w-0"
                                    } else {
                                        "objects-tree-item flex-1 min-w-0"
                                    },
                                    "aria-current": selected.then_some("true"),
                                    aria_pressed: selected,
                                    onclick: {
                                        let id = connection.id.clone();
                                        move |_| canvas_ui.write().selected_connection_id = Some(id.clone())
                                    },
                                    span { class: "objects-tree-label",
                                        "Connection {index + 1} · {connection.points.len()} points · {connection.width:.2} mm"
                                    }
                                }
                        if let Some(before) = geometry.connection_feature.as_ref() {
                            Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled,
    aria_label: "Remove connection {index + 1}",
    onclick: {
                            let session = session.clone();
                            let before = before.clone();
                            let version_id = active_version.clone();
                            let connection_id = connection.id.clone();
                            move |_| {
                                let mut after = before.clone();
                                if let OutlineFeature::PartEnvelope { connections, .. } = &mut after {
                                    connections.retain(|item| item.id != connection_id);
                                }
                                set_connection_feature(&session, version_id.clone(), before.clone(), after);
                                canvas_ui.write().selected_connection_id = None;
                            }
                        },

                                "Remove"

                             }
                        }
                    }
                        }
                    }
                }
                }
            }
        }
        if let (Some(connection_id), Some(before)) = (
            selected_conn.as_ref(),
            geometry.connection_feature.as_ref(),
        )
        {
            if let OutlineFeature::PartEnvelope { connections, .. } = before {
                if let Some(connection) = connections
                    .iter()
                    .find(|connection| &connection.id == connection_id)
                {
                    OutlineDimension {
                        label: "Connection width",
                        value: connection.width,
                        minimum: 0.001,
                        editable: enabled,
                        on_commit: {
                            let session = session.clone();
                            let before = before.clone();
                            let version_id = active_version.clone();
                            let connection_id = connection_id.clone();
                            move |value| {
                                let mut after = before.clone();
                                if let OutlineFeature::PartEnvelope { connections, .. } = &mut after
                                    && let Some(connection) = connections
                                        .iter_mut()
                                        .find(|connection| connection.id == connection_id)
                                {
                                    connection.width = value;
                                }
                                set_connection_feature(&session, version_id.clone(), before.clone(), after);
                            }
                        },
                    }
                    if !connection.points.is_empty() {
                        {
                            let index = selected_pt.min(connection.points.len() - 1);
                            let point = &connection.points[index];
                            let world = connection_point_world(point, &geometry.outline_parts);
                            rsx! {
                                SubSection { title: format!("Connection point {} of {}", index + 1, connection.points.len()),
                                {
                                    let session = session.clone();
                                    let before = before.clone();
                                    let version_id = active_version.clone();
                                    let connection_id = connection.id.clone();
                                    let parts = geometry.outline_parts.clone();
                                    vec2_fields(format!("Point {}", index + 1), world, enabled, move |world| {
                                        let next = move_connection_point(&before, &connection_id, index, world, &parts);
                                        set_connection_feature(&session, version_id.clone(), before.clone(), next);
                                    })
                                }
                                SelectField {
                                    label: "Point attachment".to_owned(),
                                    value: point_attachment().unwrap_or_default(),
                                    options: {
                                        let mut attachment = vec![(
                                            "".to_owned(),
                                            "Fixed on board".to_owned(),
                                        )];
                                        if let Some(id) = point.part_id.as_ref().filter(|id| {
                                            !geometry
                                                .outline_parts
                                                .iter()
                                                .any(|part| &part.id == *id)
                                        }) {
                                            attachment.push((
                                                id.to_string(),
                                                "Missing component".to_owned(),
                                            ));
                                        }
                                        attachment.extend(
                                            geometry.outline_parts.iter().map(|part| {
                                                (part.id.clone(), part.reference.clone())
                                            }),
                                        );
                                        attachment
                                    },
                                    aria_label: format!("Point {} attachment", index + 1),
                                    disabled: !enabled,
                                        on_commit: {
                                            let session = session.clone();
                                            let before = before.clone();
                                            let version_id = active_version.clone();
                                            let connection_id = connection.id.clone();
                                            let parts = geometry.outline_parts.clone();
                                            move |value: String| {
                                                let next = attach_connection_point(
                                                    &before,
                                                    &connection_id,
                                                    index,
                                                    (!value.is_empty()).then_some(value.as_str()),
                                                    &parts,
                                                );
                                                set_connection_feature(&session, version_id.clone(), before.clone(), next);
                                            }
                                        },
                                }
                                div { class: "my-3 flex flex-wrap gap-2",
                                    Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled || index + 1 == connection.points.len(),
    aria_label: "Insert after connection point {index + 1}",
    onclick: {
                                    let session = session.clone();
                                    let before = before.clone();
                                    let version_id = active_version.clone();
                                    let connection_id = connection.id.clone();
                                    let parts = geometry.outline_parts.clone();
                                    move |_| {
                                        let mut after = before.clone();
                                        if let OutlineFeature::PartEnvelope { connections, .. } = &mut after
                                            && let Some(connection) = connections.iter_mut().find(|connection| connection.id == connection_id)
                                            && index + 1 < connection.points.len()
                                        {
                                            let a = connection_point_world(&connection.points[index], &parts);
                                            let b = connection_point_world(&connection.points[index + 1], &parts);
                                            connection.points.insert(index + 1, OutlineControlPoint {
                                                at: Vec2 { x: (a.x + b.x) * 0.5, y: (a.y + b.y) * 0.5 },
                                                part_id: None,
                                            });
                                            canvas_ui.write().selected_point = index + 1;
                                            set_connection_feature(&session, version_id.clone(), before.clone(), after);
                                        }
                                    }
                                },

                                        "Insert after"

                                     }
                                    Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled || connection.points.len() <= 2,
    aria_label: "Remove connection point {index + 1}",
    onclick: {
                                    let session = session.clone();
                                    let before = before.clone();
                                    let version_id = active_version.clone();
                                    let connection_id = connection.id.clone();
                                    move |_| {
                                        let mut after = before.clone();
                                        if let OutlineFeature::PartEnvelope { connections, .. } = &mut after
                                            && let Some(connection) = connections.iter_mut().find(|connection| connection.id == connection_id)
                                            && connection.points.len() > 2 && index < connection.points.len()
                                        {
                                            connection.points.remove(index);
                                            canvas_ui.write().selected_point = index.saturating_sub(1);
                                            set_connection_feature(&session, version_id.clone(), before.clone(), after);
                                        }
                                    }
                                },

                                        "Remove point"

                                     }
                                }
                                div {
                                    class: "max-h-[220px] overflow-auto rounded-md border border-border",
                                    role: "group",
                                    aria_label: "Connection points",
                                    for (index, control) in connection.points.iter().enumerate() {
                                        {
                                            let point = connection_point_world(control, &geometry.outline_parts);
                                            let selected = index == selected_pt;
                                            rsx! {
                                                button {
                                                    key: "connection-point-{index}",
                                                    r#type: "button",
                                                    class: if selected {
                                                        "od-net-row is-selected grid! w-full! grid-cols-[54px_minmax(0,1fr)_minmax(0,1fr)] gap-2 rounded-none! px-2 py-1.5 text-left text-xs! font-normal! tabular-nums max-[760px]:min-h-control-touch"
                                                    } else {
                                                        "od-net-row grid! w-full! grid-cols-[54px_minmax(0,1fr)_minmax(0,1fr)] gap-2 rounded-none! px-2 py-1.5 text-left text-xs! font-normal! tabular-nums max-[760px]:min-h-control-touch"
                                                    },
                                                    aria_label: "Select connection point {index + 1}",
                                                    "aria-current": selected.then_some("true"),
                                                    aria_pressed: selected,
                                                    onclick: move |_| canvas_ui.write().selected_point = index,
                                                    span { "{index + 1}" }
                                                    span { "{point.x:.3}" }
                                                    span { "{point.y:.3}" }
                                                }
                                            }
                                        }
                                    }
                                }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
