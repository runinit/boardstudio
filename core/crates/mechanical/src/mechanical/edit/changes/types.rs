//! Shared constants and collection helper for mechanical change handlers.

pub(super) const OPENING_UNAVAILABLE: &str = "The selected access opening is no longer available.";
pub(super) const VERTEX_UNAVAILABLE: &str = "The selected opening vertex is no longer available.";
pub(super) const MOUNT_UNAVAILABLE: &str = "The selected mount is no longer available.";

pub(super) fn remove_item<T>(
    items: Option<&mut Vec<T>>,
    matches: impl FnMut(&T) -> bool,
    unavailable: &str,
) -> Result<T, String> {
    let items = items.ok_or_else(|| unavailable.to_owned())?;
    let index = items
        .iter()
        .position(matches)
        .ok_or_else(|| unavailable.to_owned())?;
    Ok(items.remove(index))
}
