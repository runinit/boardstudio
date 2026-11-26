use super::*;
use boardstudio_web_runtime::test_support::{TestDoc, empty_scene};

#[test]
fn an_unconfigured_or_unprepared_board_is_never_admitted() {
    let document = TestDoc::new("d").board("b", &[]).build();
    let scene = empty_scene(1);
    for instance in [None, Some("left")] {
        assert!(!is_ready(&document, &scene, "b", false, instance));
        assert!(!is_ready(&document, &scene, "b", true, instance));
    }
}
