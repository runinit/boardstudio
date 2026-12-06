use super::builders::TestDoc;
use boardstudio_model::model::{ProjectDoc, Vec2};

pub fn position_edit_document() -> ProjectDoc {
    TestDoc::new("remainder-doc")
        .board("board", &["a", "b"])
        .part("a", 0.0, 0.0)
        .part("b", 40.0, 0.0)
        .with(|document| document.name = "Remainder".into())
        .build()
}

pub fn part_position(runtime: &crate::runtime::Runtime, id: &str) -> Option<Vec2> {
    runtime
        .model()
        .accepted?
        .document
        .parts
        .iter()
        .find(|part| part.id == id)
        .map(|part| part.pose.at)
}
