use crate::keycaps_scene::KeycapsView;
use crate::keycaps_settings::{KeycapsSettingsActions, PROFILES, profile_label};
use boardstudio_model::model::{KeycapProfile, ProjectDoc};
use boardstudio_web_ui_model::AppStore;
use boardstudio_web_ui_shared::{
    panels::PanelSide,
    stage_toolbar::{
        StageToolbarConfig, StageToolbarGroup, render_stage_toolbar, stage_choice_shelf,
        stage_view_shelf, use_stage_toolbar_state,
    },
    workbench_actions::{jump_to_inspector_selector, toggle_footprints},
};
use dioxus::prelude::*;
use std::rc::Rc;

pub(super) fn target_matrix_profile(
    document: &ProjectDoc,
    view: Option<&KeycapsView>,
    selected_key_id: Option<&str>,
) -> Option<(String, Rc<str>, Option<KeycapProfile>)> {
    let view = view?;
    let by_selected_key = selected_key_id.and_then(|key_id| {
        document
            .matrices
            .iter()
            .find(|m| m.part_ids.iter().any(|id| id == key_id))
            .and_then(|m| view.matrices.iter().find(|vm| vm.id.as_ref() == m.id))
    });
    let matrix =
        by_selected_key.or_else(|| view.matrices.first().filter(|_| view.matrices.len() == 1))?;
    Some((
        matrix.id.to_string(),
        matrix.name.clone(),
        matrix.settings.profile,
    ))
}

pub(super) fn use_keycaps_toolbar(
    store: AppStore,
    visible: bool,
    (assembly_3d, on_view_mode): (Signal<bool>, EventHandler<bool>),
    selected_key_id: Option<&str>,
    matrix_count: usize,
    target_matrix: Option<(String, Rc<str>, Option<KeycapProfile>)>,
    actions: Option<&KeycapsSettingsActions>,
) -> (Element, Option<Element>, bool) {
    let on_toggle_footprints = toggle_footprints(store.layers);
    let footprints_visible =
        (store.layers.footprints)() && !(store.layers.hidden)().contains("Footprints");
    let toolbar_state = use_stage_toolbar_state(visible);
    let active_group = toolbar_state.active();
    let on_matrix_profile = {
        let target_matrix_id = target_matrix.as_ref().map(|(id, _, _)| id.clone());
        let actions = actions.cloned();
        use_callback(move |profile: KeycapProfile| {
            if let (Some(matrix_id), Some(actions)) = (target_matrix_id.clone(), actions.as_ref()) {
                actions.set_matrix_profile(matrix_id, Some(profile));
            }
        })
    };
    let shelf_content = match active_group {
        Some("profile") => {
            if let (Some((_, matrix_name, current_profile)), Some(_)) = (target_matrix, actions) {
                let profiles = stage_choice_shelf(
                    "Matrix keycap profile",
                    current_profile,
                    &PROFILES.map(|profile| (profile_label(profile), profile)),
                    on_matrix_profile,
                );
                rsx! {
                    span { class: "layout-toolbar-note", "Matrix · {matrix_name}" }
                    {profiles}
                }
            } else if matrix_count > 1 {
                rsx! { span { class: "layout-toolbar-note", "Select a key to choose which matrix profile to edit." } }
            } else {
                rsx! { span { class: "layout-toolbar-note", "Add a matrix in Layout to set a profile." } }
            }
        }
        Some("keycap") => rsx! {
            div { class: "layout-toolbar-controls", role: "group", aria_label: "Keycaps tools",
                for (name, selector) in [
                    ("Profile override", "[aria-label^='Keycap overrides for '] [data-slot='select-trigger'][aria-label^='Profile override for ']"),
                    ("Legend", "[aria-label^='Keycap overrides for '] [aria-label^='Legend for ']"),
                    ("Color", "[aria-label^='Keycap overrides for '] [aria-label^='Keycap color for '] button"),
                ] {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: "layout-toolbar-control",
                        aria_label: name,
                        disabled: selected_key_id.is_none(),
                        onclick: move |_| {
                            jump_to_inspector_selector(store, store.workspace, PanelSide::Inspector, selector, false);
                        },
                        "{name}"
                    }
                }
            }
        },
        Some("view") => stage_view_shelf(
            "Keycaps view",
            assembly_3d(),
            on_view_mode,
            Some((footprints_visible, on_toggle_footprints)),
        ),
        _ => rsx! {},
    };
    render_stage_toolbar(StageToolbarConfig {
        group_id: None,
        shelf_id: "m1-keycaps-toolbar-shelf",
        aria_label: "Keycaps commands".to_owned(),
        groups: vec![
            StageToolbarGroup::new("profile", "m1-keycaps-profile-trigger", "Profile"),
            StageToolbarGroup::new("keycap", "m1-keycaps-edit-trigger", "Keycap"),
            StageToolbarGroup::new("view", "m1-keycaps-view-trigger", "View"),
        ],
        active_group,
        on_toggle: toolbar_state.on_toggle,
        on_close: toolbar_state.on_close,
        leading: None,
        trailing: None,
        shelf_content,
        visible,
    })
}
