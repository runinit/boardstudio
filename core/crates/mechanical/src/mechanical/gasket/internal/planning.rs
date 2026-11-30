use super::*;

impl InternalGasket<'_> {
    pub(super) fn clears_keepouts(&self, polygon: &[Vec2], owner: Option<&str>) -> bool {
        let bounds = points_bounds(polygon);
        !self
            .keepouts
            .entries()
            .iter()
            .any(|entry| owner != Some(entry.owner.as_str()) && entry.overlaps(polygon, bounds))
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
        matches!(self.closure, Some(CaseClosureSpec::Magnets { .. }))
    }

    /// Magnet pocket diameter (magnet + glue/fit allowance), pocket depth,
    /// and per-half minimum site count.
    pub(super) fn magnet_pocket(&self) -> Option<(f64, f64, u32)> {
        match self.closure {
            Some(CaseClosureSpec::Magnets {
                diameter_mm,
                depth_mm,
                min_per_half,
                ..
            }) => Some((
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
            scale(c.normal, self.env.front + self.magnet_land_half()),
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

    fn resolve_magnet_region(
        &self,
        index: usize,
        caps: &[Vec<Vec2>],
        closures: &mut Vec<(String, Candidate)>,
    ) -> Result<(), String> {
        let ring = &self.rings[index];
        let Some((pocket_diameter, _, min_per_half)) = self.magnet_pocket() else {
            return Err("Magnetic closure needs magnet dimensions.".into());
        };
        let id = region_id(self.document, &self.config.board_id, ring, index);
        let closure_ring = placement::closure_ring(ring);
        let land_half = self.magnet_land_half();
        let pocket_disc = |c: &Candidate| {
            crate::geometry2d::regular_polygon(
                self.magnet_center(c),
                pocket_diameter / 2.,
                pocket_diameter / 2.,
                16,
                true,
            )
        };
        let available: Vec<_> = candidates(&closure_ring, land_half + 1.)
            .into_iter()
            .filter(|c| {
                let land = self.closure_land_poly(c, 0., self.settings.tolerance);
                contained(&land, self.outer)
                    && !overlaps(&land, &ring.points)
                    && !caps.iter().any(|o| overlaps(&land, o))
                    && remaining_wall(&pocket_disc(c), self.outer) + 1e-9 >= MAGNET_MIN_WALL_MM
            })
            .collect();
        let prefix = format!("magnet:{id}:");
        if let Some(saved) = self
            .config
            .closure_mounts
            .as_ref()
            .filter(|mounts| mounts.iter().any(|m| m.id.starts_with(&prefix)))
        {
            for mount in saved.iter().filter(|m| m.id.starts_with(&prefix)) {
                let candidate = available
                    .iter()
                    .filter_map(|c| {
                        let center = self.magnet_center(c);
                        let delta = sub(mount.at, center);
                        let along = delta.x * c.tangent.x + delta.y * c.tangent.y;
                        if (delta.x * c.normal.x + delta.y * c.normal.y).abs() > 1e-2
                            || along.abs() > 0.51
                        {
                            return None;
                        }
                        let mut placed = c.clone();
                        placed.at = add(c.at, scale(c.tangent, along));
                        let land = self.closure_land_poly(&placed, 0., self.settings.tolerance);
                        (contained(&land, self.outer)
                            && remaining_wall(&pocket_disc(&placed), self.outer) + 1e-9
                                >= MAGNET_MIN_WALL_MM
                            && self.clears_keepouts(&land, Some(&mount.id)))
                        .then_some(placed)
                    })
                    .next()
                    .ok_or_else(|| {
                        format!(
                            "Closure {} no longer fits its fixed position; move it explicitly or change the hardware/clearance.",
                            mount.id
                        )
                    })?;
                closures.push((mount.id.clone(), candidate));
            }
            return Ok(());
        }
        let available: Vec<_> = available
            .into_iter()
            .filter(|candidate| {
                let land = self.closure_land_poly(candidate, 0., self.settings.tolerance);
                self.clears_keepouts(&land, None)
            })
            .collect();
        let (_, perimeter) = ring_edges(ring);
        // Site pairs keep opposite rails balanced; magnetic closure honors
        // its per-half minimum on top of the spacing-driven count.
        let closure_count = ((perimeter / (2. * CLOSURE_SPACING_MM)).ceil() * 2.)
            .max(4.)
            .max(min_per_half as f64) as usize;
        if closure_count > MAX_AUTOMATIC_CLOSURES {
            return Err(format!(
                "Case region {id} needs more than {MAX_AUTOMATIC_CLOSURES} automatic magnet sites; split the case into smaller regions."
            ));
        }
        let end_search_radius = if closure_count == 4 {
            f64::INFINITY
        } else {
            CLOSURE_END_PREFERENCE_MM
        };
        let minimum_anchor_gap = 0.5 / closure_count as f64;
        for slot in 0..closure_count {
            let clear: Vec<_> = available
                .iter()
                .filter(|c| {
                    !closures.iter().any(|(other_id, other)| {
                        (other_id.starts_with(&prefix)
                            && anchor_distance(c.anchor, other.anchor) < minimum_anchor_gap)
                            || overlaps(
                                &self.closure_land_poly(c, 1., 0.),
                                &self.closure_land_poly(other, 1., 0.),
                            )
                    })
                })
                .cloned()
                .collect();
            let candidate = placement::closure(
                &closure_ring,
                &clear,
                land_half + 1.,
                slot as f64 / closure_count as f64,
                end_search_radius,
            )
            .ok_or_else(|| {
                format!("No independent magnet layout fits {id}; increase perimeter clearance or move openings.")
            })?;
            closures.push((format!("{prefix}{slot}"), candidate));
        }
        Ok(())
    }

    fn resolve_magnet_closures(
        &mut self,
        caps: &[Vec<Vec2>],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let mut closures: Vec<(String, Candidate)> = vec![];
        for index in 0..self.rings.len() {
            self.resolve_magnet_region(index, caps, &mut closures)?;
        }
        if let Some(saved) = self
            .config
            .closure_mounts
            .as_ref()
            .filter(|m| !m.is_empty())
            && saved
                .iter()
                .any(|m| !closures.iter().any(|(id, _)| *id == m.id))
        {
            return Err("An established closure references an unresolved case region; explicitly convert or reset closures.".into());
        }
        for (index, (id, c)) in closures.iter().enumerate() {
            if closures[..index].iter().any(|(other_id, other)| {
                id == other_id
                    || overlaps(
                        &self.closure_land_poly(c, self.env.clearance, 0.),
                        &self.closure_land_poly(other, self.env.clearance, 0.),
                    )
            }) {
                return Err(format!("Closure {id} conflicts with another closure land."));
            }
        }
        let pocket_diameter = self
            .magnet_pocket()
            .map(|(diameter, _, _)| diameter)
            .unwrap_or(0.);
        result.suggested_mounts = closures
            .iter()
            .map(|(id, c)| {
                let at = self
                    .config
                    .closure_mounts
                    .as_ref()
                    .and_then(|mounts| mounts.iter().find(|mount| mount.id == *id))
                    .map_or_else(|| self.magnet_center(c), |mount| mount.at);
                Mount {
                    id: id.clone(),
                    at,
                    kind: MountKind::Hole,
                    hole_diameter: pocket_diameter,
                    boss_diameter: Some(2. * self.magnet_land_half()),
                    height: None,
                }
            })
            .collect();
        self.closures = closures;
        Ok(())
    }

    fn resolve_region(
        &self,
        index: usize,
        caps: &[Vec<Vec2>],
        closures: &mut Vec<(String, Candidate)>,
    ) -> Result<(), String> {
        let ring = &self.rings[index];
        let env = self.env;
        let id = region_id(self.document, &self.config.board_id, ring, index);
        let closure_ring = placement::closure_ring(ring);
        let available: Vec<_> = candidates(&closure_ring, env.closure_radius + 1.)
            .into_iter()
            .filter(|c| {
                let land = closure_land(c, env, 0., self.settings.tolerance);
                contained(&land, self.outer)
                    && !overlaps(&land, &ring.points)
                    && !caps.iter().any(|o| overlaps(&land, o))
            })
            .collect();
        let prefix = format!("closure:{id}:");
        if let Some(saved) = self
            .config
            .closure_mounts
            .as_ref()
            .filter(|mounts| mounts.iter().any(|m| m.id.starts_with(&prefix)))
        {
            for mount in saved.iter().filter(|m| m.id.starts_with(&prefix)) {
                let candidate = available
                    .iter()
                    .filter_map(|c| {
                        let center = add(c.at, scale(c.normal, env.front + env.closure_radius));
                        let delta = sub(mount.at, center);
                        let along = delta.x * c.tangent.x + delta.y * c.tangent.y;
                        if (delta.x * c.normal.x + delta.y * c.normal.y).abs() > 1e-2
                            || along.abs() > 0.51
                        {
                            return None;
                        }
                        let mut placed = c.clone();
                        placed.at = add(c.at, scale(c.tangent, along));
                        let land = closure_land(&placed, env, 0., self.settings.tolerance);
                        (contained(&land, self.outer)
                            && self.clears_keepouts(&land, Some(&mount.id)))
                        .then_some(placed)
                    })
                    .next()
                    .ok_or_else(|| {
                        format!(
                            "Closure {} no longer fits its fixed position; move it explicitly or change the hardware/clearance.",
                            mount.id
                        )
                    })?;
                closures.push((mount.id.clone(), candidate));
            }
            return Ok(());
        }
        let available: Vec<_> = available
            .into_iter()
            .filter(|candidate| {
                let land = closure_land(candidate, env, 0., self.settings.tolerance);
                self.clears_keepouts(&land, None)
            })
            .collect();
        let (_, perimeter) = ring_edges(ring);
        // Add screws in pairs to keep opposite perimeter targets balanced.
        let closure_count = ((perimeter / (2. * CLOSURE_SPACING_MM)).ceil() * 2.).max(4.) as usize;
        if closure_count > MAX_AUTOMATIC_CLOSURES {
            return Err(format!(
                "Case region {id} needs more than {MAX_AUTOMATIC_CLOSURES} automatic closure screws; split the case into smaller regions."
            ));
        }
        // Compact four-screw cases reserve long straight runs for pads.
        // Larger layouts also need screws along those runs to limit gaps.
        let end_search_radius = if closure_count == 4 {
            f64::INFINITY
        } else {
            CLOSURE_END_PREFERENCE_MM
        };
        let minimum_anchor_gap = 0.5 / closure_count as f64;
        for slot in 0..closure_count {
            let clear: Vec<_> = available
                .iter()
                .filter(|c| {
                    !closures.iter().any(|(other_id, other)| {
                        (other_id.starts_with(&prefix)
                            && anchor_distance(c.anchor, other.anchor) < minimum_anchor_gap)
                            || overlaps(
                                &closure_land(c, env, 1., 0.),
                                &closure_land(other, env, 1., 0.),
                            )
                    })
                })
                .cloned()
                .collect();
            let candidate = placement::closure(
                &closure_ring,
                &clear,
                env.closure_radius + 1.,
                slot as f64 / closure_count as f64,
                end_search_radius,
            )
            .ok_or_else(|| {
                format!("No independent closure layout fits {id}; increase perimeter clearance or move openings.")
            })?;
            closures.push((format!("{prefix}{slot}"), candidate));
        }
        Ok(())
    }

    pub(super) fn resolve_closures(
        &mut self,
        caps: &[Vec<Vec2>],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        if self.is_magnets() {
            return self.resolve_magnet_closures(caps, result);
        }
        let env = self.env;
        let mut closures: Vec<(String, Candidate)> = vec![];
        for index in 0..self.rings.len() {
            self.resolve_region(index, caps, &mut closures)?;
        }
        if let Some(saved) = self
            .config
            .closure_mounts
            .as_ref()
            .filter(|m| !m.is_empty())
            && saved
                .iter()
                .any(|m| !closures.iter().any(|(id, _)| *id == m.id))
        {
            return Err("An established closure references an unresolved case region; explicitly convert or reset closures.".into());
        }
        for (index, (id, c)) in closures.iter().enumerate() {
            if closures[..index].iter().any(|(other_id, other)| {
                id == other_id
                    || overlaps(
                        &closure_land(c, env, env.clearance, 0.),
                        &closure_land(other, env, env.clearance, 0.),
                    )
            }) {
                return Err(format!("Closure {id} conflicts with another closure land."));
            }
        }
        result.suggested_mounts = closures
            .iter()
            .map(|(id, c)| {
                let at = self
                    .config
                    .closure_mounts
                    .as_ref()
                    .and_then(|mounts| mounts.iter().find(|mount| mount.id == *id))
                    .map_or_else(
                        || add(c.at, scale(c.normal, env.front + env.closure_radius)),
                        |mount| mount.at,
                    );
                Mount {
                    id: id.clone(),
                    at,
                    kind: MountKind::Hole,
                    hole_diameter: self.settings.hardware.hole_diameter,
                    boss_diameter: Some(2. * env.closure_radius),
                    height: None,
                }
            })
            .collect();
        self.closures = closures;
        Ok(())
    }
    fn valid_support(
        &self,
        candidate: &Candidate,
        length: f64,
        width: f64,
        owner: Option<&str>,
    ) -> bool {
        let clearance = self.env.clearance;
        let tab_outer = self.env.pad_inner + width + TAB_MARGIN;
        let pocket_outer = tab_outer + clearance;
        let pocket = rectangle(
            candidate,
            length + 2. * TAB_MARGIN + 2. * clearance + 1.,
            ROOT_OVERLAP,
            pocket_outer,
        );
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
            return false;
        }
        if !self.clears_keepouts(&pocket, owner) {
            return false;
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
            return false;
        }
        if self
            .base_rings
            .iter()
            .any(|r| overlaps(&outward, &r.points))
        {
            return false;
        }
        if self
            .nominal
            .iter()
            .filter(|c| c.hole)
            .any(|hole| overlaps(&root, &hole.points))
        {
            return false;
        }
        if self
            .closures
            .iter()
            .any(|(_, c)| overlaps(&pocket, &self.closure_land_poly(c, clearance, 0.)))
        {
            return false;
        }
        if !(contained(&root, self.outer) && contained(&tower, self.outer)) {
            return false;
        }
        if remaining_wall(&pocket, self.outer) + 1e-9
            < self.settings.minimum_wall + self.settings.tolerance
        {
            return false;
        }
        // The pocket is a true rectangle, so the wall offset expands
        // analytically; the boolean offset remains as a fallback.
        let wall = self.settings.minimum_wall + self.settings.tolerance;
        match super::envelope::expand_rectangle(&pocket, wall) {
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
        }
    }

    fn resolve_slot(
        &self,
        region: &Region,
        planned: &mut std::vec::IntoIter<(Candidate, f64)>,
        chosen: &mut Vec<(String, Candidate, f64, f64)>,
        slot: usize,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let foam = self.foam;
        let automatic = foam.auto_size.unwrap_or(true);
        let support_id = format!("{}:{slot}", region.id);
        let saved = foam
            .supports
            .iter()
            .find(|s| s.id == support_id && s.placement != Some(GasketPlacement::Generated));
        let width = saved.and_then(|s| s.width).unwrap_or(foam.width);
        let (candidate, length, mut fit_error) = if let Some(saved) = saved {
            let length = saved.length.unwrap_or(foam.length);
            let c = on_track(region, saved.anchor)
                .ok_or_else(|| format!("Support {support_id} has an invalid perimeter anchor."))?;
            let error = if saved.region_id != region.id || saved.outline_key != region.key {
                Some("Outline changed; move this gasket to confirm its position.".to_string())
            } else if !length.is_finite()
                || length <= 0.
                || !width.is_finite()
                || width <= 0.
                || !self.valid_support(&c, length, width, None)
                || chosen.iter().any(|(_, other, other_length, other_width)| {
                    overlaps(
                        &self.pocket(&c, length, width),
                        &self.pocket(other, *other_length, *other_width),
                    )
                })
            {
                Some("Gasket does not fit here; shorten it or move it clear of corners, closures and other supports.".to_string())
            } else {
                None
            };
            (c, length, error)
        } else {
            planned
                .next()
                .map(|(c, length)| (c, length, None))
                .or_else(|| {
                    let occupied: Vec<_> = result
                        .gasket_supports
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
                                if automatic { 5. } else { foam.length },
                                Some("No clear support fits this count; reduce the count or adjust the gasket, openings or closures.".into()),
                            )
                        })
                })
                .ok_or_else(|| format!("No gasket support position fits {support_id}"))?
        };
        if !length.is_finite() || !width.is_finite() {
            fit_error = Some("Gasket dimensions must be finite.".into());
        }
        result.gasket_supports.push(MechanicalGasketSupport {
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
        chosen.push((support_id, candidate, length, width));
        Ok(())
    }

    fn plan_region(
        &self,
        index: usize,
        chosen: &mut Vec<(String, Candidate, f64, f64)>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let foam = self.foam;
        let settings = self.settings;
        let ring = &self.rings[index];
        let automatic = foam.auto_size.unwrap_or(true);
        let automatic_count = settings.auto_count.unwrap_or(settings.support_count == 4);
        let id = region_id(self.document, &self.config.board_id, ring, index);
        let key = outline_key(ring);
        // Editing tracks cover the entire perimeter. Fit is a separate result.
        let region = Region {
            id: id.clone(),
            key,
            tracks: placement::tracks(ring, &id),
        };
        let prefix = format!("{id}:");
        let linked: Vec<_> = result
            .gasket_supports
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
            .filter(|s| s.region_id == id && s.placement != Some(GasketPlacement::Generated))
            .filter(|s| !slot_of(&s.id).is_some_and(|slot| linked_slots.contains(&slot)))
            .filter_map(|s| on_track(&region, s.anchor).map(|c| (s, c)))
            .collect();
        let pinned: Vec<_> = local
            .iter()
            .map(|(support, c)| (support.id.as_str(), c.clone()))
            .chain(linked)
            .collect();
        let lengths: Vec<f64> = if automatic {
            vec![80., 60., 40., 30., 20., 15., 10., 8., 5.]
        } else {
            vec![foam.length]
        };
        let plan = placement::plan(
            &region,
            (!automatic_count).then_some(settings.support_count.saturating_sub(pinned.len())),
            &lengths,
            TAB_MARGIN + self.env.clearance + 1.,
            &pinned.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(),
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
                            self.valid_support(&reflect(c, link.axis_x), length, foam.width, None)
                        })
            },
        );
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
                self.resolve_slot(&region, &mut planned, chosen, slot, result)?;
            }
        }
        result.gasket_tracks.extend(region.tracks);
        Ok(())
    }

    /// Suspension points for a PCB-carried gasket come straight from the
    /// resolved or synthesized tabs: each contact pad becomes one support, and
    /// pair-projected plate-tab supports do not apply (tabs mirror as parts).
    fn plan_pcb_tabs(
        &self,
        result: &mut MechanicalAssembly,
    ) -> Result<Vec<(String, Candidate, f64, f64)>, String> {
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            result.gasket_tracks.extend(placement::tracks(ring, &id));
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
            } else if !self.valid_support(
                &tab.candidate,
                tab.length,
                tab.width,
                tab.part_id.as_deref(),
            ) || chosen.iter().any(|(_, other, other_length, other_width)| {
                overlaps(
                    &self.pocket(&tab.candidate, tab.length, tab.width),
                    &self.pocket(other, *other_length, *other_width),
                )
            }) {
                Some(
                    "Gasket tab pocket does not fit here; move the tab clear of corners, closures, and other tabs."
                        .to_string(),
                )
            } else {
                None
            };
            let support_id = format!("{}:{}", id, tab.tab_id);
            result.gasket_supports.push(MechanicalGasketSupport {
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
        result
            .gasket_supports
            .sort_unstable_by(|a, b| a.region_id.cmp(&b.region_id).then_with(|| a.id.cmp(&b.id)));
        Ok(chosen)
    }

    pub(super) fn plan_supports(
        &self,
        projected: Vec<MechanicalGasketSupport>,
        result: &mut MechanicalAssembly,
    ) -> Result<Vec<(String, Candidate, f64, f64)>, String> {
        if self.carrier == GasketCarrier::Pcb {
            let _ = projected;
            return self.plan_pcb_tabs(result);
        }
        let mut chosen = Vec::new();
        for mut support in projected {
            // PCB-tab supports belong to GasketCarrier::Pcb; ignore them when
            // resolving Plate tabs so switching Pcb -> Plate never traps saved
            // PCB-tab supports in an unrecoverable error.
            if support.id.contains(":gasket-tab/") {
                continue;
            }
            // Pinned pair placements participate in planning from the start,
            // so generated neighbors and local anchors see their actual footprint.
            let limit = if self
                .settings
                .auto_count
                .unwrap_or(self.settings.support_count == 4)
            {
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
                    self.rings
                        .iter()
                        .enumerate()
                        .map(|(index, ring)| {
                            let id = region_id(self.document, &self.config.board_id, ring, index);
                            let dist = ring
                                .points
                                .iter()
                                .zip(ring.points.iter().cycle().skip(1))
                                .map(|(&a, &b)| point_segment_distance(support.at, a, b))
                                .fold(f64::INFINITY, f64::min);
                            (dist, id, outline_key(ring))
                        })
                        .min_by(|(a, ..), (b, ..)| a.total_cmp(b))
                        .map(|(_, id, key)| (id, key))
                });
            let Some((id, key)) = region else {
                if support.fit_error.is_none() {
                    support.fit_error = Some(
                        "Pair-linked gasket support has no matching destination slot on this half."
                            .into(),
                    );
                }
                result.gasket_supports.push(support);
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
            result.gasket_supports.push(support);
        }
        for index in 0..self.rings.len() {
            self.plan_region(index, &mut chosen, result)?;
        }
        if let Some(saved) = self.foam.supports.iter().find(|s| {
            s.placement != Some(GasketPlacement::Generated)
                && !s.id.contains(":gasket-tab/")
                && !chosen.iter().any(|(id, _, _, _)| *id == s.id)
        }) {
            return Err(format!(
                "Saved support {} cannot be discarded by a count or region change; remove it explicitly.",
                saved.id
            ));
        }
        // Placement prioritizes pinned supports; presentation keeps stable slot order.
        result.gasket_supports.sort_unstable_by(|a, b| {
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

    pub(super) fn reconcile_mirrors(
        &self,
        chosen: &mut [(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        // PCB tabs mirror as placed parts through the outline composer, so
        // there are no follower support placements to reconcile here.
        if self.carrier == GasketCarrier::Pcb {
            let _ = chosen;
            return Ok(());
        }
        for layout in &self.document.layouts {
            let Some(link) = &layout.mirror_link else {
                continue;
            };
            for slot in 0..result
                .gasket_supports
                .iter()
                .filter_map(|s| s.id.rsplit(':').next()?.parse::<usize>().ok())
                .max()
                .map_or(0, |slot| slot + 1)
            {
                let source_id = format!("{}:{slot}", link.source_id);
                let target_id = format!("{}:{slot}", layout.id);
                let Some((source, target)) =
                    find_mirror_pair_indices(&result.gasket_supports, &source_id, &target_id)
                else {
                    continue;
                };
                let (master, follower) =
                    if result.gasket_supports[target].placement == Some(GasketPlacement::User) {
                        (target, source)
                    } else {
                        (source, target)
                    };
                let master_support = result.gasket_supports[master].clone();
                let follower_support = result.gasket_supports[follower].clone();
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
                let tracks: Vec<_> = result
                    .gasket_tracks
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
                let conflict = !self.valid_support(
                    &candidate,
                    master_support.length,
                    master_support.width,
                    None,
                );
                let support = &mut result.gasket_supports[follower];
                support.length = master_support.length;
                support.width = master_support.width;
                support.fit_error = if conflict {
                    Some("Linked gasket does not fit; resize, move or unlink it.".into())
                } else {
                    master_support.fit_error.clone()
                };
                apply_mirrored_placement(support, &candidate);
                support.placement = master_support.placement.clone();
                link_mirror_pair(&mut result.gasket_supports, master, follower, link.axis_x);
                let Some(slot) = chosen
                    .iter_mut()
                    .find(|(id, _, _, _)| *id == follower_support.id)
                else {
                    return Err(format!(
                        "Linked gasket support {} is missing",
                        follower_support.id
                    ));
                };
                *slot = (
                    follower_support.id.clone(),
                    candidate,
                    master_support.length,
                    master_support.width,
                );
            }
        }
        for support in result
            .gasket_supports
            .iter_mut()
            .filter(|support| support.pair_id.is_some() && support.mirror_axis.is_none())
        {
            let Some((_, candidate, length, width)) =
                chosen.iter().find(|(id, ..)| *id == support.id)
            else {
                return Err("Linked gasket support is missing its placement.".into());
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
                        (!self.valid_support(candidate, *length, *width, None)).then(|| {
                            "Linked gasket does not fit; resize, move or unlink it.".into()
                        })
                    });
            }
        }
        Ok(())
    }
}
