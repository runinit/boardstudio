use boardstudio_web_runtime::platform;
use boardstudio_web_ui_model::transform_feedback::{
    FeedbackDelta, FeedbackEvent, FeedbackState, advance_feedback,
};
use dioxus::prelude::*;

/// Raise one commit toast and arm its 1.8 s expiry; the timer only touches live signals.
pub(in crate::objects) fn raise_toast(
    feedback: Signal<FeedbackState>,
    mut generation: Signal<u64>,
    value: String,
    delta: FeedbackDelta,
) {
    feedback_event(feedback, FeedbackEvent::Commit { value, delta });
    generation.set(generation() + 1);
    let seen = generation();
    let mut fb = feedback;
    spawn(async move {
        platform::sleep(1800).await;
        if generation.try_peek().is_ok_and(|c| *c == seen)
            && let Ok(mut st) = fb.try_write()
        {
            *st = advance_feedback(&st, FeedbackEvent::Expire);
        }
    });
}

pub(in crate::objects) fn feedback_event(
    mut feedback: Signal<FeedbackState>,
    event: FeedbackEvent,
) {
    let next = advance_feedback(&feedback(), event);
    feedback.set(next);
}
