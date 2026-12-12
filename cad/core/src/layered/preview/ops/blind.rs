use super::*;

fn preview_bands_cover_span(
    layers: &[Band],
    pocket: &[PreviewRegion],
    req_lo: f64,
    req_hi: f64,
) -> Option<bool> {
    let required = req_hi - req_lo;
    if !required.is_finite() || required <= 0.0 {
        return Some(false);
    }
    let mut covered = 0.0;
    for band in layers {
        let o_lo = band.low.max(req_lo);
        let o_hi = band.high.min(req_hi);
        if o_hi - o_lo <= 1e-6 {
            continue;
        }
        if !region::subtract_profile(pocket, &band.lower)
            .ok()?
            .is_empty()
            || !region::subtract_profile(pocket, &band.upper)
                .ok()?
                .is_empty()
        {
            return Some(false);
        }
        covered += o_hi - o_lo;
    }
    Some(covered + 1e-6 >= required)
}

pub(super) fn validate_blind_ops_preview(
    role: BodyRole,
    ops: &[BodyOp],
    features: &[FeatureOp],
    heights: &[f64],
    layers: &[Band],
) -> Option<()> {
    let blind: Vec<(usize, f64)> = ops
        .iter()
        .enumerate()
        .filter_map(|(index, op)| blind_magnet_op_roof(op).map(|roof| (index, roof)))
        .collect();
    if blind.is_empty() {
        return Some(());
    }
    let stock_features: Vec<FeatureOp> = features
        .iter()
        .enumerate()
        .filter(|(index, _)| blind_magnet_op_roof(&ops[*index]).is_none())
        .map(|(_, feature)| feature.clone())
        .collect();
    let mut stock_profiles = PrefixCache::new();
    let stock_layers = bands(heights, &stock_features, &mut stock_profiles)?;
    for (index, min_roof) in blind {
        let feature = &features[index];
        let pocket = match &feature.operation {
            Operation::Bore(ring) => vec![PreviewRegion::filled(ring.clone())],
            Operation::Taper(cone) => vec![PreviewRegion::filled(PreviewRing::circle(
                cone.center,
                cone.radii[0].max(cone.radii[1]),
                None,
            )?)],
            _ => return None,
        };
        let [lo, hi] = feature.span;
        let has_floor = preview_bands_cover_span(layers, &pocket, lo - min_roof, lo)?;
        let has_roof = preview_bands_cover_span(layers, &pocket, hi, hi + min_roof)?;
        let backing_ok = match role {
            BodyRole::BottomCase => has_floor,
            BodyRole::TopCase => has_roof,
            _ => has_floor || has_roof,
        };
        if !backing_ok || !preview_bands_cover_span(&stock_layers, &pocket, lo, hi)? {
            return None;
        }
    }
    Some(())
}
