use super::*;
use crate::outline::{OutlineGeometryData, OutlineVersionsView};

pub(super) fn manual_features(
    session: &OutlineSession,
    versions: &OutlineVersionsView,
    geometry: &OutlineGeometryData,
) -> Element {
    let active_version = versions.active_version_id.clone();
    let enabled = session.enabled;
    let mut perimeter_open = session.ui.editing_points;
    let mut canvas_ui = session.ui.canvas_ui;
    rsx! {
        if !geometry.geometry_features.is_empty() {
            SubSection { title: "Saved geometry".to_owned(),
                div {
                    class: "grid gap-1.5",
                    role: "group",
                    aria_label: "Saved outline geometry",
                    for (index, feature) in geometry.geometry_features.iter().enumerate() {
                    {
                        let feature_id = feature.id().to_owned();
                        let selected = canvas_ui.read().selected_feature_id.as_deref() == Some(feature_id.as_str());
                        let feature_name = match feature {
                            OutlineFeature::Polygon { operation, .. } => {
                                match operation {
                                    Operation::Add => "Addition",
                                    Operation::Subtract => "Cutout",
                                }
                            }
                            OutlineFeature::Rect { operation, .. } => {
                                match operation {
                                    Operation::Add => "Rectangle addition",
                                    Operation::Subtract => "Rectangle cutout",
                                }
                            }
                            OutlineFeature::PartEnvelope { .. } => "Generated perimeter",
                        };
                        rsx! {
                            div { class: "flex items-center gap-1.5 min-w-0", key: "outline-feature-{feature_id}",
                                button {
                                    r#type: "button",
                                    class: if selected {
                                        "objects-tree-item is-selected flex-1 min-w-0"
                                    } else {
                                        "objects-tree-item flex-1 min-w-0"
                                    },
                                    "aria-current": selected.then_some("true"),
                                    aria_pressed: selected,
                                    disabled: !enabled,
                                    onclick: {
                                        let feature_id = feature_id.clone();
                                        move |_| canvas_ui.write().selected_feature_id = Some(feature_id.clone())
                                    },
                                    span { class: "objects-tree-label", "{feature_name} {index + 1}" }
                                }
                                if matches!(feature, OutlineFeature::Polygon { .. }) {
                                    Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled,
    onclick: {
                                    let feature_id = feature_id.clone();
                                    move |_| {
                                        let mut canvas = canvas_ui.write();
                                        canvas.selected_feature_id = Some(feature_id.clone());
                                        canvas.selected_point = 0;
                                        perimeter_open.set(true);
                                    }
                                },

                                        "Edit points"

                                     }
                                }
                                if let Some(version_id) = active_version.as_ref().filter(|_| index > 0) {
                                    Button { variant: ButtonVariant::Secondary,
    button_type: "button",
    disabled: !enabled,
    aria_label: "Remove {feature_name} {index + 1}",
    onclick: {
                                    let session = session.clone();
                                    let version_id = version_id.clone();
                                    let feature_id = feature_id.clone();
                                    move |_| session.dispatch(OutlineActionKind::RemoveFeature {
                                        version_id: version_id.clone(),
                                        feature_id: feature_id.clone(),
                                    })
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
        if let Some(feature) = geometry
            .geometry_features
            .iter()
            .find(|feature| Some(feature.id()) == canvas_ui.read().selected_feature_id.as_deref())
        {
            if let OutlineFeature::Rect { center, size, anchor_part_id, .. } = feature {
                ItemCard { title: "Selected rectangle".to_owned(),
                    {
                        let anchor = anchor_part_id
                            .as_deref()
                            .and_then(|id| geometry.outline_parts.iter().find(|part| part.id == id))
                            .map(|part| PerimeterAnchor {
                                at: part.pose.at,
                                rotation: part.pose.rotation,
                                back: part.side == Side::Back,
                            });
                        let world_center = anchor.map_or(*center, |anchor| anchor.world(*center));
                        let session = session.clone();
                        let before = feature.clone();
                        let version_id = active_version.clone();
                        vec2_fields("Rectangle center".to_owned(), world_center, enabled, move |world| {
                            let mut after = before.clone();
                            if let OutlineFeature::Rect { center, .. } = &mut after {
                                *center = anchor.map_or(world, |anchor| anchor.local(world));
                            }
                            session.dispatch(OutlineActionKind::SetFeature {
                                version_id: version_id.clone(),
                                before: before.clone(),
                                after,
                            });
                        })
                    }
                    div { class: "od-field-row",
                        OutlineDimension {
                            label: "Rectangle width",
                            value: size.x,
                            minimum: 0.001,
                            editable: enabled,
                            on_commit: commit_feature_edit(
                                session.clone(),
                                feature.clone(),
                                active_version.clone(),
                                |after, value| {
                                    if let OutlineFeature::Rect { size, .. } = after {
                                        size.x = value;
                                    }
                                },
                            ),
                        }
                        OutlineDimension {
                            label: "Rectangle height",
                            value: size.y,
                            minimum: 0.001,
                            editable: enabled,
                            on_commit: commit_feature_edit(
                                session.clone(),
                                feature.clone(),
                                active_version.clone(),
                                |after, value| {
                                    if let OutlineFeature::Rect { size, .. } = after {
                                        size.y = value;
                                    }
                                },
                            ),
                        }
                        if let OutlineFeature::Rect { radius, .. } = feature {
                            OutlineDimension {
                                label: "Rectangle corner radius",
                                value: *radius,
                                minimum: 0.0,
                                editable: enabled,
                                on_commit: commit_feature_edit(
                                    session.clone(),
                                    feature.clone(),
                                    active_version.clone(),
                                    |after, value| {
                                        if let OutlineFeature::Rect { radius, .. } = after {
                                            *radius = value;
                                        }
                                    },
                                ),
                            }
                        }
                    }
                }
            }
        }
    }
}
