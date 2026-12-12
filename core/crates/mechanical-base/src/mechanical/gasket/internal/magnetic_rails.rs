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

/// Exact reason a magnetic rail candidate fails [`InternalGasket::rail_fits`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum RailFitFailure {
    TooShort { length: f64, minimum: f64 },
    OuterContainment,
    RingOverlap,
    PcbOutline,
    ORingChannel,
    RemainingWall { remaining: f64, required: f64 },
    Keepout,
    ShellOpening,
    SiblingOverlap,
}

impl RailFitFailure {
    /// Lowercase cause phrase embedded in `fit_error` sentences.
    fn describe(&self) -> String {
        match self {
            Self::TooShort { length, minimum } if !length.is_finite() => format!(
                "the rail length is not finite, below the {minimum:.1} mm minimum segment length"
            ),
            Self::TooShort { length, minimum } => format!(
                "the rail is {length:.1} mm long, below the {minimum:.1} mm minimum segment length"
            ),
            Self::OuterContainment => "the rail land leaves the case outline".into(),
            Self::RingOverlap => "the rail land crosses the board edge".into(),
            Self::PcbOutline => "the rail land overlaps the PCB outline".into(),
            Self::ORingChannel => "the rail land crosses an O-ring channel".into(),
            Self::RemainingWall {
                remaining,
                required,
            } => format!(
                "the channel leaves {remaining:.2} mm of wall, below the {required:.2} mm minimum"
            ),
            Self::Keepout => "the rail land overlaps a component keepout".into(),
            Self::ShellOpening => "the rail land overlaps a case opening".into(),
            Self::SiblingOverlap => "the rail land overlaps another magnetic rail".into(),
        }
    }
}

impl InternalGasket<'_> {
    pub(super) fn magnetic_rail_spec(&self) -> Option<RailSpec> {
        match self.closure {
            CaseClosureSpec::MagneticRails {
                strip_width_mm,
                strip_depth_mm,
                recess_clearance_mm,
                min_wall_mm,
                min_segment_length_mm,
                profile,
                ..
            } => Some(RailSpec {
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
        self.rail_fit_reason(
            region_index,
            candidate,
            length,
            spec,
            occupied_lands,
            o_ring_channels,
            owner,
        )
        .is_none()
    }

    /// Exact reason a rail candidate fails, or `None` when it fits. The
    /// predicate order and arithmetic match [`Self::rail_fits`]; only the
    /// verdict detail is new.
    #[allow(clippy::too_many_arguments)]
    fn rail_fit_reason(
        &self,
        region_index: usize,
        candidate: &Candidate,
        length: f64,
        spec: &RailSpec,
        occupied_lands: &[Vec<Vec2>],
        o_ring_channels: &[Contour],
        owner: Option<&str>,
    ) -> Option<RailFitFailure> {
        if !length.is_finite() || length + 1e-9 < spec.min_segment_length_mm {
            return Some(RailFitFailure::TooShort {
                length,
                minimum: spec.min_segment_length_mm,
            });
        }
        let land = self.rail_land_poly(candidate, length, spec, 0.0);
        let outer_half = std::slice::from_ref(&self.outer[region_index]);
        if !contained(&land, outer_half) {
            return Some(RailFitFailure::OuterContainment);
        }
        if overlaps(&land, &self.rings[region_index].points) {
            return Some(RailFitFailure::RingOverlap);
        }
        if self
            .base_rings
            .iter()
            .any(|ring| overlaps(&land, &ring.points))
        {
            return Some(RailFitFailure::PcbOutline);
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
                return Some(RailFitFailure::ORingChannel);
            }
        }
        let channel = self.rail_channel_rect(candidate, length, spec);
        let remaining = remaining_wall(&channel, self.outer);
        let required = self.env.groove_inner_offset + spec.min_wall_mm;
        if remaining + 1e-9 < required {
            return Some(RailFitFailure::RemainingWall {
                remaining,
                required,
            });
        }
        if !self.clears_keepouts(&land, owner) {
            return Some(RailFitFailure::Keepout);
        }
        if self
            .shell_openings
            .iter()
            .any(|opening| overlaps(&land, &opening.points))
        {
            return Some(RailFitFailure::ShellOpening);
        }
        if occupied_lands.iter().any(|other| overlaps(&land, other)) {
            return Some(RailFitFailure::SiblingOverlap);
        }
        None
    }

    /// Step 1 of coordinated planning: resolve pair-linked and user-authored
    /// magnetic rails first and record their lands as exclusion zones for gasket supports.
    pub(super) fn plan_user_magnetic_rails(
        &mut self,
        projected_rails: Vec<ResolvedMagneticRail>,
        suppressed_pair_rails: Vec<crate::mechanical::inputs::SuppressedPairMagneticRail>,
        remote_linked_rail_ids: Vec<String>,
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
            let inherited_error = rail.fit_error.is_some();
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
                ) {
                    Some(
                        "The reflected magnetic rail does not fit on this half (the rail leaves its straight perimeter run); move it clear of corners, openings, and other rails."
                            .into(),
                    )
                } else {
                    self.rail_fit_reason(
                        region_index,
                        &candidate,
                        rail.length,
                        &spec,
                        &occupied_lands,
                        &o_ring_channels,
                        Some(&rail.id),
                    )
                    .map(|failure| {
                        format!(
                            "The reflected magnetic rail does not fit on this half ({}); move it clear of corners, openings, and other rails.",
                            failure.describe()
                        )
                    })
                };
            }
            if !inherited_error && rail.length.is_finite() && rail.length > 0.0 {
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
        for sup in suppressed_pair_rails {
            handled_ids.insert(sup.id.clone());
            self.suppressed_rail_ids.push(sup.id);
            let length = sup.length.unwrap_or(spec.min_segment_length_mm);
            if length.is_finite() && length > 0.0 {
                let candidate = Candidate {
                    at: sup.at,
                    normal: sup.normal,
                    tangent: sup.tangent,
                    anchor: 0.0,
                };
                self.suppressed_rail_zones
                    .push(self.rail_land_poly(&candidate, length, &spec, 0.0));
            }
        }
        for id in remote_linked_rail_ids {
            handled_ids.insert(id.clone());
            if self
                .config
                .magnetic_rails
                .iter()
                .flatten()
                .any(|anchor| anchor.id == id && anchor.suppressed)
                && !self.suppressed_rail_ids.iter().any(|known| known == &id)
            {
                self.suppressed_rail_ids.push(id);
            }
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
                let fallback = regions.first().and_then(|(region, _)| {
                    on_track(region, anchor.anchor.rem_euclid(1.0))
                        .or_else(|| on_track(region, 0.5))
                });
                let candidate = fallback.unwrap_or(Candidate {
                    at: Vec2::default(),
                    tangent: Vec2 { x: 1.0, y: 0.0 },
                    normal: Vec2 { x: 0.0, y: -1.0 },
                    anchor: anchor.anchor,
                });
                let length = anchor.length.unwrap_or(spec.min_segment_length_mm);
                result.magnetic_rails.push(ResolvedMagneticRail {
                    id: anchor.id.clone(),
                    region_id: anchor.region_id.clone(),
                    outline_key: anchor.outline_key.clone(),
                    anchor: anchor.anchor,
                    at: candidate.at,
                    channel_center: self.rail_channel_center(&candidate, &spec),
                    tangent: candidate.tangent,
                    normal: candidate.normal,
                    length,
                    channel_width: spec.channel_width,
                    pocket_depth: spec.pocket_depth,
                    land_width: self.rail_land_width(),
                    lower_z_band: (self.env.parting - spec.pocket_depth, self.env.parting),
                    upper_z_band: (self.env.parting, self.env.parting + spec.pocket_depth),
                    profile: spec.profile,
                    disc_centers: Vec::new(),
                    placement: Some(GasketPlacement::User),
                    pair_id: None,
                    mirror_axis: None,
                    unlinked: anchor.unlinked,
                    fit_error: Some("Outline changed; move or remove this magnetic rail.".into()),
                });
                continue;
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
                magnetic_rail_disc_centers(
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
                let a = if candidate.anchor < run.start_anchor {
                    candidate.anchor + 1.0
                } else {
                    candidate.anchor
                };
                if a < run.start_anchor - 1e-9
                    || a > run.end_anchor + 1e-9
                    || run.end_anchor <= run.start_anchor
                {
                    return false;
                }
                let s = (a - run.start_anchor) / (run.end_anchor - run.start_anchor) * run.span;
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
            } else if !on_single_run {
                Some(
                    "Magnetic rail does not fit here (the rail leaves its straight perimeter run); shorten it or move it clear of corners, openings, and other rails."
                        .into(),
                )
            } else {
                self.rail_fit_reason(
                    region_index,
                    &candidate,
                    length,
                    &spec,
                    &occupied_lands,
                    &o_ring_channels,
                    Some(&anchor.id),
                )
                .map(|failure| {
                    format!(
                        "Magnetic rail does not fit here ({}); shorten it or move it clear of corners, openings, and other rails.",
                        failure.describe()
                    )
                })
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
            .filter(|rail| {
                rail.length.is_finite()
                    && rail.length > 0.0
                    && regions
                        .iter()
                        .any(|(region, _)| region.id == rail.region_id)
            })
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
            if rail.length.is_finite()
                && rail.length > 0.0
                && regions
                    .iter()
                    .any(|(region, _)| region.id == rail.region_id)
            {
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
                    let anchor = (run.start_anchor
                        + (run.end_anchor - run.start_anchor) * (s_mid / len))
                        .rem_euclid(1.0);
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
                    let disc_centers = magnetic_rail_disc_centers(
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

fn project_anchor_on_region(region: &Region, at: Vec2) -> Option<f64> {
    project_anchor_on_tracks(&region.tracks, at).map(|(_, anchor)| anchor)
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

#[cfg(test)]
mod tests {
    use super::super::envelope::InternalEnvelope;
    use super::super::placement;
    use super::super::state::InternalGasket;
    use super::super::tabs::PcbTab;
    use super::*;
    use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
    use crate::test_support::{self, configuration, rect_points};

    /// Synthetic single-region gasket over a 100×60 ring in an 8 mm outer
    /// case; the bottom-edge rail candidate at anchor 0.15 fits by default.
    struct RailHarness {
        document: ProjectDoc,
        config: MechanicalConfiguration,
        settings: GasketSettings,
        foam: GasketFoam,
        compression: GasketCompressionSpec,
        nominal: Vec<Contour>,
        rings: Vec<Contour>,
        base_rings: Vec<Contour>,
        outer: Vec<Contour>,
        top_opening: Vec<Contour>,
        keepouts: KeepoutMap,
        tabs: Vec<PcbTab>,
        shell_openings: Vec<CaseOpening>,
        env: InternalEnvelope,
        closure: CaseClosureSpec,
    }

    impl RailHarness {
        fn new() -> Self {
            let config = configuration("board");
            let keepouts = KeepoutMap::from_configuration(&config);
            let architecture = EnclosureArchitecture::plate_tab_gasket_default();
            let spec = GasketSpec::of(&architecture).expect("gasket architecture");
            Self {
                document: ProjectDoc::empty("doc", "Fixture"),
                config,
                settings: GasketSettings::resolve(spec),
                foam: GasketFoam::resolve(spec, &[]),
                compression: spec.compression.clone(),
                nominal: Vec::new(),
                rings: vec![test_support::rectangle(0.0, 0.0, 100.0, 60.0)],
                base_rings: Vec::new(),
                outer: vec![test_support::rectangle(-8.0, -8.0, 108.0, 68.0)],
                top_opening: Vec::new(),
                keepouts,
                tabs: Vec::new(),
                shell_openings: Vec::new(),
                env: InternalEnvelope {
                    compressed: 1.7,
                    front: 4.0,
                    o_ring_channel_offset: 0.0,
                    rail_inner: 1.0,
                    groove_inner_offset: 1.0,
                    seam: 0.0,
                    pad_inner: 2.0,
                    contact: 1.8,
                    floor_z: 0.0,
                    bottom_z: 0.0,
                    length: 0.0,
                    boss_depth: 0.0,
                    top_height: 0.0,
                    boss_radius: 0.0,
                    closure_radius: 3.0,
                    cavity_offset: 0.0,
                    outer_offset: 8.0,
                    clearance: 0.3,
                    carrier_bottom: 0.0,
                    carrier_top: 0.0,
                    parting: 0.0,
                    wall: 0.0,
                    travel_down: 0.0,
                },
                closure: CaseClosureSpec::default_screws(),
            }
        }

        fn gasket(&self) -> InternalGasket<'_> {
            InternalGasket {
                document: &self.document,
                config: &self.config,
                settings: &self.settings,
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                closure: &self.closure,
                compression: &self.compression,
                foam: &self.foam,
                nominal: &self.nominal,
                rings: &self.rings,
                base_rings: &self.base_rings,
                outer: &self.outer,
                top_opening: &self.top_opening,
                keepouts: &self.keepouts,
                closures: Vec::new(),
                user_rail_exclusions: Vec::new(),
                suppressed_rail_ids: Vec::new(),
                suppressed_rail_zones: Vec::new(),
                pcb_tabs: &self.tabs,
                shell_openings: &self.shell_openings,
                two_piece: None,
                env: &self.env,
            }
        }

        fn candidate(&self) -> Candidate {
            let region = Region {
                id: "board".into(),
                key: outline_key(&self.rings[0]),
                tracks: placement::tracks(&self.rings[0], "board"),
            };
            on_track(&region, 0.15).expect("bottom-edge candidate")
        }

        fn add_keepout(&mut self, points: Vec<Vec2>) {
            self.keepouts
                .add_with_z("part", KeepoutKind::ComponentBody, points, (-2.0, 2.0));
        }
    }

    fn rail_spec() -> RailSpec {
        RailSpec {
            strip_width_mm: 3.0,
            recess_clearance_mm: 0.1,
            min_wall_mm: 1.0,
            min_segment_length_mm: 15.0,
            profile: MagneticRailProfile::default(),
            channel_width: 3.2,
            pocket_depth: 2.1,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn reason_of(
        harness: &RailHarness,
        candidate: &Candidate,
        length: f64,
        occupied: &[Vec<Vec2>],
        o_ring: &[Contour],
    ) -> Option<RailFitFailure> {
        let gasket = harness.gasket();
        let spec = rail_spec();
        let reason = gasket.rail_fit_reason(0, candidate, length, &spec, occupied, o_ring, None);
        assert_eq!(
            gasket.rail_fits(0, candidate, length, &spec, occupied, o_ring, None),
            reason.is_none(),
            "bool wrapper matches the attributed reason"
        );
        reason
    }

    #[test]
    fn rail_fit_base_candidate_fits() {
        let harness = RailHarness::new();
        let candidate = harness.candidate();
        assert_eq!(reason_of(&harness, &candidate, 20.0, &[], &[]), None);
    }

    #[test]
    fn rail_fit_attributes_each_failure() {
        let base = RailHarness::new();
        let candidate = base.candidate();
        let empty: &[Contour] = &[];

        assert!(
            matches!(
                reason_of(&base, &candidate, 10.0, &[], empty),
                Some(RailFitFailure::TooShort { .. })
            ),
            "short rail reports TooShort"
        );
        assert!(
            matches!(
                reason_of(&base, &candidate, f64::NAN, &[], empty),
                Some(RailFitFailure::TooShort { .. })
            ),
            "non-finite length reports TooShort"
        );

        let mut outer = RailHarness::new();
        outer.outer = vec![test_support::rectangle(-8.0, -5.0, 108.0, 68.0)];
        assert_eq!(
            reason_of(&outer, &candidate, 20.0, &[], empty),
            Some(RailFitFailure::OuterContainment)
        );

        // A candidate pushed inside the ring crosses the board edge while its
        // land stays inside the case outline.
        let inside = Candidate {
            at: Vec2 { x: 48.0, y: 3.0 },
            ..candidate.clone()
        };
        assert_eq!(
            reason_of(&base, &inside, 20.0, &[], empty),
            Some(RailFitFailure::RingOverlap)
        );

        let mut pcb = RailHarness::new();
        pcb.base_rings = vec![test_support::rectangle(40.0, -6.0, 56.0, -2.0)];
        assert_eq!(
            reason_of(&pcb, &candidate, 20.0, &[], empty),
            Some(RailFitFailure::PcbOutline)
        );

        let o_ring = vec![test_support::rectangle(40.0, -6.0, 56.0, -2.0)];
        assert_eq!(
            reason_of(&base, &candidate, 20.0, &[], &o_ring),
            Some(RailFitFailure::ORingChannel)
        );

        // The outer wall 1.5 mm from the channel side clears containment but
        // misses the 2.0 mm rail minimum wall.
        let mut wall = RailHarness::new();
        wall.outer = vec![test_support::rectangle(-8.0, -8.0, 59.5, 68.0)];
        match reason_of(&wall, &candidate, 20.0, &[], empty) {
            Some(RailFitFailure::RemainingWall {
                remaining,
                required,
            }) => {
                assert!((remaining - 1.5).abs() < 1e-6, "remaining {remaining}");
                assert!((required - 2.0).abs() < 1e-9, "required {required}");
            }
            other => panic!("expected RemainingWall, got {other:?}"),
        }

        let mut keepout = RailHarness::new();
        keepout.add_keepout(rect_points(40.0, -6.0, 56.0, -2.0));
        assert_eq!(
            reason_of(&keepout, &candidate, 20.0, &[], empty),
            Some(RailFitFailure::Keepout)
        );

        let mut opening = RailHarness::new();
        opening.shell_openings = vec![CaseOpening {
            points: rect_points(40.0, -6.0, 56.0, -2.0),
            z: 0.0,
            height: 2.0,
        }];
        assert_eq!(
            reason_of(&opening, &candidate, 20.0, &[], empty),
            Some(RailFitFailure::ShellOpening)
        );

        let land = base
            .gasket()
            .rail_land_poly(&candidate, 20.0, &rail_spec(), 0.0);
        assert_eq!(
            reason_of(&base, &candidate, 20.0, &[land], empty),
            Some(RailFitFailure::SiblingOverlap)
        );
    }

    #[test]
    fn rail_fit_descriptions_name_the_cause() {
        for (failure, noun) in [
            (
                RailFitFailure::TooShort {
                    length: 10.0,
                    minimum: 15.0,
                },
                "minimum segment",
            ),
            (RailFitFailure::OuterContainment, "case outline"),
            (RailFitFailure::RingOverlap, "board edge"),
            (RailFitFailure::PcbOutline, "PCB"),
            (RailFitFailure::ORingChannel, "O-ring"),
            (
                RailFitFailure::RemainingWall {
                    remaining: 1.0,
                    required: 2.0,
                },
                "wall",
            ),
            (RailFitFailure::Keepout, "keepout"),
            (RailFitFailure::ShellOpening, "opening"),
            (RailFitFailure::SiblingOverlap, "another magnetic rail"),
        ] {
            assert!(
                failure.describe().contains(noun),
                "{failure:?} names {noun}"
            );
        }
        let short = |length| RailFitFailure::TooShort {
            length,
            minimum: 15.0,
        };
        assert_eq!(
            short(10.0).describe(),
            "the rail is 10.0 mm long, below the 15.0 mm minimum segment length"
        );
        let non_finite = short(f64::NAN).describe();
        assert_eq!(
            non_finite,
            "the rail length is not finite, below the 15.0 mm minimum segment length"
        );
        assert!(!non_finite.contains("NaN") && !non_finite.contains("here (is "));
    }
}
