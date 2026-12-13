use super::super::shared::*;
use super::constants::*;
use super::envelope::{closure_land, magnet_land};
use super::perimeter_fit::{
    build_region, check_outline_staleness, format_fit_error, nearest_ring_index,
    remaining_wall_failure, resolve_saved_track_candidate,
};
use super::placement;
use super::state::InternalGasket;
use super::tabs::{candidates, reflect};
use super::validation::remaining_wall;
use crate::compilers::shared::CompiledEnclosure;
use crate::geometry2d::{
    add, distance, overlaps, points_bounds, polygon_within_contours as contained, regular_polygon,
    scale, sub,
};
use crate::mechanical::inputs;
use crate::mechanical::types::expanded_outline;
use crate::model::*;

pub(super) type PlacedSupport = (String, Candidate, f64, f64);

struct ClosureMismatch {
    stage: u8,
    normal_err: f64,
    along_abs: f64,
    detail: String,
}

pub(super) fn magnet_pocket_dims(closure: &CaseClosureSpec) -> Option<(f64, f64, u32)> {
    match closure {
        CaseClosureSpec::Magnets {
            diameter_mm,
            depth_mm,
            min_per_half,
            ..
        } => Some((
            diameter_mm + MAGNET_POCKET_ALLOWANCE_MM,
            *depth_mm,
            *min_per_half,
        )),
        _ => None,
    }
}

pub(super) fn magnet_land_half_mm(pocket_diameter: f64, clearance: f64) -> f64 {
    pocket_diameter / 2. + MAGNET_MIN_WALL_MM + clearance
}

pub(super) fn magnet_center_at(c: &Candidate, rail_inner: f64, land_half: f64) -> Vec2 {
    add(c.at, scale(c.normal, rail_inner + land_half))
}

pub(super) fn magnet_pocket_disc_at(
    c: &Candidate,
    rail_inner: f64,
    land_half: f64,
    pocket_diameter: f64,
) -> Vec<Vec2> {
    regular_polygon(
        magnet_center_at(c, rail_inner, land_half),
        pocket_diameter / 2.,
        pocket_diameter / 2.,
        16,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn valid_closure_candidates(
    ring: &Contour,
    outer_half: &[Contour],
    base_rings: &[Contour],
    carrier: GasketCarrier,
    clearance: f64,
    tolerance: f64,
    caps: &[Vec<Vec2>],
    land_half: f64,
    land_poly: &dyn Fn(&Candidate, f64, f64) -> Vec<Vec2>,
    wall_ok: &dyn Fn(&Candidate) -> bool,
) -> Vec<Candidate> {
    let closure_ring = placement::closure_ring(ring);
    let cap_bounds: Vec<(Vec2, Vec2)> = caps.iter().map(|cap| points_bounds(cap)).collect();
    candidates(&closure_ring, land_half + 1.)
        .into_iter()
        .filter(|c| {
            let land = land_poly(c, 0., tolerance);
            if !contained(&land, outer_half)
                || overlaps(&land, &ring.points)
                || (carrier == GasketCarrier::Plate
                    && base_rings
                        .iter()
                        .any(|r| overlaps(&land_poly(c, clearance, 0.), &r.points)))
            {
                return false;
            }
            let (land_min, land_max) = points_bounds(&land);
            let hits_cap = caps
                .iter()
                .zip(cap_bounds.iter())
                .any(|(cap, (cap_min, cap_max))| {
                    land_min.x < cap_max.x
                        && land_max.x > cap_min.x
                        && land_min.y < cap_max.y
                        && land_max.y > cap_min.y
                        && overlaps(&land, cap)
                });
            !hits_cap && wall_ok(c)
        })
        .collect()
}

/// Per-closure-architecture parameters for the shared region-resolution
/// engine below..
/// Screws and magnets share the region-resolution skeleton (candidate
/// filtering, saved-mount matching, keepout filtering, slot filling) and
/// differ only in land geometry, site counts, and diagnostic labels.
struct ClosureSitePolicy<'a> {
    slot_offset: &'a dyn Fn(&str) -> f64,
    prefix_kind: &'static str,
    land_half: f64,
    hole_diameter: f64,
    /// Extra minimum site count on top of the spacing-driven count
    /// (magnet per-half minimum; `0.0` for screws).
    min_count: f64,
    too_many_label: &'static str,
    no_layout_label: &'static str,
    land_poly: &'a dyn Fn(&Candidate, f64, f64) -> Vec<Vec2>,
    center: &'a dyn Fn(&Candidate) -> Vec2,
    /// Extra per-candidate wall check (magnet pocket wall; always true
    /// for screws).
    wall_ok: &'a dyn Fn(&Candidate) -> bool,
}

/// Exact reason a gasket support candidate fails [`InternalGasket::valid_support`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SupportFitFailure {
    TopOpening,
    Keepout,
    PcbOutline,
    BoardHole,
    ClosureLand,
    MagneticRail,
    OuterContainment,
    RemainingWall { remaining: f64, required: f64 },
    WallBuffer,
}

impl SupportFitFailure {
    /// Lowercase cause phrase embedded in `fit_error` sentences.
    fn describe(&self) -> String {
        match self {
            Self::TopOpening => "the pad overlaps the top bezel opening".into(),
            Self::Keepout => "the support overlaps a component keepout".into(),
            Self::PcbOutline => "the tower overlaps the PCB outline".into(),
            Self::BoardHole => "the root overlaps a board hole".into(),
            Self::ClosureLand => "the pocket overlaps a closure land".into(),
            Self::MagneticRail => "the pocket overlaps a magnetic rail exclusion".into(),
            Self::OuterContainment => "the support leaves the case outline".into(),
            Self::RemainingWall {
                remaining,
                required,
            } => remaining_wall_failure("pocket", *remaining, *required),
            Self::WallBuffer => "the pocket's minimum-wall buffer leaves the case outline".into(),
        }
    }
}

impl InternalGasket<'_> {
    pub(super) fn clears_keepouts(&self, polygon: &[Vec2], owner: Option<&str>) -> bool {
        !self.keepouts.overlaps_excluding_owner(polygon, owner)
    }

    pub(super) fn pocket(&self, c: &Candidate, length: f64, width: f64) -> Vec<Vec2> {
        rectangle(
            c,
            length + 2. * TAB_MARGIN + 2. * self.env.clearance,
            ROOT_OVERLAP,
            self.env.pad_inner + width + TAB_MARGIN + self.env.clearance,
        )
    }

    pub(super) fn is_magnets(&self) -> bool {
        matches!(self.closure, CaseClosureSpec::Magnets { .. })
    }

    /// Whether a saved closure is fixed to its authored position: every screw
    /// closure is, and magnets only when pinned.
    fn closure_is_fixed_saved(&self, id: &str) -> bool {
        !self.is_magnets()
            || self
                .config
                .pinned_closure_mount_ids
                .as_ref()
                .is_none_or(|pinned| pinned.iter().any(|pinned| pinned == id))
    }

    pub(super) fn is_magnetic_rails(&self) -> bool {
        matches!(self.closure, CaseClosureSpec::MagneticRails { .. })
    }

    /// Magnet pocket diameter (magnet + glue/fit allowance), pocket depth,
    /// and per-half minimum site count.
    pub(super) fn magnet_pocket(&self) -> Option<(f64, f64, u32)> {
        magnet_pocket_dims(self.closure)
    }

    fn magnet_land_half(&self) -> f64 {
        let pocket_diameter = self
            .magnet_pocket()
            .map(|(diameter, _, _)| diameter)
            .unwrap_or(0.);
        magnet_land_half_mm(pocket_diameter, self.env.clearance)
    }

    pub(super) fn magnet_center(&self, c: &Candidate) -> Vec2 {
        magnet_center_at(c, self.env.rail_inner, self.magnet_land_half())
    }

    /// Closure-rail footprint for either closure architecture (screw lands or
    /// magnet rail blocks).
    pub(super) fn closure_land_poly(
        &self,
        c: &Candidate,
        extra_width: f64,
        outer_inset: f64,
    ) -> Vec<Vec2> {
        if self.is_magnets() {
            magnet_land(
                c,
                self.env,
                self.magnet_land_half(),
                extra_width,
                outer_inset,
            )
        } else {
            closure_land(c, self.env, extra_width, outer_inset)
        }
    }

    /// Evaluates one candidate closure site against a saved mount through all
    /// matcher stages in order. Returns `Ok((normal_err, along_abs, placed))`
    /// when every check passes, or `Err(ClosureMismatch)` naming the first
    /// failing stage.
    fn evaluate_closure_candidate(
        &self,
        mount: &Mount,
        c: &Candidate,
        policy: &ClosureSitePolicy<'_>,
        land_half: f64,
    ) -> Result<(f64, f64, Candidate), ClosureMismatch> {
        let max_radial_shift = self.env.outer_offset.max(land_half * 2.);
        let delta = sub(mount.at, (policy.center)(c));
        let normal_err = (delta.x * c.normal.x + delta.y * c.normal.y).abs();
        let along = delta.x * c.tangent.x + delta.y * c.tangent.y;
        let along_abs = along.abs();
        let fail = |stage: u8, detail: String| {
            Err(ClosureMismatch {
                stage,
                normal_err,
                along_abs,
                detail,
            })
        };
        if self.is_magnets() {
            let from_ring = sub(mount.at, c.at);
            if from_ring.x * c.normal.x + from_ring.y * c.normal.y <= 0. {
                return fail(
                    0,
                    "the mount lies inside the case ring instead of outboard of it".into(),
                );
            }
            if normal_err > max_radial_shift {
                return fail(
                    1,
                    format!(
                        "the mount is {normal_err:.1} mm off the magnet track (limit {max_radial_shift:.1} mm)"
                    ),
                );
            }
        } else if normal_err > 1e-2 {
            return fail(
                1,
                format!("the mount is {normal_err:.2} mm off the closure track"),
            );
        }
        if along_abs > 0.51 {
            return fail(
                2,
                format!(
                    "the mount is {along_abs:.1} mm along the track from the nearest closure site"
                ),
            );
        }
        let mut placed = c.clone();
        placed.at = add(c.at, scale(c.tangent, along));
        let land = (policy.land_poly)(&placed, 0., self.settings.tolerance);
        if !contained(&land, self.outer) {
            return fail(
                3,
                "the closure land leaves the case outline at the nearest site".into(),
            );
        }
        if !(policy.wall_ok)(&placed) {
            return fail(
                4,
                "the magnet pocket leaves too little wall at the nearest site".into(),
            );
        }
        if !self.clears_keepouts(&land, Some(&mount.id)) {
            return fail(
                5,
                "the closure land overlaps a component keepout at the nearest site".into(),
            );
        }
        Ok((normal_err, along_abs, placed))
    }

    /// Why a saved closure mount matches no current candidate site. Every
    /// candidate runs [`Self::evaluate_closure_candidate`], and the candidate
    /// that progressed furthest (ties: smaller normal error, then smaller
    /// along-track offset) names the cause.
    fn saved_closure_mismatch_detail(
        &self,
        mount: &Mount,
        available: &[Candidate],
        policy: &ClosureSitePolicy<'_>,
        land_half: f64,
    ) -> String {
        self.saved_closure_mismatch_detail_of(mount, available.iter(), policy, land_half)
    }

    /// [`Self::saved_closure_mismatch_detail`] over candidates from any number
    /// of regions, so an unresolved closure can name the best mismatch once.
    fn saved_closure_mismatch_detail_of<'a>(
        &self,
        mount: &Mount,
        candidates: impl Iterator<Item = &'a Candidate>,
        policy: &ClosureSitePolicy<'_>,
        land_half: f64,
    ) -> String {
        candidates
            .map(
                |c| match self.evaluate_closure_candidate(mount, c, policy, land_half) {
                    Err(failure) => failure,
                    Ok((normal_err, along_abs, _)) => ClosureMismatch {
                        stage: 6,
                        normal_err,
                        along_abs,
                        detail: "the mount no longer aligns with any closure site on this region"
                            .into(),
                    },
                },
            )
            .max_by(|a, b| {
                a.stage
                    .cmp(&b.stage)
                    .then_with(|| b.normal_err.total_cmp(&a.normal_err))
                    .then_with(|| b.along_abs.total_cmp(&a.along_abs))
            })
            .map_or_else(
                || "no closure sites fit the current outline, openings, and clearance".into(),
                |m| m.detail,
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_closure_region(
        &self,
        index: usize,
        available: &[Candidate],
        closures: &mut Vec<(String, Candidate)>,
        prefix: &str,
        policy: &ClosureSitePolicy<'_>,
        gap_scale: f64,
    ) -> Result<(), String> {
        let ring = &self.rings[index];
        let id = region_id(self.document, &self.config.board_id, ring, index);
        let land_half = policy.land_half;
        let saved_for_region: Vec<&Mount> = self
            .config
            .active_closure_mounts()
            .filter(|closure| {
                let m = &closure.mount;
                self.closure_is_fixed_saved(&m.id)
                    && (closure.region_id.as_deref() == Some(id.as_str())
                        || (closure.region_id.is_none()
                            && !closures.iter().any(|(id, _)| *id == m.id)
                            && available.iter().any(|c| {
                                self.evaluate_closure_candidate(m, c, policy, land_half)
                                    .is_ok()
                            })))
            })
            .map(|closure| &closure.mount)
            .collect();
        let mut fixed_in_region = 0usize;
        for mount in &saved_for_region {
            let matched = if self.is_magnets() {
                available
                    .iter()
                    .filter_map(|c| {
                        self.evaluate_closure_candidate(mount, c, policy, land_half)
                            .ok()
                    })
                    .min_by(|(na, aa, _), (nb, ab, _)| {
                        na.total_cmp(nb).then_with(|| aa.total_cmp(ab))
                    })
                    .map(|(_, _, placed)| placed)
            } else {
                available
                    .iter()
                    .filter_map(|c| {
                        self.evaluate_closure_candidate(mount, c, policy, land_half)
                            .ok()
                    })
                    .next()
                    .map(|(_, _, placed)| placed)
            };
            let Some(candidate) = matched else {
                let detail =
                    self.saved_closure_mismatch_detail(mount, available, policy, land_half);
                return Err(format!(
                    "Closure {} no longer fits its fixed position ({detail}); move it explicitly or change the hardware/clearance.",
                    mount.id
                ));
            };
            closures.push((mount.id.clone(), candidate));
            fixed_in_region += 1;
        }
        if !self.is_magnets() && fixed_in_region > 0 {
            return Ok(());
        }
        let (_, perimeter) = ring_edges(ring);
        // Site pairs keep opposite rails balanced; magnetic closure honors
        // its per-half minimum on top of the spacing-driven count.
        let closure_count = ((perimeter / (2. * CLOSURE_SPACING_MM)).ceil() * 2.)
            .max(4.)
            .max(policy.min_count) as usize;
        if closure_count > MAX_AUTOMATIC_CLOSURES {
            return Err(format!(
                "Case region {id} needs more than {MAX_AUTOMATIC_CLOSURES} automatic {}; split the case into smaller regions.",
                policy.too_many_label
            ));
        }
        let remaining = closure_count.saturating_sub(fixed_in_region);
        if remaining == 0 {
            return Ok(());
        }
        let clear_extra = if self.is_magnets() {
            self.env.clearance.max(1.)
        } else {
            1.
        };
        let tab_pockets: Vec<(Vec<Vec2>, (Vec2, Vec2))> = self
            .pcb_tabs
            .iter()
            .map(|tab| {
                let pocket = self.tab_fit_pocket(&tab.candidate, tab.length, tab.width);
                let bounds = points_bounds(&pocket);
                (pocket, bounds)
            })
            .collect();
        let mut available: Vec<_> = available
            .iter()
            .cloned()
            .filter_map(|candidate| {
                let land = (policy.land_poly)(&candidate, 0., self.settings.tolerance);
                if !self.clears_keepouts(&land, None) {
                    return None;
                }
                if !tab_pockets.is_empty() {
                    let fit_land = (policy.land_poly)(&candidate, self.env.clearance, 0.);
                    let (fit_min, fit_max) = points_bounds(&fit_land);
                    let hits_pocket = tab_pockets.iter().any(|(pocket, (min, max))| {
                        fit_min.x < max.x
                            && fit_max.x > min.x
                            && fit_min.y < max.y
                            && fit_max.y > min.y
                            && overlaps(&fit_land, pocket)
                    });
                    if hits_pocket {
                        return None;
                    }
                }
                let expanded_land = (policy.land_poly)(&candidate, clear_extra, 0.);
                Some((candidate, expanded_land))
            })
            .collect();
        let end_search_radius = if closure_count == 4 {
            f64::INFINITY
        } else {
            CLOSURE_END_PREFERENCE_MM
        };
        let minimum_anchor_gap = (0.5 * gap_scale) / closure_count as f64;
        // Prune against each selected land once, retaining the original
        // candidate order and the exact contact test for every remaining site.
        let clear_land =
            |available: &mut Vec<(Candidate, Vec<Vec2>)>, other_id: &str, other: &Candidate| {
                let same_region = other_id.starts_with(prefix);
                let occupied = (policy.land_poly)(other, clear_extra, 0.);
                available.retain(|(candidate, land)| {
                    !(same_region
                        && anchor_distance(candidate.anchor, other.anchor) < minimum_anchor_gap
                        || overlaps(land, &occupied))
                });
            };
        for (id, candidate) in closures.iter() {
            clear_land(&mut available, id, candidate);
        }
        let closure_ring = placement::closure_ring(ring);
        let placement = placement::ClosurePlacement::new(&closure_ring);
        let mut next_slot = 0usize;
        for step in 0..remaining {
            while closures
                .iter()
                .any(|(existing, _)| *existing == format!("{prefix}{next_slot}"))
            {
                next_slot += 1;
            }
            let target = ((next_slot % closure_count) as f64 + (policy.slot_offset)(&id))
                / closure_count as f64;
            let candidate = placement
                .select(
                    available.iter().map(|(candidate, _)| candidate),
                    land_half + 1.,
                    target,
                    end_search_radius,
                )
                .ok_or_else(|| {
                    format!(
                        "No independent {} fits {id}; increase perimeter clearance or move openings.",
                        policy.no_layout_label
                    )
                })?;
            let id = format!("{prefix}{next_slot}");
            next_slot += 1;
            if step + 1 < remaining {
                clear_land(&mut available, &id, &candidate);
            }
            closures.push((id, candidate));
        }
        Ok(())
    }

    fn resolve_closures_with_policy(
        &self,
        caps: &[Vec<Vec2>],
        out: &mut CompiledEnclosure,
        policy: &ClosureSitePolicy<'_>,
    ) -> Result<Vec<(String, Candidate)>, String> {
        // Test containment against each region's own outer half only: the
        // candidate ring already traces `rings[index]`, so other halves can
        // never contain its lands. The candidates do not depend on the slot
        // offset, so they are computed once and published before any saved
        // closure is matched: a closure that no longer fits still leaves the
        // placement editor eligible sites to snap it back onto.
        let available_by_region: Vec<Vec<Candidate>> = self
            .rings
            .iter()
            .zip(self.outer)
            .map(|(ring, outer_half)| {
                valid_closure_candidates(
                    ring,
                    std::slice::from_ref(outer_half),
                    self.base_rings,
                    self.carrier,
                    self.env.clearance,
                    self.settings.tolerance,
                    caps,
                    policy.land_half,
                    policy.land_poly,
                    policy.wall_ok,
                )
            })
            .collect();
        out.gasket_outputs
            .get_or_insert_with(Default::default)
            .closure_sites = available_by_region
            .iter()
            .enumerate()
            .flat_map(|(index, available)| {
                let region = region_id(
                    self.document,
                    &self.config.board_id,
                    &self.rings[index],
                    index,
                );
                available.iter().map(move |c| MechanicalClosureSite {
                    region_id: region.clone(),
                    center: (policy.center)(c),
                    tangent: c.tangent,
                    normal: c.normal,
                })
            })
            .collect();
        let mut closures: Vec<(String, Candidate)> = vec![];
        // The region each resolved closure belongs to, parallel to `closures`.
        let mut closure_regions: Vec<String> = vec![];
        for (index, available) in available_by_region.iter().enumerate() {
            let ring = &self.rings[index];
            let id = region_id(self.document, &self.config.board_id, ring, index);
            let prefix = format!("{}:{id}:", policy.prefix_kind);
            let base = (policy.slot_offset)(&id);
            let mut failure: Option<String> = None;
            'search: for gap_scale in [1.0, 0.5] {
                for offset in [base, base + 0.5, base + 0.25, base + 0.75] {
                    let shadow = ClosureSitePolicy {
                        slot_offset: &|_: &str| offset,
                        ..*policy
                    };
                    let checkpoint = closures.len();
                    match self.resolve_closure_region(
                        index,
                        available,
                        &mut closures,
                        &prefix,
                        &shadow,
                        gap_scale,
                    ) {
                        Ok(()) => {
                            failure = None;
                            break 'search;
                        }
                        Err(err) => {
                            closures.truncate(checkpoint);
                            failure = Some(err);
                        }
                    }
                }
            }
            if let Some(err) = failure {
                return Err(err);
            }
            closure_regions.resize(closures.len(), id);
        }
        if let Some(closure) = self
            .config
            .active_closure_mounts()
            .filter(|closure| self.closure_is_fixed_saved(&closure.mount.id))
            .find(|closure| {
                if closure.region_id.is_some() {
                    !closures.iter().any(|(id, _)| *id == closure.mount.id)
                } else {
                    // A region-less closure is resolved when a region accepts
                    // it. A generated site can reuse its id, so test the mount
                    // against the published candidates instead of the ids.
                    !available_by_region.iter().any(|available| {
                        available.iter().any(|candidate| {
                            self.evaluate_closure_candidate(
                                &closure.mount,
                                candidate,
                                policy,
                                policy.land_half,
                            )
                            .is_ok()
                        })
                    })
                }
            })
        {
            if closure.region_id.is_some() {
                return Err("An established closure references an unresolved case region; explicitly convert or reset closures.".into());
            }
            // A fixed saved closure that matches no region is a fixed-position
            // failure, not an unplaced hand-added closure: name the mismatch so
            // the user knows to move it rather than re-place it from scratch.
            let detail = self.saved_closure_mismatch_detail_of(
                &closure.mount,
                available_by_region.iter().flatten(),
                policy,
                policy.land_half,
            );
            return Err(format!(
                "Closure {} no longer fits its fixed position ({detail}); move it explicitly or change the hardware/clearance.",
                closure.mount.id
            ));
        }
        for (index, (id, c)) in closures.iter().enumerate() {
            if closures[..index].iter().any(|(other_id, other)| {
                id == other_id
                    || overlaps(
                        &(policy.land_poly)(c, self.env.clearance, 0.),
                        &(policy.land_poly)(other, self.env.clearance, 0.),
                    )
            }) {
                return Err(format!("Closure {id} conflicts with another closure land."));
            }
        }
        let kind = if self.is_magnets() {
            ClosureMountKind::Magnet
        } else {
            ClosureMountKind::GasketScrew
        };
        out.suggested_mounts = Some(
            closures
                .iter()
                .zip(closure_regions)
                .map(|((id, c), region)| {
                    let at = if self.is_magnets() {
                        (policy.center)(c)
                    } else {
                        self.config
                            .closure_mounts
                            .iter()
                            .flatten()
                            .find(|closure| closure.mount.id == *id)
                            .map_or_else(|| (policy.center)(c), |closure| closure.mount.at)
                    };
                    ClosureMount {
                        kind,
                        region_id: Some(region),
                        mount: Mount {
                            id: id.clone(),
                            at,
                            kind: MountKind::Hole,
                            hole_diameter: policy.hole_diameter,
                            boss_diameter: Some(2. * policy.land_half),
                            height: None,
                        },
                    }
                })
                .collect(),
        );
        Ok(closures)
    }

    pub(super) fn resolve_closures(
        &mut self,
        caps: &[Vec<Vec2>],
        slot_offset: &dyn Fn(&str) -> f64,
        out: &mut CompiledEnclosure,
    ) -> Result<(), String> {
        if self.is_magnetic_rails() {
            self.closures.clear();
            out.suggested_mounts = Some(Vec::new());
            out.gasket_outputs
                .get_or_insert_with(Default::default)
                .closure_sites
                .clear();
            return Ok(());
        }
        self.closures = if self.is_magnets() {
            let Some((pocket_diameter, _, min_per_half)) = self.magnet_pocket() else {
                return Err("Magnetic closure needs magnet dimensions.".into());
            };
            let land_half = self.magnet_land_half();
            let policy = ClosureSitePolicy {
                slot_offset,
                prefix_kind: "magnet",
                land_half,
                hole_diameter: pocket_diameter,
                min_count: min_per_half as f64,
                too_many_label: "magnet sites",
                no_layout_label: "magnet layout",
                land_poly: &|c, extra, tol| self.closure_land_poly(c, extra, tol),
                center: &|c| self.magnet_center(c),
                wall_ok: &|c| {
                    let disc =
                        magnet_pocket_disc_at(c, self.env.rail_inner, land_half, pocket_diameter);
                    remaining_wall(&disc, self.outer) + 1e-9
                        >= self.env.groove_inner_offset + MAGNET_MIN_WALL_MM
                },
            };
            self.resolve_closures_with_policy(caps, out, &policy)?
        } else {
            let env = self.env;
            let policy = ClosureSitePolicy {
                slot_offset,
                prefix_kind: "closure",
                land_half: env.closure_radius,
                hole_diameter: self.settings.hardware.hole_diameter,
                min_count: 0.0,
                too_many_label: "closure screws",
                no_layout_label: "closure layout",
                land_poly: &|c, extra, tol| closure_land(c, env, extra, tol),
                center: &|c| add(c.at, scale(c.normal, env.front + env.closure_radius)),
                wall_ok: &|_| true,
            };
            self.resolve_closures_with_policy(caps, out, &policy)?
        };
        Ok(())
    }
    fn valid_support(
        &self,
        candidate: &Candidate,
        length: f64,
        width: f64,
        owner: Option<&str>,
    ) -> bool {
        self.valid_support_reason(candidate, length, width, owner)
            .is_none()
    }

    fn tab_fit_pocket(&self, candidate: &Candidate, length: f64, width: f64) -> Vec<Vec2> {
        let clearance = self.env.clearance;
        let pocket_outer = self.env.pad_inner + width + TAB_MARGIN + clearance;
        rectangle(
            candidate,
            length + 2. * TAB_MARGIN + 2. * clearance + 1.,
            ROOT_OVERLAP,
            pocket_outer,
        )
    }

    /// Exact reason a support candidate fails, or `None` when it fits. The
    /// predicate order and arithmetic match [`Self::valid_support`]; only the
    /// verdict detail is new.
    fn valid_support_reason(
        &self,
        candidate: &Candidate,
        length: f64,
        width: f64,
        owner: Option<&str>,
    ) -> Option<SupportFitFailure> {
        let clearance = self.env.clearance;
        let tab_outer = self.env.pad_inner + width + TAB_MARGIN;
        let pocket_outer = tab_outer + clearance;
        let pocket = self.tab_fit_pocket(candidate, length, width);
        // Cheap bounds/keepout rejections run before any `i_overlay`
        // containment: every predicate below is pure, so reordering the
        // conjunction only skips work, never changes the verdict.
        let pad = gasket_pad_footprint(
            candidate.at,
            candidate.tangent,
            candidate.normal,
            length,
            width,
            self.env.pad_inner,
        );
        if self
            .top_opening
            .iter()
            .any(|opening| overlaps(&pad, &opening.points))
        {
            return Some(SupportFitFailure::TopOpening);
        }
        if !self.clears_keepouts(&pocket, owner) {
            return Some(SupportFitFailure::Keepout);
        }
        // The tower extends beyond the pad pocket to meet the case wall.
        // Check its full reach so concave outlines cannot put an opposite
        // edge of the floating assembly inside the tower.
        let outward = rectangle(
            candidate,
            length + 2. * TAB_MARGIN + 2. * clearance + 1.,
            -self.env.front,
            pocket_outer.max(self.env.outer_offset),
        );
        let root = rectangle(candidate, length + 2. * TAB_MARGIN, ROOT_OVERLAP, tab_outer);
        let tower = rectangle(
            candidate,
            length + 2. * TAB_MARGIN,
            -self.env.front,
            self.env.outer_offset - self.settings.tolerance,
        );
        if !self.clears_keepouts(&tower, owner) {
            return Some(SupportFitFailure::Keepout);
        }
        if self
            .base_rings
            .iter()
            .any(|r| overlaps(&outward, &r.points))
        {
            return Some(SupportFitFailure::PcbOutline);
        }
        if self
            .nominal
            .iter()
            .filter(|c| c.hole)
            .any(|hole| overlaps(&root, &hole.points))
        {
            return Some(SupportFitFailure::BoardHole);
        }
        if self
            .closures
            .iter()
            .any(|(_, c)| overlaps(&pocket, &self.closure_land_poly(c, clearance, 0.)))
        {
            return Some(SupportFitFailure::ClosureLand);
        }
        if self
            .user_rail_exclusions
            .iter()
            .any(|zone| overlaps(&pocket, zone) || overlaps(&tower, zone))
        {
            return Some(SupportFitFailure::MagneticRail);
        }
        if !(contained(&root, self.outer) && contained(&tower, self.outer)) {
            return Some(SupportFitFailure::OuterContainment);
        }
        let remaining = remaining_wall(&pocket, self.outer);
        let required = self.settings.minimum_wall + self.settings.tolerance;
        if remaining + 1e-9 < required {
            return Some(SupportFitFailure::RemainingWall {
                remaining,
                required,
            });
        }
        // The pocket is a true rectangle, so the wall offset expands
        // analytically; the boolean offset remains as a fallback.
        let wall = self.settings.minimum_wall + self.settings.tolerance;
        let fits = match super::envelope::expand_rectangle(&pocket, wall) {
            Some(buffered) => contained(&buffered, self.outer),
            None => expanded_outline(
                &[Contour {
                    points: pocket.clone(),
                    hole: false,
                }],
                wall,
                self.document.revision,
            )
            .is_ok_and(|contours| contours.iter().all(|c| contained(&c.points, self.outer))),
        };
        (!fits).then_some(SupportFitFailure::WallBuffer)
    }

    fn resolve_slot(
        &self,
        region: &Region,
        planned: &mut std::vec::IntoIter<(Candidate, f64)>,
        chosen: &mut Vec<PlacedSupport>,
        slot: usize,
        out: &mut CompiledEnclosure,
    ) -> Result<(), String> {
        let foam = self.foam;
        let automatic = foam.auto_size;
        let support_id = format!("{}:{slot}", region.id);
        let saved = foam
            .supports
            .iter()
            .find(|s| s.id == support_id && s.placement != Some(GasketPlacement::Generated));
        let width = saved.and_then(|s| s.width).unwrap_or(foam.width);
        // A placeholder at a fallback anchor or a support without usable
        // dimensions occupies no real track span, so it must not reserve space
        // in `chosen` and blame valid neighbors for overlapping it.
        let mut occupies_track = true;
        let (candidate, length, mut fit_error) = if let Some(saved) = saved {
            let length = saved.length.unwrap_or(foam.length);
            // An invalid saved anchor degrades to an editable `fit_error` at a
            // fallback track position (matching the magnetic rail path) instead
            // of failing the entire assembly resolution.
            let (c, anchor_error) = resolve_saved_track_candidate(
                region,
                saved.anchor,
                &format!("Support {support_id}"),
            )?;
            occupies_track = anchor_error.is_none()
                && length.is_finite()
                && width.is_finite()
                && length > 0.
                && width > 0.;
            let error = anchor_error.or_else(|| {
                if let Some(msg) = check_outline_staleness(
                    Some(&saved.region_id),
                    &saved.outline_key,
                    region,
                    "gasket",
                ) {
                    Some(msg)
                } else if !length.is_finite() || !width.is_finite() {
                    Some("Gasket dimensions must be finite.".to_string())
                } else if length <= 0. || width <= 0. {
                    Some("Gasket length and width must be positive.".to_string())
                } else if let Some(failure) = self.valid_support_reason(&c, length, width, None) {
                    Some(format_fit_error(
                        "Gasket does not fit here",
                        &failure.describe(),
                        "shorten it or move it clear of corners, closures and other supports.",
                    ))
                } else if chosen.iter().any(|(_, other, other_length, other_width)| {
                    overlaps(
                        &self.pocket(&c, length, width),
                        &self.pocket(other, *other_length, *other_width),
                    )
                }) {
                    Some("Gasket overlaps another support; shorten or move it.".to_string())
                } else {
                    None
                }
            });
            (c, length, error)
        } else {
            match planned.next() {
                Some((c, length)) => (c, length, None),
                None => {
                    occupies_track = false;
                    let occupied: Vec<_> = out
                        .gasket_outputs
                        .as_ref()
                        .map_or(&[][..], |g| g.supports.as_slice())
                        .iter()
                        .filter(|support| support.region_id == region.id)
                        .map(|support| compass_side(support.normal))
                        .collect();
                    let target_side = (0..4)
                        .min_by_key(|s| occupied.iter().filter(|other| *other == s).count())
                        .unwrap_or(0);
                    region
                        .tracks
                        .iter()
                        .filter_map(|track| {
                            on_track(region, (track.start_anchor + track.end_anchor) / 2.)
                        })
                        .find(|c| compass_side(c.normal) == target_side)
                        .or_else(|| on_track(region, 0.5))
                        .map(|candidate| {
                            (
                                candidate,
                                if automatic {
                                    crate::mechanical::rules::MIN_GASKET_SUPPORT_LENGTH_MM
                                } else {
                                    foam.length
                                },
                                Some("No clear support fits this count; reduce the count or adjust the gasket, openings or closures.".into()),
                            )
                        })
                        .ok_or_else(|| format!("No gasket support position fits {support_id}"))?
                }
            }
        };
        if !length.is_finite() || !width.is_finite() {
            fit_error = Some("Gasket dimensions must be finite.".into());
            occupies_track = false;
        }
        out.gasket_outputs
            .get_or_insert_with(Default::default)
            .supports
            .push(MechanicalGasketSupport {
                fit_error,
                placement: Some(if saved.is_some() {
                    GasketPlacement::User
                } else {
                    GasketPlacement::Generated
                }),
                id: support_id.clone(),
                region_id: region.id.clone(),
                outline_key: region.key.clone(),
                anchor: candidate.anchor,
                at: candidate.at,
                tangent: candidate.tangent,
                normal: candidate.normal,
                length,
                width,
                z: self.env.contact,
                thickness: self.env.compressed,
                pair_id: None,
                mirror_axis: None,
                unlinked: saved.is_some_and(|s| s.unlinked),
            });
        if occupies_track {
            chosen.push((support_id, candidate, length, width));
        }
        Ok(())
    }

    fn plan_region(
        &self,
        index: usize,
        chosen: &mut Vec<PlacedSupport>,
        out: &mut CompiledEnclosure,
    ) -> Result<(), String> {
        let foam = self.foam;
        let settings = self.settings;
        let ring = &self.rings[index];
        let automatic = foam.auto_size;
        let automatic_count = settings.auto_count;
        // Editing tracks cover the entire perimeter. Fit is a separate result.
        let region = build_region(self.document, &self.config.board_id, ring, index);
        let id = region.id.clone();
        let prefix = format!("{id}:");
        let linked: Vec<_> = out
            .gasket_outputs
            .as_ref()
            .map_or(&[][..], |g| g.supports.as_slice())
            .iter()
            .filter(|support| support.region_id == id && support.pair_id.is_some())
            .filter_map(|support| {
                chosen
                    .iter()
                    .find(|(chosen_id, ..)| chosen_id == &support.id)
                    .map(|(chosen_id, candidate, _, _)| (chosen_id.as_str(), candidate.clone()))
            })
            .collect();
        // A linked support retains its member ID after being assigned to a
        // different region. Its suffix still reserves that region's slot.
        let slot_of = |id: &str| {
            id.rsplit_once(':')
                .and_then(|(_, n)| n.parse::<usize>().ok())
        };
        let linked_slots: Vec<_> = linked.iter().filter_map(|(id, _)| slot_of(id)).collect();
        let local: Vec<_> = foam
            .supports
            .iter()
            .filter(|s| {
                s.region_id == id
                    && s.placement != Some(GasketPlacement::Generated)
                    && !is_pcb_tab_support_id(&s.id)
            })
            .filter(|s| !slot_of(&s.id).is_some_and(|slot| linked_slots.contains(&slot)))
            .filter_map(|s| on_track(&region, s.anchor).map(|c| (s, c)))
            .collect();
        let pinned: Vec<_> = local
            .iter()
            .map(|(support, c)| (support.id.as_str(), c.clone()))
            .chain(linked)
            .collect();
        let lengths: Vec<f64> = if automatic {
            crate::mechanical::rules::STANDARD_GASKET_SUPPORT_LENGTHS_MM.to_vec()
        } else {
            vec![foam.length]
        };
        let base_margin = TAB_MARGIN + self.env.clearance + 1.;
        let budget =
            (!automatic_count).then_some(settings.support_count.saturating_sub(pinned.len()));
        let pinned_candidates: Vec<_> = pinned.iter().map(|(_, c)| c.clone()).collect();
        let plan_with_margins = |margins: (f64, f64)| {
            placement::plan(
                &region,
                budget,
                &lengths,
                margins,
                &pinned_candidates,
                |c, length, planned| {
                    let pocket = self.pocket(c, length, foam.width);
                    self.valid_support(c, length, foam.width, None)
                        && !local.iter().any(|(s, other)| {
                            overlaps(
                                &pocket,
                                &self.pocket(
                                    other,
                                    s.length.unwrap_or(foam.length),
                                    s.width.unwrap_or(foam.width),
                                ),
                            )
                        })
                        && !chosen.iter().any(|(_, other, other_length, other_width)| {
                            overlaps(&pocket, &self.pocket(other, *other_length, *other_width))
                        })
                        && !planned.iter().any(|(other, other_length)| {
                            overlaps(&pocket, &self.pocket(other, *other_length, foam.width))
                        })
                        && self
                            .document
                            .layouts
                            .iter()
                            .filter_map(|l| l.mirror_link.as_ref().map(|link| (l, link)))
                            .filter(|(l, link)| l.id == id || link.source_id == id)
                            .all(|(_, link)| {
                                self.valid_support(
                                    &reflect(c, link.axis_x),
                                    length,
                                    foam.width,
                                    None,
                                )
                            })
                },
            )
        };
        let plan = if self.style != GasketStyle::ORing
            && automatic
            && let Some(spec) = self.magnetic_rail_spec()
        {
            // Reserve run end space for a magnetic rail when auto-sizing
            // discrete gasket tabs, stepping down from both ends to one end
            // before dropping rail reservation.
            let rail_margin = base_margin.max(
                spec.min_segment_length_mm
                    + 2.0 * spec.min_wall_mm
                    + TAB_MARGIN
                    + 2.0 * self.env.clearance,
            );
            [
                (rail_margin, rail_margin),
                (base_margin, rail_margin),
                (rail_margin, base_margin),
            ]
            .into_iter()
            .map(plan_with_margins)
            .find(|planned| {
                let normals: Vec<Vec2> = pinned_candidates
                    .iter()
                    .chain(planned.iter().map(|(c, _)| c))
                    .map(|c| c.normal)
                    .collect();
                has_balanced_perimeter_coverage(&normals)
            })
            .unwrap_or_else(|| plan_with_margins((base_margin, base_margin)))
        } else {
            plan_with_margins((base_margin, base_margin))
        };
        let slots: Vec<usize> = if automatic_count {
            let mut taken: Vec<usize> = local
                .iter()
                .filter_map(|(support, _)| support.id.strip_prefix(&prefix)?.parse().ok())
                .chain(linked_slots.iter().copied())
                .filter(|slot| *slot < MAX_SUPPORTS)
                .collect();
            let mut slot = 0;
            for _ in &plan {
                while taken.contains(&slot) {
                    slot += 1;
                }
                taken.push(slot);
                slot += 1;
            }
            taken
        } else {
            (0..settings.support_count).collect()
        };
        // Pinned slots first; the index tie-break keeps each group's plan order.
        let mut indexed = slots.into_iter().enumerate().collect::<Vec<_>>();
        indexed.sort_unstable_by_key(|(index, slot)| {
            (
                !foam.supports.iter().any(|s| {
                    s.id == format!("{prefix}{slot}")
                        && s.placement != Some(GasketPlacement::Generated)
                }),
                *index,
            )
        });
        let mut planned = plan.into_iter();
        for (_, slot) in indexed {
            if !linked_slots.contains(&slot)
                && !chosen
                    .iter()
                    .any(|(id, ..)| *id == format!("{prefix}{slot}"))
            {
                self.resolve_slot(&region, &mut planned, chosen, slot, out)?;
            }
        }
        out.gasket_outputs
            .get_or_insert_with(Default::default)
            .tracks
            .extend(region.tracks);
        Ok(())
    }

    /// Suspension points for a PCB-carried gasket come straight from the
    /// resolved or synthesized tabs: each contact pad becomes one support, and
    /// pair-projected plate-tab supports do not apply (tabs mirror as parts).
    fn plan_pcb_tabs(&self, out: &mut CompiledEnclosure) -> Result<Vec<PlacedSupport>, String> {
        let gasket_out = out.gasket_outputs.get_or_insert_with(Default::default);
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            gasket_out.tracks.extend(placement::tracks(ring, &id));
        }
        let mut chosen = Vec::new();
        for tab in self.pcb_tabs {
            let Some(ring) = self.rings.get(tab.region) else {
                return Err(format!(
                    "Gasket tab {} references a missing PCB region.",
                    tab.tab_id
                ));
            };
            let id = region_id(self.document, &self.config.board_id, ring, tab.region);
            let key = outline_key(ring);
            let fit_error = if !tab.length.is_finite() || !tab.width.is_finite() {
                Some("Gasket dimensions must be finite.".to_string())
            } else if let Some(failure) = self.valid_support_reason(
                &tab.candidate,
                tab.length,
                tab.width,
                tab.part_id.as_deref(),
            ) {
                Some(format_fit_error(
                    "Gasket tab pocket does not fit here",
                    &failure.describe(),
                    "move the tab clear of corners, closures, and other tabs.",
                ))
            } else if chosen.iter().any(|(_, other, other_length, other_width)| {
                overlaps(
                    &self.pocket(&tab.candidate, tab.length, tab.width),
                    &self.pocket(other, *other_length, *other_width),
                )
            }) {
                Some(
                    "Gasket tab pocket overlaps another tab; move the tab clear of corners, closures, and other tabs."
                        .to_string(),
                )
            } else {
                None
            };
            let support_id = format!("{}:{}", id, tab.tab_id);
            gasket_out.supports.push(MechanicalGasketSupport {
                fit_error,
                placement: Some(if tab.synthesized {
                    GasketPlacement::Generated
                } else {
                    GasketPlacement::User
                }),
                id: support_id.clone(),
                region_id: id,
                outline_key: key,
                anchor: tab.candidate.anchor,
                at: tab.candidate.at,
                tangent: tab.candidate.tangent,
                normal: tab.candidate.normal,
                length: tab.length,
                width: tab.width,
                z: self.env.contact,
                thickness: self.env.compressed,
                pair_id: None,
                mirror_axis: None,
                unlinked: false,
            });
            chosen.push((support_id, tab.candidate.clone(), tab.length, tab.width));
        }
        gasket_out
            .supports
            .sort_unstable_by(|a, b| a.region_id.cmp(&b.region_id).then_with(|| a.id.cmp(&b.id)));
        Ok(chosen)
    }

    pub(super) fn resolve_support_layout(
        &self,
        projected: &[MechanicalGasketSupport],
        out: &mut CompiledEnclosure,
    ) -> Result<Vec<PlacedSupport>, String> {
        let mut chosen = self.plan_supports(projected, out)?;
        self.reconcile_mirrors(&mut chosen, out)?;
        self.plan_auto_magnetic_rails(&chosen, out)?;
        self.validate_layout(&chosen, out);
        Ok(chosen)
    }

    fn plan_supports(
        &self,
        projected: &[MechanicalGasketSupport],
        out: &mut CompiledEnclosure,
    ) -> Result<Vec<PlacedSupport>, String> {
        if self.carrier == GasketCarrier::Pcb {
            let _ = projected;
            return self.plan_pcb_tabs(out);
        }
        let mut chosen = Vec::new();
        for mut support in projected.iter().cloned() {
            // PCB-tab supports belong to GasketCarrier::Pcb; ignore them when
            // resolving Plate tabs so switching Pcb -> Plate never traps saved
            // PCB-tab supports in an unrecoverable error.
            if is_pcb_tab_support_id(&support.id) {
                continue;
            }
            // Pinned pair placements participate in planning from the start,
            // so generated neighbors and local anchors see their actual footprint.
            let limit = if self.settings.auto_count {
                MAX_SUPPORTS
            } else {
                self.settings.support_count
            };
            let region = self
                .rings
                .iter()
                .enumerate()
                .find_map(|(index, ring)| {
                    let id = region_id(self.document, &self.config.board_id, ring, index);
                    let slot = support
                        .id
                        .strip_prefix(&format!("{id}:"))?
                        .parse::<usize>()
                        .ok()?;
                    (slot < limit).then(|| (id, outline_key(ring)))
                })
                .or_else(|| {
                    let slot = support
                        .id
                        .rsplit_once(':')
                        .and_then(|(_, value)| value.parse::<usize>().ok())?;
                    (slot < limit).then_some(())?;
                    nearest_ring_index(self.rings, support.at).map(|index| {
                        let ring = &self.rings[index];
                        (
                            region_id(self.document, &self.config.board_id, ring, index),
                            outline_key(ring),
                        )
                    })
                });
            let Some((id, key)) = region else {
                if support.fit_error.is_none() {
                    support.fit_error = Some(
                        "Pair-linked gasket support has no matching destination slot on this half."
                            .into(),
                    );
                }
                out.gasket_outputs
                    .get_or_insert_with(Default::default)
                    .supports
                    .push(support);
                continue;
            };
            support.region_id = id;
            support.outline_key = key;
            support.z = self.env.contact;
            support.thickness = self.env.compressed;
            let candidate = Candidate {
                at: support.at,
                normal: support.normal,
                tangent: support.tangent,
                anchor: support.anchor,
            };
            chosen.push((support.id.clone(), candidate, support.length, support.width));
            out.gasket_outputs
                .get_or_insert_with(Default::default)
                .supports
                .push(support);
        }
        for index in 0..self.rings.len() {
            self.plan_region(index, &mut chosen, out)?;
        }
        let gasket_out = out.gasket_outputs.get_or_insert_with(Default::default);
        if let Some(saved) = self.foam.supports.iter().find(|s| {
            s.placement != Some(GasketPlacement::Generated)
                && !is_pcb_tab_support_id(&s.id)
                && !gasket_out.supports.iter().any(|support| support.id == s.id)
        }) {
            return Err(format!(
                "Saved support {} cannot be discarded by a count or region change; remove it explicitly.",
                saved.id
            ));
        }
        // Placement prioritizes pinned supports; presentation keeps stable slot order.
        gasket_out.supports.sort_unstable_by(|a, b| {
            let slot = |id: &str| {
                id.rsplit(':')
                    .next()
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0)
            };
            a.region_id
                .cmp(&b.region_id)
                .then_with(|| slot(&a.id).cmp(&slot(&b.id)))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(chosen)
    }

    fn reconcile_mirrors(
        &self,
        chosen: &mut Vec<PlacedSupport>,
        out: &mut CompiledEnclosure,
    ) -> Result<(), String> {
        // PCB tabs mirror as placed parts through the outline composer, so
        // there are no follower support placements to reconcile here.
        if self.carrier == GasketCarrier::Pcb {
            let _ = chosen;
            return Ok(());
        }
        let gasket_out = out.gasket_outputs.get_or_insert_with(Default::default);
        for layout in &self.document.layouts {
            let Some(link) = &layout.mirror_link else {
                continue;
            };
            for slot in 0..gasket_out
                .supports
                .iter()
                .filter_map(|s| s.id.rsplit(':').next()?.parse::<usize>().ok())
                .max()
                .map_or(0, |slot| slot + 1)
            {
                let source_id = format!("{}:{slot}", link.source_id);
                let target_id = format!("{}:{slot}", layout.id);
                let Some((source, target)) =
                    find_mirror_pair_indices(&gasket_out.supports, &source_id, &target_id)
                else {
                    continue;
                };
                let (master, follower) =
                    if gasket_out.supports[target].placement == Some(GasketPlacement::User) {
                        (target, source)
                    } else {
                        (source, target)
                    };
                let master_support = gasket_out.supports[master].clone();
                let follower_support = gasket_out.supports[follower].clone();
                // Internal tabs require a bounded capture fraction and resolve toward
                // the user-pinned master; outer shells clamp and snap to nearest instead.
                let reflected = reflect_x(master_support.at, link.axis_x);
                if follower_support.placement == Some(GasketPlacement::User)
                    && distance(reflected, follower_support.at) > 0.001
                {
                    return Err(format!(
                        "Pinned linked supports {source_id} and {target_id} disagree; explicitly move or unlink them."
                    ));
                }
                let tracks: Vec<_> = gasket_out
                    .tracks
                    .iter()
                    .filter(|t| t.region_id == follower_support.region_id)
                    .cloned()
                    .collect();
                let region = Region {
                    id: follower_support.region_id.clone(),
                    key: follower_support.outline_key.clone(),
                    tracks,
                };
                let candidate = region
                    .tracks
                    .iter()
                    .filter_map(|track| {
                        let fraction = track_fraction(track, reflected)?;
                        if !(0. ..=1.).contains(&fraction) {
                            return None;
                        }
                        mirrored_candidate(&region, track, reflected, fraction)
                    })
                    .next()
                    .ok_or_else(|| {
                        format!(
                            "Linked support {} does not fit its reflected capture track; move or unlink it.",
                            follower_support.id
                        )
                    })?;
                let conflict = self.valid_support_reason(
                    &candidate,
                    master_support.length,
                    master_support.width,
                    None,
                );
                let support = &mut gasket_out.supports[follower];
                support.length = master_support.length;
                support.width = master_support.width;
                support.fit_error = match conflict {
                    Some(failure) => Some(format_fit_error(
                        "Linked gasket does not fit",
                        &failure.describe(),
                        "resize, move or unlink it.",
                    )),
                    None => master_support.fit_error.clone(),
                };
                apply_mirrored_placement(support, &candidate);
                support.placement = master_support.placement.clone();
                link_mirror_pair(&mut gasket_out.supports, master, follower, link.axis_x);
                // The follower occupies track space exactly when its master
                // does: an invalid master placeholder reserves nothing.
                let master_occupies = chosen.iter().any(|(id, ..)| *id == master_support.id);
                let follower_slot = chosen
                    .iter()
                    .position(|(id, ..)| *id == follower_support.id);
                let placed = (
                    follower_support.id.clone(),
                    candidate,
                    master_support.length,
                    master_support.width,
                );
                match (master_occupies, follower_slot) {
                    (true, Some(index)) => chosen[index] = placed,
                    (true, None) => chosen.push(placed),
                    (false, Some(index)) => {
                        chosen.remove(index);
                    }
                    (false, None) => {}
                }
            }
        }
        for support in gasket_out
            .supports
            .iter_mut()
            .filter(|support| support.pair_id.is_some() && support.mirror_axis.is_none())
        {
            // Supports without a placement are invalid placeholders that
            // already carry their own fit error.
            let Some((_, candidate, length, width)) =
                chosen.iter().find(|(id, ..)| *id == support.id)
            else {
                continue;
            };
            let pad = gasket_pad_footprint(
                candidate.at,
                candidate.tangent,
                candidate.normal,
                *length,
                *width,
                self.env.pad_inner,
            );
            if support.fit_error.is_none() {
                support.fit_error = inputs::pair_support_conflict(self.document, support, &pad)
                    .or_else(|| {
                        self.valid_support_reason(candidate, *length, *width, None)
                            .map(|failure| {
                                format_fit_error(
                                    "Linked gasket does not fit",
                                    &failure.describe(),
                                    "resize, move or unlink it.",
                                )
                            })
                    });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::envelope::InternalEnvelope;
    use super::super::placement;
    use super::super::tabs::PcbTab;
    use super::*;
    use crate::mechanical::keepouts::{KeepoutKind, KeepoutMap};
    use crate::test_support::{self, configuration, rect_points};

    /// Synthetic single-region gasket over a 100×60 ring in an 8 mm outer
    /// case; the bottom-edge candidate at anchor 0.15 fits by default.
    struct FitHarness {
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
        closure_spec: CaseClosureSpec,
        closures: Vec<(String, Candidate)>,
        exclusions: Vec<Vec<Vec2>>,
    }

    impl FitHarness {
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
                closure_spec: CaseClosureSpec::default_screws(),
                closures: Vec::new(),
                exclusions: Vec::new(),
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
                closure: &self.closure_spec,
                compression: &self.compression,
                foam: &self.foam,
                nominal: &self.nominal,
                rings: &self.rings,
                base_rings: &self.base_rings,
                outer: &self.outer,
                top_opening: &self.top_opening,
                keepouts: &self.keepouts,
                closures: self.closures.clone(),
                user_rail_exclusions: self.exclusions.clone(),
                suppressed_rail_ids: Vec::new(),
                suppressed_rail_zones: Vec::new(),
                pcb_tabs: &self.tabs,
                shell_openings: &self.shell_openings,
                accepted_contours: &self.base_rings,
                two_piece: None,
                env: &self.env,
            }
        }

        fn region(&self) -> Region {
            Region {
                id: "board".into(),
                key: outline_key(&self.rings[0]),
                tracks: placement::tracks(&self.rings[0], "board"),
            }
        }

        fn candidate(&self) -> Candidate {
            on_track(&self.region(), 0.15).expect("bottom-edge candidate")
        }

        fn add_keepout(&mut self, points: Vec<Vec2>) {
            self.keepouts
                .add_with_z("part", KeepoutKind::ComponentBody, points, (-2.0, 2.0));
        }
    }

    fn reason_of(harness: &FitHarness, candidate: &Candidate) -> Option<SupportFitFailure> {
        let gasket = harness.gasket();
        let reason = gasket.valid_support_reason(candidate, 20.0, 3.0, None);
        assert_eq!(
            gasket.valid_support(candidate, 20.0, 3.0, None),
            reason.is_none(),
            "bool wrapper matches the attributed reason"
        );
        reason
    }

    #[test]
    fn support_fit_base_candidate_fits() {
        let harness = FitHarness::new();
        let candidate = harness.candidate();
        assert!((candidate.at.x - 48.0).abs() < 1e-6 && candidate.at.y.abs() < 1e-6);
        assert_eq!(reason_of(&harness, &candidate), None);
    }

    #[test]
    fn support_fit_attributes_each_failure() {
        let base = FitHarness::new();
        let candidate = base.candidate();
        let pocket = base.gasket().pocket(&candidate, 20.0, 3.0);

        let mut top = FitHarness::new();
        top.top_opening = vec![test_support::rectangle(40.0, -6.0, 56.0, -1.0)];
        assert_eq!(
            reason_of(&top, &candidate),
            Some(SupportFitFailure::TopOpening)
        );

        let mut keepout = FitHarness::new();
        keepout.add_keepout(rect_points(40.0, -6.0, 56.0, -1.0));
        assert_eq!(
            reason_of(&keepout, &candidate),
            Some(SupportFitFailure::Keepout)
        );

        // A keepout overlapping only the tower (below the pocket) reports the
        // same keepout reason.
        let mut tower_keepout = FitHarness::new();
        tower_keepout.add_keepout(rect_points(40.0, -7.9, 56.0, -6.1));
        assert_eq!(
            reason_of(&tower_keepout, &candidate),
            Some(SupportFitFailure::Keepout)
        );

        let mut pcb = FitHarness::new();
        pcb.base_rings = vec![test_support::rectangle(40.0, -9.0, 56.0, -3.0)];
        assert_eq!(
            reason_of(&pcb, &candidate),
            Some(SupportFitFailure::PcbOutline)
        );

        let mut hole = FitHarness::new();
        hole.nominal = vec![Contour {
            points: rect_points(40.0, -2.0, 56.0, 1.0),
            hole: true,
        }];
        assert_eq!(
            reason_of(&hole, &candidate),
            Some(SupportFitFailure::BoardHole)
        );

        let mut closure = FitHarness::new();
        closure.closures = vec![("closure:x".into(), candidate.clone())];
        assert_eq!(
            reason_of(&closure, &candidate),
            Some(SupportFitFailure::ClosureLand)
        );

        let mut rail = FitHarness::new();
        rail.exclusions = vec![pocket];
        assert_eq!(
            reason_of(&rail, &candidate),
            Some(SupportFitFailure::MagneticRail)
        );

        let mut outer = FitHarness::new();
        outer.outer = vec![test_support::rectangle(-8.0, -5.0, 108.0, 68.0)];
        assert_eq!(
            reason_of(&outer, &candidate),
            Some(SupportFitFailure::OuterContainment)
        );

        // The outer wall 1.7 mm from the pocket side clears containment but
        // misses the 2.05 mm minimum wall.
        let mut wall = FitHarness::new();
        wall.outer = vec![test_support::rectangle(-8.0, -8.0, 61.0, 68.0)];
        match reason_of(&wall, &candidate) {
            Some(SupportFitFailure::RemainingWall {
                remaining,
                required,
            }) => {
                assert!((remaining - 1.7).abs() < 1e-6, "remaining {remaining}");
                assert!((required - 2.05).abs() < 1e-9, "required {required}");
            }
            other => panic!("expected RemainingWall, got {other:?}"),
        }

        // A chamfered outer corner keeps every vertex-to-edge distance above
        // the minimum wall but cuts the analytic wall buffer.
        let mut buffer = FitHarness::new();
        buffer.outer = vec![Contour {
            points: vec![
                Vec2 { x: -8.0, y: -8.0 },
                Vec2 { x: 61.0, y: -8.0 },
                Vec2 { x: 66.0, y: -3.0 },
                Vec2 { x: 66.0, y: 68.0 },
                Vec2 { x: -8.0, y: 68.0 },
            ],
            hole: false,
        }];
        assert_eq!(
            reason_of(&buffer, &candidate),
            Some(SupportFitFailure::WallBuffer)
        );
    }

    #[test]
    fn support_fit_descriptions_name_the_cause() {
        for (failure, noun) in [
            (SupportFitFailure::TopOpening, "bezel"),
            (SupportFitFailure::Keepout, "keepout"),
            (SupportFitFailure::PcbOutline, "PCB"),
            (SupportFitFailure::BoardHole, "board hole"),
            (SupportFitFailure::ClosureLand, "closure land"),
            (SupportFitFailure::MagneticRail, "rail"),
            (SupportFitFailure::OuterContainment, "case outline"),
            (
                SupportFitFailure::RemainingWall {
                    remaining: 1.0,
                    required: 2.0,
                },
                "wall",
            ),
            (SupportFitFailure::WallBuffer, "buffer"),
        ] {
            assert!(
                failure.describe().contains(noun),
                "{failure:?} names {noun}"
            );
        }
    }

    #[test]
    fn resolve_slot_degrades_an_invalid_saved_anchor_to_a_fit_error() {
        let mut harness = FitHarness::new();
        let region = harness.region();
        harness.foam.supports = vec![MechanicalGasketAnchor {
            length: Some(20.0),
            width: Some(3.0),
            placement: Some(GasketPlacement::User),
            id: "board:0".into(),
            region_id: region.id.clone(),
            outline_key: region.key.clone(),
            anchor: 1.5,
            unlinked: false,
        }];
        let gasket = harness.gasket();
        let mut out = CompiledEnclosure::default();
        let mut planned = Vec::new().into_iter();
        let mut chosen = Vec::new();
        gasket
            .resolve_slot(&region, &mut planned, &mut chosen, 0, &mut out)
            .unwrap();
        assert!(
            chosen.is_empty(),
            "a fallback placeholder reserves no track"
        );
        let supports = &out.gasket_outputs.as_ref().unwrap().supports;
        assert_eq!(supports.len(), 1);
        let support = &supports[0];
        assert_eq!(support.id, "board:0");
        assert!(
            support
                .fit_error
                .as_deref()
                .is_some_and(|message| message.contains("anchor")),
            "degraded fit_error: {:?}",
            support.fit_error
        );

        // A valid saved anchor still resolves cleanly.
        let mut valid = FitHarness::new();
        let region = valid.region();
        valid.foam.supports = vec![MechanicalGasketAnchor {
            length: Some(20.0),
            width: Some(3.0),
            placement: Some(GasketPlacement::User),
            id: "board:0".into(),
            region_id: region.id.clone(),
            outline_key: region.key.clone(),
            anchor: 0.15,
            unlinked: false,
        }];
        let gasket = valid.gasket();
        let mut out = CompiledEnclosure::default();
        let mut planned = Vec::new().into_iter();
        let mut chosen = Vec::new();
        gasket
            .resolve_slot(&region, &mut planned, &mut chosen, 0, &mut out)
            .unwrap();
        assert_eq!(
            out.gasket_outputs.as_ref().unwrap().supports[0].fit_error,
            None
        );

        // A region without tracks cannot place even a fallback.
        let mut trackless = FitHarness::new();
        trackless.foam.supports = vec![MechanicalGasketAnchor {
            length: Some(20.0),
            width: Some(3.0),
            placement: Some(GasketPlacement::User),
            id: "board:0".into(),
            region_id: "board".into(),
            outline_key: "key".into(),
            anchor: 1.5,
            unlinked: false,
        }];
        let gasket = trackless.gasket();
        let mut out = CompiledEnclosure::default();
        let mut planned = Vec::new().into_iter();
        let mut chosen = Vec::new();
        let region = Region {
            id: "board".into(),
            key: "key".into(),
            tracks: Vec::new(),
        };
        assert!(
            gasket
                .resolve_slot(&region, &mut planned, &mut chosen, 0, &mut out)
                .is_err()
        );
    }

    #[test]
    fn invalid_saved_anchor_placeholder_does_not_overlap_valid_supports() {
        let mut harness = FitHarness::new();
        let region = harness.region();
        let saved = |id: &str, anchor: f64| MechanicalGasketAnchor {
            length: Some(20.0),
            width: Some(3.0),
            placement: Some(GasketPlacement::User),
            id: id.into(),
            region_id: region.id.clone(),
            outline_key: region.key.clone(),
            anchor,
            unlinked: false,
        };
        // `1.15` falls back to the same track position as the valid `0.15`.
        harness.foam.supports = vec![saved("board:0", 0.15), saved("board:1", 1.15)];
        let gasket = harness.gasket();
        let mut out = CompiledEnclosure::default();
        let mut planned = Vec::new().into_iter();
        let mut chosen = Vec::new();
        for slot in [1, 0] {
            gasket
                .resolve_slot(&region, &mut planned, &mut chosen, slot, &mut out)
                .unwrap();
        }
        let error = |id: &str| {
            out.gasket_outputs
                .as_ref()
                .unwrap()
                .supports
                .iter()
                .find(|support| support.id == id)
                .and_then(|support| support.fit_error.clone())
        };
        assert!(error("board:1").is_some_and(|message| message.contains("anchor")));
        assert_eq!(
            error("board:0"),
            None,
            "no spurious overlap with the placeholder"
        );
        assert_eq!(
            chosen
                .iter()
                .map(|(id, ..)| id.as_str())
                .collect::<Vec<_>>(),
            ["board:0"]
        );
    }

    fn screw_policy<'a>(
        land_poly: &'a dyn Fn(&Candidate, f64, f64) -> Vec<Vec2>,
        center: &'a dyn Fn(&Candidate) -> Vec2,
        wall_ok: &'a dyn Fn(&Candidate) -> bool,
        slot_offset: &'a dyn Fn(&str) -> f64,
    ) -> ClosureSitePolicy<'a> {
        ClosureSitePolicy {
            slot_offset,
            prefix_kind: "closure",
            land_half: 2.0,
            hole_diameter: 2.2,
            min_count: 0.0,
            too_many_label: "closure screws",
            no_layout_label: "closure layout",
            land_poly,
            center,
            wall_ok,
        }
    }

    fn mount_at(id: &str, at: Vec2) -> Mount {
        Mount {
            id: id.into(),
            at,
            kind: MountKind::Hole,
            hole_diameter: 2.2,
            boss_diameter: None,
            height: None,
        }
    }

    #[test]
    fn saved_closure_mismatch_attributes_each_cause() {
        let harness = FitHarness::new();
        let candidate = harness.candidate();
        let available = vec![candidate.clone()];
        let land_poly = |c: &Candidate, _: f64, _: f64| rectangle(c, 4.0, 2.0, 2.0);
        let center = |c: &Candidate| c.at;
        let wall_ok = |_: &Candidate| true;
        let slot_offset = |_: &str| 0.0;
        let policy = screw_policy(&land_poly, &center, &wall_ok, &slot_offset);
        let gasket = harness.gasket();
        let detail =
            |mount: &Mount| gasket.saved_closure_mismatch_detail(mount, &available, &policy, 2.0);

        assert!(
            gasket
                .saved_closure_mismatch_detail(
                    &mount_at("closure:x", Vec2 { x: 48.0, y: 0.0 }),
                    &[],
                    &policy,
                    2.0
                )
                .contains("no closure sites")
        );
        assert!(
            detail(&mount_at("closure:x", Vec2 { x: 48.0, y: -0.5 }))
                .contains("off the closure track")
        );
        assert!(
            detail(&mount_at("closure:x", Vec2 { x: 49.0, y: 0.0 })).contains("along the track")
        );
        // A mount matching every check in isolation falls back to the
        // region-level diagnosis.
        assert!(
            detail(&mount_at("closure:x", Vec2 { x: 48.0, y: 0.0 })).contains("no longer aligns")
        );

        let mut keepout = FitHarness::new();
        keepout.add_keepout(rect_points(46.0, -2.0, 50.0, 2.0));
        assert!(
            keepout
                .gasket()
                .saved_closure_mismatch_detail(
                    &mount_at("closure:x", Vec2 { x: 48.0, y: 0.0 }),
                    &available,
                    &policy,
                    2.0
                )
                .contains("keepout")
        );

        let mut tight = FitHarness::new();
        tight.outer = vec![test_support::rectangle(0.0, 0.0, 1.0, 1.0)];
        assert!(
            tight
                .gasket()
                .saved_closure_mismatch_detail(
                    &mount_at("closure:x", Vec2 { x: 48.0, y: 0.0 }),
                    &available,
                    &policy,
                    2.0
                )
                .contains("leaves the case outline")
        );

        let mut magnets = FitHarness::new();
        magnets.closure_spec = CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        };
        let magnetic = magnets.gasket();
        let magnet_center = |c: &Candidate| add(c.at, scale(c.normal, 7.0));
        let magnet_policy = screw_policy(&land_poly, &magnet_center, &wall_ok, &slot_offset);
        let magnetic_detail = |mount: &Mount| {
            magnetic.saved_closure_mismatch_detail(mount, &available, &magnet_policy, 2.0)
        };
        assert!(
            magnetic_detail(&mount_at("magnet:x", Vec2 { x: 48.0, y: 5.0 }))
                .contains("inside the case ring")
        );
        assert!(
            magnetic_detail(&mount_at("magnet:x", Vec2 { x: 48.0, y: -30.0 }))
                .contains("off the magnet track")
        );
        assert!(
            magnetic_detail(&mount_at("magnet:x", Vec2 { x: 49.0, y: -7.0 }))
                .contains("along the track")
        );

        let wall_fails = |_: &Candidate| false;
        let wall_policy = screw_policy(&land_poly, &magnet_center, &wall_fails, &slot_offset);
        assert!(
            magnetic
                .saved_closure_mismatch_detail(
                    &mount_at("magnet:x", Vec2 { x: 48.0, y: -7.0 }),
                    &available,
                    &wall_policy,
                    2.0
                )
                .contains("too little wall")
        );
    }

    #[test]
    fn saved_closure_mismatch_blames_the_furthest_progressing_candidate() {
        let land_poly = |c: &Candidate, _: f64, _: f64| rectangle(c, 4.0, 2.0, 2.0);
        let center = |c: &Candidate| c.at;
        let wall_ok = |_: &Candidate| true;
        let slot_offset = |_: &str| 0.0;
        let policy = screw_policy(&land_poly, &center, &wall_ok, &slot_offset);
        let shifted = |base: &Candidate, at: Vec2| Candidate { at, ..base.clone() };

        // Screws: the nearest-normal candidate fails along-track, while the
        // other clears every check up to the keepout.
        let mut keepout = FitHarness::new();
        keepout.add_keepout(rect_points(46.0, -2.0, 50.0, 2.0));
        let site = keepout.candidate();
        let available = vec![shifted(&site, Vec2 { x: 46.0, y: 0.005 }), site.clone()];
        let detail = keepout.gasket().saved_closure_mismatch_detail(
            &mount_at("closure:x", Vec2 { x: 48.0, y: 0.005 }),
            &available,
            &policy,
            2.0,
        );
        assert!(detail.contains("keepout"), "{detail}");

        // Magnets: the nearest-normal candidate sits on the wrong side of the
        // mount, while the other only misses along the track.
        let mut magnets = FitHarness::new();
        magnets.closure_spec = CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        };
        let site = magnets.candidate();
        let available = vec![shifted(&site, Vec2 { x: 49.0, y: -0.6 }), site.clone()];
        let detail = magnets.gasket().saved_closure_mismatch_detail(
            &mount_at("magnet:x", Vec2 { x: 49.0, y: -0.5 }),
            &available,
            &policy,
            2.0,
        );
        assert!(detail.contains("along the track"), "{detail}");
    }

    #[test]
    fn is_pcb_tab_support_id_parses_canonical_mirrored_and_custom_tab_ids() {
        let cases = [
            ("board:0", false),
            ("left:3", false),
            ("right/left:0", false),
            ("outline-0:1", false),
            ("region", false),
            ("", false),
            ("board:", false),
            ("board::tab", false),
            ("board:custom", false),
            ("board:gasket-tab/1:tab", true),
            ("left:gasket-tab/left/e0/f33:tab", true),
            ("right:5/right/part/gasket-tab/left/e0/f33:tab", true),
            ("right:4/pair/part/custom-tab:tab", true),
            ("board:tab-bottom:tab", true),
            ("board:tab-bottom:left:pad-0", true),
            ("board:custom-tab:0", true),
            ("board:synth:0:2", true),
        ];
        for (id, expected) in cases {
            assert_eq!(is_pcb_tab_support_id(id), expected, "id = {id:?}");
        }
    }

    #[test]
    fn plate_transition_ignores_mirrored_prefix_and_custom_saved_pcb_tab_supports() {
        let mut harness = FitHarness::new();
        let region = harness.region();
        let saved_tab = |id: &str, anchor: f64| MechanicalGasketAnchor {
            length: Some(12.0),
            width: Some(3.0),
            placement: Some(GasketPlacement::User),
            id: id.into(),
            region_id: region.id.clone(),
            outline_key: region.key.clone(),
            anchor,
            unlinked: false,
        };
        harness.foam.supports = vec![
            saved_tab("board:gasket-tab/left/e0/f33:tab", 0.10),
            saved_tab("board:5/right/part/gasket-tab/left/e0/f33:tab", 0.25),
            saved_tab("board:custom-hand-tab:tab", 0.40),
            saved_tab("board:custom-hand-tab:left:pad-0", 0.60),
        ];
        let projected_tab = MechanicalGasketSupport {
            id: "board:5/right/part/gasket-tab/left/e0/f33:tab".into(),
            region_id: region.id.clone(),
            outline_key: region.key.clone(),
            anchor: 0.25,
            at: Vec2 { x: 50.0, y: 0.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: -1.0 },
            length: 12.0,
            width: 3.0,
            z: 1.8,
            thickness: 1.7,
            placement: Some(GasketPlacement::User),
            fit_error: None,
            pair_id: Some("pair".into()),
            mirror_axis: None,
            unlinked: false,
        };
        let gasket = harness.gasket();
        let mut out = CompiledEnclosure::default();
        let chosen = gasket
            .resolve_support_layout(&[projected_tab], &mut out)
            .expect("Pcb -> Plate transition must ignore saved and projected PCB-tab supports");
        assert!(!chosen.is_empty());
        let supports = &out.gasket_outputs.as_ref().unwrap().supports;
        assert!(
            supports
                .iter()
                .all(|support| !is_pcb_tab_support_id(&support.id)),
            "plate supports must exclude all PCB-tab supports: {supports:?}"
        );
    }
}
