//! Shared test fixtures for `objects` unit tests.
use crate::runtime::Runtime;
use boardstudio_core::model::{Board, ProjectDoc};
pub use boardstudio_web_catalogue::matrix_setup_operation::test_catalogue::catalogue;
use std::rc::Rc;

/// An empty saved document with one board, optionally carrying the
/// single configured physical instance the setup owners admit.
pub fn board_document(id: &str, revision: u64, with_instance: bool) -> ProjectDoc {
    let mut document = ProjectDoc::empty(id, id);
    document.revision = revision;
    document.boards.push(Board {
        id: "board".into(),
        name: "Board".into(),
        outline_ids: vec![],
        part_ids: vec![],
        net_ids: vec![],
        thickness: 1.6,
        traces: vec![],
        vias: vec![],
    });
    if with_instance {
        document.hardware = Some(
            serde_json::from_value(serde_json::json!({"instances":[{
                "id":"primary", "name":"Primary", "boardId":"board", "half":"single", "role":"standalone", "flipped":false, "constructionLinked":false
            }]})).unwrap(),
        );
    }
    document
}

/// Open `board_document` on the headless test Runtime.
pub fn open_board_document(runtime: &Rc<Runtime>, id: &str, revision: u64, with_instance: bool) {
    let _ = runtime.open_project(board_document(id, revision, with_instance));
}
