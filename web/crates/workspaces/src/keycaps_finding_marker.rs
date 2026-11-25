//! Projection of the focused Keycaps fit finding onto its accepted Layout scene.
pub use boardstudio_web_ui_model::finding_navigation::{
    FocusedFinding, is_current_finding, next_navigation_id,
};
#[cfg(target_arch = "wasm32")]
pub use boardstudio_web_ui_shared::viewport_3d::assembly_viewer::FocusedFindingMarker;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use boardstudio_application::{Scope, SessionEpoch, SnapshotToken};
    use boardstudio_web_ui_model::Workspace;

    #[test]
    fn current_finding_requires_matching_layout_owner_and_advances_id() {
        let scope = Scope {
            session_epoch: SessionEpoch(1),
            scope_epoch: 0,
            document_id: "doc".into(),
            board_id: "b1".into(),
            instance_id: None,
        };
        let f = FocusedFinding {
            scope: scope.clone(),
            token: SnapshotToken(3),
            revision: 5,
            finding_id: "f1".into(),
            navigation_id: next_navigation_id(None),
        };
        assert_eq!(f.navigation_id, 0);
        assert_eq!(next_navigation_id(Some(&f)), 1);
        assert!(is_current_finding(
            &f,
            Workspace::Layout,
            Some(&scope),
            Some(SnapshotToken(3)),
            Some(5),
            "b1"
        ));
        assert!(!is_current_finding(
            &f,
            Workspace::Keycaps,
            Some(&scope),
            Some(SnapshotToken(3)),
            Some(5),
            "b1"
        ));
        assert!(!is_current_finding(
            &f,
            Workspace::Layout,
            Some(&scope),
            Some(SnapshotToken(4)),
            Some(5),
            "b1"
        ));
    }
}
