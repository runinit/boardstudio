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
// Default bezel top (from `pcb_top`) for floating-gasket builds without an
// explicit `TwoPieceSpec`: plated frames the switches, plateless sits lower.
const PLATED_BEZEL_TOP_MM: f64 = 8.5;
const PLATELESS_BEZEL_TOP_MM: f64 = 8.0;
// O-ring cord bites the carrier edge by this radial interference per side
// (plan §2.9: 0.25–0.40 mm/side).
const O_RING_INTERFERENCE_MM: f64 = 0.3;
// Magnet pocket diametral glue/fit allowance (plan §3.4: Ø3.1 pockets for
// Ø3 mm magnets).
const MAGNET_POCKET_ALLOWANCE_MM: f64 = 0.1;
// Minimum solid wall around a magnet pocket and blind roof over one.
const MAGNET_MIN_WALL_MM: f64 = 1.0;
// Synthesized PCB tab contact pad inside the shared canonical tab solid.
const SYNTH_TAB_PAD_LENGTH_MM: f64 = 12.0;
const SYNTH_TAB_PAD_WIDTH_MM: f64 = 3.0;
// Floor hard-stop boss footprint diameter.
const HARD_STOP_DIAMETER_MM: f64 = 6.0;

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

/// The suspension datum carrier after orthogonal-axis resolution: a plateless
/// O-ring has no switch plate, so the cord suspends the PCB directly even when
/// `carrier` still reads `Plate`.
fn effective_carrier(spec: GasketSpec<'_>) -> GasketCarrier {
    if spec.plate_mode == PlateMode::Plateless && spec.style == GasketStyle::ORing {
        GasketCarrier::Pcb
    } else {
        spec.carrier
    }
}

fn validate_gasket_spec(spec: GasketSpec<'_>) -> Result<(), String> {
    if spec.plate_mode == PlateMode::Plateless
        && spec.carrier == GasketCarrier::Plate
        && spec.style != GasketStyle::ORing
    {
        return Err(
            "Plateless gasket builds suspend the PCB itself: choose GasketCarrier::Pcb (or the O-ring style) instead of plate tabs.".into(),
        );
    }
    if effective_carrier(spec) == GasketCarrier::Pcb
        && matches!(spec.style, GasketStyle::Tadpole | GasketStyle::LeafSpring)
    {
        return Err(format!(
            "The {:?} gasket style cuts its retention into the switch plate and needs GasketCarrier::Plate; PCB-carried gaskets use PoronStrip, GasketSock, or ORing.",
            spec.style
        ));
    }
    if let Some(compression) = spec.compression {
        let finite_positive = [
            compression.free_thickness_mm,
            compression.max_compression_ratio,
        ];
        if finite_positive.iter().any(|v| !v.is_finite() || *v <= 0.)
            || compression.max_compression_ratio >= 1.
            || !compression.preload_ratio.is_finite()
            || !(0. ..0.5).contains(&compression.preload_ratio)
            || [
                compression.downward_travel_mm,
                compression.upward_travel_mm,
                compression.tolerance_mm,
                compression.lateral_clearance_mm,
                compression.hard_stop_clearance_mm,
            ]
            .iter()
            .any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(
                "Gasket compression needs a positive free thickness, a preload ratio in [0, 0.5), a max compression ratio in (0, 1), and finite nonnegative travel, tolerance, and clearances.".into(),
            );
        }
        if compression.max_compression_ratio <= compression.preload_ratio {
            return Err(
                "Gasket max_compression_ratio must exceed preload_ratio or the pads bottom out before reaching travel.".into(),
            );
        }
    }
    match spec.closure {
        Some(CaseClosureSpec::Magnets {
            diameter_mm,
            depth_mm,
            step_height_mm,
            radial_clearance_mm,
            ..
        }) => {
            if ![diameter_mm, depth_mm, step_height_mm]
                .iter()
                .all(|v| v.is_finite() && **v > 0.)
                || !radial_clearance_mm.is_finite()
                || *radial_clearance_mm < 0.
            {
                return Err(
                    "Magnetic closure needs positive finite magnet diameter, pocket depth, and step height plus a nonnegative radial clearance.".into(),
                );
            }
        }
        Some(CaseClosureSpec::Screws { .. } | CaseClosureSpec::Snap { .. }) | None => {}
    }
    if let Some(two_piece) = spec.two_piece
        && (!two_piece.bezel_top_height.is_finite()
            || !two_piece.bezel_margin.is_finite()
            || two_piece.bezel_margin < 0.
            || two_piece.parting_seam_z.is_some_and(|z| !z.is_finite())
            || two_piece
                .blocker
                .as_ref()
                .is_some_and(|blocker| !blocker.gap_mm.is_finite() || blocker.gap_mm < 0.))
    {
        return Err(
            "The gasket two-piece spec needs a finite bezel top, a nonnegative bezel margin, a finite parting seam, and a nonnegative blocker gap.".into(),
        );
    }
    Ok(())
}

fn validate(
    config: &MechanicalConfiguration,
    settings: &InternalGasketConfiguration,
    foam: &MechanicalGasketLayout,
    spec: GasketSpec<'_>,
    travel: f64,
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
    validate_gasket_spec(spec)?;
    if !travel.is_finite() || travel <= 0. {
        return Err("Gasket travel must be positive and finite.".into());
    }
    // Rebound extends the far pad by the upward travel; without a compression
    // spec both directions share the single travel value (legacy behavior).
    let travel_up = spec
        .compression
        .map(|compression| compression.upward_travel_mm)
        .unwrap_or(travel);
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
    // Contact is lost only past the preload deflection: at exactly the
    // boundary the rebounding pad rests at free length, still touching.
    if travel.max(travel_up) + settings.tolerance > foam.thickness * foam.compression {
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

/// One PCB gasket-tab suspension point in board coordinates: either resolved
/// from a placed `BoardStudio:GasketTab` part or synthesized canonically when
/// the board carries no tab parts yet.
struct PcbTab {
    tab_id: String,
    /// Owning part for placed tabs (`None` when synthesized): pocket keepout
    /// checks exclude the tab's own part footprint.
    part_id: Option<String>,
    /// Index into the planning rings.
    region: usize,
    /// Support candidate on the ring edge under the contact pad.
    candidate: Candidate,
    /// Contact-pad extent along the edge tangent / outward normal.
    length: f64,
    width: f64,
    /// World-space tab solid polygon (plate subtraction + ring union source).
    tab_outline: Vec<Vec2>,
    synthesized: bool,
}

/// Footprint generator source carrying [`MountingTabInterface`] metadata (mirrors
/// the kernel's private `GASKET_TAB_SOURCE`, which this crate cannot import).
const GASKET_TAB_SOURCE: &str = "boardstudio/gasket_tab";

/// Chord an [`ExactRing`] (tab solids carry tip/root arc segments) into a polygon.
fn tessellate_ring(ring: &ExactRing) -> Vec<Vec2> {
    use std::f64::consts::TAU;
    let mut points = vec![ring.start];
    for segment in &ring.segments {
        match *segment {
            RingSegment::Line { end } => points.push(end),
            RingSegment::Arc { end, center, ccw } => {
                let start = points.last().copied().unwrap_or(center);
                let radius = distance(start, center);
                if radius <= 1e-9 {
                    points.push(end);
                    continue;
                }
                let a0 = (start.y - center.y).atan2(start.x - center.x);
                let mut a1 = (end.y - center.y).atan2(end.x - center.x);
                if ccw {
                    while a1 <= a0 {
                        a1 += TAU;
                    }
                } else {
                    while a1 >= a0 {
                        a1 -= TAU;
                    }
                }
                let steps = ((a1 - a0).abs() / 15.0_f64.to_radians()).ceil() as usize + 1;
                let steps = steps.clamp(2, 64);
                for i in 1..steps {
                    let angle = a0 + (a1 - a0) * i as f64 / steps as f64;
                    points.push(Vec2 {
                        x: center.x + radius * angle.cos(),
                        y: center.y + radius * angle.sin(),
                    });
                }
                points.push(end);
            }
        }
    }
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

/// Project a world point onto a ring edge, returning the on-edge candidate
/// with its exact perimeter anchor.
fn edge_candidate(ring: &Contour, point: Vec2) -> Option<Candidate> {
    let (_, perimeter) = ring_edges(ring);
    if perimeter <= 1e-9 {
        return None;
    }
    let mut best: Option<(f64, Candidate)> = None;
    let mut travelled = 0.;
    for (index, a) in ring.points.iter().enumerate() {
        let b = ring.points[(index + 1) % ring.points.len()];
        let edge = sub(b, *a);
        let length = distance(*a, b);
        if length > 1e-9 {
            let tangent = scale(edge, 1. / length);
            let along =
                ((point.x - a.x) * tangent.x + (point.y - a.y) * tangent.y).clamp(0., length);
            let projected = add(*a, scale(tangent, along));
            let gap = distance(point, projected);
            let candidate = Candidate {
                at: projected,
                tangent,
                normal: Vec2 {
                    x: tangent.y,
                    y: -tangent.x,
                },
                anchor: (travelled + along) / perimeter,
            };
            if best.as_ref().is_none_or(|(best_gap, _)| gap < *best_gap) {
                best = Some((gap, candidate));
            }
            travelled += length;
        }
    }
    best.map(|(_, candidate)| candidate)
}

fn is_gasket_tab_definition(definition: &PartDefinition) -> bool {
    !definition.mounting_tabs.is_empty()
        || definition
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == GASKET_TAB_SOURCE)
}

/// Resolve every placed `BoardStudio:GasketTab` tab on a board into world-space
/// suspension points, mirroring the outline composer's pose handling.
fn placed_pcb_tabs(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    rings: &[Contour],
) -> Result<Vec<PcbTab>, String> {
    let board = document
        .boards
        .iter()
        .find(|board| board.id == config.board_id)
        .ok_or_else(|| format!("Unknown board {}", config.board_id))?;
    let members: std::collections::BTreeSet<_> = board.part_ids.iter().collect();
    let definitions: std::collections::BTreeMap<_, _> = document
        .definitions
        .iter()
        .filter(|definition| is_gasket_tab_definition(definition))
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    if definitions.is_empty() {
        return Ok(Vec::new());
    }
    let mut tabs = Vec::new();
    for part in document
        .parts
        .iter()
        .filter(|part| members.contains(&part.id) && !part.is_visual_only())
    {
        let Some(definition) = definitions.get(part.definition_id.as_str()) else {
            continue;
        };
        // Definition parameters plus per-part overrides, exactly as rendered.
        let mut resolved = (*definition).clone();
        if let (Some(generator), Some(overrides)) = (
            resolved.generator.as_mut(),
            part.generator_parameters.as_ref(),
        ) {
            generator.parameters.extend(overrides.clone());
        }
        let interfaces = if resolved
            .generator
            .as_ref()
            .is_some_and(|generator| generator.source == GASKET_TAB_SOURCE)
        {
            crate::generators::normalize_definition(resolved)
                .map_err(|message| format!("{}: {message}", part.reference))?
                .mounting_tabs
        } else {
            resolved.mounting_tabs.clone()
        };
        if interfaces.is_empty() {
            return Err(format!("{}: invalid gasket tab parameters", part.reference));
        }
        let pose = crate::matrix::layout::evaluated_part_pose(document, part);
        let world = |point| crate::geometry::part_to_world(point, &pose, part.side.clone());
        for interface in &interfaces {
            let tab_id = format!("{}:{}", part.id, interface.local_id);
            let outward = crate::geometry::part_to_world(
                interface.outward_normal,
                &Pose2 {
                    at: Vec2::default(),
                    rotation: pose.rotation,
                },
                part.side.clone(),
            );
            let mut solid = interface.material_polygon.clone();
            solid.start = world(solid.start);
            for segment in &mut solid.segments {
                match segment {
                    RingSegment::Line { end } => *end = world(*end),
                    RingSegment::Arc { end, center, ccw } => {
                        *end = world(*end);
                        *center = world(*center);
                        if part.side == Side::Back {
                            *ccw = !*ccw;
                        }
                    }
                }
            }
            let tab_outline = tessellate_ring(&solid);
            for (pad_index, zone) in interface.contact_pads.iter().enumerate() {
                let pad: Vec<Vec2> = zone.points.iter().map(|point| world(*point)).collect();
                if pad.len() < 3 {
                    continue;
                }
                let centroid = scale(
                    pad.iter()
                        .fold(Vec2::default(), |sum, point| add(sum, *point)),
                    1. / pad.len() as f64,
                );
                // The tab root sits just inside the PCB edge along the inward normal.
                let root = add(centroid, scale(outward, -SYNTH_TAB_PAD_WIDTH_MM));
                let Some(region) = rings
                    .iter()
                    .position(|ring| inside_outline(root, std::slice::from_ref(ring)))
                else {
                    return Err(format!(
                        "Gasket tab {tab_id} floats disconnected from the PCB outline; move it so its root overlaps the board edge."
                    ));
                };
                let candidate = edge_candidate(&rings[region], centroid).ok_or_else(|| {
                    format!("Gasket tab {tab_id} needs a nondegenerate PCB edge.")
                })?;
                let (mut along_min, mut along_max, mut out_min, mut out_max) = (
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                );
                for point in &pad {
                    let delta = sub(*point, candidate.at);
                    let along = delta.x * candidate.tangent.x + delta.y * candidate.tangent.y;
                    let out = delta.x * candidate.normal.x + delta.y * candidate.normal.y;
                    along_min = along_min.min(along);
                    along_max = along_max.max(along);
                    out_min = out_min.min(out);
                    out_max = out_max.max(out);
                }
                tabs.push(PcbTab {
                    tab_id: if interface.contact_pads.len() > 1 {
                        format!("{tab_id}:pad-{pad_index}")
                    } else {
                        tab_id.clone()
                    },
                    part_id: Some(part.id.clone()),
                    region,
                    candidate,
                    length: (along_max - along_min).max(1.),
                    width: (out_max - out_min).max(1.),
                    tab_outline: tab_outline.clone(),
                    synthesized: false,
                });
            }
        }
    }
    Ok(tabs)
}

/// Canonical per-ring tab placements used when a board carries no placed tab
/// parts yet: the shared canonical sites, nudged to clear switches,
/// components, and port openings so compilation always succeeds cleanly. (The
/// contact pad sits inside the tab solid, so checking the solid covers both.)
fn synthesize_pcb_tabs(
    rings: &[Contour],
    keepouts: &KeepoutMap,
    openings: &[CaseOpening],
) -> Vec<PcbTab> {
    canonical_tab_sites(rings, &|solid| {
        let bounds = points_bounds(solid);
        if keepouts
            .entries()
            .iter()
            .any(|entry| entry.overlaps(solid, bounds))
        {
            return false;
        }
        !openings
            .iter()
            .any(|opening| overlaps(solid, &opening.points))
    })
    .into_iter()
    .enumerate()
    .filter_map(|(slot, (region, site))| {
        let candidate = edge_candidate(&rings[region], site.at)?;
        Some(PcbTab {
            tab_id: format!("synth:{region}:{slot}"),
            part_id: None,
            region,
            candidate,
            length: SYNTH_TAB_PAD_LENGTH_MM,
            width: SYNTH_TAB_PAD_WIDTH_MM,
            tab_outline: tab_solid(&site),
            synthesized: true,
        })
    })
    .collect()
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
    carrier_bottom: f64,
    carrier_top: f64,
    parting: f64,
    wall: f64,
    travel_down: f64,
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
    tabs: &[PcbTab],
) -> Result<(InternalEnvelope, Vec<Vec<Vec2>>), String> {
    let style = spec.style;
    let carrier = effective_carrier(spec);
    let two_piece = spec.two_piece;
    let hardware = &settings.hardware;
    let clearance = config.clearance.max(settings.tolerance);
    let compressed = spec
        .compression
        .map(|compression| compression.free_thickness_mm * (1. - compression.preload_ratio))
        .unwrap_or_else(|| super::super::datums::gasket_compressed_thickness(foam));
    let travel = spec
        .compression
        .map(|compression| compression.downward_travel_mm)
        .unwrap_or(config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL));
    let lateral = spec
        .compression
        .map(|compression| compression.lateral_clearance_mm)
        .unwrap_or(0.);
    let front =
        (settings.support_clearance.unwrap_or(config.clearance) + settings.tolerance).max(lateral);
    // Suspension datum branches on the carrier: plate tabs (Blossom) seat at
    // +1.80/+6.70 around the switch plate, PCB tabs (Cherish-75) at -3.30/+1.70
    // around the PCB (2.0 mm Poron at 15% preload = 1.70 mm assembled).
    let (carrier_bottom, carrier_top) = match carrier {
        GasketCarrier::Plate => (
            config.plate_to_pcb,
            config.plate_to_pcb + config.plate_thickness,
        ),
        GasketCarrier::Pcb => (-config.pcb_thickness, 0.),
    };
    let seam = carrier_top + compressed;
    let contact = carrier_bottom - compressed;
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
        .fold(foam.width, f64::max)
        .max(tabs.iter().map(|tab| tab.width).fold(0., f64::max));
    let pocket_outer = match style {
        GasketStyle::GasketSock => pad_inner + maximum_width + TAB_MARGIN + SOCK_WALL + clearance,
        GasketStyle::ORing => (pad_inner + maximum_width + TAB_MARGIN + clearance)
            .max(front + foam.width.clamp(1.5, 4.0) + clearance + 1.0),
        _ => pad_inner + maximum_width + TAB_MARGIN + clearance,
    };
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
    let (mut floor_z, mut bottom_z) = super::super::datums::gasket_floor_and_bottom(
        config,
        settings,
        nominal_floor,
        occupied_bottom,
        travel,
    );
    if carrier == GasketCarrier::Pcb {
        // The lower pad seat hangs below the PCB: drop the floor so support
        // towers keep at least 1 mm of height even on component-free boards
        // (whose occupied floor would otherwise sit above the seat).
        let tower_floor = contact - 1.;
        if floor_z > tower_floor {
            bottom_z -= floor_z - tower_floor;
            floor_z = tower_floor;
        }
    }
    if contact <= floor_z {
        return Err("Lower pad leaves no positive support tower above the floor.".into());
    }
    // The shell parting defaults to the upper gasket seat; an authored seam
    // may split the sandwich anywhere between the seats, but never outside
    // them: the seats stay on opposing shells so closure torque compresses the
    // shell seam without changing pad preload.
    let parting = two_piece
        .and_then(|spec| spec.parting_seam_z)
        .unwrap_or(seam);
    if !(contact <= parting && parting <= seam) {
        return Err(format!(
            "The gasket parting seam ({parting:.2} mm) must lie within the pad sandwich ({contact:.2}..{seam:.2} mm) so shell closure cannot change pad preload."
        ));
    }
    let (length, boss_depth) =
        select_closure_screw(settings, parting, bottom_z, floor_z, clearance)?;
    let mut top_height = (hardware.seat_depth - boss_depth + hardware.roof).max(hardware.roof);
    // `bezel_top_height` is measured from `pcb_top = 0.0` (matching `EnclosureDatums`).
    let bezel_top = two_piece.map(|spec| spec.bezel_top_height).unwrap_or(
        if spec.plate_mode == PlateMode::Plateless {
            PLATELESS_BEZEL_TOP_MM
        } else {
            PLATED_BEZEL_TOP_MM
        },
    );
    if bezel_top.is_finite() && bezel_top > parting {
        top_height = top_height.max(bezel_top - parting);
    }
    let boss_radius = hardware.insert_diameter / 2. + hardware.surround;
    let closure_radius = (hardware.head_diameter.max(hardware.insert_diameter) / 2.
        + hardware.surround)
        .max(if boss_depth > 0. {
            boss_radius + clearance + hardware.surround
        } else {
            0.
        });
    let wall = two_piece
        .map(|spec| config.wall_thickness.max(spec.bezel_margin))
        .unwrap_or(config.wall_thickness);
    let cavity_radius = dfm::cavity_corner_radius(config, "bottom", parting - floor_z);
    let cavity_offset = dfm::cavity_clearance(config.clearance, cavity_radius)
        .max(component_offset)
        .max(
            pocket_outer + settings.tolerance + OFFSET_GRID_ALLOWANCE
                - (wall - settings.minimum_wall),
        )
        .max(front + 2. * closure_radius + settings.tolerance - wall);
    let outer_offset = cavity_offset + wall;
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
            carrier_bottom,
            carrier_top,
            parting,
            wall,
            travel_down: travel,
        },
        caps,
    ))
}

fn tag_last_gasket_body(result: &mut MechanicalAssembly, group: ExplosionGroup) {
    if let Some(body) = result.case.bodies.last_mut() {
        body.body.explosion_group = Some(group);
    }
}

/// Inset a plate's outer rings, keeping cutouts that stay strictly inside.
/// Returns `None` when any outer vanishes or any cutout breaks out.
fn inset_plate_contours(plate: &[Contour], inset: f64) -> Option<Vec<Contour>> {
    let mut inset_outer = Vec::new();
    for ring in plate.iter().filter(|ring| !ring.hole) {
        let shrunk = crate::case::offset_polygon(&ring.points, -inset, "plate-bezel-clearance")
            .ok()?
            .into_iter()
            .filter(|points| points.len() >= 3)
            .map(|points| Contour {
                hole: false,
                points,
            })
            .collect::<Vec<_>>();
        if shrunk.is_empty() {
            return None;
        }
        inset_outer.extend(shrunk);
    }
    if inset_outer.is_empty() {
        return None;
    }
    let mut inset_plate = inset_outer.clone();
    for hole in plate.iter().filter(|ring| ring.hole) {
        if !contained(&hole.points, &inset_outer) {
            return None;
        }
        inset_plate.push(hole.clone());
    }
    Some(inset_plate)
}

/// Outboard closure-rail block around one magnet site: spans the full rail
/// like a screw land so the pocket walls stay connected to the shell.
fn magnet_land(
    c: &Candidate,
    env: &InternalEnvelope,
    half: f64,
    extra_width: f64,
    outer_inset: f64,
) -> Vec<Vec2> {
    rectangle(
        c,
        2. * half + extra_width,
        -env.front,
        env.outer_offset - outer_inset,
    )
}

struct InternalGasket<'a> {
    document: &'a ProjectDoc,
    config: &'a MechanicalConfiguration,
    settings: &'a InternalGasketConfiguration,
    style: GasketStyle,
    carrier: GasketCarrier,
    plate_mode: PlateMode,
    closure: Option<&'a CaseClosureSpec>,
    compression: Option<&'a GasketCompressionSpec>,
    foam: &'a MechanicalGasketLayout,
    nominal: &'a [Contour],
    rings: &'a [Contour],
    /// Pre-tab base rings: tower footprints overlap the tab solids they carry
    /// by design, so concavity checks run against the base outline instead.
    base_rings: &'a [Contour],
    outer: &'a [Contour],
    top_opening: &'a [Contour],
    keepouts: &'a KeepoutMap,
    closures: Vec<(String, Candidate)>,
    pcb_tabs: &'a [PcbTab],
    shell_openings: &'a [CaseOpening],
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

    fn is_magnets(&self) -> bool {
        matches!(self.closure, Some(CaseClosureSpec::Magnets { .. }))
    }

    /// Magnet pocket diameter (magnet + glue/fit allowance), pocket depth,
    /// and per-half minimum site count.
    fn magnet_pocket(&self) -> Option<(f64, f64, u32)> {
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

    fn magnet_center(&self, c: &Candidate) -> Vec2 {
        add(
            c.at,
            scale(c.normal, self.env.front + self.magnet_land_half()),
        )
    }

    /// Closure-rail footprint for either closure architecture (screw lands or
    /// magnet rail blocks).
    fn closure_land_poly(&self, c: &Candidate, extra_width: f64, outer_inset: f64) -> Vec<Vec2> {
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

    fn resolve_closures(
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
        let pad = gasket_pad_footprint(
            candidate.at,
            candidate.tangent,
            candidate.normal,
            length,
            width,
            self.env.pad_inner,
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
            && !self
                .base_rings
                .iter()
                .any(|r| overlaps(&outward, &r.points))
            && !self
                .nominal
                .iter()
                .filter(|c| c.hole)
                .any(|hole| overlaps(&root, &hole.points))
            && self.clears_keepouts(&pocket, owner)
            && self.clears_keepouts(&tower, owner)
            && !self
                .closures
                .iter()
                .any(|(_, c)| overlaps(&pocket, &self.closure_land_poly(c, clearance, 0.)))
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

    fn plan_supports(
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

    fn validate_layout(
        &self,
        chosen: &[(String, Candidate, f64, f64)],
        result: &mut MechanicalAssembly,
    ) {
        // PCB-carried layouts guide rather than block: synthesis guarantees
        // tabs exist, so sparse or single-sided user tab sets warn instead of
        // failing the build.
        if self.carrier == GasketCarrier::Pcb {
            for (index, ring) in self.rings.iter().enumerate() {
                let id = region_id(self.document, &self.config.board_id, ring, index);
                let normals: Vec<Vec2> = result
                    .gasket_supports
                    .iter()
                    .filter(|support| support.region_id == id)
                    .map(|support| support.normal)
                    .collect();
                if normals.len() < 2 {
                    result.diagnostics.push(case_finding(
                        format!("gasket-tab-coverage:{id}"),
                        Severity::Warning,
                        "A floating PCB gasket region floats best on at least two tabs; add another BoardStudio:GasketTab or reset to the canonical placements.",
                        vec![],
                    ));
                    continue;
                }
                let opposed = normals.iter().enumerate().any(|(a, first)| {
                    normals
                        .iter()
                        .skip(a + 1)
                        .any(|second| first.x * second.x + first.y * second.y < -0.5)
                });
                if !opposed {
                    result.diagnostics.push(case_finding(
                        format!("gasket-tab-coverage:{id}"),
                        Severity::Warning,
                        "Gasket tabs should oppose across the PCB; single-sided tabs let the board rock under typing load.",
                        vec![],
                    ));
                }
            }
            record_support_fit_errors(result);
            return;
        }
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

    fn emit_closure_warnings(&self, result: &mut MechanicalAssembly) {
        match self.closure {
            Some(CaseClosureSpec::Screws {
                hardware_id: Some(requested),
            }) => result.diagnostics.push(case_finding(
                "closure-hardware",
                Severity::Warning,
                format!(
                    "Closure hardware '{requested}' is not resolved to a gasket screw preset; the internal M2 gasket closure hardware was built instead."
                ),
                vec!["bottom".into(), "top-case".into()],
            )),
            Some(CaseClosureSpec::Snap { .. }) => result.diagnostics.push(case_finding(
                "closure-snap",
                Severity::Warning,
                "Snap-fit closure is not modeled for gasket mounts; an outboard screw closure was built instead.",
                vec!["bottom".into(), "top-case".into()],
            )),
            _ => {}
        }
    }

    /// Plateless retention validation: plate-mount stabilizers and 3-pin
    /// switches (flagged through a numeric `pins` part property) have nothing
    /// to hold them without a switch plate.
    fn emit_plateless_warnings(&self, result: &mut MechanicalAssembly) {
        let stabilizers: Vec<String> = self
            .config
            .stabilizers
            .iter()
            .flatten()
            .filter(|stabilizer| stabilizer.kind == MechanicalStabilizerKind::PlateMount)
            .map(|stabilizer| stabilizer.part_id.clone())
            .collect();
        if !stabilizers.is_empty() {
            result.diagnostics.push(case_finding(
                "plateless-stabilizers",
                Severity::Warning,
                "Plateless builds need PCB-mount stabilizers; these wide keys still request plate-mount stabilizers.",
                stabilizers,
            ));
        }
        let board_members: std::collections::BTreeSet<_> = self
            .document
            .boards
            .iter()
            .find(|board| board.id == self.config.board_id)
            .map(|board| board.part_ids.iter().collect())
            .unwrap_or_default();
        let three_pin: Vec<String> = self
            .document
            .parts
            .iter()
            .filter(|part| board_members.contains(&part.id))
            .filter(|part| {
                self.document.definitions.iter().any(|definition| {
                    definition.id == part.definition_id && definition.kind == PartKind::Switch
                })
            })
            .filter(|part| {
                part.properties.as_ref().is_some_and(|properties| {
                    properties.get("pins").is_some_and(|pins| {
                        pins.as_u64() == Some(3)
                            || pins.as_i64() == Some(3)
                            || pins.as_f64() == Some(3.)
                    })
                })
            })
            .map(|part| part.id.clone())
            .collect();
        if !three_pin.is_empty() {
            result.diagnostics.push(case_finding(
                "plateless-switch-retention",
                Severity::Warning,
                "Plateless builds need 5-pin PCB-mount switches for retention; these switches are flagged as 3-pin plate-mount.",
                three_pin,
            ));
        }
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

    fn build_case(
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
    let carrier = effective_carrier(spec);
    let defaults = fallback_gasket_layout();
    let base_foam = config.gasket_layout.as_ref().unwrap_or(&defaults);
    // An explicit compression spec overrides pad thickness, preload, bottom-out
    // limit, and tolerance; user-authored supports and materials carry over.
    let foam_owned;
    let foam = match spec.compression {
        Some(compression) => {
            foam_owned = MechanicalGasketLayout {
                thickness: compression.free_thickness_mm,
                compression: compression.preload_ratio,
                adhesive_thickness: None,
                minimum_foam_thickness: Some(
                    compression.free_thickness_mm * (1. - compression.max_compression_ratio),
                ),
                ..base_foam.clone()
            };
            &foam_owned
        }
        None => base_foam,
    };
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
    let tolerance_owned;
    let settings = match spec.compression {
        Some(compression) => {
            tolerance_owned = InternalGasketConfiguration {
                tolerance: compression.tolerance_mm,
                ..settings.clone()
            };
            &tolerance_owned
        }
        None => settings,
    };
    let travel = spec
        .compression
        .map(|compression| compression.downward_travel_mm)
        .unwrap_or(config.gasket_travel.unwrap_or(INTERNAL_GASKET_TRAVEL));
    validate(config, settings, foam, spec, travel)?;
    if dfm::process_profile(config, "top-case") == Some(ManufacturingProcessProfile::Jlc3dpSla) {
        result.diagnostics.push(case_finding(
            "mechanical:gasket-sla-tap", Severity::Warning,
            "SLA resin is brittle. Hand-tap the pilot gently or choose press-fit or captive hardware.",
            vec!["top-case".into()],
        ));
    }
    // Both plated and plateless builds plan base rings from the pre-tab base
    // outline (`result.plate_contours` when available) so plateless PCB tabs
    // are never unioned twice or projected off the PCB.
    let nominal = if !result.plate_contours.is_empty() {
        result.plate_contours.clone()
    } else {
        accepted_contours.to_vec()
    };
    let rings = outer_rings(&nominal);
    if rings.is_empty() {
        return Err("Gasket construction needs a nondegenerate outer contour.".into());
    }
    let openings = result
        .case
        .bodies
        .iter()
        .find(|b| b.body.id == "bottom")
        .and_then(|b| b.body.openings.clone())
        .unwrap_or_default();
    // PCB-carried gaskets suspend from resolved tab parts, or from canonical
    // synthesized tabs when the board carries none yet (with an actionable
    // synchronization warning). The planning rings union every tab solid so
    // rails, cavity, and pockets clear them even when the accepted outline
    // predates the tabs.
    let no_tabs = Vec::new();
    let tabs;
    let planning_rings;
    if carrier == GasketCarrier::Pcb {
        let discovered = placed_pcb_tabs(document, config, &rings)?;
        tabs = if discovered.is_empty() {
            result.diagnostics.push(case_finding(
                "mechanical:pcb-gasket-tabs-missing",
                Severity::Warning,
                "Floating-PCB gasket synthesized preview tabs because no BoardStudio:GasketTab footprints are placed on the PCB; generate or place gasket tabs before manufacturing so PCB and case stay synchronized.",
                vec![config.board_id.clone()],
            ));
            synthesize_pcb_tabs(&rings, keepouts, &openings)
        } else {
            discovered
        };
        // Union each ring with its own tabs separately so ring count and order
        // (and every tab's region index) survive planning.
        let mut planned = Vec::with_capacity(rings.len());
        for (index, ring) in rings.iter().enumerate() {
            let solids: Vec<Vec<Vec2>> = tabs
                .iter()
                .filter(|tab| tab.region == index)
                .map(|tab| tab.tab_outline.clone())
                .collect();
            planned.extend(
                union(std::slice::from_ref(ring), &solids)
                    .into_iter()
                    .filter(|contour| !contour.hole),
            );
        }
        planning_rings = planned;
    } else {
        tabs = no_tabs;
        planning_rings = rings.clone();
    }
    let (env, caps) = resolve_internal_envelope(
        document,
        config,
        settings,
        spec,
        foam,
        result,
        component_volumes,
        &planning_rings,
        &tabs,
    )?;
    let outer = expanded_outline(&planning_rings, env.outer_offset, document.revision)?;
    if outer.len() != planning_rings.len() {
        return Err(
            "Internal case offsets merge disconnected regions; increase the split clearance."
                .into(),
        );
    }
    let cavity = expanded_outline(&planning_rings, env.cavity_offset, document.revision)?;
    // The bezel window follows the base outline (PCB tabs and their pads stay
    // buried under the bezel, never inside the key window); rails, cavity, and
    // pockets plan against the tabbed planning rings above.
    let mut top_opening = union(
        &expanded_outline(&rings, env.front, document.revision)?,
        &caps,
    );
    // An authored blocker narrows the bezel window to gapped keycap slots and
    // keeps blocked regions (and unoccupied slots) solid.
    if let Some(blocker) = spec
        .two_piece
        .as_ref()
        .and_then(|spec| spec.blocker.as_ref())
        && !caps.is_empty()
    {
        let cap_contours: Vec<Contour> = caps
            .iter()
            .map(|points| Contour {
                hole: false,
                points: points.clone(),
            })
            .collect();
        let windows = expanded_outline(&cap_contours, blocker.gap_mm, document.revision)?;
        let mut windowed = crate::geometry2d::shapes_ref_to_contours(&crate::geometry::overlay(
            &crate::geometry2d::paths(&windows),
            &crate::geometry2d::paths(&top_opening),
            crate::geometry::BooleanOverlayRule::Intersect,
        ));
        for region in &blocker.blocked_regions {
            windowed = crate::geometry2d::subtract_polygon(&windowed, region);
        }
        top_opening = windowed;
    }
    // Lane D2 owns post-finalization floor/travel validation; staging keeps
    // only the XY containment check so already-placed components still resolve
    // against the cavity they were planned for.
    for (id, volume) in component_volumes {
        if !contained(&volume.points, &cavity) {
            return Err(format!(
                "Component {id} exceeds the resolved floating clearance envelope; supply a compatible component profile or case dimensions."
            ));
        }
    }
    let mut gasket = InternalGasket {
        document,
        config,
        settings,
        style,
        carrier,
        plate_mode: spec.plate_mode,
        closure: spec.closure,
        compression: spec.compression,
        foam,
        nominal: &nominal,
        rings: &planning_rings,
        base_rings: &rings,
        outer: &outer,
        top_opening: &top_opening,
        keepouts,
        closures: vec![],
        pcb_tabs: &tabs,
        shell_openings: &openings,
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
    gasket.build_case(&chosen, openings.clone(), result)?;
    // Lane D2 validates motion post-finalization against the real moving PCB
    // body; staging only clears foam overlap here.
    motion::clear_foam(config, settings, result)?;
    Ok(())
}
