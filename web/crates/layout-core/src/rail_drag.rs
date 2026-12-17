//! Session admission and preview progression for the canvas transform rails.

use boardstudio_application::{Lifecycle, ReadModel};

/// A nudge is queued intent and can compose with an edit already saving.
pub fn nudge_session_is_ready(model: &ReadModel) -> bool {
    model.lifecycle == Lifecycle::Ready && pointer_edit_is_idle(model)
}

fn pointer_edit_is_idle(model: &ReadModel) -> bool {
    model.display_preview.is_none() && model.gesture.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use boardstudio_application::Durability;

    #[test]
    fn queued_nudges_and_pointer_drags_have_distinct_admission() {
        let mut model = ReadModel {
            lifecycle: Lifecycle::Ready,
            durability: Durability::Saved { revision: 7 },
            ..ReadModel::default()
        };
        assert!(nudge_session_is_ready(&model));
        model.durability = Durability::Saving { revision: 7 };
        assert!(nudge_session_is_ready(&model));
        model.durability = Durability::Saved { revision: 7 };
        model.gesture = Some(boardstudio_application::GestureView {
            pointer_id: 1,
            generation: 1,
            target_ids: vec![],
            changed: false,
            snap: false,
            alt: false,
        });
        assert!(!nudge_session_is_ready(&model));
        model.gesture = None;
        model.display_preview = Some(std::sync::Arc::new(
            crate::engine_test_support::open_engine(boardstudio_model::model::ProjectDoc::empty(
                "p", "P",
            ))
            .1,
        ));
        assert!(!nudge_session_is_ready(&model));
    }
}
