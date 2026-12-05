use super::super::shared::*;
use super::constants::*;
use crate::geometry2d::{add, distance, inside_outline, overlaps, points_bounds, scale, sub};
use crate::mechanical::keepouts::KeepoutMap;
use crate::mechanical::profiles::transform_part_points;
use crate::mechanical::types::expanded_outline;
use crate::model::*;
use std::collections::{HashMap, HashSet};

pub(super) fn candidates(ring: &Contour, margin: f64) -> Vec<Candidate> {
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

pub(super) fn reflect(candidate: &Candidate, axis: f64) -> Candidate {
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

pub(super) fn nearest(candidates: &[Candidate], ideal: f64) -> Option<Candidate> {
    candidates
        .iter()
        .min_by(|a, b| {
            anchor_distance(a.anchor, ideal).total_cmp(&anchor_distance(b.anchor, ideal))
        })
        .cloned()
}

pub(super) fn keycap_envelopes(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
) -> Result<Vec<Vec<Vec2>>, String> {
    let board = document
        .boards
        .iter()
        .find(|b| b.id == config.board_id)
        .ok_or("Board is missing")?;
    let board_parts: HashSet<&str> = board.part_ids.iter().map(String::as_str).collect();
    // First definition wins, exactly like the `find` this replaces.
    let mut definitions: HashMap<&str, &PartDefinition> =
        HashMap::with_capacity(document.definitions.len());
    for definition in &document.definitions {
        definitions
            .entry(definition.id.as_str())
            .or_insert(definition);
    }
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    let mut caps = vec![];
    for part in document
        .parts
        .iter()
        .filter(|p| board_parts.contains(p.id.as_str()))
    {
        let definition = definitions.get(part.definition_id.as_str()).copied();
        let Some(size) = part.keycap.or_else(|| definition.and_then(|d| d.keycap)) else {
            continue;
        };
        if !size.x.is_finite() || !size.y.is_finite() || size.x <= 0. || size.y <= 0. {
            return Err(format!("Keycap {} needs positive finite bounds", part.id));
        }
        // Expand the axis-aligned footprint analytically before placing it: the
        // uniform clearance commutes with the rigid part transform, and the
        // sharp-corner expansion conservatively covers the rounded outline
        // offset without a per-part `expanded_outline` case preparation.
        let inflated = Vec2 {
            x: size.x + 2. * config.clearance,
            y: size.y + 2. * config.clearance,
        };
        let local = crate::geometry2d::centered_rect(inflated);
        let evaluated = poses.evaluated_part(part);
        caps.push(transform_part_points(&evaluated, &local));
    }
    Ok(caps)
}

/// Polygon containment via the shared [`crate::geometry2d::polygon_within_contours`]
/// fast path (strictly-inside polygons skip `i_overlay` entirely). The
/// `clipper` parameter is kept so existing call sites stay unchanged; the
/// overlay adapter itself is no longer used.
fn contained_reused(
    _clipper: &mut crate::geometry::OutlineClipper,
    points: &[Vec2],
    contours: &[Contour],
) -> bool {
    crate::geometry2d::polygon_within_contours(points, contours)
}

/// FNV-1a over the exact input bytes. The cache stores the full key bytes
/// alongside the hash and only hits on exact byte equality, so two
/// different inputs can never alias to a stale result.
fn required_offset_fingerprint(
    rings: &[Contour],
    envelopes: &[Vec<Vec2>],
    revision: u64,
) -> (u64, Vec<u8>) {
    fn mix(hash: &mut u64, bytes: &[u8], key: &mut Vec<u8>) {
        key.extend_from_slice(bytes);
        for byte in bytes {
            *hash ^= u64::from(*byte);
            *hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    let mut hash = 0xcbf29ce484222325u64;
    let mut key = Vec::new();
    mix(&mut hash, &revision.to_le_bytes(), &mut key);
    mix(&mut hash, &(rings.len() as u64).to_le_bytes(), &mut key);
    for ring in rings {
        mix(&mut hash, &[u8::from(ring.hole)], &mut key);
        mix(
            &mut hash,
            &(ring.points.len() as u64).to_le_bytes(),
            &mut key,
        );
        for point in &ring.points {
            mix(&mut hash, &point.x.to_bits().to_le_bytes(), &mut key);
            mix(&mut hash, &point.y.to_bits().to_le_bytes(), &mut key);
        }
    }
    mix(&mut hash, &(envelopes.len() as u64).to_le_bytes(), &mut key);
    for points in envelopes {
        mix(&mut hash, &(points.len() as u64).to_le_bytes(), &mut key);
        for point in points {
            mix(&mut hash, &point.x.to_bits().to_le_bytes(), &mut key);
            mix(&mut hash, &point.y.to_bits().to_le_bytes(), &mut key);
        }
    }
    (hash, key)
}

type RequiredOffsetCacheValue = Result<f64, String>;

pub(super) fn required_offset(
    rings: &[Contour],
    envelopes: &[Vec<Vec2>],
    revision: u64,
) -> Result<f64, String> {
    thread_local! {
        static ENTRIES: std::cell::RefCell<
            std::collections::VecDeque<(u64, Vec<u8>, RequiredOffsetCacheValue)>,
        > = const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
    }
    let (fingerprint, key) = required_offset_fingerprint(rings, envelopes, revision);
    if let Some(hit) = ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        let position = entries
            .iter()
            .position(|(cached_fingerprint, cached_key, _)| {
                *cached_fingerprint == fingerprint && cached_key == &key
            })?;
        let entry = entries.remove(position)?;
        let value = entry.2.clone();
        entries.push_back(entry);
        Some(value)
    }) {
        return hit;
    }
    let computed = compute_required_offset(rings, envelopes, revision);
    ENTRIES.with(|entries| {
        let mut entries = entries.borrow_mut();
        if entries.len() >= 8 {
            entries.pop_front();
        }
        entries.push_back((fingerprint, key, computed.clone()));
    });
    computed
}

fn compute_required_offset(
    rings: &[Contour],
    envelopes: &[Vec<Vec2>],
    revision: u64,
) -> Result<f64, String> {
    let mut clipper = crate::geometry::OutlineClipper::default();
    // Envelopes already inside the rings can never affect the search.
    let need: Vec<&Vec<Vec2>> = envelopes
        .iter()
        .filter(|points| !contained_reused(&mut clipper, points, rings))
        .collect();
    if need.is_empty() {
        return Ok(0.);
    }
    // Tight initial lower bound: any feasible offset must reach every outside
    // vertex, so the search starts at the maximum vertex-to-ring distance.
    let mut lower: f64 = 0.;
    for points in &need {
        for vertex in points.iter() {
            if inside_outline(*vertex, rings) {
                continue;
            }
            let distance: f64 = rings
                .iter()
                .map(|ring| crate::mechanical::keepouts::edge_distance(&ring.points, *vertex))
                .fold(f64::INFINITY, f64::min);
            lower = lower.max(distance);
        }
    }
    if !lower.is_finite() {
        lower = 0.;
    }
    let mut upper = lower.max(1.);
    // The analytic bound assumes a disc offset; bounded-miter spikes can cover
    // a vertex from slightly closer, so back off exponentially until the lower
    // bound is provably infeasible before growing.
    while lower > 0. {
        let offset = expanded_outline(rings, lower, revision)?;
        if !need
            .iter()
            .all(|points| contained_reused(&mut clipper, points, &offset))
        {
            break;
        }
        upper = lower;
        lower /= 2.;
        if lower < 0.0005 {
            lower = 0.;
            break;
        }
    }
    loop {
        let offset = expanded_outline(rings, upper, revision)?;
        if need
            .iter()
            .all(|points| contained_reused(&mut clipper, points, &offset))
        {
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
        if need
            .iter()
            .all(|points| contained_reused(&mut clipper, points, &offset))
        {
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
pub(super) struct PcbTab {
    pub(super) tab_id: String,
    /// Owning part for placed tabs (`None` when synthesized): pocket keepout
    /// checks exclude the tab's own part footprint.
    pub(super) part_id: Option<String>,
    /// Index into the planning rings.
    pub(super) region: usize,
    /// Support candidate on the ring edge under the contact pad.
    pub(super) candidate: Candidate,
    /// Contact-pad extent along the edge tangent / outward normal.
    pub(super) length: f64,
    pub(super) width: f64,
    /// World-space tab solid polygon (plate subtraction + ring union source).
    pub(super) tab_outline: Vec<Vec2>,
    pub(super) synthesized: bool,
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
pub(super) fn placed_pcb_tabs(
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
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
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
        let pose = poses.evaluated_part_pose(part);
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
pub(super) fn synthesize_pcb_tabs(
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
