//! Shared 2.5D band helpers: Z snapping, bit-key canonicalization, and band merging.
//!
//! `build_regions`, `build_ops`, and `preview` evaluate the same snapped Z-bands;
//! the snapping, merging, and connectivity helpers live here so the three
//! pipelines cannot drift apart.
use super::feature::Feature;
use std::{collections::HashMap, rc::Rc};

pub(super) use crate::vec3::canonical_f64_bits;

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

/// Band profiles keyed by `[has_base, mask[..=i]]` for each applied active feature `i`.
pub(super) type PrefixCache<P> = HashMap<Vec<bool>, Rc<P>>;

/// Evaluates the features active in `mask` (in authored order) on top of the
/// longest cached prefix that agrees with `mask`, caching every new prefix.
///
/// A band's profile after feature `i` depends only on the base and `mask[..=i]`,
/// so bands sharing leading features reuse that profile and apply only their
/// extra features, through the same `apply` calls in the same order as a full
/// evaluation. Callers must stop the mask before the first active feature
/// whose result depends on the band's height.
/// With no active feature the fresh `base()` is returned uncached.
pub(super) fn prefix_profile<P: Clone, E>(
    cache: &mut PrefixCache<P>,
    has_base: bool,
    mask: &[bool],
    base: impl FnOnce() -> Rc<P>,
    mut apply: impl FnMut(&P, usize) -> Result<P, E>,
) -> Result<Rc<P>, E> {
    let active: Vec<usize> = (0..mask.len()).filter(|&i| mask[i]).collect();
    if active.is_empty() {
        return Ok(base());
    }
    let key: Vec<bool> = std::iter::once(has_base)
        .chain(mask.iter().copied())
        .collect();
    let prefix = |i: usize| &key[..i + 2];
    let (mut profile, start) = active
        .iter()
        .enumerate()
        .rev()
        .find_map(|(n, &i)| cache.get(prefix(i)).map(|hit| (Rc::clone(hit), n + 1)))
        .unwrap_or_else(|| (base(), 0));
    #[cfg(all(feature = "bench-timing", not(target_arch = "wasm32")))]
    if start > 0 {
        use crate::bench_timing::{Stage, count};
        count(Stage::PrefixHit, 1);
        count(Stage::PrefixFeaturesReused, start);
    }
    for &i in &active[start..] {
        profile = Rc::new(apply(&profile, i)?);
        cache.insert(prefix(i).to_vec(), Rc::clone(&profile));
    }
    Ok(profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_profile_reuses_the_longest_shared_prefix_in_order() {
        let mut cache = PrefixCache::new();
        let mut calls = vec![];
        let mut run = |cache: &mut PrefixCache<Vec<usize>>, mask: &[bool]| {
            prefix_profile(
                cache,
                true,
                mask,
                || Rc::new(vec![]),
                |p: &Vec<usize>, i| {
                    calls.push(i);
                    Ok::<_, ()>([p.as_slice(), &[i]].concat())
                },
            )
            .unwrap()
        };
        assert_eq!(*run(&mut cache, &[true, false, true]), [0, 2]);
        assert_eq!(*run(&mut cache, &[true, false, true, true]), [0, 2, 3]);
        let shared = run(&mut cache, &[true, false, false]);
        assert_eq!(*shared, [0]);
        assert!(Rc::ptr_eq(&shared, &run(&mut cache, &[true])));
        assert_eq!(*run(&mut cache, &[false, true]), [1]);
        assert!(run(&mut cache, &[false, false]).is_empty());
        // Each feature application happens once per distinct prefix.
        assert_eq!(calls, [0, 2, 3, 1]);
    }
}
