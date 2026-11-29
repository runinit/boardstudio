//! Versioned internal plate-tab construction. Legacy projects never enter this path.
use super::*;
use crate::geometry2d::{
    point_segment_distance, points_bounds, polygon_within_contours as contained,
};
use crate::mechanical::keepouts::KeepoutMap;
mod motion;
mod placement;

const MAX_SUPPORTS: usize = 64;
const CLOSURE_SPACING_MM: f64 = 120.;
const MAX_AUTOMATIC_CLOSURES: usize = 64;
const CLOSURE_END_PREFERENCE_MM: f64 = 20.;
const TAB_MARGIN: f64 = 0.5;
const ROOT_OVERLAP: f64 = 0.6;
const SOCK_WALL: f64 = 0.4;
const RETAINER_PIN_RADIUS: f64 = 1.0;
const LEAF_SLOT_WIDTH: f64 = 1.0;
const LEAF_SLOT_INWARD: f64 = 1.0;
// The preparer quantizes both boundaries to 0.001 mm; reserve both roundings.
const OFFSET_GRID_ALLOWANCE: f64 = 0.002;

fn remaining_wall(pocket: &[Vec2], outer: &[Contour]) -> f64 {
    let mut minimum = f64::INFINITY;
    for (a, b) in pocket
        .iter()
        .zip(pocket.iter().cycle().skip(1))
        .take(pocket.len())
    {
        for contour in outer {
            for (c, d) in contour
                .points
                .iter()
                .zip(contour.points.iter().cycle().skip(1))
                .take(contour.points.len())
            {
                minimum = minimum
                    .min(point_segment_distance(*a, *c, *d))
                    .min(point_segment_distance(*c, *a, *b));
            }
        }
    }
    minimum
}

fn retainer_installation(config: &MechanicalConfiguration) -> Option<InsertInstallation> {
    match part_method(config, "top-case") {
        PlateMethod::Printed
            if dfm::process_profile(config, "top-case")
                == Some(ManufacturingProcessProfile::Jlc3dpSla) =>
        {
            Some(InsertInstallation::Tapped)
        }
        PlateMethod::Printed => Some(InsertInstallation::HeatSet),
        PlateMethod::Cnc => Some(InsertInstallation::Tapped),
        _ => None,
    }
}

pub(in crate::mechanical) fn reconcile_installation(config: &mut MechanicalConfiguration) {
    if let Some(installation) = retainer_installation(config)
        && let Some(settings) = &mut config.internal_gasket
    {
        settings.hardware.installation = installation;
    }
}

fn validate(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    foam: &MechanicalGasketLayout,
) -> Result<(), String> {
    let hardware = &settings.hardware;
    let positive = [
        settings.minimum_wall,
        foam.length,
        foam.width,
        foam.thickness,
        hardware.head_diameter,
        hardware.head_height,
        hardware.hole_diameter,
        hardware.insert_diameter,
        hardware.seat_diameter,
        hardware.seat_depth,
        hardware.engagement,
        hardware.bottoming_clearance,
        hardware.roof,
        hardware.surround,
        hardware.thread_diameter,
        hardware.pitch,
        hardware.insert_length,
        hardware.seat_lead_depth,
        hardware.seat_lead_diameter,
        hardware.bearing_thickness,
    ];
    if positive.iter().any(|v| !v.is_finite() || *v <= 0.)
        || [
            settings.support_clearance.unwrap_or(config.clearance),
            settings.tolerance,
            hardware.thread_start,
            hardware.tip_allowance,
        ]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.)
        || !(2..=64).contains(&settings.support_count)
        || !foam.compression.is_finite()
        || !(0.0..0.5).contains(&foam.compression)
        || hardware.screw_lengths.is_empty()
        || hardware
            .screw_lengths
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.)
    {
        return Err(
            "Internal gasket dimensions, hardware and support count must be finite and feasible."
                .into(),
        );
    }
    if hardware.id.is_empty()
        || hardware.thread.is_empty()
        || hardware.hole_diameter <= hardware.thread_diameter
        || (hardware.installation == InsertInstallation::Tapped
            && hardware.pitch >= hardware.thread_diameter)
        || hardware.thread_start + hardware.engagement > hardware.insert_length
        || hardware.seat_depth < hardware.insert_length + hardware.bottoming_clearance
        || hardware.seat_lead_depth >= hardware.seat_depth
        || hardware.seat_lead_diameter <= hardware.seat_diameter
        || hardware.seat_lead_diameter > hardware.insert_diameter
        || hardware
            .fixed_length
            .is_some_and(|v| !v.is_finite() || v <= 0. || !hardware.screw_lengths.contains(&v))
    {
        return Err("Custom closure requires compatible thread, insert length, lead-in, bearing material and a listed fixed screw length.".into());
    }
    if !matches!(
        part_method(config, "bottom"),
        PlateMethod::Printed | PlateMethod::Cnc
    ) || retainer_installation(config).as_ref() != Some(&hardware.installation)
    {
        return Err("Selected insert installation is incompatible with the top-case process; supply a matching printed or machined installation specification.".into());
    }
    if config.wall_thickness < settings.minimum_wall {
        return Err("Nominal wall is smaller than the minimum wall behind gasket pockets.".into());
    }
    if hardware.head_diameter <= hardware.hole_diameter
        || hardware.seat_diameter >= hardware.insert_diameter
        || hardware.engagement + hardware.bottoming_clearance > hardware.seat_depth
    {
        return Err(
            "Closure head, insert seat, engagement and bottoming clearance are incompatible."
                .into(),
        );
    }
    let travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL);
    if !travel.is_finite() || travel <= 0. {
        return Err("Gasket travel must be positive and finite.".into());
    }
    if foam
        .adhesive_thickness
        .is_some_and(|v| !v.is_finite() || v < 0.)
        || foam.minimum_foam_thickness.is_some_and(|v| {
            !v.is_finite()
                || v < 0.
                || v > foam.thickness
                || foam.thickness * (1. - foam.compression) - travel - settings.tolerance < v
        })
    {
        return Err("Adhesive thickness or the minimum compressed foam thickness is incompatible with the requested travel.".into());
    }
    if travel + settings.tolerance >= foam.thickness * foam.compression {
        return Err("Upper or lower pad loses contact before the requested vertical travel; reduce travel or choose a different preload.".into());
    }
    if travel + settings.tolerance >= foam.thickness * (1. - foam.compression) {
        return Err(
            "The compressing gasket has no remaining thickness at the vertical travel limit."
                .into(),
        );
    }
    Ok(())
}

fn candidates(ring: &Contour, margin: f64) -> Vec<Candidate> {
    let (lengths, perimeter) = ring_edges(ring);
    let mut travelled = 0.;
    let mut candidates = vec![];
    for (edge, length) in lengths.into_iter().enumerate() {
        if length == 0. {
            continue;
        }
        let a = ring.points[edge];
        let b = ring.points[(edge + 1) % ring.points.len()];
        let tangent = Vec2 {
            x: (b.x - a.x) / length,
            y: (b.y - a.y) / length,
        };
        let mut t = margin;
        while t <= length - margin {
            candidates.push(Candidate {
                at: add(a, scale(tangent, t)),
                tangent,
                normal: Vec2 {
                    x: tangent.y,
                    y: -tangent.x,
                },
                anchor: (travelled + t) / perimeter,
            });
            t += 1.;
        }
        travelled += length;
    }
    candidates
}

fn reflect(candidate: &Candidate, axis: f64) -> Candidate {
    Candidate {
        at: reflect_x(candidate.at, axis),
        tangent: Vec2 {
            x: -candidate.tangent.x,
            y: candidate.tangent.y,
        },
        normal: Vec2 {
            x: -candidate.normal.x,
            y: candidate.normal.y,
        },
        anchor: candidate.anchor,
    }
}

fn nearest(candidates: &[Candidate], ideal: f64) -> Option<Candidate> {
    candidates
        .iter()
        .min_by(|a, b| {
            anchor_distance(a.anchor, ideal).total_cmp(&anchor_distance(b.anchor, ideal))
        })
        .cloned()
}

fn keycap_envelopes(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> Result<Vec<Vec<Vec2>>, String> {
    let board = document
        .boards
        .iter()
        .find(|b| b.id == config.board_id)
        .ok_or("Board is missing")?;
    let mut caps = vec![];
    for part in document
        .parts
        .iter()
        .filter(|p| board.part_ids.contains(&p.id))
    {
        let definition = document
            .definitions
            .iter()
            .find(|d| d.id == part.definition_id);
        let Some(size) = part.keycap.or_else(|| definition.and_then(|d| d.keycap)) else {
            continue;
        };
        if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0. || size.y <= 0. {
            return Err(format!("Keycap {} needs positive finite bounds", part.id));
        }
        let local = crate::geometry2d::centered_rect(size);
        let evaluated = crate::matrix::layout::evaluated_part(document, part);
        let outline = Contour {
            points: transform_part_points(&evaluated, &local),
            hole: false,
        };
        caps.extend(
            expanded_outline(&[outline], config.clearance, document.revision)?
                .into_iter()
                .map(|c| c.points),
        );
    }
    Ok(caps)
}

fn required_offset(
    rings: &[Contour],
    envelopes: &[Vec<Vec2>],
    revision: u64,
) -> Result<f64, String> {
    if envelopes.iter().all(|p| contained(p, rings)) {
        return Ok(0.);
    }
    let mut upper = 1.;
    let mut lower = 0.;
    loop {
        let offset = expanded_outline(rings, upper, revision)?;
        if envelopes.iter().all(|p| contained(p, &offset)) {
            break;
        }
        lower = upper;
        upper *= 2.;
        if upper > 128. {
            return Err("Moving envelope requires more than the bounded 128 mm case-offset search; review the board and component positions.".into());
        }
    }
    while upper - lower > 0.001 {
        let middle = (upper + lower) / 2.;
        let offset = expanded_outline(rings, middle, revision)?;
        if envelopes.iter().all(|p| contained(p, &offset)) {
            upper = middle;
        } else {
            lower = middle;
        }
    }
    Ok((upper * 1000.).ceil() / 1000.)
}

struct InternalEnvelope {
    compressed: f64,
    front: f64,
    seam: f64,
    pad_inner: f64,
    contact: f64,
    floor_z: f64,
    bottom_z: f64,
    length: f64,
    boss_depth: f64,
    top_height: f64,
    boss_radius: f64,
    closure_radius: f64,
    cavity_offset: f64,
    outer_offset: f64,
    clearance: f64,
}

fn closure_land(
    c: &Candidate,
    env: &InternalEnvelope,
    extra_width: f64,
    outer_inset: f64,
) -> Vec<Vec2> {
    rectangle(
        c,
        2. * env.closure_radius + extra_width,
        -env.front,
        env.outer_offset - outer_inset,
    )
}

fn select_closure_screw(
    settings: &InternalGasketConfiguration,
    seam: f64,
    bottom_z: f64,
    floor_z: f64,
    clearance: f64,
) -> Result<(f64, f64), String> {
    let hardware = &settings.hardware;
    let grip = seam - (bottom_z + hardware.head_height);
    let length_correction = match hardware.length_datum {
        ScrewLengthDatum::UnderHead => 0.,
        ScrewLengthDatum::Overall => hardware.head_height,
        ScrewLengthDatum::Unresolved => {
            return Err(
                "Selected screw length datum is unresolved; supply a product drawing or explicit Custom datum.".into(),
            );
        }
    };
    if hardware.head_profile == ScrewHeadProfile::Countersunk
        && hardware.length_datum != ScrewLengthDatum::Overall
    {
        return Err("Countersunk screw length must use the overall-length datum.".into());
    }
    let available: Vec<_> = hardware
        .screw_lengths
        .iter()
        .copied()
        .filter(|l| hardware.fixed_length.is_none_or(|fixed| fixed == *l))
        .collect();
    let fits = |length: f64| {
        let reach = length - length_correction;
        reach - hardware.tip_allowance >= grip + hardware.thread_start + hardware.engagement
            && reach <= grip + hardware.seat_depth - hardware.bottoming_clearance
    };
    if let Some(length) = available
        .iter()
        .copied()
        .filter(|l| fits(*l))
        .min_by(f64::total_cmp)
    {
        return Ok((length, 0.));
    }
    available
        .iter()
        .copied()
        .filter_map(|length| {
            let depth = grip
                + hardware.thread_start
                + hardware.engagement
                + hardware.tip_allowance
                - (length - length_correction);
            (depth > 0. && depth < seam - floor_z - clearance && length > length_correction)
                .then_some((length, depth))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or_else(|| {
            "No listed screw reaches the insert with a supported boss and receiving clearance; choose a compatible length or insert.".into()
        })
}

#[allow(clippy::too_many_arguments)]
fn resolve_internal_envelope(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    spec: GasketSpec<'_>,
    foam: &MechanicalGasketLayout,
    result: &MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    rings: &[Contour],
) -> Result<(InternalEnvelope, Vec<Vec<Vec2>>), String> {
    let style = spec.style;
    let two_piece = spec.two_piece;
    let hardware = &settings.hardware;
    let clearance = config.clearance.max(settings.tolerance);
    let compressed = super::super::datums::gasket_compressed_thickness(foam);
    let travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL);
    let front = settings.support_clearance.unwrap_or(config.clearance) + settings.tolerance;
    let seam =
        super::super::datums::gasket_seam_z(config.plate_to_pcb + config.plate_thickness, foam);
    let mut caps = keycap_envelopes(document, config)?;
    let mut component_envelopes = vec![];
    for (_, volume) in component_volumes {
        let expanded = expanded_outline(
            &[Contour {
                points: volume.points.clone(),
                hole: false,
            }],
            clearance,
            document.revision,
        )?;
        if volume.z + volume.height + travel + settings.tolerance > seam {
            caps.extend(expanded.iter().map(|c| c.points.clone()));
        }
        component_envelopes.extend(expanded.into_iter().map(|c| c.points));
    }
    let component_offset = required_offset(rings, &component_envelopes, document.revision)?;
    let cap_offset = required_offset(rings, &caps, document.revision)?;
    let pad_inner = front.max(cap_offset) + TAB_MARGIN;
    let maximum_width = foam
        .supports
        .iter()
        .filter_map(|s| s.width)
        .fold(foam.width, f64::max);
    let pocket_outer = match style {
        GasketStyle::GasketSock => pad_inner + maximum_width + TAB_MARGIN + SOCK_WALL + clearance,
        GasketStyle::ORing => (pad_inner + maximum_width + TAB_MARGIN + clearance)
            .max(front + foam.width.clamp(1.5, 4.0) + clearance + 1.0),
        _ => pad_inner + maximum_width + TAB_MARGIN + clearance,
    };
    let contact = config.plate_to_pcb - compressed;
    let old_bottom = result
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .ok_or("Bottom case is missing")?;
    // Apply the motion reserve to occupied layers. A fixed module support
    // can extend below that envelope and already sets the nominal floor.
    let occupied_bottom = result
        .stack
        .iter()
        .filter(|layer| matches!(layer.id.as_str(), "pcb" | "bottom-foam" | "battery"))
        .map(|layer| layer.z)
        .chain(component_volumes.iter().map(|(_, volume)| volume.z))
        .fold(-config.pcb_thickness, f64::min);
    let nominal_floor = old_bottom.body.z.unwrap_or(0.) + old_bottom.body.thickness;
    let (floor_z, bottom_z) = super::super::datums::gasket_floor_and_bottom(
        config,
        settings,
        nominal_floor,
        occupied_bottom,
        travel,
    );
    if contact <= floor_z {
        return Err("Lower pad leaves no positive support tower above the floor.".into());
    }
    let (length, boss_depth) = select_closure_screw(settings, seam, bottom_z, floor_z, clearance)?;
    let mut top_height = (hardware.seat_depth - boss_depth + hardware.roof).max(hardware.roof);
    if let Some(spec) = two_piece
        && spec.bezel_top_height.is_finite()
        && spec.bezel_top_height > seam
    {
        // `bezel_top_height` is measured from `pcb_top = 0.0` (matching `EnclosureDatums`).
        top_height = top_height.max(spec.bezel_top_height - seam);
    }
    let boss_radius = hardware.insert_diameter / 2. + hardware.surround;
    let closure_radius = (hardware.head_diameter.max(hardware.insert_diameter) / 2.
        + hardware.surround)
        .max(if boss_depth > 0. {
            boss_radius + clearance + hardware.surround
        } else {
            0.
        });
    let cavity_radius = dfm::cavity_corner_radius(config, "bottom", seam - floor_z);
    let cavity_offset = dfm::cavity_clearance(config.clearance, cavity_radius)
        .max(component_offset)
        .max(
            pocket_outer + settings.tolerance + OFFSET_GRID_ALLOWANCE
                - (config.wall_thickness - settings.minimum_wall),
        )
        .max(front + 2. * closure_radius + settings.tolerance - config.wall_thickness);
    let outer_offset = cavity_offset + config.wall_thickness;
    Ok((
        InternalEnvelope {
            compressed,
            front,
            seam,
            pad_inner,
            contact,
            floor_z,
            bottom_z,
            length,
            boss_depth,
            top_height,
            boss_radius,
            closure_radius,
            cavity_offset,
            outer_offset,
            clearance,
        },
        caps,
    ))
}

struct InternalGasket<'a> {
    document: &'a ProjectDoc,
    config: &'a MechanicalConfiguration,
    settings: &'a InternalGasketConfiguration,
    style: GasketStyle,
    foam: &'a MechanicalGasketLayout,
    nominal: &'a [Contour],
    rings: &'a [Contour],
    outer: &'a [Contour],
    top_opening: &'a [Contour],
    keepouts: &'a KeepoutMap,
    closures: Vec<(String, Candidate)>,
    env: &'a InternalEnvelope,
}

impl InternalGasket<'_> {
    fn clears_keepouts(&self, polygon: &[Vec2], owner: Option<&str>) -> bool {
        let bounds = points_bounds(polygon);
        !self
            .keepouts
            .entries()
            .iter()
            .any(|entry| owner != Some(entry.owner.as_str()) && entry.overlaps(polygon, bounds))
    }

    fn pocket(&self, c: &Candidate, length: f64, width: f64) -> Vec<Vec2> {
        rectangle(
            c,
            length + 2. * TAB_MARGIN + 2. * self.env.clearance,
            ROOT_OVERLAP,
            self.env.pad_inner + width + TAB_MARGIN + self.env.clearance,
        )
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

    fn resolve_closures(
        &mut self,
        caps: &[Vec<Vec2>],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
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
    fn valid_support(&self, candidate: &Candidate, length: f64, width: f64) -> bool {
        let clearance = self.env.clearance;
        let tab_outer = self.env.pad_inner + width + TAB_MARGIN;
        let pocket_outer = tab_outer + clearance;
        let pocket = rectangle(
            candidate,
            length + 2. * TAB_MARGIN + 2. * clearance + 1.,
            ROOT_OVERLAP,
            pocket_outer,
        );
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
        let buffered = expanded_outline(
            &[Contour {
                points: pocket.clone(),
                hole: false,
            }],
            self.settings.minimum_wall + self.settings.tolerance,
            self.document.revision,
        );
        let pad = rectangle(
            candidate,
            length,
            -self.env.pad_inner,
            self.env.pad_inner + width,
        );
        let tower = rectangle(
            candidate,
            length + 2. * TAB_MARGIN,
            -self.env.front,
            self.env.outer_offset - self.settings.tolerance,
        );
        contained(&root, self.outer)
            && contained(&tower, self.outer)
            && remaining_wall(&pocket, self.outer) + 1e-9
                >= self.settings.minimum_wall + self.settings.tolerance
            && !self
                .top_opening
                .iter()
                .any(|opening| overlaps(&pad, &opening.points))
            && buffered
                .is_ok_and(|contours| contours.iter().all(|c| contained(&c.points, self.outer)))
            && !self.rings.iter().any(|r| overlaps(&outward, &r.points))
            && !self
                .nominal
                .iter()
                .filter(|c| c.hole)
                .any(|hole| overlaps(&root, &hole.points))
            && self.clears_keepouts(&pocket, None)
            && self.clears_keepouts(&tower, None)
            && !self
                .closures
                .iter()
                .any(|(_, c)| overlaps(&pocket, &closure_land(c, self.env, clearance, 0.)))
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
                || !self.valid_support(&c, length, width)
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
                self.valid_support(c, length, foam.width)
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
                            self.valid_support(&reflect(c, link.axis_x), length, foam.width)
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

    fn plan_supports(
        &self,
        projected: Vec<MechanicalGasketSupport>,
        result: &mut MechanicalAssembly,
    ) -> Result<Vec<(String, Candidate, f64, f64)>, String> {
        let mut chosen = Vec::new();
        for mut support in projected {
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

    fn reconcile_mirrors(
        &self,
        chosen: &mut [(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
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
                let conflict =
                    !self.valid_support(&candidate, master_support.length, master_support.width);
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
            let pad = rectangle(
                candidate,
                *length,
                -self.env.pad_inner,
                self.env.pad_inner + width,
            );
            if support.fit_error.is_none() {
                support.fit_error = inputs::pair_support_conflict(self.document, support, &pad)
                    .or_else(|| {
                        (!self.valid_support(candidate, *length, *width)).then(|| {
                            "Linked gasket does not fit; resize, move or unlink it.".into()
                        })
                    });
            }
        }
        Ok(())
    }

    fn validate_layout(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        // Validate final reflected positions together, not against a follower's temporary placement.
        for (index, (id, candidate, length, width)) in chosen.iter().enumerate() {
            let pocket = self.pocket(candidate, *length, *width);
            if chosen[..index]
                .iter()
                .any(|(_, other, other_length, other_width)| {
                    overlaps(&pocket, &self.pocket(other, *other_length, *other_width))
                })
                && let Some(support) = result.gasket_supports.iter_mut().find(|s| s.id == *id)
            {
                support.fit_error =
                    Some("Gasket overlaps another support; shorten or move it.".into());
            }
        }
        for (index, ring) in self.rings.iter().enumerate() {
            let id = region_id(self.document, &self.config.board_id, ring, index);
            let sides: std::collections::HashSet<_> = result
                .gasket_supports
                .iter()
                .filter(|support| support.region_id == id)
                .map(|support| compass_side(support.normal))
                .collect();
            let balanced_pair = sides.len() == 2
                && ((sides.contains(&0) && sides.contains(&2))
                    || (sides.contains(&1) && sides.contains(&3)));
            if sides.len() < 3 && !balanced_pair {
                result.diagnostics.push(case_finding(
                    format!("gasket-coverage:{id}"),
                    Severity::Error,
                    "Gaskets must support opposing or at least three perimeter sides; move or reset the supports to restore coverage.",
                    vec![],
                ));
                result.generation_blocked = true;
            }
        }
        record_support_fit_errors(result);
    }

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
                height: env.seam - env.floor_z,
            });
            bottom_features.push(CaseFeature::RoundSeat {
                id: format!("bore:{id}"),
                at,
                z: env.bottom_z,
                height: env.seam - env.bottom_z,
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
                    z: env.seam - env.boss_depth,
                    height: env.boss_depth + env.top_height / 2.,
                });
                openings.push(CaseOpening {
                    points: rectangle(
                        c,
                        2. * (env.boss_radius + env.clearance),
                        -(boss_front - env.clearance),
                        boss_outer + env.clearance,
                    ),
                    z: env.seam - env.boss_depth - env.clearance,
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
                z: env.seam - env.boss_depth,
                height: hardware.seat_depth,
                diameter,
            });
            let lead_id = format!("{seat}-lead:{id}");
            top_semantics.insert(lead_id.clone(), lead_semantic);
            top_features.push(CaseFeature::ConicalSeat {
                id: lead_id,
                at,
                z: env.seam - env.boss_depth,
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

    fn build_case(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        mut openings: Vec<CaseOpening>,
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let env = self.env;
        let foam = self.foam;
        let mut top_openings = openings.clone();
        if self.style != GasketStyle::ORing {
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
        let o_ring_cs = foam.width.clamp(1.5, 4.0);

        match self.style {
            GasketStyle::ORing => {
                let channel_height = env.seam - env.contact;
                let top_relief_height = (o_ring_cs * 0.4).min(env.top_height * 0.5);
                // Notch the O-ring relief channel around every closure land so closure
                // bosses remain intact all the way up to `env.seam` (B4).
                for ring in self.rings {
                    let mut channel = expanded_outline(
                        std::slice::from_ref(ring),
                        env.front + o_ring_cs + env.clearance,
                        self.document.revision,
                    )?;
                    for (_, closure) in &self.closures {
                        let land =
                            closure_land(closure, env, env.clearance, self.settings.tolerance);
                        channel = crate::geometry2d::subtract_polygon(&channel, &land);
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
                            z: env.seam,
                            height: top_relief_height,
                        });
                        top_semantics
                            .insert(format!("opening:{top_idx}"), FeatureSemantic::GasketSeat);
                    }
                }
                // Retainer shelves terminate at `env.contact` so they support the O-ring
                // from underneath without being sliced by the O-ring channel above them.
                for (id, c, _, _) in chosen {
                    bottom_features.push(CaseFeature::SupportPrism {
                        id: format!("retainer:{id}"),
                        points: rectangle(
                            c,
                            2. * RETAINER_PIN_RADIUS,
                            -(env.front + o_ring_cs),
                            env.outer_offset - self.settings.tolerance,
                        ),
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
                        height: env.seam - env.contact,
                    });
                    bottom_semantics.insert(
                        format!("opening:{opening_idx}"),
                        FeatureSemantic::GasketSeat,
                    );
                    match self.style {
                        GasketStyle::GasketSock | GasketStyle::LeafSpring => {
                            let top_idx = top_openings.len();
                            top_openings.push(CaseOpening {
                                points: pocket,
                                z: env.seam,
                                height: (env.compressed + env.clearance).min(env.top_height * 0.5),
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
                                z: env.seam,
                                height: (env.compressed + 0.3).min(env.top_height * 0.5),
                                diameter: seat_dia,
                            });
                        }
                        GasketStyle::PoronStrip | GasketStyle::ORing => {}
                    }
                }
            }
        }
        self.build_closure_features(
            &mut bottom_features,
            &mut top_features,
            &mut bottom_semantics,
            &mut top_semantics,
            &mut openings,
            result,
        );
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
        bottom.body.wall_height = Some(env.seam - env.floor_z);
        bottom.body.wall_thickness = Some(self.config.wall_thickness);
        bottom.body.cavity_corner_radius =
            dfm::cavity_corner_radius(self.config, "bottom", env.seam - env.floor_z);
        bottom.body.mounts = None;
        bottom.body.gasket = None;
        bottom.body.openings = Some(openings);
        bottom.body.features = Some(bottom_features);
        bottom.body.feature_semantics = bottom_semantics;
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
            Some(env.seam),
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
            z: env.seam,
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
                    let pad = rectangle(c, *length, -env.pad_inner, env.pad_inner + width);
                    push_gasket_pad_bodies(
                        self.config,
                        self.document.revision,
                        result,
                        id,
                        pad,
                        [
                            ("lower", env.contact),
                            (
                                "upper",
                                self.config.plate_to_pcb + self.config.plate_thickness,
                            ),
                        ],
                        env.compressed,
                    );
                }
            }
            GasketStyle::GasketSock => {
                let sock_thickness = env.seam - env.contact;
                let plate_top = self.config.plate_to_pcb + self.config.plate_thickness;
                for (id, c, length, width) in chosen {
                    let span = *length + 2. * (TAB_MARGIN + SOCK_WALL);
                    let outer_edge = env.pad_inner + *width + TAB_MARGIN;
                    let flange = rectangle(c, span, -env.pad_inner, outer_edge + SOCK_WALL);
                    // Lower and upper flanges wrap the plate tab without intersecting it (M1).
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
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:sock-upper"),
                        plate_top,
                        env.compressed,
                        vec![Contour {
                            hole: false,
                            points: flange,
                        }],
                    );
                    let cap = rectangle(c, span, -outer_edge, outer_edge + SOCK_WALL);
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:sock-cap"),
                        self.config.plate_to_pcb,
                        self.config.plate_thickness,
                        vec![Contour {
                            hole: false,
                            points: cap,
                        }],
                    );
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
                let plate_top = self.config.plate_to_pcb + self.config.plate_thickness;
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
                    // Lower bulb, stem fitting strictly inside the plate hole, and upper bulb (M1).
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
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:tadpole-stem"),
                        self.config.plate_to_pcb,
                        self.config.plate_thickness,
                        vec![Contour {
                            hole: false,
                            points: stem_points,
                        }],
                    );
                    push_gasket_element_body(
                        self.config,
                        self.document.revision,
                        result,
                        format!("gasket:{id}:tadpole-upper"),
                        plate_top,
                        env.compressed,
                        vec![Contour {
                            hole: false,
                            points: bulb_points,
                        }],
                    );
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
                let outer_contours =
                    expanded_outline(self.rings, env.front + o_ring_cs, self.document.revision)?;
                let inner_contours =
                    expanded_outline(self.rings, env.front, self.document.revision)?;
                let centerline_contours = expanded_outline(
                    self.rings,
                    env.front + o_ring_cs / 2.0,
                    self.document.revision,
                )?;
                let mut ring_contours = outer_contours;
                for mut inner in inner_contours {
                    inner.hole = true;
                    inner.points.reverse();
                    ring_contours.push(inner);
                }
                let o_ring_thickness = env.seam - env.contact;
                push_gasket_element_body(
                    self.config,
                    self.document.revision,
                    result,
                    "gasket:o-ring".into(),
                    env.contact,
                    o_ring_thickness,
                    ring_contours,
                );
                let total_perimeter: f64 = centerline_contours
                    .iter()
                    .filter(|r| !r.hole)
                    .map(|r| ring_edges(r).1)
                    .sum();
                result
                    .generated_materials
                    .push(MechanicalMaterialSpecification {
                        adhesive_thickness: 0.,
                        id: "o-ring:perimeter".into(),
                        feature_id: "gasket:o-ring".into(),
                        quantity: 1,
                        size: Vec3 {
                            x: total_perimeter,
                            y: o_ring_cs,
                            z: o_ring_cs,
                        },
                        preset_id: None,
                        material: Some("Silicone O-ring".into()),
                        notes: "Continuous perimeter silicone O-ring friction mount.".into(),
                    });
            }
        }
        if let Some(layer) = result.stack.iter_mut().find(|l| l.id == "bottom") {
            layer.z = env.bottom_z;
            layer.thickness = env.floor_z - env.bottom_z;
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

#[allow(clippy::too_many_arguments)]
pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    spec: GasketSpec<'_>,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &KeepoutMap,
    accepted_contours: &[Contour],
) -> Result<(), String> {
    let style = spec.style;
    let defaults = fallback_gasket_layout();
    let foam = config.gasket_layout.as_ref().unwrap_or(&defaults);
    let mut reconciled;
    let mut default = crate::mechanical::default_internal_gasket().hardware;
    default.installation = settings.hardware.installation.clone();
    let settings = if settings.hardware == default {
        reconciled = settings.clone();
        if let Some(installation) = retainer_installation(config) {
            reconciled.hardware.installation = installation;
        }
        &reconciled
    } else {
        settings
    };
    validate(config, settings, foam)?;
    if dfm::process_profile(config, "top-case") == Some(ManufacturingProcessProfile::Jlc3dpSla) {
        result.diagnostics.push(case_finding(
            "mechanical:gasket-sla-tap", Severity::Warning,
            "SLA resin is brittle. Hand-tap the pilot gently or choose press-fit or captive hardware.",
            vec!["top-case".into()],
        ));
    }
    let travel = config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL);
    let nominal = result.plate_contours.clone();
    let rings = outer_rings(&nominal);
    if rings.is_empty() {
        return Err("Gasket construction needs a nondegenerate outer contour.".into());
    }
    let (env, caps) = resolve_internal_envelope(
        document,
        config,
        settings,
        spec,
        foam,
        result,
        component_volumes,
        &rings,
    )?;
    let outer = expanded_outline(&rings, env.outer_offset, document.revision)?;
    if outer.len() != rings.len() {
        return Err(
            "Internal case offsets merge disconnected regions; increase the split clearance."
                .into(),
        );
    }
    let cavity = expanded_outline(&rings, env.cavity_offset, document.revision)?;
    let top_opening = union(
        &expanded_outline(&rings, env.front, document.revision)?,
        &caps,
    );
    for (id, volume) in component_volumes {
        if volume.z - travel - settings.tolerance < env.floor_z
            || !contained(&volume.points, &cavity)
        {
            return Err(format!(
                "Component {id} exceeds the resolved floating clearance envelope; supply a compatible component profile or case dimensions."
            ));
        }
    }
    let openings = result
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .and_then(|b| b.body.openings.clone())
        .unwrap_or_default();
    let mut gasket = InternalGasket {
        document,
        config,
        settings,
        style,
        foam,
        nominal: &nominal,
        rings: &rings,
        outer: &outer,
        top_opening: &top_opening,
        keepouts,
        closures: vec![],
        env: &env,
    };
    gasket.resolve_closures(&caps, result)?;
    let projected = pair_supports(document, config, accepted_contours)?;
    let mut chosen = gasket.plan_supports(projected, result)?;
    gasket.reconcile_mirrors(&mut chosen, result)?;
    gasket.validate_layout(&chosen, result);
    if result.generation_blocked {
        return Ok(());
    }
    gasket.build_case(&chosen, openings, result)?;
    motion::clear_foam(config, settings, result)?;
    motion::validate(config, settings, result, component_volumes)?;
    Ok(())
}
