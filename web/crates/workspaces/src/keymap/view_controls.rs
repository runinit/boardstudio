use super::view::KeymapView;
use boardstudio_web_ui_model::Bounds2;
pub use boardstudio_web_ui_shared::layout_camera::fit_camera;
use std::collections::BTreeSet;

pub fn selected_bounds(
    view: &KeymapView,
    selected_ids: &BTreeSet<String>,
) -> Option<(f64, f64, f64, f64)> {
    let mut bounds = Bounds2::new();
    for key in view
        .keys
        .iter()
        .filter(|k| selected_ids.contains(k.id.as_ref()))
    {
        bounds.include_rotated_rect(key.pose, key.size);
    }
    bounds.into_tuple()
}

#[cfg(test)]
mod behavior_tests;
