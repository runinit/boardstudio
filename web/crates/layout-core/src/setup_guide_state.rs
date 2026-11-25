//! Private guide presentation transitions, re-exported from `ui-model::setup_guide`.
pub use boardstudio_web_ui_model::setup_guide::{
    CreationSettlement, GuideReveal, PanelReveal, accepted_name_change, creation_settlement,
    panel_reveal,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(name: &str) -> (String, String) {
        ("keyboard-a".into(), name.into())
    }

    #[test]
    fn accepted_rename_and_undo_replace_the_visible_name() {
        let initial = accepted("Original");
        let renamed = accepted("Renamed");
        assert_eq!(
            accepted_name_change(Some(&initial), &renamed),
            Some(renamed.clone())
        );
        assert_eq!(
            accepted_name_change(Some(&renamed), &initial),
            Some(initial)
        );
    }

    #[test]
    fn unrelated_accepted_edits_preserve_typing_but_project_switch_resets_it() {
        let current = accepted("Original");
        assert_eq!(accepted_name_change(Some(&current), &current), None);
        let switched = ("keyboard-b".into(), "Original".into());
        assert_eq!(
            accepted_name_change(Some(&current), &switched),
            Some(switched)
        );
    }

    #[test]
    fn desktop_reveal_pins_only_the_requested_panel() {
        assert!(panel_reveal(GuideReveal::Guide, false).pin_objects);
        assert!(!panel_reveal(GuideReveal::Guide, false).pin_inspector);
        assert!(panel_reveal(GuideReveal::Settings, false).pin_inspector);
        assert!(!panel_reveal(GuideReveal::Settings, false).pin_objects);
    }
}

#[cfg(test)]
mod creation_tests {
    use super::*;

    #[test]
    fn closed_or_superseded_completed_creation_releases_the_pending_slot() {
        assert_eq!(
            creation_settlement("new", None, false),
            CreationSettlement::Retire
        );
        assert_eq!(
            creation_settlement("new", Some("other"), true),
            CreationSettlement::Retire
        );
        assert_eq!(
            creation_settlement("new", Some("new"), false),
            CreationSettlement::Wait
        );
        assert_eq!(
            creation_settlement("new", Some("new"), true),
            CreationSettlement::Reveal
        );
    }
}
