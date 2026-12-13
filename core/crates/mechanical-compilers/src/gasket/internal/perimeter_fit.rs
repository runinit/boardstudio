//! Shared perimeter-region lookup, fallback anchor recovery, outline-key
//! staleness checks, and fit-failure sentence formatting for gasket supports
//! and magnetic rails.
use super::super::shared::{Candidate, Region, on_track, outline_key, region_id};
use super::placement;
use crate::geometry2d::{point_segment_distance, ring_edge_segments};
use crate::model::{Contour, ProjectDoc, Vec2};

/// Construct a [`Region`] with its stable region ID, outline fingerprint, and
/// perimeter tracks.
pub(super) fn build_region(
    document: &ProjectDoc,
    board_id: &str,
    ring: &Contour,
    index: usize,
) -> Region {
    let id = region_id(document, board_id, ring, index);
    let key = outline_key(ring);
    Region {
        id: id.clone(),
        key,
        tracks: placement::tracks(ring, &id),
    }
}

/// Index of the ring in `rings` whose perimeter lies closest to `at`.
pub(super) fn nearest_ring_index(rings: &[Contour], at: Vec2) -> Option<usize> {
    rings
        .iter()
        .enumerate()
        .map(|(index, ring)| {
            let dist = ring_edge_segments(&ring.points)
                .map(|(a, b)| point_segment_distance(at, a, b))
                .fold(f64::INFINITY, f64::min);
            (dist, index)
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, index)| index)
}

/// Wrap an out-of-range anchor onto `[0, 1)` or fall back to the region midpoint.
pub(super) fn fallback_track_candidate(region: &Region, anchor: f64) -> Option<Candidate> {
    on_track(region, anchor.rem_euclid(1.0)).or_else(|| on_track(region, 0.5))
}

/// Resolve a saved perimeter anchor on `region`, degrading out-of-range anchors
/// to a recoverable fallback candidate plus an actionable error sentence.
pub(super) fn resolve_saved_track_candidate(
    region: &Region,
    anchor: f64,
    label: &str,
) -> Result<(Candidate, Option<String>), String> {
    if let Some(candidate) = on_track(region, anchor) {
        return Ok((candidate, None));
    }
    let Some(candidate) = fallback_track_candidate(region, anchor) else {
        return Err(format!("{label} has an invalid perimeter anchor."));
    };
    Ok((
        candidate,
        Some(format!(
            "{label} has an invalid perimeter anchor; move it to confirm its position."
        )),
    ))
}

/// Sentence for a saved perimeter feature whose region or outline fingerprint
/// no longer matches the current board ring.
pub(super) fn check_outline_staleness(
    saved_region_id: Option<&str>,
    saved_outline_key: &str,
    region: &Region,
    noun: &str,
) -> Option<String> {
    (saved_region_id.is_some_and(|id| id != region.id) || saved_outline_key != region.key)
        .then(|| format!("Outline changed; move this {noun} to confirm its position."))
}

/// Sentence for a saved perimeter feature whose region ID disappeared entirely.
pub(super) fn missing_region_outline_error(noun: &str) -> String {
    format!("Outline changed; move or remove this {noun}.")
}

/// Shared lowercase wall-deficit phrase for support pockets and rail channels.
pub(super) fn remaining_wall_failure(feature_noun: &str, remaining: f64, required: f64) -> String {
    format!(
        "the {feature_noun} leaves {remaining:.2} mm of wall, below the {required:.2} mm minimum"
    )
}

/// Format `{prefix} ({cause}); {remedy}` consistently across fit validators.
pub(super) fn format_fit_error(prefix: &str, cause: &str, remedy: &str) -> String {
    format!("{prefix} ({cause}); {remedy}")
}
