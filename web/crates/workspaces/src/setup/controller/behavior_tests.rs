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
    assert!(active(
        preferences(true),
        "p",
        Workspace::Case,
        false,
        false
    ));
    assert!(!active(None, "p", Workspace::Case, false, false));
    assert!(!active(
        preferences(false),
        "p",
        Workspace::Case,
        false,
        false
    ));
    assert!(!active(
        preferences(true),
        "other",
        Workspace::Case,
        false,
        false
    ));
    assert!(!active(
        preferences(true),
        "p",
        Workspace::Case,
        false,
        true
    ));
    // The Layout overlay hides the guide in Layout only.
    assert!(!active(
        preferences(true),
        "p",
        Workspace::Layout,
        true,
        false
    ));
    assert!(active(preferences(true), "p", Workspace::Case, true, false));
}
