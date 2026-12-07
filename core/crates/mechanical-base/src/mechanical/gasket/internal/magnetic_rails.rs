//! Continuous straight-run magnetic closure rails (`Bar` and `DiscArray`).
use super::super::shared::*;
use super::constants::{OFFSET_GRID_ALLOWANCE, TAB_MARGIN};
use super::placement::{self, Run};
use super::state::InternalGasket;
use super::validation::remaining_wall;
use crate::geometry2d::{add, overlaps, polygon_within_contours as contained, scale, sub};
use crate::model::*;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Copy)]
pub(super) struct RailSpec {
    pub(super) strip_width_mm: f64,
    pub(super) recess_clearance_mm: f64,
    pub(super) min_wall_mm: f64,
    pub(super) min_segment_length_mm: f64,
    pub(super) profile: MagneticRailProfile,
    pub(super) channel_width: f64,
    pub(super) pocket_depth: f64,
}

impl InternalGasket<'_> {
    pub(super) fn magnetic_rail_spec(&self) -> Option<RailSpec> {
        match self.closure {
            Some(CaseClosureSpec::MagneticRails {
                strip_width_mm,
                strip_depth_mm,
                recess_clearance_mm,
                min_wall_mm,
                min_segment_length_mm,
                profile,
                ..
            }) => Some(RailSpec {
                strip_width_mm: *strip_width_mm,
                recess_clearance_mm: *recess_clearance_mm,
                min_wall_mm: *min_wall_mm,
                min_segment_length_mm: *min_segment_length_mm,
                profile: *profile,
                channel_width: *strip_width_mm + 2.0 * *recess_clearance_mm,
                pocket_depth: *strip_depth_mm,
            }),
            _ => None,
        }
    }

    fn rail_regions(&self) -> Vec<(Region, Vec<Run>)> {
        self.rings
            .iter()
            .enumerate()
            .map(|(index, ring)| {
                let id = region_id(self.document, &self.config.board_id, ring, index);
                let key = outline_key(ring);
                let region = Region {
                    id: id.clone(),
                    key,
                    tracks: placement::tracks(ring, &id),
                };
                let runs = placement::runs(&region);
                (region, runs)
            })
            .collect()
    }

    fn rail_land_poly(
        &self,
        c: &Candidate,
        length: f64,
        spec: &RailSpec,
        extra_along: f64,
    ) -> Vec<Vec2> {
        rectangle(
            c,
            length + 2.0 * spec.min_wall_mm + 2.0 * extra_along,
            -self.env.rail_inner,
            self.env.outer_offset - self.settings.tolerance,
        )
    }

    fn rail_channel_rect(&self, c: &Candidate, length: f64, spec: &RailSpec) -> Vec<Vec2> {
        let ch_in = self.env.rail_inner + spec.min_wall_mm;
        rectangle(c, length, -ch_in, ch_in + spec.channel_width)
    }

    fn rail_channel_center(&self, c: &Candidate, spec: &RailSpec) -> Vec2 {
        add(
            c.at,
            scale(
                c.normal,
                self.env.rail_inner + spec.min_wall_mm + spec.channel_width / 2.0,
            ),
        )
    }

    fn rail_land_width(&self) -> f64 {
        (self.env.outer_offset - self.settings.tolerance - self.env.rail_inner).max(0.0)
    }

    fn o_ring_channels(&self) -> Result<Vec<Contour>, String> {
        if self.style != GasketStyle::ORing || self.env.o_ring_channel_offset <= 0.0 {
            return Ok(Vec::new());
        }
        let mut channels = Vec::new();
        for ring in self.rings {
            let expanded = crate::mechanical::types::expanded_outline(
                std::slice::from_ref(ring),
                self.env.o_ring_channel_offset,
                self.document.revision,
            )?;
            channels.extend(expanded.into_iter().filter(|c| !c.hole));
        }
        Ok(channels)
    }

    #[allow(clippy::too_many_arguments)]
    fn rail_fits(
        &self,
        region_index: usize,
        candidate: &Candidate,
        length: f64,
        spec: &RailSpec,
        occupied_lands: &[Vec<Vec2>],
        o_ring_channels: &[Contour],
        owner: Option<&str>,
    ) -> bool {
        if !length.is_finite() || length + 1e-9 < spec.min_segment_length_mm {
            return false;
        }
        let land = self.rail_land_poly(candidate, length, spec, 0.0);
        let outer_half = std::slice::from_ref(&self.outer[region_index]);
        if !contained(&land, outer_half) || overlaps(&land, &self.rings[region_index].points) {
            return false;
        }
        if self
            .base_rings
            .iter()
            .any(|ring| overlaps(&land, &ring.points))
        {
            return false;
        }
        if !o_ring_channels.is_empty() {
            let inset_land = rectangle(
                candidate,
                length + 2.0 * spec.min_wall_mm,
                -(self.env.rail_inner + OFFSET_GRID_ALLOWANCE),
                self.env.outer_offset - self.settings.tolerance,
            );
            if o_ring_channels
                .iter()
                .any(|channel| overlaps(&inset_land, &channel.points))
            {
                return false;
            }
        }
        let channel = self.rail_channel_rect(candidate, length, spec);
        if remaining_wall(&channel, self.outer) + 1e-9
            < self.env.groove_inner_offset + spec.min_wall_mm
        {
            return false;
        }
        if !self.clears_keepouts(&land, owner) {
            return false;
        }
        if self
            .shell_openings
            .iter()
            .any(|opening| overlaps(&land, &opening.points))
        {
            return false;
        }
        if occupied_lands.iter().any(|other| overlaps(&land, other)) {
            return false;
        }
        true
    }

    /// Step 1 of coordinated planning: resolve pair-linked and user-authored
    /// magnetic rails first and record their lands as exclusion zones for gasket supports.
    pub(super) fn plan_user_magnetic_rails(
        &mut self,
        projected_rails: Vec<ResolvedMagneticRail>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let Some(spec) = self.magnetic_rail_spec() else {
            return Ok(());
        };
        let regions = self.rail_regions();
        let o_ring_channels = self.o_ring_channels()?;
        let mut occupied_lands: Vec<Vec<Vec2>> = Vec::new();
        let mut handled_ids: HashSet<String> = HashSet::new();
        for mut rail in projected_rails {
            let Some((region_index, (region, runs))) = regions
                .iter()
                .enumerate()
                .find(|(_, (region, _))| rail.id.starts_with(&format!("{}:", region.id)))
                .or_else(|| {
                    regions
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| {
                            let dist = self.rings[index]
                                .points
                                .iter()
                                .zip(self.rings[index].points.iter().cycle().skip(1))
                                .map(|(&a, &b)| {
                                    crate::geometry2d::point_segment_distance(rail.at, a, b)
                                })
                                .fold(f64::INFINITY, f64::min);
                            (dist, index, entry)
                        })
                        .min_by(|(a, ..), (b, ..)| a.total_cmp(b))
                        .map(|(_, index, entry)| (index, entry))
                })
            else {
                continue;
            };
            if let Some(projected_anchor) = project_anchor_on_region(region, rail.at) {
                rail.anchor = projected_anchor;
            }
            let candidate = Candidate {
                at: rail.at,
                normal: rail.normal,
                tangent: rail.tangent,
                anchor: rail.anchor,
            };
            rail.region_id = region.id.clone();
            rail.outline_key = region.key.clone();
            rail.channel_width = spec.channel_width;
            rail.pocket_depth = spec.pocket_depth;
            rail.land_width = self.rail_land_width();
            rail.lower_z_band = (self.env.parting - spec.pocket_depth, self.env.parting);
            rail.upper_z_band = (self.env.parting, self.env.parting + spec.pocket_depth);
            rail.profile = spec.profile;
            if rail.fit_error.is_none() {
                rail.fit_error = if !rail.length.is_finite() || rail.length <= 0.0 {
                    Some("Magnetic rail length must be finite and positive.".into())
                } else if rail.length + 1e-9 < spec.min_segment_length_mm {
                    Some(format!(
                        "Magnetic rail length ({:.1} mm) is shorter than the {:.1} mm minimum segment length.",
                        rail.length, spec.min_segment_length_mm
                    ))
                } else if matches!(spec.profile, MagneticRailProfile::DiscArray { .. })
                    && rail.disc_centers.is_empty()
                {
                    Some("Magnetic rail is too short to fit a circular disc pocket.".into())
                } else if !rail_on_straight_run(
                    runs,
                    rail.at,
                    rail.tangent,
                    rail.length,
                    spec.min_wall_mm,
                ) || !self.rail_fits(
                    region_index,
                    &candidate,
                    rail.length,
                    &spec,
                    &occupied_lands,
                    &o_ring_channels,
                    Some(&rail.id),
                ) {
                    Some(
                        "The reflected magnetic rail does not fit on this half; move it clear of corners, openings, and other rails."
                            .into(),
                    )
                } else {
                    None
                };
            }
            if rail.length.is_finite() && rail.length > 0.0 {
                occupied_lands.push(self.rail_land_poly(&candidate, rail.length, &spec, 0.0));
                if self.style != GasketStyle::ORing {
                    self.user_rail_exclusions.push(self.rail_land_poly(
                        &candidate,
                        rail.length,
                        &spec,
                        self.env.clearance,
                    ));
                }
            }
            handled_ids.insert(rail.id.clone());
            result.magnetic_rails.push(rail);
        }
        for anchor in self.config.magnetic_rails.iter().flatten().filter(|rail| {
            rail.placement != Some(GasketPlacement::Generated) && !handled_ids.contains(&rail.id)
        }) {
            if anchor.suppressed {
                self.suppressed_rail_ids.push(anchor.id.clone());
                if let Some((_, (region, _))) = regions
                    .iter()
                    .enumerate()
                    .find(|(_, (region, _))| region.id == anchor.region_id)
                    && let Some(candidate) = on_track(region, anchor.anchor)
                {
                    let length = anchor.length.unwrap_or(spec.min_segment_length_mm);
                    if length.is_finite() && length > 0.0 {
                        self.suppressed_rail_zones
                            .push(self.rail_land_poly(&candidate, length, &spec, 0.0));
                    }
                }
                continue;
            }
            let Some((region_index, (region, runs))) = regions
                .iter()
                .enumerate()
                .find(|(_, (region, _))| region.id == anchor.region_id)
            else {
                return Err(format!(
                    "Magnetic rail {} references unknown case region {}.",
                    anchor.id, anchor.region_id
                ));
            };
            let candidate = on_track(region, anchor.anchor).ok_or_else(|| {
                format!(
                    "Magnetic rail {} has an invalid perimeter anchor.",
                    anchor.id
                )
            })?;
            let length = anchor.length.unwrap_or(spec.min_segment_length_mm);
            let channel_center = self.rail_channel_center(&candidate, &spec);
            let disc_centers = if length.is_finite() && length > 0.0 {
                disc_centers_for(
                    channel_center,
                    candidate.tangent,
                    length,
                    spec.channel_width,
                    spec.profile,
                )
            } else {
                Vec::new()
            };
            let on_single_run = runs.iter().any(|run| {
                let a = if candidate.anchor < run.start {
                    candidate.anchor + 1.0
                } else {
                    candidate.anchor
                };
                if a < run.start - 1e-9 || a > run.end + 1e-9 || run.end <= run.start {
                    return false;
                }
                let s = (a - run.start) / (run.end - run.start) * run.span;
                let half = length / 2.0;
                s - half >= spec.min_wall_mm - 1e-6
                    && s + half <= run.span - spec.min_wall_mm + 1e-6
            });
            let fit_error = if anchor.outline_key != region.key {
                Some("Outline changed; move this magnetic rail to confirm its position.".into())
            } else if !length.is_finite() || length <= 0.0 {
                Some("Magnetic rail length must be finite and positive.".into())
            } else if length + 1e-9 < spec.min_segment_length_mm {
                Some(format!(
                    "Magnetic rail length ({length:.1} mm) is shorter than the {:.1} mm minimum segment length.",
                    spec.min_segment_length_mm
                ))
            } else if matches!(spec.profile, MagneticRailProfile::DiscArray { .. })
                && disc_centers.is_empty()
            {
                Some("Magnetic rail is too short to fit a circular disc pocket.".into())
            } else if !on_single_run
                || !self.rail_fits(
                    region_index,
                    &candidate,
                    length,
                    &spec,
                    &occupied_lands,
                    &o_ring_channels,
                    Some(&anchor.id),
                )
            {
                Some(
                    "Magnetic rail does not fit here; shorten it or move it clear of corners, openings, and other rails."
                        .into(),
                )
            } else {
                None
            };
            if length.is_finite() && length > 0.0 {
                occupied_lands.push(self.rail_land_poly(&candidate, length, &spec, 0.0));
                if self.style != GasketStyle::ORing {
                    self.user_rail_exclusions.push(self.rail_land_poly(
                        &candidate,
                        length,
                        &spec,
                        self.env.clearance,
                    ));
                }
            }
            result.magnetic_rails.push(ResolvedMagneticRail {
                id: anchor.id.clone(),
                region_id: region.id.clone(),
                outline_key: region.key.clone(),
                anchor: candidate.anchor,
                at: candidate.at,
                channel_center,
                tangent: candidate.tangent,
                normal: candidate.normal,
                length,
                channel_width: spec.channel_width,
                pocket_depth: spec.pocket_depth,
                land_width: self.rail_land_width(),
                lower_z_band: (self.env.parting - spec.pocket_depth, self.env.parting),
                upper_z_band: (self.env.parting, self.env.parting + spec.pocket_depth),
                profile: spec.profile,
                disc_centers,
                placement: Some(GasketPlacement::User),
                pair_id: None,
                mirror_axis: None,
                unlinked: anchor.unlinked,
                fit_error,
            });
        }
        Ok(())
    }

    /// Step 3 of coordinated planning: auto-fill remaining straight perimeter
    /// runs between gasket towers/pockets, keepouts, user rails, and corners.
    pub(super) fn plan_auto_magnetic_rails(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let Some(spec) = self.magnetic_rail_spec() else {
            return Ok(());
        };
        let regions = self.rail_regions();
        let o_ring_channels = self.o_ring_channels()?;
        let mut used_ids: HashSet<String> = result
            .magnetic_rails
            .iter()
            .map(|rail| rail.id.clone())
            .chain(self.suppressed_rail_ids.iter().cloned())
            .collect();
        if let (Some(hardware), Some(instance_id)) = (
            self.document.hardware.as_ref(),
            self.document.physical_instance_id.as_deref(),
        ) {
            for pair in &hardware.pairs {
                if !pair.members.iter().any(|member| member == instance_id) {
                    continue;
                }
                for feature in &pair.features {
                    if feature.kind == MechanicalFeatureKind::MagneticRail
                        && feature.members.iter().any(|member| {
                            member.instance_id == instance_id
                                && member.state == MechanicalFeatureState::Omitted
                        })
                    {
                        for member in &feature.members {
                            if member.instance_id == instance_id {
                                used_ids.insert(member.feature_id.clone());
                            }
                        }
                    }
                }
            }
        }
        let mut occupied_lands: Vec<Vec<Vec2>> = result
            .magnetic_rails
            .iter()
            .filter(|rail| rail.length.is_finite() && rail.length > 0.0)
            .map(|rail| {
                let c = Candidate {
                    at: rail.at,
                    tangent: rail.tangent,
                    normal: rail.normal,
                    anchor: rail.anchor,
                };
                self.rail_land_poly(&c, rail.length, &spec, 0.0)
            })
            .collect();

        let land_lo = self.env.rail_inner - self.env.clearance;
        let land_hi = self.env.outer_offset - self.settings.tolerance + self.env.clearance;

        let mut static_obstacles: Vec<(Vec<Vec2>, f64, f64, f64)> = Vec::new();
        if self.style != GasketStyle::ORing {
            for (_, c, length, width) in chosen {
                let pocket = self.pocket(c, *length, *width);
                let tower = rectangle(
                    c,
                    *length + 2.0 * TAB_MARGIN,
                    -self.env.front,
                    self.env.outer_offset - self.settings.tolerance,
                );
                let pad = self.env.clearance + spec.min_wall_mm;
                static_obstacles.push((pocket, land_lo, land_hi, pad));
                static_obstacles.push((tower, land_lo, land_hi, pad));
            }
        }
        for rail in &result.magnetic_rails {
            if rail.length.is_finite() && rail.length > 0.0 {
                let c = Candidate {
                    at: rail.at,
                    tangent: rail.tangent,
                    normal: rail.normal,
                    anchor: rail.anchor,
                };
                static_obstacles.push((
                    self.rail_land_poly(&c, rail.length, &spec, 0.0),
                    land_lo,
                    land_hi,
                    spec.min_wall_mm,
                ));
            }
        }
        for zone in &self.suppressed_rail_zones {
            static_obstacles.push((zone.clone(), land_lo, land_hi, spec.min_wall_mm));
        }
        for entry in self.keepouts.entries() {
            static_obstacles.push((entry.points.clone(), land_lo, land_hi, spec.min_wall_mm));
        }
        for opening in self.shell_openings {
            static_obstacles.push((opening.points.clone(), land_lo, land_hi, spec.min_wall_mm));
        }
        for ring in self.rings.iter().chain(self.base_rings.iter()) {
            static_obstacles.push((
                ring.points.clone(),
                self.env.rail_inner - 1e-6,
                land_hi,
                spec.min_wall_mm,
            ));
        }
        for opening in self.top_opening {
            static_obstacles.push((
                opening.points.clone(),
                self.env.rail_inner + OFFSET_GRID_ALLOWANCE,
                land_hi,
                spec.min_wall_mm,
            ));
        }
        for contour in &o_ring_channels {
            static_obstacles.push((
                contour.points.clone(),
                self.env.rail_inner + OFFSET_GRID_ALLOWANCE,
                land_hi,
                spec.min_wall_mm,
            ));
        }

        for (region_index, (region, runs)) in regions.iter().enumerate() {
            let mut slot = 0usize;
            for run in runs {
                let p0 = run.points[0];
                let Some(&p_end) = run.points.last() else {
                    continue;
                };
                let len = run.span;
                if len + 1e-9 < spec.min_segment_length_mm + 2.0 * spec.min_wall_mm {
                    continue;
                }
                let t = scale(sub(p_end, p0), 1.0 / len);
                let n = Vec2 { x: t.y, y: -t.x };
                let mut blocked: Vec<(f64, f64)> = Vec::new();
                for (poly, n_lo, n_hi, pad_s) in &static_obstacles {
                    if let Some((s0, s1)) = clip_polygon_to_band(poly, p0, t, n, *n_lo, *n_hi) {
                        blocked.push((s0 - *pad_s, s1 + *pad_s));
                    }
                }
                let clear =
                    subtract_intervals(vec![(spec.min_wall_mm, len - spec.min_wall_mm)], &blocked);
                for (a, b) in clear {
                    if b - a + 1e-9 < spec.min_segment_length_mm {
                        continue;
                    }
                    let Some((a_trim, b_trim)) = self.trim_interval_to_outer(
                        region_index,
                        p0,
                        t,
                        n,
                        (a, b),
                        &spec,
                        &occupied_lands,
                    ) else {
                        continue;
                    };
                    let rail_len = b_trim - a_trim;
                    if rail_len + 1e-9 < spec.min_segment_length_mm {
                        continue;
                    }
                    let s_mid = (a_trim + b_trim) / 2.0;
                    let anchor =
                        (run.start + (run.end - run.start) * (s_mid / len)).rem_euclid(1.0);
                    let candidate = Candidate {
                        at: add(p0, scale(t, s_mid)),
                        tangent: t,
                        normal: n,
                        anchor,
                    };
                    if !self.rail_fits(
                        region_index,
                        &candidate,
                        rail_len,
                        &spec,
                        &occupied_lands,
                        &o_ring_channels,
                        None,
                    ) {
                        continue;
                    }
                    let channel_center = self.rail_channel_center(&candidate, &spec);
                    let disc_centers = disc_centers_for(
                        channel_center,
                        t,
                        rail_len,
                        spec.channel_width,
                        spec.profile,
                    );
                    if matches!(spec.profile, MagneticRailProfile::DiscArray { .. })
                        && disc_centers.is_empty()
                    {
                        continue;
                    }
                    let mut id = format!("{}:rail:{slot}", region.id);
                    while !used_ids.insert(id.clone()) {
                        slot += 1;
                        id = format!("{}:rail:{slot}", region.id);
                    }
                    slot += 1;
                    occupied_lands.push(self.rail_land_poly(&candidate, rail_len, &spec, 0.0));
                    result.magnetic_rails.push(ResolvedMagneticRail {
                        id,
                        region_id: region.id.clone(),
                        outline_key: region.key.clone(),
                        anchor,
                        at: candidate.at,
                        channel_center,
                        tangent: t,
                        normal: n,
                        length: rail_len,
                        channel_width: spec.channel_width,
                        pocket_depth: spec.pocket_depth,
                        land_width: self.rail_land_width(),
                        lower_z_band: (self.env.parting - spec.pocket_depth, self.env.parting),
                        upper_z_band: (self.env.parting, self.env.parting + spec.pocket_depth),
                        profile: spec.profile,
                        disc_centers,
                        placement: Some(GasketPlacement::Generated),
                        pair_id: None,
                        mirror_axis: None,
                        unlinked: false,
                        fit_error: None,
                    });
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn trim_interval_to_outer(
        &self,
        region_index: usize,
        p0: Vec2,
        t: Vec2,
        n: Vec2,
        (a, b): (f64, f64),
        spec: &RailSpec,
        occupied_lands: &[Vec<Vec2>],
    ) -> Option<(f64, f64)> {
        let slice_ok = |s: f64| -> bool {
            let c = Candidate {
                at: add(p0, scale(t, s)),
                tangent: t,
                normal: n,
                anchor: 0.0,
            };
            let land_slice = self.rail_land_poly(&c, 0.2, spec, 0.0);
            let channel_slice = self.rail_channel_rect(&c, 0.2, spec);
            contained(&land_slice, std::slice::from_ref(&self.outer[region_index]))
                && !overlaps(&land_slice, &self.rings[region_index].points)
                && remaining_wall(&channel_slice, self.outer) + 1e-9
                    >= self.env.groove_inner_offset + spec.min_wall_mm
                && !occupied_lands
                    .iter()
                    .any(|other| overlaps(&land_slice, other))
        };
        let mut a_out = a;
        if !slice_ok(a_out) {
            let mut s = a + 0.5;
            while s <= b - spec.min_segment_length_mm && !slice_ok(s) {
                s += 0.5;
            }
            if !slice_ok(s) {
                return None;
            }
            let (mut lo, mut hi) = (s - 0.5, s);
            for _ in 0..10 {
                let mid = (lo + hi) / 2.0;
                if slice_ok(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            a_out = hi;
        }
        let mut b_out = b;
        if !slice_ok(b_out) {
            let mut s = b - 0.5;
            while s >= a_out + spec.min_segment_length_mm && !slice_ok(s) {
                s -= 0.5;
            }
            if !slice_ok(s) {
                return None;
            }
            let (mut lo, mut hi) = (s, s + 0.5);
            for _ in 0..10 {
                let mid = (lo + hi) / 2.0;
                if slice_ok(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            b_out = lo;
        }
        (b_out - a_out + 1e-9 >= spec.min_segment_length_mm).then_some((a_out, b_out))
    }

    pub(super) fn validate_magnetic_rail_layout(&self, result: &mut MechanicalAssembly) {
        if !self.is_magnetic_rails() {
            return;
        }
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            let normals: Vec<Vec2> = result
                .magnetic_rails
                .iter()
                .filter(|rail| rail.region_id == id && rail.fit_error.is_none())
                .map(|rail| rail.normal)
                .collect();
            if !has_balanced_perimeter_coverage(&normals) {
                result.diagnostics.push(case_finding(
                    format!("magnetic-rail-coverage:{id}"),
                    Severity::Error,
                    "Magnetic rails must cover opposing or at least three perimeter sides; adjust openings, gasket supports, or rail placements to restore coverage.",
                    vec![],
                ));
                result.generation_blocked = true;
            }
        }
        for rail in &result.magnetic_rails {
            if let Some(message) = &rail.fit_error {
                result.diagnostics.push(case_finding(
                    format!("magnetic-rail-fit:{}", rail.id),
                    Severity::Error,
                    message.clone(),
                    vec![rail.id.clone()],
                ));
                result.generation_blocked = true;
            }
        }
    }

    pub(super) fn build_magnetic_rail_features(
        &self,
        bottom_features: &mut Vec<CaseFeature>,
        top_features: &mut Vec<CaseFeature>,
        bottom_semantics: &mut BTreeMap<String, FeatureSemantic>,
        top_semantics: &mut BTreeMap<String, FeatureSemantic>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let Some(spec) = self.magnetic_rail_spec() else {
            return Err("Magnetic rail closure needs rail dimensions.".into());
        };
        let env = self.env;
        if env.parting + spec.pocket_depth > env.parting + env.top_height - spec.min_wall_mm + 1e-9
        {
            return Err(format!(
                "Magnetic rail pockets ({depth:.2} mm deep) need at least {wall:.1} mm of blind roof below the {top:.2} mm bezel; raise the bezel or shallow the pockets.",
                depth = spec.pocket_depth,
                wall = spec.min_wall_mm,
                top = env.parting + env.top_height,
            ));
        }
        if env.parting - spec.pocket_depth < env.floor_z + spec.min_wall_mm - 1e-9 {
            return Err(format!(
                "Magnetic rail pockets leave less than {wall:.1} mm above the case floor; deepen the floor or shallow the pockets.",
                wall = spec.min_wall_mm,
            ));
        }
        if env.outer_offset
            < env.rail_inner
                + spec.min_wall_mm
                + spec.channel_width
                + spec.min_wall_mm
                + env.groove_inner_offset
                - 1e-6
        {
            return Err(
                "Magnetic rail channel leaves insufficient wall to the alignment step groove."
                    .into(),
            );
        }
        let bottom_cnc = *part_method(self.config, "bottom") == PlateMethod::Cnc;
        let top_cnc = *part_method(self.config, "top-case") == PlateMethod::Cnc;
        for rail in &result.magnetic_rails {
            let c = Candidate {
                at: rail.at,
                tangent: rail.tangent,
                normal: rail.normal,
                anchor: rail.anchor,
            };
            bottom_features.push(CaseFeature::SupportPrism {
                id: format!("magnet-rail-land:{}", rail.id),
                points: self.rail_land_poly(&c, rail.length, &spec, 0.0),
                z: env.floor_z,
                height: env.parting - env.floor_z,
            });
            match spec.profile {
                MagneticRailProfile::Bar { end_cap } => {
                    let rounded = |is_cnc: bool| match end_cap {
                        MagneticRailEndCap::Auto => is_cnc,
                        MagneticRailEndCap::Rounded => true,
                        MagneticRailEndCap::Square => false,
                    };
                    let lower_id = format!("magnet-rail-lower:{}", rail.id);
                    bottom_semantics.insert(lower_id.clone(), FeatureSemantic::MagnetRail);
                    bottom_features.push(CaseFeature::PrismPocket {
                        id: lower_id,
                        ring: bar_channel_ring(
                            rail.channel_center,
                            rail.tangent,
                            rail.normal,
                            rail.length,
                            rail.channel_width,
                            rounded(bottom_cnc),
                        ),
                        z: env.parting - spec.pocket_depth,
                        height: spec.pocket_depth,
                    });
                    let upper_id = format!("magnet-rail-upper:{}", rail.id);
                    top_semantics.insert(upper_id.clone(), FeatureSemantic::MagnetRail);
                    top_features.push(CaseFeature::PrismPocket {
                        id: upper_id,
                        ring: bar_channel_ring(
                            rail.channel_center,
                            rail.tangent,
                            rail.normal,
                            rail.length,
                            rail.channel_width,
                            rounded(top_cnc),
                        ),
                        z: env.parting,
                        height: spec.pocket_depth,
                    });
                    let any_rounded = rounded(bottom_cnc) || rounded(top_cnc);
                    let bar_length = if any_rounded {
                        (rail.length - rail.channel_width).max(1.0)
                    } else {
                        (rail.length - 2.0 * spec.recess_clearance_mm).max(1.0)
                    };
                    let notes = if any_rounded {
                        "Opposed blind bar-magnet rail pair; square bar sized inside rounded CNC stadium channel ends."
                    } else {
                        "Opposed blind bar-magnet rail pair; bond into opposed channels with alternating polarity."
                    };
                    result
                        .generated_materials
                        .push(MechanicalMaterialSpecification {
                            adhesive_thickness: 0.0,
                            id: format!("magnet-rail:{}", rail.id),
                            feature_id: rail.id.clone(),
                            quantity: 2,
                            size: Vec3 {
                                x: bar_length,
                                y: spec.strip_width_mm,
                                z: (spec.pocket_depth - spec.recess_clearance_mm).max(0.5),
                            },
                            preset_id: None,
                            material: Some("Sintered NdFeB bar magnet".into()),
                            notes: notes.into(),
                        });
                }
                MagneticRailProfile::DiscArray { .. } => {
                    for (index, &disc_at) in rail.disc_centers.iter().enumerate() {
                        let lower_id = format!("magnet-rail-disc-lower:{}:{index}", rail.id);
                        bottom_semantics.insert(lower_id.clone(), FeatureSemantic::MagnetRail);
                        bottom_features.push(CaseFeature::RoundSeat {
                            id: lower_id,
                            at: disc_at,
                            z: env.parting - spec.pocket_depth,
                            height: spec.pocket_depth,
                            diameter: rail.channel_width,
                        });
                        let upper_id = format!("magnet-rail-disc-upper:{}:{index}", rail.id);
                        top_semantics.insert(upper_id.clone(), FeatureSemantic::MagnetRail);
                        top_features.push(CaseFeature::RoundSeat {
                            id: upper_id,
                            at: disc_at,
                            z: env.parting,
                            height: spec.pocket_depth,
                            diameter: rail.channel_width,
                        });
                    }
                    result
                        .generated_materials
                        .push(MechanicalMaterialSpecification {
                            adhesive_thickness: 0.0,
                            id: format!("magnet-rail:{}", rail.id),
                            feature_id: rail.id.clone(),
                            quantity: (rail.disc_centers.len() as u32) * 2,
                            size: Vec3 {
                                x: spec.strip_width_mm,
                                y: spec.strip_width_mm,
                                z: (spec.pocket_depth - spec.recess_clearance_mm).max(0.5),
                            },
                            preset_id: None,
                            material: Some("Sintered NdFeB disc magnet".into()),
                            notes: "Opposed blind disc-array closure magnets; bond into rail pockets with alternating polarity.".into(),
                        });
                }
            }
        }
        Ok(())
    }
}

pub(super) fn disc_centers_for(
    channel_center: Vec2,
    tangent: Vec2,
    length: f64,
    channel_width: f64,
    profile: MagneticRailProfile,
) -> Vec<Vec2> {
    match profile {
        MagneticRailProfile::Bar { .. } => Vec::new(),
        MagneticRailProfile::DiscArray { spacing_mm } => {
            if length + 1e-9 < channel_width || spacing_mm <= 1e-9 {
                return Vec::new();
            }
            let count = (((length - channel_width + 1e-9) / spacing_mm).floor() as usize) + 1;
            (0..count)
                .map(|index| {
                    let offset = (index as f64 - (count as f64 - 1.0) / 2.0) * spacing_mm;
                    add(channel_center, scale(tangent, offset))
                })
                .collect()
        }
    }
}

pub(super) fn bar_channel_ring(
    center: Vec2,
    tangent: Vec2,
    normal: Vec2,
    length: f64,
    width: f64,
    rounded: bool,
) -> ExactRing {
    // Reflection across X/Y reverses `(tangent, normal)` handedness; keep a
    // consistent left-handed basis (`tangent × normal < 0`) so semicircular
    // end-cap arcs always sweep outward with positive CCW area.
    let tangent = if tangent.x * normal.y - tangent.y * normal.x > 0.0 {
        scale(tangent, -1.0)
    } else {
        tangent
    };
    let radius = width / 2.0;
    if !rounded {
        let half = length / 2.0;
        let c_neg = sub(center, scale(tangent, half));
        let c_pos = add(center, scale(tangent, half));
        return ExactRing::from_polygon(&[
            sub(c_neg, scale(normal, radius)),
            add(c_neg, scale(normal, radius)),
            add(c_pos, scale(normal, radius)),
            sub(c_pos, scale(normal, radius)),
        ]);
    }
    let half_straight = ((length - width) / 2.0).max(0.0);
    if half_straight <= 1e-6 {
        let p0 = sub(center, scale(normal, radius));
        let p1 = add(center, scale(normal, radius));
        return ExactRing {
            start: p0,
            segments: vec![
                RingSegment::Arc {
                    end: p1,
                    center,
                    ccw: true,
                },
                RingSegment::Arc {
                    end: p0,
                    center,
                    ccw: true,
                },
            ],
        };
    }
    let c_neg = sub(center, scale(tangent, half_straight));
    let c_pos = add(center, scale(tangent, half_straight));
    let p0 = sub(c_neg, scale(normal, radius));
    let p1 = add(c_neg, scale(normal, radius));
    let p2 = add(c_pos, scale(normal, radius));
    let p3 = sub(c_pos, scale(normal, radius));
    ExactRing {
        start: p0,
        segments: vec![
            RingSegment::Arc {
                end: p1,
                center: c_neg,
                ccw: true,
            },
            RingSegment::Line { end: p2 },
            RingSegment::Arc {
                end: p3,
                center: c_pos,
                ccw: true,
            },
            RingSegment::Line { end: p0 },
        ],
    }
}

fn clip_polygon_to_band(
    poly: &[Vec2],
    p0: Vec2,
    t: Vec2,
    n: Vec2,
    n_lo: f64,
    n_hi: f64,
) -> Option<(f64, f64)> {
    if poly.len() < 3 {
        return None;
    }
    let mut pts: Vec<(f64, f64)> = poly
        .iter()
        .map(|p| {
            let d = sub(*p, p0);
            (d.x * t.x + d.y * t.y, d.x * n.x + d.y * n.y)
        })
        .collect();
    pts = clip_half_plane(pts, n_lo, true);
    if pts.is_empty() {
        return None;
    }
    pts = clip_half_plane(pts, n_hi, false);
    if pts.is_empty() {
        return None;
    }
    let s_min = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let s_max = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    Some((s_min, s_max))
}

fn clip_half_plane(pts: Vec<(f64, f64)>, bound: f64, keep_ge: bool) -> Vec<(f64, f64)> {
    let inside = |y: f64| if keep_ge { y >= bound } else { y <= bound };
    let mut out = Vec::with_capacity(pts.len() + 2);
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let a_in = inside(a.1);
        let b_in = inside(b.1);
        let interp = || {
            let denom = b.1 - a.1;
            let frac = if denom.abs() > 1e-12 {
                (bound - a.1) / denom
            } else {
                0.0
            };
            (a.0 + frac * (b.0 - a.0), bound)
        };
        match (a_in, b_in) {
            (true, true) => out.push(b),
            (true, false) => out.push(interp()),
            (false, true) => {
                out.push(interp());
                out.push(b);
            }
            (false, false) => {}
        }
    }
    out
}

fn subtract_intervals(mut base: Vec<(f64, f64)>, blocked: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if blocked.is_empty() {
        return base;
    }
    let mut sorted = blocked.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(sorted.len());
    for (s, e) in sorted {
        if e <= s {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && s <= last.1 + 1e-9
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    for (bs, be) in merged {
        let mut next = Vec::with_capacity(base.len() + 1);
        for (a, b) in base {
            if be <= a + 1e-9 || bs >= b - 1e-9 {
                next.push((a, b));
            } else {
                if bs > a + 1e-9 {
                    next.push((a, bs));
                }
                if be < b - 1e-9 {
                    next.push((be, b));
                }
            }
        }
        base = next;
    }
    base
}

fn project_anchor_on_region(region: &Region, at: Vec2) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for track in &region.tracks {
        let Some(frac) = track_fraction(track, at) else {
            continue;
        };
        let frac = frac.clamp(0.0, 1.0);
        let dist = crate::geometry2d::point_segment_distance(at, track.start, track.end);
        let anchor =
            (track.start_anchor + frac * (track.end_anchor - track.start_anchor)).clamp(0.0, 1.0);
        if best.is_none_or(|(best_dist, _)| dist < best_dist) {
            best = Some((dist, anchor));
        }
    }
    best.map(|(_, anchor)| anchor)
}

fn rail_on_straight_run(runs: &[Run], at: Vec2, tangent: Vec2, length: f64, min_wall: f64) -> bool {
    let half = length / 2.0;
    runs.iter().any(|run| {
        let Some(&p_end) = run.points.last() else {
            return false;
        };
        if run.span <= 1e-6 {
            return false;
        }
        let p0 = run.points[0];
        let t = scale(sub(p_end, p0), 1.0 / run.span);
        if (t.x * tangent.x + t.y * tangent.y).abs() < 1.0 - 1e-4 {
            return false;
        }
        let d = sub(at, p0);
        if (d.x * t.y - d.y * t.x).abs() > 0.15 {
            return false;
        }
        let s = d.x * t.x + d.y * t.y;
        s - half >= min_wall - 1e-6 && s + half <= run.span - min_wall + 1e-6
    })
}
