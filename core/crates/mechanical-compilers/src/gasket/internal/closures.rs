//! Closure-site resolution for internal gasket screw and magnet closures.

use super::super::shared::*;
use super::constants::*;
use super::envelope::{closure_land, magnet_land};
use super::placement;
use super::state::InternalGasket;
use super::tabs::candidates;
use super::validation::remaining_wall;
use crate::compilers::shared::CompiledEnclosure;
use crate::geometry2d::{
    aabbs_overlap, add, overlaps, points_bounds, polygon_within_contours as contained,
    regular_polygon, scale,
};
use crate::model::*;

struct ClosureMismatch {
    stage: u8,
    normal_err: f64,
    along_abs: f64,
    detail: String,
}

/// Per-closure-architecture parameters for the shared region-resolution
/// engine below.
/// Screws and magnets share the region-resolution skeleton (candidate
/// filtering, saved-mount matching, keepout filtering, slot filling) and
/// differ only in land geometry, site counts, and diagnostic labels.
#[derive(Clone, Copy)]
struct ClosureSitePolicy<'a> {
    slot_offset: &'a dyn Fn(&str) -> f64,
    prefix_kind: &'static str,
    kind: ClosureMountKind,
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
    /// Clearance added to the land when reserving space against neighbors.
    clear_extra: f64,
    /// Every saved closure stays fixed to its authored position.
    all_saved_fixed: bool,
    /// Band for matching a saved mount to a site, published with every site
    /// so live placement applies the same rule: exact for screws, a radial
    /// shift outboard of the case ring for magnets.
    site_tolerance: ClosureSiteTolerance,
    /// Pick the nearest matching site instead of the first one.
    pick_closest_match: bool,
    /// Stop after placing fixed saved closures (screws keep their exact set).
    stop_after_fixed: bool,
    /// Report a saved screw mount at its authored position.
    preserve_saved_at: bool,
}

/// Whether `polygon` overlaps any polygon in `others`, rejecting cheaply on
/// non-overlapping axis-aligned bounds.
fn overlaps_any_bounded<'a>(
    polygon: &[Vec2],
    others: impl IntoIterator<Item = (&'a [Vec2], (Vec2, Vec2))>,
) -> bool {
    let (min, max) = points_bounds(polygon);
    others.into_iter().any(|(other, (other_min, other_max))| {
        aabbs_overlap(min, max, other_min, other_max, 0.0) && overlaps(polygon, other)
    })
}

impl InternalGasket<'_> {
    pub(super) fn is_magnets(&self) -> bool {
        matches!(self.closure, CaseClosureSpec::Magnets { .. })
    }

    pub(super) fn is_magnetic_rails(&self) -> bool {
        matches!(self.closure, CaseClosureSpec::MagneticRails { .. })
    }

    /// Whether a saved closure is fixed to its authored position: every screw
    /// closure is, and magnets only when pinned.
    fn closure_is_fixed_saved(&self, id: &str, policy: &ClosureSitePolicy<'_>) -> bool {
        policy.all_saved_fixed
            || self
                .config
                .pinned_closure_mount_ids
                .as_ref()
                .is_none_or(|pinned| pinned.iter().any(|pinned| pinned == id))
    }

    /// Magnet pocket diameter (magnet + glue/fit allowance), pocket depth,
    /// and per-half minimum site count.
    pub(super) fn magnet_pocket(&self) -> Option<(f64, f64, u32)> {
        match self.closure {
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

    fn magnet_land_half(&self) -> f64 {
        let pocket_diameter = self
            .magnet_pocket()
            .map(|(diameter, _, _)| diameter)
            .unwrap_or(0.);
        pocket_diameter / 2. + MAGNET_MIN_WALL_MM + self.env.clearance
    }

    pub(super) fn magnet_center(&self, c: &Candidate) -> Vec2 {
        add(
            c.at,
            scale(c.normal, self.env.rail_inner + self.magnet_land_half()),
        )
    }

    fn magnet_pocket_disc(&self, c: &Candidate, land_half: f64, pocket_diameter: f64) -> Vec<Vec2> {
        regular_polygon(
            add(c.at, scale(c.normal, self.env.rail_inner + land_half)),
            pocket_diameter / 2.,
            pocket_diameter / 2.,
            16,
            true,
        )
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

    /// Eligible closure candidates for one ring, before any saved-mount
    /// matching or keepout pruning.
    fn closure_candidates_for_region(
        &self,
        ring: &Contour,
        outer_half: &Contour,
        caps: &[(&[Vec2], (Vec2, Vec2))],
        policy: &ClosureSitePolicy<'_>,
    ) -> Vec<Candidate> {
        let closure_ring = placement::closure_ring(ring);
        candidates(&closure_ring, policy.land_half + 1.)
            .into_iter()
            .filter(|c| {
                let land = (policy.land_poly)(c, 0., self.settings.tolerance);
                if !contained(&land, std::slice::from_ref(outer_half))
                    || overlaps(&land, &ring.points)
                    || (self.carrier == GasketCarrier::Plate
                        && self.base_rings.iter().any(|r| {
                            overlaps(&(policy.land_poly)(c, self.env.clearance, 0.), &r.points)
                        }))
                {
                    return false;
                }
                !overlaps_any_bounded(&land, caps.iter().copied()) && (policy.wall_ok)(c)
            })
            .collect()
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
    ) -> Result<(f64, f64, Candidate), ClosureMismatch> {
        let center = (policy.center)(c);
        let (normal, along) = ClosureSiteTolerance::offsets(center, c.normal, c.tangent, mount.at);
        let normal_err = normal.abs();
        let along_abs = along.abs();
        let tolerance = policy.site_tolerance;
        let fail = |stage: u8, detail: String| {
            Err(ClosureMismatch {
                stage,
                normal_err,
                along_abs,
                detail,
            })
        };
        if tolerance.deficit(normal, 0.0) > 0. {
            if policy.kind != ClosureMountKind::Magnet {
                return fail(
                    1,
                    format!("the mount is {normal_err:.2} mm off the closure track"),
                );
            }
            let ring_offset = (center.x - c.at.x) * c.normal.x + (center.y - c.at.y) * c.normal.y;
            if normal <= -ring_offset {
                return fail(
                    0,
                    "the mount lies inside the case ring instead of outboard of it".into(),
                );
            }
            let limit = if normal >= 0. {
                tolerance.outboard_mm
            } else {
                tolerance.inboard_mm
            };
            return fail(
                1,
                format!(
                    "the mount is {normal_err:.1} mm off the magnet track (limit {limit:.1} mm)"
                ),
            );
        }
        if along_abs > tolerance.along_mm {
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
    ) -> String {
        self.saved_closure_mismatch_detail_of(mount, available.iter(), policy)
    }

    /// [`Self::saved_closure_mismatch_detail`] over candidates from any number
    /// of regions, so an unresolved closure can name the best mismatch once.
    fn saved_closure_mismatch_detail_of<'a>(
        &self,
        mount: &Mount,
        candidates: impl Iterator<Item = &'a Candidate>,
        policy: &ClosureSitePolicy<'_>,
    ) -> String {
        candidates
            .map(
                |c| match self.evaluate_closure_candidate(mount, c, policy) {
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

    fn resolve_closure_region(
        &self,
        ring: &Contour,
        region_id: &str,
        available: &[Candidate],
        closures: &mut Vec<(String, Candidate)>,
        policy: &ClosureSitePolicy<'_>,
        gap_scale: f64,
    ) -> Result<(), String> {
        let prefix = format!("{}:{region_id}:", policy.prefix_kind);
        let land_half = policy.land_half;
        let saved_for_region: Vec<&Mount> = self
            .config
            .active_closure_mounts()
            .filter(|closure| {
                let m = &closure.mount;
                self.closure_is_fixed_saved(&m.id, policy)
                    && (closure.region_id.as_deref() == Some(region_id)
                        || (closure.region_id.is_none()
                            && !closures.iter().any(|(id, _)| *id == m.id)
                            && available
                                .iter()
                                .any(|c| self.evaluate_closure_candidate(m, c, policy).is_ok())))
            })
            .map(|closure| &closure.mount)
            .collect();
        let mut fixed_in_region = 0usize;
        for mount in &saved_for_region {
            let matched = if policy.pick_closest_match {
                available
                    .iter()
                    .filter_map(|c| self.evaluate_closure_candidate(mount, c, policy).ok())
                    .min_by(|(na, aa, _), (nb, ab, _)| {
                        na.total_cmp(nb).then_with(|| aa.total_cmp(ab))
                    })
                    .map(|(_, _, placed)| placed)
            } else {
                available
                    .iter()
                    .filter_map(|c| self.evaluate_closure_candidate(mount, c, policy).ok())
                    .next()
                    .map(|(_, _, placed)| placed)
            };
            let Some(candidate) = matched else {
                let detail = self.saved_closure_mismatch_detail(mount, available, policy);
                return Err(format!(
                    "Closure {} no longer fits its fixed position ({detail}); move it explicitly or change the hardware/clearance.",
                    mount.id
                ));
            };
            closures.push((mount.id.clone(), candidate));
            fixed_in_region += 1;
        }
        if policy.stop_after_fixed && fixed_in_region > 0 {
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
                "Case region {region_id} needs more than {MAX_AUTOMATIC_CLOSURES} automatic {}; split the case into smaller regions.",
                policy.too_many_label
            ));
        }
        let remaining = closure_count.saturating_sub(fixed_in_region);
        if remaining == 0 {
            return Ok(());
        }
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
                    if overlaps_any_bounded(
                        &fit_land,
                        tab_pockets
                            .iter()
                            .map(|(poly, bounds)| (poly.as_slice(), *bounds)),
                    ) {
                        return None;
                    }
                }
                let expanded_land = (policy.land_poly)(&candidate, policy.clear_extra, 0.);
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
                let same_region = other_id.starts_with(&prefix);
                let occupied = (policy.land_poly)(other, policy.clear_extra, 0.);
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
            let target = ((next_slot % closure_count) as f64 + (policy.slot_offset)(region_id))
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
                        "No independent {} fits {region_id}; increase perimeter clearance or move openings.",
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
        let region_ids = region_ids_for_rings(self.document, &self.config.board_id, self.rings);
        // Test containment against each region's own outer half only: the
        // candidate ring already traces `rings[index]`, so other halves can
        // never contain its lands. The candidates do not depend on the slot
        // offset, so they are computed once and published before any saved
        // closure is matched: a closure that no longer fits still leaves the
        // placement editor eligible sites to snap it back onto.
        let caps_bounded: Vec<(&[Vec2], (Vec2, Vec2))> = caps
            .iter()
            .map(|poly| (poly.as_slice(), points_bounds(poly)))
            .collect();
        let available_by_region: Vec<Vec<Candidate>> = self
            .rings
            .iter()
            .zip(self.outer)
            .map(|(ring, outer_half)| {
                self.closure_candidates_for_region(ring, outer_half, &caps_bounded, policy)
            })
            .collect();
        out.gasket_outputs
            .get_or_insert_with(Default::default)
            .closure_sites = available_by_region
            .iter()
            .enumerate()
            .flat_map(|(index, available)| {
                let region = &region_ids[index];
                available.iter().map(move |c| MechanicalClosureSite {
                    region_id: region.clone(),
                    center: (policy.center)(c),
                    tangent: c.tangent,
                    normal: c.normal,
                    tolerance: policy.site_tolerance,
                })
            })
            .collect();
        let mut closures: Vec<(String, Candidate)> = vec![];
        // The region each resolved closure belongs to, parallel to `closures`.
        let mut closure_regions: Vec<String> = vec![];
        for (index, available) in available_by_region.iter().enumerate() {
            let id = &region_ids[index];
            let base = (policy.slot_offset)(id);
            let mut failure: Option<String> = None;
            'search: for gap_scale in [1.0, 0.5] {
                for offset in [base, base + 0.5, base + 0.25, base + 0.75] {
                    let shadow = ClosureSitePolicy {
                        slot_offset: &|_: &str| offset,
                        ..*policy
                    };
                    let checkpoint = closures.len();
                    match self.resolve_closure_region(
                        &self.rings[index],
                        id,
                        available,
                        &mut closures,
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
            closure_regions.resize(closures.len(), id.clone());
        }
        if let Some(closure) = self
            .config
            .active_closure_mounts()
            .filter(|closure| self.closure_is_fixed_saved(&closure.mount.id, policy))
            .find(|closure| {
                if closure.region_id.is_some() {
                    !closures.iter().any(|(id, _)| *id == closure.mount.id)
                } else {
                    // A region-less closure is resolved when a region accepts
                    // it. A generated site can reuse its id, so test the mount
                    // against the published candidates instead of the ids.
                    !available_by_region.iter().any(|available| {
                        available.iter().any(|candidate| {
                            self.evaluate_closure_candidate(&closure.mount, candidate, policy)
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
        self.check_overlap_driver_clearances(&closures, &closure_regions, &region_ids, policy)?;
        out.suggested_mounts = Some(
            closures
                .iter()
                .zip(closure_regions)
                .map(|((id, c), region)| {
                    let at = if policy.preserve_saved_at {
                        self.config
                            .closure_mounts
                            .iter()
                            .flatten()
                            .find(|closure| closure.mount.id == *id)
                            .map_or_else(|| (policy.center)(c), |closure| closure.mount.at)
                    } else {
                        (policy.center)(c)
                    };
                    ClosureMount {
                        kind: policy.kind,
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

    /// Bottom-up screw driver check under deep overlap: once the skirt drops
    /// past the screw-head plane, every screw center must sit inside the
    /// shroud inner wall with driver radius + clearance to spare. Shallow
    /// drops and driverless (magnetic) closures skip this entirely.
    fn check_overlap_driver_clearances(
        &self,
        closures: &[(String, Candidate)],
        closure_regions: &[String],
        region_ids: &[String],
        policy: &ClosureSitePolicy<'_>,
    ) -> Result<(), String> {
        if policy.kind != ClosureMountKind::GasketScrew {
            return Ok(());
        }
        let Some(overlap) = self
            .two_piece
            .and_then(|two_piece| two_piece.overlap.as_ref())
        else {
            return Ok(());
        };
        overlap.validate()?;
        let hardware = &self.settings.hardware;
        if !super::overlap::driver_interacts_with_skirt(
            self.env.parting - overlap.drop_mm,
            self.env.bottom_z,
            hardware.head_height,
        ) {
            return Ok(());
        }
        for ((id, candidate), region) in closures.iter().zip(closure_regions.iter()) {
            let Some(index) = region_ids.iter().position(|known| known == region) else {
                continue;
            };
            let Some(outer_half) = self.outer.get(index) else {
                continue;
            };
            let skirt = crate::mechanical::types::expanded_outline(
                std::slice::from_ref(outer_half),
                overlap.radial_clearance_mm,
                self.document.revision,
            )?;
            // Expansion cannot vanish; if it ever did, the structural outer
            // is a strictly conservative stand-in for the shroud inner wall.
            let ring = skirt
                .iter()
                .find(|ring| !ring.hole)
                .map(|ring| ring.points.as_slice())
                .unwrap_or(outer_half.points.as_slice());
            crate::mechanical::joints::check_bottom_driver_clearance(
                id,
                (policy.center)(candidate),
                ring,
                hardware.thread_diameter,
                self.env.clearance,
            )?;
        }
        Ok(())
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
            let max_radial_shift = self.env.outer_offset.max(land_half * 2.);
            let policy = ClosureSitePolicy {
                slot_offset,
                prefix_kind: "magnet",
                kind: ClosureMountKind::Magnet,
                land_half,
                hole_diameter: pocket_diameter,
                min_count: min_per_half as f64,
                too_many_label: "magnet sites",
                no_layout_label: "magnet layout",
                land_poly: &|c, extra, tol| self.closure_land_poly(c, extra, tol),
                center: &|c| self.magnet_center(c),
                wall_ok: &|c| {
                    let disc = self.magnet_pocket_disc(c, land_half, pocket_diameter);
                    remaining_wall(&disc, self.outer) + 1e-9
                        >= self.env.groove_inner_offset + MAGNET_MIN_WALL_MM
                },
                clear_extra: self.env.clearance.max(1.),
                all_saved_fixed: false,
                // Inboard, the band ends at the case ring the track follows.
                site_tolerance: ClosureSiteTolerance {
                    inboard_mm: max_radial_shift.min(self.env.rail_inner + land_half),
                    outboard_mm: max_radial_shift,
                    along_mm: ClosureSiteTolerance::EXACT.along_mm,
                },
                pick_closest_match: true,
                stop_after_fixed: false,
                preserve_saved_at: false,
            };
            self.resolve_closures_with_policy(caps, out, &policy)?
        } else {
            let env = self.env;
            let policy = ClosureSitePolicy {
                slot_offset,
                prefix_kind: "closure",
                kind: ClosureMountKind::GasketScrew,
                land_half: env.closure_radius,
                hole_diameter: self.settings.hardware.hole_diameter,
                min_count: 0.0,
                too_many_label: "closure screws",
                no_layout_label: "closure layout",
                land_poly: &|c, extra, tol| closure_land(c, env, extra, tol),
                center: &|c| add(c.at, scale(c.normal, env.front + env.closure_radius)),
                wall_ok: &|_| true,
                clear_extra: 1.,
                all_saved_fixed: true,
                site_tolerance: ClosureSiteTolerance::EXACT,
                pick_closest_match: false,
                stop_after_fixed: true,
                preserve_saved_at: true,
            };
            self.resolve_closures_with_policy(caps, out, &policy)?
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::planning::tests::FitHarness;
    use super::*;
    use crate::test_support::{self, rect_points};

    #[test]
    fn overlap_driver_check_runs_only_past_the_head_plane() {
        use super::super::super::shared::GasketSettings;
        use super::super::envelope::InternalEnvelope;
        use crate::mechanical::keepouts::KeepoutMap;
        let document = ProjectDoc::empty("doc", "Fixture");
        let config = test_support::configuration("board");
        let keepouts = KeepoutMap::from_configuration(&config);
        let compression = GasketCompressionSpec::poron_default();
        let foam = GasketFoam {
            auto_size: false,
            adhesive_thickness: None,
            minimum_foam_thickness: None,
            preset_id: None,
            material: None,
            length: 8.0,
            width: 6.0,
            thickness: 2.0,
            compression: 0.15,
            supports: Vec::new(),
        };
        let settings = GasketSettings {
            minimum_wall: 2.0,
            support_clearance: None,
            tolerance: 0.25,
            support_count: 4,
            auto_count: true,
            hardware: InternalClosureHardware::default_m2(),
        };
        let closure_spec = CaseClosureSpec::default_screws();
        let outer = vec![test_support::rectangle(-8.0, -8.0, 108.0, 68.0)];
        let env = InternalEnvelope {
            compressed: 1.7,
            front: 0.5,
            o_ring_channel_offset: 0.0,
            rail_inner: 0.5,
            groove_inner_offset: 0.0,
            seam: 8.0,
            pad_inner: 1.0,
            contact: 3.0,
            floor_z: -6.0,
            bottom_z: -8.0,
            length: 4.0,
            boss_depth: 0.0,
            top_height: 4.0,
            boss_radius: 2.0,
            closure_radius: 3.5,
            cavity_offset: 6.0,
            outer_offset: 10.0,
            clearance: 0.25,
            carrier_bottom: 5.0,
            carrier_top: 6.5,
            parting: 8.0,
            wall: 4.0,
            travel_down: 0.25,
        };
        let nominal: Vec<Contour> = Vec::new();
        let rings: Vec<Contour> = Vec::new();
        let tabs: Vec<super::super::tabs::PcbTab> = Vec::new();
        let shell_openings: Vec<CaseOpening> = Vec::new();
        let two_piece = |drop: f64| TwoPieceSpec {
            bezel_top_height: 8.0,
            bezel_margin: 2.0,
            bezel_overhang: 0.0,
            parting_seam_z: None,
            lip: None,
            blocker: None,
            overlap: Some(ShellOverlapSpec {
                drop_mm: drop,
                skirt_thickness_mm: 2.0,
                radial_clearance_mm: 0.25,
                edge_clearance_mm: 0.5,
                seam_gasket: None,
            }),
        };
        let deep = two_piece(20.0);
        let shallow = two_piece(6.0);
        let candidate = Candidate {
            at: Vec2 { x: 50.0, y: -8.0 },
            tangent: Vec2 { x: 1.0, y: 0.0 },
            normal: Vec2 { x: 0.0, y: -1.0 },
            anchor: 0.15,
        };
        let land_poly = |c: &Candidate, _: f64, _: f64| rectangle(c, 4.0, 2.0, 2.0);
        let wall_ok = |_: &Candidate| true;
        let slot_offset = |_: &str| 0.0;
        let check = |two_piece: Option<&TwoPieceSpec>, center: Vec2| {
            let gasket = InternalGasket {
                document: &document,
                config: &config,
                settings: &settings,
                style: GasketStyle::PoronStrip,
                carrier: GasketCarrier::Plate,
                plate_mode: PlateMode::Plated,
                closure: &closure_spec,
                compression: &compression,
                foam: &foam,
                nominal: &nominal,
                rings: &rings,
                base_rings: &rings,
                outer: &outer,
                top_opening: &rings,
                keepouts: &keepouts,
                closures: Vec::new(),
                user_rail_exclusions: Vec::new(),
                suppressed_rail_ids: Vec::new(),
                suppressed_rail_zones: Vec::new(),
                pcb_tabs: &tabs,
                shell_openings: &shell_openings,
                accepted_contours: &rings,
                two_piece,
                env: &env,
            };
            let center_fn = |_: &Candidate| center;
            let policy = closure_policy(false, &land_poly, &center_fn, &wall_ok, &slot_offset);
            gasket.check_overlap_driver_clearances(
                &[("closure:x".into(), candidate.clone())],
                &["board".into()],
                &["board".into()],
                &policy,
            )
        };
        // Deep skirt + screw hugging the wall: the M2 driver (2.0 mm) plus
        // 0.25 clearance needs 2.25 mm but finds 0.75 mm.
        let err = check(Some(&deep), Vec2 { x: 50.0, y: -7.5 }).unwrap_err();
        assert!(err.contains("driver needs 2.25 mm"), "{err}");
        // Clear centers pass under the same deep skirt.
        check(Some(&deep), Vec2 { x: 50.0, y: 30.0 }).unwrap();
        // Shallow skirts (lower edge above the head plane) and flush seams
        // skip the check even for wall-hugging screws.
        check(Some(&shallow), Vec2 { x: 50.0, y: -7.5 }).unwrap();
        check(None, Vec2 { x: 50.0, y: -7.5 }).unwrap();
    }

    fn closure_policy<'a>(
        magnet: bool,
        land_poly: &'a dyn Fn(&Candidate, f64, f64) -> Vec<Vec2>,
        center: &'a dyn Fn(&Candidate) -> Vec2,
        wall_ok: &'a dyn Fn(&Candidate) -> bool,
        slot_offset: &'a dyn Fn(&str) -> f64,
    ) -> ClosureSitePolicy<'a> {
        ClosureSitePolicy {
            slot_offset,
            prefix_kind: "closure",
            kind: if magnet {
                ClosureMountKind::Magnet
            } else {
                ClosureMountKind::GasketScrew
            },
            land_half: 2.0,
            hole_diameter: 2.2,
            min_count: 0.0,
            too_many_label: "closure screws",
            no_layout_label: "closure layout",
            land_poly,
            center,
            wall_ok,
            clear_extra: 1.0,
            all_saved_fixed: !magnet,
            // Test centers sit on the ring, so the magnet band ends there.
            site_tolerance: if magnet {
                ClosureSiteTolerance {
                    inboard_mm: 0.0,
                    outboard_mm: 8.0,
                    along_mm: ClosureSiteTolerance::EXACT.along_mm,
                }
            } else {
                ClosureSiteTolerance::EXACT
            },
            pick_closest_match: magnet,
            stop_after_fixed: !magnet,
            preserve_saved_at: !magnet,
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
        let policy = closure_policy(false, &land_poly, &center, &wall_ok, &slot_offset);
        let gasket = harness.gasket();
        let detail =
            |mount: &Mount| gasket.saved_closure_mismatch_detail(mount, &available, &policy);

        assert!(
            gasket
                .saved_closure_mismatch_detail(
                    &mount_at("closure:x", Vec2 { x: 48.0, y: 0.0 }),
                    &[],
                    &policy,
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
        let magnet_policy =
            closure_policy(true, &land_poly, &magnet_center, &wall_ok, &slot_offset);
        let magnetic_detail = |mount: &Mount| {
            magnetic.saved_closure_mismatch_detail(mount, &available, &magnet_policy)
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
        let wall_policy =
            closure_policy(true, &land_poly, &magnet_center, &wall_fails, &slot_offset);
        assert!(
            magnetic
                .saved_closure_mismatch_detail(
                    &mount_at("magnet:x", Vec2 { x: 48.0, y: -7.0 }),
                    &available,
                    &wall_policy,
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
        let policy = closure_policy(false, &land_poly, &center, &wall_ok, &slot_offset);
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
        let magnet_policy = closure_policy(true, &land_poly, &center, &wall_ok, &slot_offset);
        let detail = magnets.gasket().saved_closure_mismatch_detail(
            &mount_at("magnet:x", Vec2 { x: 49.0, y: -0.5 }),
            &available,
            &magnet_policy,
        );
        assert!(detail.contains("along the track"), "{detail}");
    }
}
