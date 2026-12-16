use super::*;
use boardstudio_web_ui_model::setup_guide::SetupGuideStage;

fn preferences(open: bool) -> Option<SetupGuidePreferences> {
    Some(SetupGuidePreferences {
        project_id: "p".into(),
        open,
        current_stage: SetupGuideStage::Layout,
    })
}

#[test]
fn the_guide_shows_only_for_its_own_open_project_and_unobstructed_workspace() {
    let active = |prefs, project: &str, workspace, layout_overlay, picker| {
        active_guide_preferences(prefs, project, workspace, layout_overlay, picker).is_some()
    };
    for (prefs, project, workspace, layout_overlay, picker) in [
        (preferences(true), "p", Workspace::Case, false, false),
        (preferences(true), "p", Workspace::Case, true, false),
    ] {
        assert!(active(prefs, project, workspace, layout_overlay, picker));
    }
    for (prefs, project, workspace, layout_overlay, picker) in [
        (None, "p", Workspace::Case, false, false),
        (preferences(false), "p", Workspace::Case, false, false),
        (preferences(true), "other", Workspace::Case, false, false),
        (preferences(true), "p", Workspace::Case, false, true),
        // The Layout overlay hides the guide in Layout only.
        (preferences(true), "p", Workspace::Layout, true, false),
    ] {
        assert!(!active(prefs, project, workspace, layout_overlay, picker));
    }
}

#[test]
fn setup_guide_active_step_renders_selection_edge_marker_and_full_case_return_path() {
    use dioxus::core::{AttributeValue, Mutation};

    fn guide_host() -> Element {
        let on_name_change = use_callback(|_: String| {});
        let on_name_commit = use_callback(|()| {});
        let on_stage_change = use_callback(|_: SetupGuideStage| {});
        let on_open_workspace = use_callback(|_: Workspace| {});
        let on_dismiss = use_callback(|()| {});
        let on_finish = use_callback(|()| {});
        rsx! {
            ProjectSetupGuide {
                stage: SetupGuideStage::Case,
                stage_readiness: [true, false, true, false, false],
                project_name: "Fixture".to_owned(),
                on_name_change,
                on_name_commit,
                on_stage_change,
                on_open_workspace,
                on_dismiss,
                on_finish,
            }
        }
    }

    let mut dom = VirtualDom::new(guide_host);
    let edits = dom.rebuild_to_vec().edits;
    // Earlier steps can still be incomplete when Case is active.
    let states = edits
        .iter()
        .filter_map(|edit| match edit {
            Mutation::SetAttribute {
                name: "data-state",
                value: AttributeValue::Text(state),
                ..
            } if matches!(state.as_str(), "Pending" | "Active" | "Completed") => {
                Some(state.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(states, ["Completed", "Pending", "Completed", "Active"]);
    let has_selection_edge = edits.iter().any(|edit| {
        matches!(
            edit,
            Mutation::SetAttribute {
                name: "class",
                value: AttributeValue::Text(classes),
                ..
            } if classes.contains("--selection-edge")
        )
    });
    assert!(
        has_selection_edge,
        "active Setup step trigger must use --selection-edge step marker"
    );

    fn back_host() -> Element {
        let on_back = use_callback(|()| {});
        let on_name_change = use_callback(|_: String| {});
        let on_name_commit = use_callback(|()| {});
        let on_stage_change = use_callback(|_: SetupGuideStage| {});
        let on_open_workspace = use_callback(|_: Workspace| {});
        let on_dismiss = use_callback(|()| {});
        let on_finish = use_callback(|()| {});
        let slots = render_guide_slots(
            ProjectSetupGuideProps {
                stage: SetupGuideStage::Case,
                stage_readiness: [true; 5],
                project_name: "Fixture".to_owned(),
                on_name_change,
                on_name_commit,
                on_stage_change,
                on_open_workspace,
                on_open_matrix_setup: None,
                matrix_setup: None,
                case_basics: None,
                controller_picker: None,
                has_matrix: true,
                on_choose_controller: None,
                on_dismiss,
                on_finish,
                project_controls: None,
            },
            None,
            Some(on_back),
            None,
            false,
            false,
        );
        assert!(slots.active);
        slots.panel.unwrap_or_else(|| rsx! {})
    }

    let mut back_dom = VirtualDom::new(back_host);
    let back_edits = back_dom.rebuild_to_vec().edits;
    assert!(back_edits.iter().any(|edit| {
        matches!(
            edit,
            Mutation::SetAttribute {
                name: "aria-label",
                value: AttributeValue::Text(label),
                ..
            } if label == "Back to setup guide"
        )
    }));
}
