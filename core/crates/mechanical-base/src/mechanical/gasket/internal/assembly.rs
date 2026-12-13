use super::super::shared::*;
use super::constants::*;
use super::envelope::InternalEnvelope;
use super::envelope::{inset_plate_contours, tag_last_gasket_body};
use super::state::InternalGasket;
use crate::geometry2d::{add, inside_outline, overlaps, points_bounds, scale};
use crate::mechanical::dfm;
use crate::mechanical::shell_builder::{LipStepSpec, ShellBuilder};
use crate::mechanical::types::expanded_outline;
use crate::model::*;
use std::collections::BTreeMap;

/// Accumulates direct `BodyOp` emission state for the two gasket shells.
/// Openings lower to `SubtractPrism` ops with `opening:{index}` IDs, and the
/// staged feature ops append in supports-then-seats order.
struct ShellAssemblyState {
    openings: Vec<CaseOpening>,
    top_openings: Vec<CaseOpening>,
    bottom_features: Vec<BodyOp>,
    top_features: Vec<BodyOp>,
    bottom_semantics: BTreeMap<String, FeatureSemantic>,
    top_semantics: BTreeMap<String, FeatureSemantic>,
}

fn semantic_for(
    op_id: &str,
    semantics: &mut BTreeMap<String, FeatureSemantic>,
) -> Option<FeatureSemantic> {
    semantics.remove(op_id)
}

impl InternalGasket<'_> {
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
        let mut lands: Vec<Vec<Vec2>> = self
            .closures
            .iter()
            .map(|(_, c)| self.closure_land_poly(c, env.clearance, 0.))
            .collect();
        if let Some(spec) = self.magnetic_rail_spec() {
            for rail in &result.magnetic_rails {
                let c = Candidate {
                    at: rail.at,
                    tangent: rail.tangent,
                    normal: rail.normal,
                    anchor: rail.anchor,
                };
                lands.push(rectangle(
                    &c,
                    rail.length + 2.0 * spec.min_wall_mm + 2.0 * env.clearance,
                    -env.rail_inner,
                    env.outer_offset,
                ));
            }
        }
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
            .find(|entry| entry.body.role == BodyRole::BottomCase)
        else {
            return;
        };
        for (stop_id, disc) in stops {
            let idx = bottom.body.ops.len();
            ShellBuilder::push_support_prism(
                &mut bottom.body.ops,
                format!("{stop_id}:{idx}"),
                disc,
                env.floor_z,
                height,
                None,
            );
        }
    }

    pub(super) fn build_case(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        openings: Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let mut live_grooves: Option<Vec<CaseOpening>> = None;
        let mut live_step_interior: Option<Vec<Contour>> = None;
        let res = self.build_case_inner(
            chosen,
            openings,
            result,
            &mut live_grooves,
            &mut live_step_interior,
        );
        self.publish_live_outputs(live_step_interior, live_grooves, result);
        res
    }

    fn build_case_inner(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        openings: Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
        live_grooves: &mut Option<Vec<CaseOpening>>,
        live_step_interior: &mut Option<Vec<Contour>>,
    ) -> Result<(), String> {
        self.prepare_plate_for_gasket(chosen, result)?;

        let bottom_semantics: BTreeMap<String, FeatureSemantic> = BTreeMap::new();
        let top_semantics = bottom_semantics.clone();
        let mut shells = ShellAssemblyState {
            top_openings: openings.clone(),
            openings,
            bottom_features: vec![],
            top_features: vec![],
            bottom_semantics,
            top_semantics,
        };
        // Round-cord diameter: the compression free thickness.
        let o_ring_cs = self.compression.free_thickness_mm.clamp(1.5, 4.0);

        if self.style == GasketStyle::ORing {
            *live_grooves = Some(self.build_o_ring_pockets(chosen, o_ring_cs, &mut shells)?);
        } else {
            self.build_pad_pockets(chosen, &mut shells);
        }
        self.assemble_case_shells(shells, result, live_step_interior)?;
        self.build_gasket_elements(chosen, o_ring_cs, result)?;
        self.finalize_case_stack(chosen, result);
        Ok(())
    }

    fn prepare_plate_for_gasket(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let env = self.env;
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
                subtract_plate_cuts(result, &cuts)?;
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
                            .find(|entry| entry.body.role == BodyRole::Plate)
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
                subtract_plate_cuts(result, &cuts)?;
            }
            GasketStyle::LeafSpring => {
                let mut cuts = Vec::with_capacity(chosen.len() * 2);
                for (_id, c, length, width) in chosen {
                    for sign in [-1., 1.] {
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
                    }
                }
                subtract_plate_cuts(result, &cuts)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn o_ring_seat_grooves(
        &self,
        o_ring_cs: f64,
    ) -> Result<Vec<(CaseOpening, CaseOpening)>, String> {
        let env = self.env;
        let channel_height = env.parting - env.contact;
        let top_relief_height =
            (env.seam - env.parting) + (o_ring_cs * 0.4).min(env.top_height * 0.5);
        // Notch the O-ring relief channel around every closure land so closure
        // bosses remain intact all the way up to the parting (B4), and
        // around every shell port opening so the groove never breaks a
        // port wall.
        let mut pairs = Vec::new();
        for ring in self.rings {
            let mut channel = expanded_outline(
                std::slice::from_ref(ring),
                env.o_ring_channel_offset,
                self.document.revision,
            )?;
            for (_, closure) in &self.closures {
                let land = self.closure_land_poly(closure, env.clearance, self.settings.tolerance);
                channel = crate::geometry2d::subtract_polygon(&channel, &land);
            }
            for opening in self.shell_openings {
                channel = crate::geometry2d::subtract_polygon(&channel, &opening.points);
            }
            for contour in channel.into_iter().filter(|c| !c.hole) {
                pairs.push((
                    CaseOpening {
                        points: contour.points.clone(),
                        z: env.contact,
                        height: channel_height,
                    },
                    CaseOpening {
                        points: contour.points,
                        z: env.parting,
                        height: top_relief_height,
                    },
                ));
            }
        }
        Ok(pairs)
    }

    fn collect_o_ring_grooves(&self, o_ring_cs: f64) -> Vec<CaseOpening> {
        let Ok(pairs) = self.o_ring_seat_grooves(o_ring_cs) else {
            return Vec::new();
        };
        let mut bottom = Vec::with_capacity(pairs.len());
        let mut top = Vec::with_capacity(pairs.len());
        for (lower, upper) in pairs {
            bottom.push(lower);
            top.push(upper);
        }
        bottom.extend(top);
        bottom
    }

    fn build_o_ring_pockets(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        o_ring_cs: f64,
        shells: &mut ShellAssemblyState,
    ) -> Result<Vec<CaseOpening>, String> {
        let env = self.env;
        let pairs = self.o_ring_seat_grooves(o_ring_cs)?;
        let mut bottom_grooves = Vec::with_capacity(pairs.len());
        let mut top_grooves = Vec::with_capacity(pairs.len());
        for (bottom, top) in pairs {
            let bottom_idx = shells.openings.len();
            bottom_grooves.push(bottom.clone());
            shells.openings.push(bottom);
            shells
                .bottom_semantics
                .insert(format!("opening:{bottom_idx}"), FeatureSemantic::GasketSeat);
            let top_idx = shells.top_openings.len();
            top_grooves.push(top.clone());
            shells.top_openings.push(top);
            shells
                .top_semantics
                .insert(format!("opening:{top_idx}"), FeatureSemantic::GasketSeat);
        }
        bottom_grooves.extend(top_grooves);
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
            let retainer_idx = shells.bottom_features.len();
            ShellBuilder::push_support_prism(
                &mut shells.bottom_features,
                format!("retainer:{id}:{retainer_idx}"),
                shelf,
                env.floor_z,
                env.contact - env.floor_z,
                None,
            );
        }
        Ok(bottom_grooves)
    }

    fn build_pad_pockets(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        shells: &mut ShellAssemblyState,
    ) {
        let env = self.env;
        let sock_extra = if self.style == GasketStyle::GasketSock {
            SOCK_WALL
        } else {
            0.
        };
        for (id, c, length, width) in chosen {
            let tower_idx = shells.bottom_features.len();
            ShellBuilder::push_support_prism(
                &mut shells.bottom_features,
                format!("tower:{id}:{tower_idx}"),
                rectangle(
                    c,
                    *length + 2. * (TAB_MARGIN + sock_extra),
                    -env.front,
                    env.outer_offset - self.settings.tolerance,
                ),
                env.floor_z,
                env.contact - env.floor_z,
                None,
            );
            let pocket = rectangle(
                c,
                *length + 2. * (TAB_MARGIN + sock_extra + env.clearance),
                ROOT_OVERLAP,
                env.pad_inner + *width + TAB_MARGIN + sock_extra + env.clearance,
            );
            let opening_idx = shells.openings.len();
            shells.openings.push(CaseOpening {
                points: pocket.clone(),
                z: env.contact,
                height: env.parting - env.contact,
            });
            shells.bottom_semantics.insert(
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
                    let top_idx = shells.top_openings.len();
                    shells.top_openings.push(CaseOpening {
                        points: pocket,
                        z: env.parting,
                        height: split_void
                            + (env.compressed + env.clearance).min(env.top_height * 0.5),
                    });
                    shells
                        .top_semantics
                        .insert(format!("opening:{top_idx}"), FeatureSemantic::GasketSeat);
                }
                GasketStyle::Tadpole => {
                    let pin_at = add(c.at, scale(c.normal, env.pad_inner + width / 2.));
                    let seat_dia = (width * 0.75).clamp(1.8, 3.5) + 1.4;
                    let lower_depth = env
                        .compressed
                        .clamp(0.2, (env.contact - env.floor_z).max(0.2));
                    let lower_idx = shells.bottom_features.len();
                    ShellBuilder::push_round_seat(
                        &mut shells.bottom_features,
                        format!("tadpole-seat-lower:{id}:{lower_idx}"),
                        pin_at,
                        env.contact - lower_depth,
                        lower_depth,
                        seat_dia,
                        Some(FeatureSemantic::GasketSeat),
                    );
                    let upper_idx = shells.top_features.len();
                    ShellBuilder::push_round_seat(
                        &mut shells.top_features,
                        format!("tadpole-seat-upper:{id}:{upper_idx}"),
                        pin_at,
                        env.parting,
                        split_void + (env.compressed + 0.3).min(env.top_height * 0.5),
                        seat_dia,
                        Some(FeatureSemantic::GasketSeat),
                    );
                }
                GasketStyle::PoronStrip | GasketStyle::ORing => {
                    if split_void > 1e-9 {
                        let top_idx = shells.top_openings.len();
                        shells.top_openings.push(CaseOpening {
                            points: pocket,
                            z: env.parting,
                            height: split_void,
                        });
                        shells
                            .top_semantics
                            .insert(format!("opening:{top_idx}"), FeatureSemantic::GasketSeat);
                    }
                }
            }
        }
    }

    /// Resolve the alignment tongue/rabbet spec: an authored `TwoPieceSpec` lip
    /// wins; otherwise magnetic closure brings its own interlocking step
    /// (Cherish-75: 3.0 mm tall). Returns `Ok(None)` when no step applies.
    fn lip_step_spec(&self) -> Result<Option<LipStepSpec>, String> {
        let step = self
            .two_piece
            .and_then(|spec| spec.lip.clone())
            .map(|lip| LipStepSpec {
                seam_z: self.env.parting,
                height: lip.height,
                width: lip.width,
                radial_clearance: lip.radial_clearance,
                vertical_clearance: lip.vertical_clearance,
            })
            .or(match self.closure {
                CaseClosureSpec::Magnets {
                    step_height_mm,
                    radial_clearance_mm,
                    ..
                } => Some(LipStepSpec {
                    seam_z: self.env.parting,
                    width: 1.0,
                    height: *step_height_mm,
                    radial_clearance: *radial_clearance_mm,
                    vertical_clearance: 0.15,
                }),
                CaseClosureSpec::MagneticRails {
                    step_height_mm,
                    radial_clearance_mm,
                    ..
                } => Some(LipStepSpec {
                    seam_z: self.env.parting,
                    width: 1.0,
                    height: *step_height_mm,
                    radial_clearance: *radial_clearance_mm,
                    vertical_clearance: 0.15,
                }),
                _ => None,
            });
        let Some(step) = step else {
            return Ok(None);
        };
        if !step.width.is_finite()
            || !step.height.is_finite()
            || !step.radial_clearance.is_finite()
            || !step.vertical_clearance.is_finite()
            || step.width <= 0.0
            || step.height <= 0.0
            || step.radial_clearance < 0.0
            || step.vertical_clearance < 0.0
        {
            return Err(
                "The gasket alignment lip/step needs finite positive width/height and nonnegative clearances."
                    .into(),
            );
        }
        let top_z = self.env.parting + self.env.top_height;
        if step.width >= self.env.wall || step.radial_clearance >= step.width {
            return Err(
                "The gasket alignment lip/step and its clearance must fit within the mating wall."
                    .into(),
            );
        }
        if step.seam_z + step.height + step.vertical_clearance >= top_z {
            return Err(
                "The gasket alignment lip/step and its clearance must fit below the bezel top."
                    .into(),
            );
        }
        Ok(Some(step))
    }

    /// Append staged shell feature ops to `ops`, supports before seats so a
    /// later support cannot fill a bore where the two overlap.
    fn lower_features_into(features: Vec<BodyOp>, ops: &mut Vec<BodyOp>) {
        let (supports, seats) = features.into_iter().partition::<Vec<_>, _>(|op| {
            matches!(
                op,
                BodyOp::UnionPrism {
                    allow_exterior: false,
                    ..
                }
            )
        });
        ops.extend(supports);
        ops.extend(seats);
    }

    /// Lower openings onto `ops` with `opening:{index}` IDs (mirroring the
    /// deferred lowering loop), taking the semantic for each.
    fn lower_openings_into(
        openings: Vec<CaseOpening>,
        semantics: &mut BTreeMap<String, FeatureSemantic>,
        ops: &mut Vec<BodyOp>,
    ) {
        for (index, opening) in openings.into_iter().enumerate() {
            let key = format!("opening:{index}");
            let idx = ops.len();
            ShellBuilder::push_opening(
                ops,
                format!("{key}:{idx}"),
                opening.points,
                opening.z,
                opening.height,
                semantic_for(&key, semantics),
            );
        }
    }

    fn assemble_case_shells(
        &self,
        mut shells: ShellAssemblyState,
        result: &mut MechanicalAssembly,
        live_step_interior: &mut Option<Vec<Contour>>,
    ) -> Result<(), String> {
        let env = self.env;
        if self.is_magnetic_rails() {
            self.build_magnetic_rail_features(
                &mut shells.bottom_features,
                &mut shells.top_features,
                result,
            )?;
        } else if self.is_magnets() {
            self.build_magnet_features(
                &mut shells.bottom_features,
                &mut shells.top_features,
                result,
            )?;
        } else {
            self.build_closure_features(
                &mut shells.bottom_features,
                &mut shells.top_features,
                &mut shells.openings,
                result,
            );
        }
        self.emit_closure_warnings(result);
        let step = self.lip_step_spec()?;
        let (bottom, top) = if let Some(step) = step {
            let (bottom, top, interior) = self.assemble_stepped_shells(shells, step)?;
            *live_step_interior = Some(interior);
            (bottom, top)
        } else {
            self.assemble_plain_shells(shells)?
        };
        // Overlay the bottom body's data; keep its position so gasket elements
        // appended after stay in stack order.
        if let Some(existing) = result
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.role == BodyRole::BottomCase)
        {
            *existing = bottom;
        } else {
            result.case.bodies.push(bottom);
        }
        result.case.bodies.push(top);
        // Stop any sheet-bottom middle-frame ring at the lower gasket seat so it
        // does not intrude into the suspended carrier's downward travel envelope.
        if let Some(middle) = result
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.role == BodyRole::MidLayer)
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
        result.stack.push(MechanicalStackLayer {
            id: "top-case".into(),
            z: env.parting,
            thickness: env.top_height,
        });
        Ok(())
    }

    fn assemble_plain_shells(
        &self,
        mut shells: ShellAssemblyState,
    ) -> Result<(CaseIR, CaseIR), String> {
        let env = self.env;
        let mut bottom = ShellBuilder::walled_tub(
            self.document.revision,
            "bottom",
            "bottom",
            &self.config.board_id,
            env.bottom_z,
            env.floor_z,
            env.parting,
            env.wall,
            dfm::cavity_corner_radius(self.config, "bottom", env.parting - env.floor_z),
            None,
            self.outer.to_vec(),
        )?;
        let mut bottom_ops: Vec<BodyOp> = Vec::new();
        let mut top = ShellBuilder::multi_band_shell(
            self.document.revision,
            "top-case",
            "Top case",
            &self.config.board_id,
            BodyRole::TopCase,
            env.parting,
            env.top_height,
            Some(env.top_height),
            Some(env.wall),
            self.top_contours(),
        );
        let mut top_ops: Vec<BodyOp> = Vec::new();
        Self::lower_features_into(shells.bottom_features, &mut bottom_ops);
        Self::lower_openings_into(
            shells.openings,
            &mut shells.bottom_semantics,
            &mut bottom_ops,
        );
        Self::lower_features_into(shells.top_features, &mut top_ops);
        Self::lower_openings_into(shells.top_openings, &mut shells.top_semantics, &mut top_ops);
        // Extrude the top band, then cut the key window with filleted corners.
        let outer_contours = self.outer.to_vec();
        let top_contours = self.top_contours();
        top.extrude_band(
            "top-stock",
            &top_contours,
            env.parting,
            env.parting + env.top_height,
        )?;
        let radius = dfm::cavity_corner_radius(self.config, "top-case", env.top_height);
        self.subtract_key_window(&mut top, &outer_contours, radius, env)?;
        // Apply the pre-built feature ops after the stock bands so cuts apply
        // over the extruded stock.
        Self::apply_ops(&mut bottom, bottom_ops)?;
        Self::apply_ops(&mut top, top_ops)?;
        Ok((bottom.build(), top.build()))
    }

    /// Replay lowered feature ops onto the builder, preserving their IDs.
    fn apply_ops(builder: &mut ShellBuilder, ops: Vec<BodyOp>) -> Result<(), String> {
        for op in ops {
            match op {
                BodyOp::Extrude { .. }
                | BodyOp::UnionPrism { .. }
                | BodyOp::SubtractPrism { .. }
                | BodyOp::UnionCylinder { .. }
                | BodyOp::SubtractCylinder { .. }
                | BodyOp::SubtractCone { .. } => builder.push_op(op),
                _ => {
                    return Err("Gasket feature lowering produced an unsupported op.".into());
                }
            }
        }
        Ok(())
    }

    fn top_contours(&self) -> Vec<Contour> {
        let mut contours = self.outer.to_vec();
        contours.extend(self.top_opening.iter().map(|c| Contour {
            hole: !c.hole,
            points: c.points.clone(),
        }));
        contours
    }

    /// Cut the key window from the extruded top band. The window is
    /// `outer \ top_opening`; fillets come from `fillet_profile_with_arcs`
    /// with the top cavity radius.
    fn subtract_key_window(
        &self,
        top: &mut ShellBuilder,
        outer: &[Contour],
        radius: Option<f64>,
        env: &InternalEnvelope,
    ) -> Result<(), String> {
        let z_min = env.parting;
        let z_max = env.parting + env.top_height;
        let window: Vec<Contour> = self.top_opening.to_vec();
        if window.is_empty() {
            return Ok(());
        }
        for ring in outer.iter().filter(|c| !c.hole) {
            let owned: Vec<Vec<Vec2>> = window
                .iter()
                .filter(|hole| {
                    boardstudio_contracts::polygon_contains(&ring.points, hole.points[0])
                })
                .map(|hole| hole.points.clone())
                .collect();
            if owned.is_empty() {
                continue;
            }
            let filleted =
                radius.and_then(|r| crate::case::fillet_profile_with_arcs(&ring.points, &owned, r));
            let (sampled, exact) = match filleted {
                Some(((_, sampled), (_, exact))) => (sampled, exact),
                None => (owned, Vec::new()),
            };
            for (j, points) in sampled.into_iter().enumerate() {
                let ring = if let Some(er) = exact.get(j) {
                    if er
                        .segments
                        .iter()
                        .any(|s| matches!(s, RingSegment::Arc { .. }))
                    {
                        er.clone()
                    } else {
                        ExactRing::from_polygon(&points)
                    }
                } else {
                    ExactRing::from_polygon(&points)
                };
                top.subtract_prism(&format!("key-window:{j}"), ring, z_min, z_max, None);
            }
        }
        Ok(())
    }

    fn compute_step_interior(
        &self,
        rabbet_rings: &[Contour],
        groove_inner_offset: f64,
    ) -> Vec<(usize, usize, Vec<Vec2>)> {
        let mut out = Vec::new();
        for (index, ring) in rabbet_rings.iter().enumerate() {
            if let Ok(interior) = crate::case::offset_polygon(
                &ring.points,
                -groove_inner_offset,
                "gasket-alignment-interior",
            ) {
                for (sub, points) in interior.into_iter().enumerate() {
                    out.push((index, sub, points));
                }
            }
        }
        out
    }

    fn fallback_step_interior(&self) -> Vec<Contour> {
        if let Ok(Some(step)) = self.lip_step_spec() {
            let rabbet_rings = if step.radial_clearance == 0.0 {
                self.outer.to_vec()
            } else {
                expanded_outline(
                    self.outer,
                    2.0 * step.radial_clearance,
                    self.document.revision,
                )
                .unwrap_or_else(|_| self.outer.to_vec())
            };
            let groove_inner_offset = (self.env.wall + step.radial_clearance)
                .max(step.width + step.radial_clearance + 0.4);
            return self
                .compute_step_interior(&rabbet_rings, groove_inner_offset)
                .into_iter()
                .map(|(_, _, points)| Contour {
                    points,
                    hole: false,
                })
                .collect();
        }
        if self.env.groove_inner_offset > 0.0 {
            return self
                .compute_step_interior(self.outer, self.env.groove_inner_offset)
                .into_iter()
                .map(|(_, _, points)| Contour {
                    points,
                    hole: false,
                })
                .collect();
        }
        Vec::new()
    }

    pub(super) fn publish_live_outputs(
        &self,
        step_interior_override: Option<Vec<Contour>>,
        gasket_grooves_override: Option<Vec<CaseOpening>>,
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let sock_extra = if self.style == GasketStyle::GasketSock {
            SOCK_WALL
        } else {
            0.0
        };
        let tower = (self.style != GasketStyle::ORing)
            .then(|| {
                let inner = env.front;
                let width = env.outer_offset - self.settings.tolerance - env.front;
                let extra_length = 2.0 * (TAB_MARGIN + sock_extra);
                let z_band = (env.floor_z, env.contact);
                (width.is_finite()
                    && width > 0.0
                    && inner.is_finite()
                    && z_band.0.is_finite()
                    && z_band.1.is_finite()
                    && z_band.1 > z_band.0)
                    .then_some(LiveGasketTower {
                        inner,
                        width,
                        extra_length,
                        z_band,
                    })
            })
            .flatten();
        let upper_z_band = (self.style != GasketStyle::ORing
            && env.compressed.is_finite()
            && env.compressed > 0.0
            && env.carrier_top.is_finite())
        .then_some((env.carrier_top, env.carrier_top + env.compressed));
        let tadpole_stem = (self.style == GasketStyle::Tadpole
            && env.carrier_top > env.carrier_bottom)
            .then(|| {
                let carrier_group = match self.carrier {
                    GasketCarrier::Plate => ExplosionGroup::Plate,
                    GasketCarrier::Pcb => ExplosionGroup::Pcb,
                };
                ((env.carrier_bottom, env.carrier_top), carrier_group)
            });
        let live_gasket = LiveGasketContext {
            style: self.style,
            pad_inner: env.pad_inner,
            upper_z_band,
            tadpole_stem,
            tower,
        };
        let live_magnetic_shell = (self.is_magnets() || self.is_magnetic_rails()).then(|| {
            let o_ring_cs = self.compression.free_thickness_mm.clamp(1.5, 4.0);
            let step_interior =
                step_interior_override.unwrap_or_else(|| self.fallback_step_interior());
            let top_cutouts = self
                .top_opening
                .iter()
                .filter(|c| !c.hole)
                .map(|c| c.points.clone())
                .collect();
            let gasket_grooves = if self.style == GasketStyle::ORing {
                gasket_grooves_override.unwrap_or_else(|| self.collect_o_ring_grooves(o_ring_cs))
            } else {
                Vec::new()
            };
            let pockets = self.magnet_pocket_bands();
            let (lower_bar_rounded, upper_bar_rounded) = self.bar_end_caps_rounded();
            LiveMagneticShell {
                floor: env.floor_z,
                seam: env.parting,
                roof: env.parting + env.top_height,
                step_interior,
                top_cutouts,
                gasket_grooves,
                magnet_pocket_radius: pockets.as_ref().map(|p| p.radius),
                lower_pocket: pockets.as_ref().map(|p| p.lower),
                upper_pocket: pockets.as_ref().map(|p| p.upper),
                lower_bar_rounded,
                upper_bar_rounded,
            }
        });
        result.live_placement = Some(LivePlacementContext {
            effective_board_contours: Vec::new(),
            outer_shell_contours: self.outer.to_vec(),
            keepouts: Vec::new(),
            datums: LiveStackDatums {
                pcb_bottom: 0.0,
                plate_bottom: 0.0,
                suspension_top: 0.0,
                stack_range: (0.0, 0.0),
                battery_z_band: None,
                tray_driver_radius: None,
                clearance: 0.0,
                minimum_wall: 0.0,
                settings_tolerance: 0.0,
                travel_down: 0.0,
                travel_up: 0.0,
                travel_tolerance: 0.0,
            },
            closure_spec: None,
            gasket: Some(live_gasket),
            magnetic_shell: live_magnetic_shell,
            battery_underside_plane: None,
        });
    }

    fn assemble_stepped_shells(
        &self,
        mut shells: ShellAssemblyState,
        step: LipStepSpec,
    ) -> Result<(CaseIR, CaseIR, Vec<Contour>), String> {
        let env = self.env;
        let lip_top = env.parting + step.height;
        let mut bottom = ShellBuilder::walled_tub(
            self.document.revision,
            "bottom",
            "bottom",
            &self.config.board_id,
            env.bottom_z,
            env.floor_z,
            lip_top,
            env.wall,
            dfm::cavity_corner_radius(self.config, "bottom", env.parting - env.floor_z),
            None,
            self.outer.to_vec(),
        )?;
        bottom.add_alignment_tongue(self.outer, step);
        let mut top = ShellBuilder::multi_band_shell(
            self.document.revision,
            "top-case",
            "Top case",
            &self.config.board_id,
            BodyRole::TopCase,
            env.parting,
            env.top_height,
            Some(env.top_height),
            Some(env.wall),
            self.top_contours(),
        );
        let outer_contours = self.outer.to_vec();
        let top_contours = self.top_contours();
        top.extrude_band(
            "top-stock",
            &top_contours,
            env.parting,
            env.parting + env.top_height,
        )?;
        let radius = dfm::cavity_corner_radius(self.config, "top-case", env.top_height);
        self.subtract_key_window(&mut top, &outer_contours, radius, env)?;
        let rabbet_rings = if step.radial_clearance == 0.0 {
            self.outer.to_vec()
        } else {
            expanded_outline(
                self.outer,
                2.0 * step.radial_clearance,
                self.document.revision,
            )?
        };
        top.add_alignment_rabbet(&rabbet_rings, &[], step, Some(env.groove_inner_offset))?;
        // Restore the interior solid inside the annular tongue groove so upper
        // gasket seats and inboard magnet/screw pockets retain full stock from
        // the parting seam up to the bezel top.
        let top_holes: Vec<ExactRing> = self
            .top_contours()
            .into_iter()
            .filter(|ring| ring.hole)
            .map(|ring| ExactRing::from_polygon(&ring.points))
            .collect();
        let groove_inner_offset =
            (env.wall + step.radial_clearance).max(step.width + step.radial_clearance + 0.4);
        let interior_pieces = self.compute_step_interior(&rabbet_rings, groove_inner_offset);
        let mut step_interior = Vec::with_capacity(interior_pieces.len());
        for (index, sub, points) in interior_pieces {
            let holes = top_holes
                .iter()
                .filter(|hole| boardstudio_contracts::polygon_contains(&points, hole.start))
                .cloned()
                .collect();
            top.extrude_ring(
                format!("alignment-interior:{index}:{sub}"),
                ExactRing::from_polygon(&points),
                holes,
                env.parting,
                env.parting + step.height + step.vertical_clearance,
            );
            step_interior.push(Contour {
                points,
                hole: false,
            });
        }
        let mut bottom_ops: Vec<BodyOp> = Vec::new();
        let mut top_ops: Vec<BodyOp> = Vec::new();
        Self::lower_features_into(shells.bottom_features, &mut bottom_ops);
        Self::lower_openings_into(
            shells.openings,
            &mut shells.bottom_semantics,
            &mut bottom_ops,
        );
        Self::lower_features_into(shells.top_features, &mut top_ops);
        Self::lower_openings_into(shells.top_openings, &mut shells.top_semantics, &mut top_ops);
        Self::apply_ops(&mut bottom, bottom_ops)?;
        Self::apply_ops(&mut top, top_ops)?;
        Ok((bottom.build(), top.build(), step_interior))
    }

    fn build_gasket_elements(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        o_ring_cs: f64,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        match self.style {
            GasketStyle::PoronStrip | GasketStyle::LeafSpring => {
                self.build_strip_gasket_elements(chosen, result);
            }
            GasketStyle::GasketSock => {
                self.build_sock_gasket_elements(chosen, result);
            }
            GasketStyle::Tadpole => {
                self.build_tadpole_gasket_elements(chosen, result);
            }
            GasketStyle::ORing => {
                self.build_o_ring_gasket_elements(o_ring_cs, result)?;
            }
        }
        Ok(())
    }

    fn build_strip_gasket_elements(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let foam = self.foam;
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
            let pad =
                gasket_pad_footprint(c.at, c.tangent, c.normal, *length, *width, env.pad_inner);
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

    fn build_sock_gasket_elements(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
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

    fn build_tadpole_gasket_elements(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        let pin_height = env.seam - env.contact;
        let carrier_group = match self.carrier {
            GasketCarrier::Plate => ExplosionGroup::Plate,
            GasketCarrier::Pcb => ExplosionGroup::Pcb,
        };
        for (id, c, _, width) in chosen {
            let pin_at = add(c.at, scale(c.normal, env.pad_inner + width / 2.));
            let (bulb_radius, stem_radius) = tadpole_pin_radii(*width);
            let outer_dia = bulb_radius * 2.;
            let bulb_points =
                crate::geometry2d::regular_polygon(pin_at, bulb_radius, bulb_radius, 24, true);
            let stem_points =
                crate::geometry2d::regular_polygon(pin_at, stem_radius, stem_radius, 24, true);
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

    fn build_o_ring_gasket_elements(
        &self,
        o_ring_cs: f64,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let env = self.env;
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
        Ok(())
    }

    fn finalize_case_stack(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        let env = self.env;
        if let Some(layer) = result.stack.iter_mut().find(|l| l.id == "bottom") {
            layer.z = env.bottom_z;
            layer.thickness = env.floor_z - env.bottom_z;
        }
        if self.carrier == GasketCarrier::Pcb {
            self.build_hard_stops(chosen, result);
        }
        if self.plate_mode == PlateMode::Plateless {
            result.case.bodies.retain(|entry| {
                entry.body.role != BodyRole::Plate
                    && !(entry.body.role == BodyRole::Foam
                        && entry.body.explosion_group == Some(ExplosionGroup::Plate))
            });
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
    }
}
