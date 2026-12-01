//! Shared 2.5D band helpers: Z snapping, bit-key canonicalization, and band merging.
//!
//! `build_regions`, `build_ops`, and `preview` evaluate the same snapped Z-bands;
//! the snapping, merging, and connectivity helpers live here so the three
//! pipelines cannot drift apart.
use super::Feature;

pub(super) const Z_EPS: f64 = 1e-7;

pub(super) fn snap_spans(spans: &mut [[f64; 2]], preserve_first: bool) -> Vec<f64> {
    let mut levels: Vec<_> = spans
        .iter()
        .enumerate()
        .flat_map(|(span, &[low, high])| [(low, span, 0), (high, span, 1)])
        .collect();
    levels.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    let mut heights = Vec::new();
    let mut remaining = levels.as_slice();
    while let Some(&(first, _, _)) = remaining.first() {
        let mut count = 0;
        for group in remaining.chunk_by(|a, b| a.0 == b.0) {
            if group[0].0 - first > Z_EPS
                || group
                    .iter()
                    .any(|&(_, span, end)| end == 1 && spans[span][0] >= first)
            {
                // Distinct ends of an authored positive span cannot share a level.
                break;
            }
            count += group.len();
        }
        let (cluster, rest) = remaining.split_at(count);
        remaining = rest;
        let level = if preserve_first {
            // Preserve the authored body bounds when a feature ends at nearly the same height.
            cluster
                .iter()
                .find(|&&(_, span, _)| span == 0)
                .map_or(first, |entry| entry.0)
        } else {
            first
        };
        heights.push(level);
        for &(_, span, end) in cluster {
            spans[span][end] = level;
        }
    }
    heights
}

pub(super) fn snap_heights(body: [f64; 2], features: &mut [Feature]) -> (Vec<f64>, [f64; 2]) {
    let mut spans = vec![body];
    spans.extend(features.iter().map(|feature| [feature.low, feature.high]));
    let heights = snap_spans(&mut spans, true);
    for (feature, &[low, high]) in features.iter_mut().zip(&spans[1..]) {
        feature.low = low;
        feature.high = high;
    }
    (heights, spans[0])
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod pcb_tests;

/// Canonical exact-equality bit key for an `f64` coordinate (`-0.0` maps to `+0.0`).
///
/// All layered vertex/edge deduplication maps must use this helper instead of a
/// local `to_bits` closure so `-0.0` and `+0.0` always share one entry.
pub(super) fn canonical_f64_bits(value: f64) -> u64 {
    if value == 0. { 0 } else { value.to_bits() }
}
