use super::*;

impl InternalGasket<'_> {
    fn build_closure_features(
        &self,
        bottom_features: &mut Vec<CaseFeature>,
        top_features: &mut Vec<CaseFeature>,
        bottom_semantics: &mut std::collections::BTreeMap<String, FeatureSemantic>,
        top_semantics: &mut std::collections::BTreeMap<String, FeatureSemantic>,
        openings: &mut Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let hardware = &self.settings.hardware;
        for (id, c) in &self.closures {
            let at = add(c.at, scale(c.normal, env.front + env.closure_radius));
            bottom_features.push(CaseFeature::SupportPrism {
                id: format!("land:{id}"),
                points: closure_land(c, env, 0., self.settings.tolerance),
                z: env.floor_z,
                height: env.parting - env.floor_z,
            });
            bottom_features.push(CaseFeature::RoundSeat {
                id: format!("bore:{id}"),
                at,
                z: env.bottom_z,
                height: env.parting - env.bottom_z,
                diameter: hardware.hole_diameter,
            });
            let head_id = format!("head:{id}");
            bottom_semantics.insert(
                head_id.clone(),
                match hardware.head_profile {
                    ScrewHeadProfile::Flat => FeatureSemantic::Counterbore,
                    ScrewHeadProfile::Countersunk => FeatureSemantic::Countersink,
                },
            );
            bottom_features.push(match hardware.head_profile {
                ScrewHeadProfile::Flat => CaseFeature::RoundSeat {
                    id: head_id,
                    at,
                    z: env.bottom_z,
                    height: hardware.head_height,
                    diameter: hardware.head_diameter,
                },
                ScrewHeadProfile::Countersunk => CaseFeature::ConicalSeat {
                    id: head_id,
                    at,
                    z: env.bottom_z,
                    height: hardware.head_height,
                    diameter: hardware.head_diameter,
                    end_diameter: hardware.hole_diameter,
                },
            });
            if env.boss_depth > 0. {
                let boss_front = env.front + env.closure_radius - env.boss_radius;
                let boss_outer = env.front + env.closure_radius + env.boss_radius;
                top_features.push(CaseFeature::SupportPrism {
                    id: format!("closure-boss:{id}"),
                    points: rectangle(c, 2. * env.boss_radius, -boss_front, boss_outer),
                    z: env.parting - env.boss_depth,
                    height: env.boss_depth + env.top_height / 2.,
                });
                openings.push(CaseOpening {
                    points: rectangle(
                        c,
                        2. * (env.boss_radius + env.clearance),
                        -(boss_front - env.clearance),
                        boss_outer + env.clearance,
                    ),
                    z: env.parting - env.boss_depth - env.clearance,
                    height: env.boss_depth + env.clearance,
                });
            }
            let tapped = hardware.installation == InsertInstallation::Tapped;
            let (seat, diameter, lead, seat_semantic, lead_semantic) = if tapped {
                (
                    "tap",
                    hardware.thread_diameter - hardware.pitch,
                    hardware.thread_diameter,
                    FeatureSemantic::TappedHole,
                    FeatureSemantic::TappedHole,
                )
            } else {
                (
                    "insert",
                    hardware.seat_diameter,
                    hardware.seat_lead_diameter,
                    FeatureSemantic::HeatSetInsert,
                    FeatureSemantic::HeatSetInsertLead,
                )
            };
            let seat_id = format!("{seat}:{id}");
            top_semantics.insert(seat_id.clone(), seat_semantic);
            top_features.push(CaseFeature::RoundSeat {
                id: seat_id,
                at,
                z: env.parting - env.boss_depth,
                height: hardware.seat_depth,
                diameter,
            });
            let lead_id = format!("{seat}-lead:{id}");
            top_semantics.insert(lead_id.clone(), lead_semantic);
            top_features.push(CaseFeature::ConicalSeat {
                id: lead_id,
                at,
                z: env.parting - env.boss_depth,
                height: hardware.seat_lead_depth,
                diameter: lead,
                end_diameter: diameter,
            });
            let insert = (!tapped).then_some((
                "insert",
                "top-case",
                "Custom insert",
                hardware.insert_length,
            ));
            for (prefix, part_id, designation, dimension) in
                std::iter::once(("screw", "bottom", "Custom screw", env.length)).chain(insert)
            {
                result
                    .generated_hardware
                    .push(MechanicalHardwareSpecification {
                        id: format!("{prefix}:{id}"),
                        part_id: part_id.into(),
                        feature_id: id.clone(),
                        designation: designation.into(),
                        thread: hardware.thread.clone(),
                        length: dimension,
                        quantity: 1,
                        notes: Some(format!(
                            "Custom geometry {}: process and fit require review",
                            hardware.id
                        )),
                        tolerance: None,
                    });
            }
        }
    }

    /// Opposed blind magnet pockets in the outboard closure rails: one pocket
    /// opening downward into each lower rail block and one opening upward into
    /// each upper rail, so closure force never touches the floating assembly.
    fn build_magnet_features(
        &self,
        bottom_features: &mut Vec<CaseFeature>,
        top_features: &mut Vec<CaseFeature>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let env = self.env;
        let Some((pocket_diameter, pocket_depth, _)) = self.magnet_pocket() else {
            return Err("Magnetic closure needs magnet dimensions.".into());
        };
        if env.parting + pocket_depth > env.parting + env.top_height - MAGNET_MIN_WALL_MM {
            return Err(format!(
                "Magnet pockets (Ø{pocket_diameter:.2} × {pocket_depth:.2} mm) need at least {MAGNET_MIN_WALL_MM:.1} mm of blind roof below the {top:.2} mm bezel; raise the bezel or shorten the pockets.",
                top = env.parting + env.top_height,
            ));
        }
        if env.parting - pocket_depth <= env.floor_z {
            return Err(
                "Magnet pockets break through the case floor; deepen the floor or shorten the pockets."
                    .into(),
            );
        }
        for (id, c) in &self.closures {
            let at = self.magnet_center(c);
            bottom_features.push(CaseFeature::SupportPrism {
                id: format!("magnet-land:{id}"),
                points: self.closure_land_poly(c, 0., self.settings.tolerance),
                z: env.floor_z,
                height: env.parting - env.floor_z,
            });
            bottom_features.push(CaseFeature::RoundSeat {
                id: format!("magnet-pocket-lower:{id}"),
                at,
                z: env.parting - pocket_depth,
                height: pocket_depth,
                diameter: pocket_diameter,
            });
            top_features.push(CaseFeature::RoundSeat {
                id: format!("magnet-pocket-upper:{id}"),
                at,
                z: env.parting,
                height: pocket_depth,
                diameter: pocket_diameter,
            });
            result
                .generated_materials
                .push(MechanicalMaterialSpecification {
                    adhesive_thickness: 0.,
                    id: format!("magnet:{id}"),
                    feature_id: id.clone(),
                    quantity: 2,
                    size: Vec3 {
                        x: pocket_diameter - MAGNET_POCKET_ALLOWANCE_MM,
                        y: pocket_diameter - MAGNET_POCKET_ALLOWANCE_MM,
                        z: pocket_depth - MAGNET_POCKET_ALLOWANCE_MM / 2.,
                    },
                    preset_id: None,
                    material: Some("Sintered NdFeB magnet".into()),
                    notes: "Opposed blind closure-magnet pair; glue into the rail pockets with alternating polarity."
                        .into(),
                });
        }
        Ok(())
    }

    /// Floor hard-stop bosses beneath component-free PCB zones. Each stop tops
    /// out exactly at full downward travel so extreme impacts bottom out on
    /// bare PCB before sockets hit the floor or Poron passes its compression
    /// limit. Lane D2 recognizes these by the `hard-stop:` ID prefix.
    fn build_hard_stops(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let stop_top = env.carrier_bottom - env.travel_down;
        let height = stop_top - env.floor_z;
        if height < 0.5 {
            result.diagnostics.push(case_finding(
                "gasket-hard-stop",
                Severity::Info,
                "The case floor leaves no room for hard-stop bosses below the PCB travel envelope.",
                vec!["bottom".into()],
            ));
            return;
        }
        let towers: Vec<Vec<Vec2>> = chosen
            .iter()
            .map(|(_, c, length, _)| {
                rectangle(
                    c,
                    length + 2. * TAB_MARGIN,
                    -env.front,
                    env.outer_offset - self.settings.tolerance,
                )
            })
            .collect();
        let pockets: Vec<Vec<Vec2>> = chosen
            .iter()
            .map(|(_, c, length, width)| self.pocket(c, *length, *width))
            .collect();
        let lands: Vec<Vec<Vec2>> = self
            .closures
            .iter()
            .map(|(_, c)| self.closure_land_poly(c, env.clearance, 0.))
            .collect();
        let mut stops = Vec::new();
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            let (min, max) = points_bounds(&ring.points);
            let inset = 4.;
            let (x0, x1, y0, y1) = (min.x + inset, max.x - inset, min.y + inset, max.y - inset);
            let mut probes = Vec::new();
            if x0 <= x1 && y0 <= y1 {
                let step = ((x1 - x0).min(y1 - y0) / 3.).clamp(6., 12.).max(1.);
                let mut y = y0;
                while y <= y1 + 1e-9 {
                    let mut x = x0;
                    while x <= x1 + 1e-9 {
                        probes.push(Vec2 { x, y });
                        x += step;
                    }
                    y += step;
                }
            }
            probes.push(scale(
                ring.points
                    .iter()
                    .fold(Vec2::default(), |sum, point| add(sum, *point)),
                1. / ring.points.len() as f64,
            ));
            let mut placed = 0;
            for probe in probes {
                if placed >= 4 {
                    break;
                }
                if !inside_outline(probe, std::slice::from_ref(ring)) {
                    continue;
                }
                if self.plate_mode == PlateMode::Plated && !inside_outline(probe, self.nominal) {
                    continue;
                }
                let disc = crate::geometry2d::regular_polygon(
                    probe,
                    HARD_STOP_DIAMETER_MM / 2.,
                    HARD_STOP_DIAMETER_MM / 2.,
                    24,
                    true,
                );
                if !self.clears_keepouts(&disc, None) {
                    continue;
                }
                if towers
                    .iter()
                    .chain(pockets.iter())
                    .chain(lands.iter())
                    .any(|zone| overlaps(&disc, zone))
                {
                    continue;
                }
                if stops
                    .iter()
                    .any(|(_, other): &(_, Vec<Vec2>)| overlaps(&disc, other))
                {
                    continue;
                }
                let stop_id = format!("hard-stop:{id}:{placed}");
                stops.push((stop_id, disc));
                placed += 1;
            }
            if placed == 0 {
                result.diagnostics.push(case_finding(
                    format!("gasket-hard-stop:{id}"),
                    Severity::Info,
                    "No component-free PCB zone fits a floor hard-stop boss in this region.",
                    vec!["bottom".into()],
                ));
            }
        }
        let Some(bottom) = result
            .case
            .bodies
            .iter_mut()
            .find(|entry| entry.body.id == "bottom")
        else {
            return;
        };
        let features = bottom.body.features.get_or_insert_with(Vec::new);
        for (stop_id, disc) in stops {
            features.push(CaseFeature::SupportPrism {
                id: stop_id,
                points: disc,
                z: env.floor_z,
                height,
            });
        }
    }

    pub(super) fn build_case(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        mut openings: Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let env = self.env;
        let foam = self.foam;
        let mut top_openings = openings.clone();
        if self.style != GasketStyle::ORing && self.carrier == GasketCarrier::Plate {
            let tab_extra = if self.style == GasketStyle::GasketSock {
                2. * SOCK_WALL
            } else {
                0.
            };
            let tabs: Vec<_> = chosen
                .iter()
                .map(|(_, c, length, width)| {
                    rectangle(
                        c,
                        length + 2. * TAB_MARGIN + tab_extra,
                        ROOT_OVERLAP,
                        env.pad_inner + width + TAB_MARGIN,
                    )
                })
                .collect();
            apply_plate_tabs(result, self.nominal, &tabs)?;
        }
        if self.carrier == GasketCarrier::Pcb && self.plate_mode == PlateMode::Plated {
            // PCB gasket tabs must never leak onto the switch plate: cut the
            // resolved tab solids of placed parts back out of the plate (the
            // cut is buffered by 0.05 mm so arc-chord mismatch with the
            // accepted outline cannot leave slivers). Synthesized tabs are not
            // in the outline yet, so there is nothing to cut for them.
            let mut cuts = Vec::new();
            for tab in self.pcb_tabs.iter().filter(|tab| !tab.synthesized) {
                let buffered = expanded_outline(
                    &[Contour {
                        hole: false,
                        points: tab.tab_outline.clone(),
                    }],
                    0.05,
                    self.document.revision,
                )?;
                cuts.extend(
                    buffered
                        .into_iter()
                        .filter(|ring| !ring.hole)
                        .map(|ring| ring.points),
                );
            }
            if !cuts.is_empty() {
                subtract_plate_cuts(result, &cuts, &[])?;
                result.nominal_plate_contours = result.plate_contours.clone();
            }
            // A floating switch plate never touches the case: inset it so the
            // bezel window (offset `front` outside the PCB) clears the plate
            // edge by at least 1.0 mm. Cutouts breaking out of the inset plate
            // keep the un-inset plate with a warning instead of blocking.
            let inset = (1. - env.front).max(0.);
            if inset > 1e-9 {
                match inset_plate_contours(&result.plate_contours, inset) {
                    Some(inset_plate) => {
                        result.plate_contours = inset_plate.clone();
                        result.nominal_plate_contours = inset_plate;
                        if let Some(plate) = result
                            .case
                            .bodies
                            .iter_mut()
                            .find(|entry| entry.body.id == "plate")
                        {
                            plate.contours = result.plate_contours.clone();
                        }
                    }
                    None => result.diagnostics.push(case_finding(
                        "plate-bezel-clearance",
                        Severity::Warning,
                        "Plate cutouts reach the board edge, so the floating plate keeps less than 1.0 mm of bezel clearance.",
                        vec!["plate".into()],
                    )),
                }
            }
        }
        match self.style {
            GasketStyle::Tadpole => {
                let cuts: Vec<_> = chosen
                    .iter()
                    .map(|(_, c, _, width)| {
                        let pin_at = add(c.at, scale(c.normal, env.pad_inner + width / 2.));
                        let r = (width * 0.75).clamp(1.8, 3.5) / 2.;
                        crate::geometry2d::regular_polygon(pin_at, r, r, 24, true)
                    })
                    .collect();
                subtract_plate_cuts(result, &cuts, &[])?;
            }
            GasketStyle::LeafSpring => {
                let mut cuts = Vec::with_capacity(chosen.len() * 2);
                let mut semantics = Vec::with_capacity(chosen.len() * 2);
                for (id, c, length, width) in chosen {
                    for (side, sign) in [("left", -1.), ("right", 1.)] {
                        let offset = sign * (length / 2. + TAB_MARGIN + LEAF_SLOT_WIDTH / 2.);
                        let slot_center = Candidate {
                            at: add(c.at, scale(c.tangent, offset)),
                            ..c.clone()
                        };
                        cuts.push(rectangle(
                            &slot_center,
                            LEAF_SLOT_WIDTH,
                            LEAF_SLOT_INWARD,
                            env.pad_inner + width + TAB_MARGIN,
                        ));
                        semantics.push(format!("leaf-slot:{id}:{side}"));
                    }
                }
                subtract_plate_cuts(result, &cuts, &semantics)?;
            }
            _ => {}
        }

        let mut bottom_features = vec![];
        let mut top_features = vec![];
        let mut bottom_semantics = result
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "bottom")
            .map(|b| b.body.feature_semantics.clone())
            .unwrap_or_default();
        let mut top_semantics = bottom_semantics.clone();
        // Round-cord diameter: the compression free thickness when specified,
        // else the authored layout width, else the Ø2.0 style nominal.
        let o_ring_cs = match self.compression {
            Some(compression) => compression.free_thickness_mm.clamp(1.5, 4.0),
            None if self.config.gasket_layout.is_some() => self.foam.width.clamp(1.5, 4.0),
            None => 2.0,
        };

        match self.style {
            GasketStyle::ORing => {
                let channel_height = env.parting - env.contact;
                let top_relief_height =
                    (env.seam - env.parting) + (o_ring_cs * 0.4).min(env.top_height * 0.5);
                // Notch the O-ring relief channel around every closure land so closure
                // bosses remain intact all the way up to the parting (B4), and
                // around every shell port opening so the groove never breaks a
                // port wall.
                for ring in self.rings {
                    let mut channel = expanded_outline(
                        std::slice::from_ref(ring),
                        env.front + o_ring_cs + env.clearance,
                        self.document.revision,
                    )?;
                    for (_, closure) in &self.closures {
                        let land =
                            self.closure_land_poly(closure, env.clearance, self.settings.tolerance);
                        channel = crate::geometry2d::subtract_polygon(&channel, &land);
                    }
                    for opening in self.shell_openings {
                        channel = crate::geometry2d::subtract_polygon(&channel, &opening.points);
                    }
                    for contour in channel.into_iter().filter(|c| !c.hole) {
                        let bottom_idx = openings.len();
                        openings.push(CaseOpening {
                            points: contour.points.clone(),
                            z: env.contact,
                            height: channel_height,
                        });
                        bottom_semantics
                            .insert(format!("opening:{bottom_idx}"), FeatureSemantic::GasketSeat);
                        let top_idx = top_openings.len();
                        top_openings.push(CaseOpening {
                            points: contour.points,
                            z: env.parting,
                            height: top_relief_height,
                        });
                        top_semantics
                            .insert(format!("opening:{top_idx}"), FeatureSemantic::GasketSeat);
                    }
                }
                // Retainer shelves terminate at `env.contact` so they support the O-ring
                // from underneath without being sliced by the O-ring channel above them.
                // A retainer landing in a port cutout is skipped instead of floating.
                for (id, c, _, _) in chosen {
                    let shelf = rectangle(
                        c,
                        2. * RETAINER_PIN_RADIUS,
                        -(env.front + o_ring_cs),
                        env.outer_offset - self.settings.tolerance,
                    );
                    if self
                        .shell_openings
                        .iter()
                        .any(|opening| overlaps(&shelf, &opening.points))
                    {
                        continue;
                    }
                    bottom_features.push(CaseFeature::SupportPrism {
                        id: format!("retainer:{id}"),
                        points: shelf,
                        z: env.floor_z,
                        height: env.contact - env.floor_z,
                    });
                }
            }
            _ => {
                let sock_extra = if self.style == GasketStyle::GasketSock {
                    SOCK_WALL
                } else {
                    0.
                };
                for (id, c, length, width) in chosen {
                    bottom_features.push(CaseFeature::SupportPrism {
                        id: format!("tower:{id}"),
                        points: rectangle(
                            c,
                            *length + 2. * (TAB_MARGIN + sock_extra),
                            -env.front,
                            env.outer_offset - self.settings.tolerance,
                        ),
                        z: env.floor_z,
                        height: env.contact - env.floor_z,
                    });
                    let pocket = rectangle(
                        c,
                        *length + 2. * (TAB_MARGIN + sock_extra + env.clearance),
                        ROOT_OVERLAP,
                        env.pad_inner + *width + TAB_MARGIN + sock_extra + env.clearance,
                    );
                    let opening_idx = openings.len();
                    openings.push(CaseOpening {
                        points: pocket.clone(),
                        z: env.contact,
                        height: env.parting - env.contact,
                    });
                    bottom_semantics.insert(
                        format!("opening:{opening_idx}"),
                        FeatureSemantic::GasketSeat,
                    );
                    // A parting seam below the upper seat splits each pad
                    // pocket across the shells: the lower shell voids up to the
                    // parting, the upper shell voids the remainder up to the
                    // seat (plus each style's own upper relief).
                    let split_void = (env.seam - env.parting).max(0.);
                    match self.style {
                        GasketStyle::GasketSock | GasketStyle::LeafSpring => {
                            let top_idx = top_openings.len();
                            top_openings.push(CaseOpening {
                                points: pocket,
                                z: env.parting,
                                height: split_void
                                    + (env.compressed + env.clearance).min(env.top_height * 0.5),
                            });
                            top_semantics
                                .insert(format!("opening:{top_idx}"), FeatureSemantic::GasketSeat);
                        }
                        GasketStyle::Tadpole => {
                            let pin_at = add(c.at, scale(c.normal, env.pad_inner + width / 2.));
                            let seat_dia = (width * 0.75).clamp(1.8, 3.5) + 1.4;
                            let lower_depth = env
                                .compressed
                                .clamp(0.2, (env.contact - env.floor_z).max(0.2));
                            let lower_id = format!("tadpole-seat-lower:{id}");
                            bottom_semantics.insert(lower_id.clone(), FeatureSemantic::GasketSeat);
                            bottom_features.push(CaseFeature::RoundSeat {
                                id: lower_id,
                                at: pin_at,
                                z: env.contact - lower_depth,
                                height: lower_depth,
                                diameter: seat_dia,
                            });
                            let upper_id = format!("tadpole-seat-upper:{id}");
                            top_semantics.insert(upper_id.clone(), FeatureSemantic::GasketSeat);
                            top_features.push(CaseFeature::RoundSeat {
                                id: upper_id,
                                at: pin_at,
                                z: env.parting,
                                height: split_void
                                    + (env.compressed + 0.3).min(env.top_height * 0.5),
                                diameter: seat_dia,
                            });
                        }
                        GasketStyle::PoronStrip | GasketStyle::ORing => {
                            if split_void > 1e-9 {
                                let top_idx = top_openings.len();
                                top_openings.push(CaseOpening {
                                    points: pocket,
                                    z: env.parting,
                                    height: split_void,
                                });
                                top_semantics.insert(
                                    format!("opening:{top_idx}"),
                                    FeatureSemantic::GasketSeat,
                                );
                            }
                        }
                    }
                }
            }
        }
        if self.is_magnets() {
            self.build_magnet_features(&mut bottom_features, &mut top_features, result)?;
        } else {
            self.build_closure_features(
                &mut bottom_features,
                &mut top_features,
                &mut bottom_semantics,
                &mut top_semantics,
                &mut openings,
                result,
            );
        }
        self.emit_closure_warnings(result);
        let Some(bottom) = result
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.id == "bottom")
        else {
            return Err("Generated case is missing its bottom body".into());
        };
        bottom.contours = self.outer.to_vec();
        bottom.body.kind = CaseKind::Tray;
        bottom.body.role = Some(BodyRole::BottomCase);
        bottom.body.z = Some(env.bottom_z);
        bottom.body.thickness = env.floor_z - env.bottom_z;
        bottom.body.wall_height = Some(env.parting - env.floor_z);
        bottom.body.wall_thickness = Some(env.wall);
        bottom.body.cavity_corner_radius =
            dfm::cavity_corner_radius(self.config, "bottom", env.parting - env.floor_z);
        bottom.body.mounts = None;
        bottom.body.gasket = None;
        bottom.body.openings = Some(openings);
        bottom.body.features = Some(bottom_features);
        bottom.body.feature_semantics = bottom_semantics;
        // Stop any sheet-bottom middle-frame ring at the lower gasket seat so it
        // does not intrude into the suspended carrier's downward travel envelope.
        if let Some(middle) = result
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.id == "middle-frame")
        {
            let middle_z = middle.body.z.unwrap_or(env.floor_z);
            let max_thickness = (env.contact - middle_z).max(0.5);
            if middle.body.thickness > max_thickness {
                middle.body.thickness = max_thickness;
                if let Some(layer) = result.stack.iter_mut().find(|l| l.id == "middle-frame") {
                    layer.thickness = max_thickness;
                }
            }
        }
        let mut top_contours = self.outer.to_vec();
        top_contours.extend(self.top_opening.iter().map(|c| Contour {
            hole: !c.hole,
            points: c.points.clone(),
        }));
        let mut top = plate_case_ir(
            self.document.revision,
            "top-case",
            "Top case",
            &self.config.board_id,
            Some(env.parting),
            env.top_height,
            top_contours,
        );
        top.body.role = Some(BodyRole::TopCase);
        top.body.cavity_corner_radius =
            dfm::cavity_corner_radius(self.config, "top-case", env.top_height);
        top.body.features = Some(top_features);
        top.body.openings = (!top_openings.is_empty()).then_some(top_openings);
        top.body.feature_semantics = top_semantics;
        result.case.bodies.push(top);
        result.stack.push(MechanicalStackLayer {
            id: "top-case".into(),
            z: env.parting,
            thickness: env.top_height,
        });

        match self.style {
            GasketStyle::PoronStrip | GasketStyle::LeafSpring => {
                let (mat_prefix, mat_name, notes) = if self.style == GasketStyle::LeafSpring {
                    (
                        "leaf-pad",
                        Some("Leaf-spring gasket pad".to_string()),
                        "Leaf-spring relief tab gasket pads.",
                    )
                } else {
                    (
                        "foam",
                        foam.material.clone(),
                        "Free cutting dimensions; preview pads use assembled thickness. Material limits and adhesive inclusion need review.",
                    )
                };
                for (id, c, length, width) in chosen {
                    result
                        .generated_materials
                        .push(MechanicalMaterialSpecification {
                            adhesive_thickness: foam.adhesive_thickness.unwrap_or(0.),
                            id: format!("{mat_prefix}:{id}"),
                            feature_id: id.clone(),
                            quantity: 2,
                            size: Vec3 {
                                x: *length,
                                y: *width,
                                z: foam.thickness,
                            },
                            preset_id: if self.style == GasketStyle::PoronStrip
                                && *length == foam.length
                                && *width == foam.width
                            {
                                foam.preset_id.clone()
                            } else {
                                None
                            },
                            material: mat_name.clone(),
                            notes: notes.into(),
                        });
                    let pad = gasket_pad_footprint(
                        c.at,
                        c.tangent,
                        c.normal,
                        *length,
                        *width,
                        env.pad_inner,
                    );
                    push_gasket_pad_bodies(
                        self.config,
                        self.document.revision,
                        result,
                        id,
                        pad,
                        [("lower", env.contact), ("upper", env.carrier_top)],
                        env.compressed,
                    );
                }
            }
            GasketStyle::GasketSock => {
                let sock_thickness = env.seam - env.contact;
                let carrier_group = match self.carrier {
                    GasketCarrier::Plate => ExplosionGroup::Plate,
                    GasketCarrier::Pcb => ExplosionGroup::Pcb,
                };
                for (id, c, length, width) in chosen {
                    let span = *length + 2. * (TAB_MARGIN + SOCK_WALL);
                    let outer_edge = env.pad_inner + *width + TAB_MARGIN;
                    let flange = rectangle(c, span, -env.pad_inner, outer_edge + SOCK_WALL);
                    // Lower and upper flanges wrap the carrier tab without intersecting it (M1).
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:sock"),
                        env.contact,
                        env.compressed,
                        vec![Contour {
                            hole: false,
                            points: flange.clone(),
                        }],
                    );
                    tag_last_gasket_body(result, ExplosionGroup::LowerGasket);
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:sock-upper"),
                        env.carrier_top,
                        env.compressed,
                        vec![Contour {
                            hole: false,
                            points: flange,
                        }],
                    );
                    tag_last_gasket_body(result, ExplosionGroup::UpperGasket);
                    let cap = rectangle(c, span, -outer_edge, outer_edge + SOCK_WALL);
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:sock-cap"),
                        env.carrier_bottom,
                        env.carrier_top - env.carrier_bottom,
                        vec![Contour {
                            hole: false,
                            points: cap,
                        }],
                    );
                    tag_last_gasket_body(result, carrier_group);
                    result
                        .generated_materials
                        .push(MechanicalMaterialSpecification {
                            adhesive_thickness: 0.,
                            id: format!("sock:{id}"),
                            feature_id: id.clone(),
                            quantity: 1,
                            size: Vec3 {
                                x: span,
                                y: *width + SOCK_WALL,
                                z: sock_thickness,
                            },
                            preset_id: None,
                            material: Some("Silicone gasket sock".into()),
                            notes: "Wrap-around silicone gasket sock.".into(),
                        });
                }
            }
            GasketStyle::Tadpole => {
                let pin_height = env.seam - env.contact;
                let carrier_group = match self.carrier {
                    GasketCarrier::Plate => ExplosionGroup::Plate,
                    GasketCarrier::Pcb => ExplosionGroup::Pcb,
                };
                for (id, c, _, width) in chosen {
                    let pin_at = add(c.at, scale(c.normal, env.pad_inner + width / 2.));
                    let hole_dia = (width * 0.75).clamp(1.8, 3.5);
                    let outer_dia = hole_dia + 1.2;
                    let stem_dia = (hole_dia - 0.1).max(0.8);
                    let bulb_points = crate::geometry2d::regular_polygon(
                        pin_at,
                        outer_dia / 2.,
                        outer_dia / 2.,
                        24,
                        true,
                    );
                    let stem_points = crate::geometry2d::regular_polygon(
                        pin_at,
                        stem_dia / 2.,
                        stem_dia / 2.,
                        24,
                        true,
                    );
                    // Lower bulb, stem fitting strictly inside the carrier hole, and upper bulb (M1).
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:tadpole"),
                        env.contact,
                        env.compressed,
                        vec![Contour {
                            hole: false,
                            points: bulb_points.clone(),
                        }],
                    );
                    tag_last_gasket_body(result, ExplosionGroup::LowerGasket);
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:tadpole-stem"),
                        env.carrier_bottom,
                        env.carrier_top - env.carrier_bottom,
                        vec![Contour {
                            hole: false,
                            points: stem_points,
                        }],
                    );
                    tag_last_gasket_body(result, carrier_group);
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:tadpole-upper"),
                        env.carrier_top,
                        env.compressed,
                        vec![Contour {
                            hole: false,
                            points: bulb_points,
                        }],
                    );
                    tag_last_gasket_body(result, ExplosionGroup::UpperGasket);
                    result
                        .generated_materials
                        .push(MechanicalMaterialSpecification {
                            adhesive_thickness: 0.,
                            id: format!("tadpole:{id}"),
                            feature_id: id.clone(),
                            quantity: 1,
                            size: Vec3 {
                                x: outer_dia,
                                y: outer_dia,
                                z: pin_height,
                            },
                            preset_id: None,
                            material: Some("Silicone tadpole pin".into()),
                            notes: "Silicone tadpole mounting pin.".into(),
                        });
                }
            }
            GasketStyle::ORing => {
                // Round-cord cross-section: the Ø `o_ring_cs` free cord bites the
                // carrier edge by the radial interference per side and seats in
                // the lower groove at `env.contact`, squeezing to the assembled
                // thickness under preload. One continuous ring per physical half.
                let o_ring_thickness = env.seam - env.contact;
                let multi = self.rings.len() > 1;
                // Inward cord offsets go through `offset_polygon`: the shared
                // `expanded_outline` preparation rejects negative clearances.
                let band = |ring: &Contour, amount: f64| {
                    crate::case::offset_polygon(&ring.points, amount, "o-ring").map(|bands| {
                        bands
                            .into_iter()
                            .map(|points| Contour {
                                hole: false,
                                points,
                            })
                            .collect::<Vec<_>>()
                    })
                };
                for (index, ring) in self.rings.iter().enumerate() {
                    let outer_contours = band(ring, o_ring_cs - O_RING_INTERFERENCE_MM)?;
                    let inner_contours = band(ring, -O_RING_INTERFERENCE_MM)?;
                    let centerline_contours = band(ring, o_ring_cs / 2. - O_RING_INTERFERENCE_MM)?;
                    let mut ring_contours = outer_contours;
                    for mut inner in inner_contours {
                        inner.hole = true;
                        inner.points.reverse();
                        ring_contours.push(inner);
                    }
                    let region = region_id(self.document, &self.config.board_id, ring, index);
                    let body_id = if multi {
                        format!("gasket:o-ring:{region}")
                    } else {
                        "gasket:o-ring".into()
                    };
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        body_id.clone(),
                        env.contact,
                        o_ring_thickness,
                        ring_contours,
                    );
                    tag_last_gasket_body(result, ExplosionGroup::LowerGasket);
                    let perimeter: f64 = centerline_contours
                        .iter()
                        .filter(|r| !r.hole)
                        .map(|r| ring_edges(r).1)
                        .sum();
                    result
                        .generated_materials
                        .push(MechanicalMaterialSpecification {
                            adhesive_thickness: 0.,
                            id: if multi {
                                format!("o-ring:{region}")
                            } else {
                                "o-ring:perimeter".into()
                            },
                            feature_id: body_id,
                            quantity: 1,
                            size: Vec3 {
                                x: perimeter,
                                y: o_ring_cs,
                                z: o_ring_cs,
                            },
                            preset_id: None,
                            material: Some("Silicone O-ring".into()),
                            notes: format!(
                                "Round-cord silicone O-ring friction mount: Ø{o_ring_cs:.2} mm free cord, {O_RING_INTERFERENCE_MM:.2} mm/side radial interference, groove seat at {seat:.2} mm.",
                                seat = env.contact,
                            ),
                        });
                }
            }
        }
        if let Some(layer) = result.stack.iter_mut().find(|l| l.id == "bottom") {
            layer.z = env.bottom_z;
            layer.thickness = env.floor_z - env.bottom_z;
        }
        if self.carrier == GasketCarrier::Pcb {
            self.build_hard_stops(chosen, result);
        }
        if self.plate_mode == PlateMode::Plateless {
            result
                .case
                .bodies
                .retain(|entry| entry.body.id != "plate" && entry.body.id != "plate-foam");
            result
                .stack
                .retain(|layer| layer.id != "plate" && layer.id != "plate-foam");
            result.plate_contours = Vec::new();
            result.nominal_plate_contours = Vec::new();
            self.emit_plateless_warnings(result);
        }
        if self.style == GasketStyle::PoronStrip {
            result.diagnostics.push(case_finding(
                "mechanical:internal-foam-material",
                Severity::Warning,
                "Foam compression limits and material tolerances are unverified; vertical geometry uses the supplied preload and tolerance.",
                vec![],
            ));
        }
        Ok(())
    }
}
