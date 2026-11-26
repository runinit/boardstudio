//! Port of `layout_remainder_tests.rs`: the legacy position inspector
//! applies both position fields as one edit, through its real resolver.
use super::open_runtime;
use boardstudio_application::SelectionMode;
use boardstudio_core::model::Vec2;
use boardstudio_web_runtime::test_support::layout_fixtures::{
    part_position, position_edit_document,
};

#[test]
fn mounted_apply_position_commits_both_axes_as_one_undo_entry() {
    let runtime = open_runtime(position_edit_document());
    runtime
        .select_parts(vec!["b".into(), "a".into()], vec![], SelectionMode::Replace)
        .expect("fixture selects both parts");
    let model = runtime.model();
    // The inspector's Apply button commits both axes through this resolver.
    runtime
        .commit(
            "layout-old-position",
            boardstudio_web_ui_shared::position_inspector::move_parts_resolver(
                model.selected_part_ids.clone(),
                model.active_board_id.clone(),
                45.0,
                7.0,
                "position-test".into(),
            ),
        )
        .expect("Apply commits both position axes");
    assert_eq!(part_position(&runtime, "b"), Some(Vec2 { x: 45.0, y: 7.0 }));
    assert_eq!(part_position(&runtime, "a"), Some(Vec2 { x: 5.0, y: 7.0 }));
    runtime.undo().expect("one undo entry covers both axes");
    assert_eq!(part_position(&runtime, "b"), Some(Vec2 { x: 40.0, y: 0.0 }));
    assert_eq!(part_position(&runtime, "a"), Some(Vec2 { x: 0.0, y: 0.0 }));
}
