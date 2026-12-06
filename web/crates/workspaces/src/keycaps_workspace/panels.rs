use crate::keycaps_fit::{KeycapsFitActions, KeycapsFitInspector};
use crate::keycaps_scene::KeycapsView;
use crate::keycaps_settings::{
    ColorwayPaletteController, KeycapsBoardSettingsEditor, KeycapsClearanceField,
    KeycapsMatrixSettingsEditor, KeycapsSettingsActions, KeycapsSettingsEditor, profile_label,
    project_selected_key,
};
use boardstudio_model::model::{KeycapProfile, ProjectDoc};
use boardstudio_web_ui_model::finding_navigation::FindingNavigationRequest;
use boardstudio_web_ui_shared::inspector_primitives::{
    KeyValueRow, PanelAccordion, PanelSection, SectionHeading,
};
use dioxus::prelude::*;
use std::{rc::Rc, sync::Arc};

pub(super) fn uniform_profile(view: &KeycapsView) -> Option<KeycapProfile> {
    let profile = view.matrices.first()?.settings.profile?;
    view.matrices
        .iter()
        .all(|m| m.settings.profile == Some(profile))
        .then_some(profile)
}

pub(super) fn render_objects(
    view: Option<&KeycapsView>,
    document: &Arc<ProjectDoc>,
    actions: Option<&KeycapsSettingsActions>,
    profile: Option<KeycapProfile>,
    fit: &KeycapsFitActions,
    mechanical_layer_ids: Rc<[String]>,
    on_finding: EventHandler<FindingNavigationRequest>,
) -> Element {
    let Some(view) = view else {
        return rsx! {
            div { class: "od-panel-stack",
                p { class: "od-hint", role: "status", "Keycaps fit data is unavailable for the current board." }
            }
        };
    };
    let matrix_profiles_summary = profile.map_or_else(
        || {
            if view.matrices.iter().any(|m| m.settings.profile.is_some()) {
                "Mixed"
            } else {
                "Unassigned"
            }
        },
        profile_label,
    );
    rsx! {
        div { class: "od-panel-stack",
            KeycapsFitInspector {
                document: document.clone(),
                state: fit.state.clone(),
                mechanical_layer_ids,
                on_retry: fit.on_retry,
                on_navigate: on_finding,
                key_count: view.keys.len(),
                clearance_mm: Some(view.board_settings.clearance),
            }

            PanelSection {
                title: "Key groups".to_owned(),
                badge: format!("{} keys", view.keys.len()),
                div { class: "grid gap-0.5",
                    for m in view.matrices.iter() {
                        {
                            let count = document
                                .matrices
                                .iter()
                                .find(|dm| dm.id == m.id.as_ref())
                                .map_or(0, |dm| dm.part_ids.len());
                            let prof = m.settings.profile.map_or("Unassigned", profile_label);
                            rsx! {
                                KeyValueRow { key: "{m.id}", label: m.name.to_string(), value: format!("{count} keys · {prof}") }
                            }
                        }
                    }
                    if view.matrices.is_empty() {
                        p { class: "od-hint", "No key matrices on this board." }
                    }
                }
            }

            PanelSection { title: "Board clearances".to_owned(),
                if let Some(actions) = actions.cloned() {
                    KeycapsClearanceField {
                        clearance: view.board_settings.clearance,
                        actions,
                    }
                }
                div { class: "flex flex-col",
                    KeyValueRow { label: "Keys".to_owned(), value: format!("{}", view.keys.len()) }
                    KeyValueRow { label: "Matrices".to_owned(), value: format!("{}", view.matrices.len()) }
                    KeyValueRow { label: "Assigned legends".to_owned(), value: format!("{}/{}", view.assigned_count, view.keys.len()) }
                    KeyValueRow { label: "Profile".to_owned(), value: matrix_profiles_summary.to_owned() }
                }
            }
        }
    }
}

pub(super) fn render_inspector(
    view: Option<&KeycapsView>,
    document: &ProjectDoc,
    selected_key_id: Option<&str>,
    actions: Option<&KeycapsSettingsActions>,
    palettes: ColorwayPaletteController,
    uniform_profile: Option<KeycapProfile>,
) -> Element {
    let Some(view) = view else {
        return rsx! {
            div { class: "od-panel-stack",
                SectionHeading { title: "Keycaps unavailable".to_owned() }
                p { class: "od-hint", "The current board has no Keycaps projection." }
            }
        };
    };
    let selected = project_selected_key(document, view, selected_key_id);
    let selected_ref = selected.as_ref().map(|s| s.key.reference.to_string());
    let active_palette = palettes.resolve(view.board_id.as_ref(), &view.board_settings);
    rsx! {
        div { class: "od-panel-stack",
            if view.keys.is_empty() {
                PanelSection { title: "Board colorway".to_owned(),
                    p { class: "od-hint", role: "status", "Add switches in Layout to style keycaps." }
                }
            } else if let Some(actions) = actions {
                KeycapsBoardSettingsEditor {
                    settings: view.board_settings.clone(),
                    actions: actions.clone(),
                    palettes,
                    active_palette: active_palette.clone(),
                    uniform_profile,
                    matrix_ids: view.matrices.iter().map(|m| m.id.to_string()).collect::<Vec<_>>(),
                }
                if !view.matrices.is_empty() {
                    PanelAccordion {
                        title: "Per-matrix profiles".to_owned(),
                        badge: view.matrices.len().to_string(),
                        default_open: false,
                        div { class: "grid min-w-0 gap-3", "aria-label": "Matrix profiles",
                            for m in view.matrices.iter() {
                                KeycapsMatrixSettingsEditor {
                                    key: "{m.id}",
                                    matrix_id: m.id.to_string(),
                                    matrix_name: m.name.to_string(),
                                    settings: m.settings.clone(),
                                    actions: actions.clone(),
                                }
                            }
                        }
                    }
                }
            }

            PanelSection {
                title: "Selected-key overrides".to_owned(),
                badge: selected_ref,
                if let Some((selected, actions)) = selected.zip(actions.cloned()) {
                    KeycapsSettingsEditor {
                        selected,
                        actions,
                        palette_swatches: active_palette.swatches,
                    }
                } else {
                    p { class: "od-hint", "Click a key on the canvas to override its color, legend, or size." }
                }
            }
        }
    }
}
