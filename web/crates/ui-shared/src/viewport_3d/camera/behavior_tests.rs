use super::*;

#[test]
fn retiring_a_drag_releases_its_draft_and_preview_together() {
    let mut drag = Drag {
        draft: Some("draft"),
        preview: Some(7_u8),
    };
    assert_eq!(drag.retire(), (Some("draft"), Some(7)));
    assert_eq!(drag.retire(), (None, None));
    assert!(Drag::<u8, u8>::default().draft.is_none());
}
