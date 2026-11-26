use super::*;
use boardstudio_web_runtime::test_support::TestDoc;

#[test]
fn a_board_without_encoders_or_electrical_plan_offers_no_encoder_inputs() {
    let doc = TestDoc::new("d").board("b", &[]).build();
    assert!(encoder_choices(&doc, "b", None).is_empty());
}
