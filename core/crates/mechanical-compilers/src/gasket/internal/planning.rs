use super::super::shared::*;
use super::constants::*;
use super::perimeter_fit::{
    build_region, check_outline_staleness, format_fit_error, nearest_ring_index,
    remaining_wall_failure, resolve_saved_track_candidate,
};
use super::placement;
use super::state::InternalGasket;
use super::tabs::reflect;
use super::validation::remaining_wall;
use crate::compilers::shared::CompiledEnclosure;
use crate::geometry2d::{distance, overlaps, polygon_within_contours as contained};
use crate::mechanical::inputs;
use crate::mechanical::types::expanded_outline;
use crate::model::*;

pub(super) type PlacedSupport = (String, Candidate, f64, f64);

/// Trailing `:N` slot index of a gasket support id.
fn support_slot(id: &str) -> Option<usize> {
    id.rsplit_once(':').and_then(|(_, n)| n.parse().ok())
}

/// Variable fields for [`InternalGasket::build_support`]; Z band, thickness,
/// and the candidate pose are filled from resolved state.
#[derive(Default)]
struct SupportSpec {
    id: String,
    region_id: String,
    outline_key: String,
    length: f64,
    width: f64,
    fit_error: Option<String>,
    placement: Option<GasketPlacement>,
    pair_id: Option<String>,
    mirror_axis: Option<f64>,
    unlinked: bool,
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
        self.pocket_with_extra(c, length, width, 0.)
    }

    /// Support pocket rectangle, extended lengthwise by `extra_length`.
    pub(super) fn pocket_with_extra(
        &self,
        c: &Candidate,
        length: f64,
        width: f64,
        extra_length: f64,
    ) -> Vec<Vec2> {
        rectangle(
            c,
            length + 2. * TAB_MARGIN + 2. * self.env.clearance + extra_length,
            ROOT_OVERLAP,
            self.env.pad_inner + width + TAB_MARGIN + self.env.clearance,
        )
    }

    /// Whether `candidate`'s pocket overlaps any pocket already in `placed`.
    pub(super) fn overlaps_placed_pocket(
        &self,
        candidate: &Candidate,
        length: f64,
        width: f64,
        placed: &[PlacedSupport],
    ) -> bool {
        let pocket = self.pocket(candidate, length, width);
        placed.iter().any(|(_, other, other_length, other_width)| {
            overlaps(&pocket, &self.pocket(other, *other_length, *other_width))
        })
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

    pub(super) fn tab_fit_pocket(
        &self,
        candidate: &Candidate,
        length: f64,
        width: f64,
    ) -> Vec<Vec2> {
        self.pocket_with_extra(candidate, length, width, 1.)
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
                } else if self.overlaps_placed_pocket(&c, length, width, chosen) {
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
        let support = self.build_support(
            &candidate,
            SupportSpec {
                fit_error,
                placement: Some(if saved.is_some() {
                    GasketPlacement::User
                } else {
                    GasketPlacement::Generated
                }),
                id: support_id.clone(),
                region_id: region.id.clone(),
                outline_key: region.key.clone(),
                length,
                width,
                unlinked: saved.is_some_and(|s| s.unlinked),
                ..SupportSpec::default()
            },
        );
        out.gasket_outputs
            .get_or_insert_with(Default::default)
            .supports
            .push(support);
        if occupies_track {
            chosen.push((support_id, candidate, length, width));
        }
        Ok(())
    }

    /// Assemble a resolved support record, filling the envelope-derived Z band
    /// and thickness.
    fn build_support(&self, candidate: &Candidate, spec: SupportSpec) -> MechanicalGasketSupport {
        MechanicalGasketSupport {
            fit_error: spec.fit_error,
            placement: spec.placement,
            id: spec.id,
            region_id: spec.region_id,
            outline_key: spec.outline_key,
            anchor: candidate.anchor,
            at: candidate.at,
            tangent: candidate.tangent,
            normal: candidate.normal,
            length: spec.length,
            width: spec.width,
            z: self.env.contact,
            thickness: self.env.compressed,
            pair_id: spec.pair_id,
            mirror_axis: spec.mirror_axis,
            unlinked: spec.unlinked,
        }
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
        let linked_slots: Vec<_> = linked
            .iter()
            .filter_map(|(id, _)| support_slot(id))
            .collect();
        let local: Vec<_> = foam
            .supports
            .iter()
            .filter(|s| {
                s.region_id == id
                    && s.placement != Some(GasketPlacement::Generated)
                    && !is_pcb_tab_support_id(&s.id)
            })
            .filter(|s| !support_slot(&s.id).is_some_and(|slot| linked_slots.contains(&slot)))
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
                        && !self.overlaps_placed_pocket(c, length, foam.width, chosen)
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
        let region_ids = region_ids_for_rings(self.document, &self.config.board_id, self.rings);
        let gasket_out = out.gasket_outputs.get_or_insert_with(Default::default);
        for (ring, id) in self.rings.iter().zip(&region_ids) {
            gasket_out.tracks.extend(placement::tracks(ring, id));
        }
        let mut chosen = Vec::new();
        for tab in self.pcb_tabs {
            let Some(ring) = self.rings.get(tab.region) else {
                return Err(format!(
                    "Gasket tab {} references a missing PCB region.",
                    tab.tab_id
                ));
            };
            let id = &region_ids[tab.region];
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
            } else if self.overlaps_placed_pocket(&tab.candidate, tab.length, tab.width, &chosen) {
                Some(
                    "Gasket tab pocket overlaps another tab; move the tab clear of corners, closures, and other tabs."
                        .to_string(),
                )
            } else {
                None
            };
            let support_id = format!("{id}:{}", tab.tab_id);
            let support = self.build_support(
                &tab.candidate,
                SupportSpec {
                    fit_error,
                    placement: Some(if tab.synthesized {
                        GasketPlacement::Generated
                    } else {
                        GasketPlacement::User
                    }),
                    id: support_id.clone(),
                    region_id: id.clone(),
                    outline_key: key,
                    length: tab.length,
                    width: tab.width,
                    ..SupportSpec::default()
                },
            );
            gasket_out.supports.push(support);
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
        let region_ids = region_ids_for_rings(self.document, &self.config.board_id, self.rings);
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
                    let id = &region_ids[index];
                    let slot = support
                        .id
                        .strip_prefix(&format!("{id}:"))?
                        .parse::<usize>()
                        .ok()?;
                    (slot < limit).then(|| (id.clone(), outline_key(ring)))
                })
                .or_else(|| {
                    let slot = support_slot(&support.id)?;
                    (slot < limit).then_some(())?;
                    nearest_ring_index(self.rings, support.at)
                        .map(|index| (region_ids[index].clone(), outline_key(&self.rings[index])))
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
            let slot = |id: &str| support_slot(id).unwrap_or(0);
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
                .filter_map(|s| support_slot(&s.id))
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
pub(super) mod tests;
