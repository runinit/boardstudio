//! Shared gasket types, tab geometry, and placement helpers.

use crate::compilers::shared::CompiledEnclosure;
pub use crate::geometry2d::paths;
use crate::geometry2d::{FloatPath, add, distance, inside_outline, overlaps, scale, sub};
pub use crate::geometry2d::{
    clip_half_plane, compass_side, non_zero_union as union, ring_edge_lengths as ring_edges,
};
use crate::mechanical::inputs;
use crate::mechanical::profiles::plate_case_ir;
use crate::mechanical::types::expanded_outline;
use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalTarget;

#[derive(Clone)]
pub struct Candidate {
    pub at: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
    pub anchor: f64,
}
pub struct Region {
    pub id: String,
    pub key: String,
    pub tracks: Vec<MechanicalGasketTrack>,
}
pub fn rectangle(c: &Candidate, length: f64, inside: f64, outside: f64) -> Vec<Vec2> {
    [
        (-length / 2., -inside),
        (length / 2., -inside),
        (length / 2., outside),
        (-length / 2., outside),
    ]
    .map(|(t, n)| add(c.at, add(scale(c.tangent, t), scale(c.normal, n))))
    .to_vec()
}
/// Compiled gasket pad footprint shared by the internal gasket compiler and
/// the live interference evaluator: the pad spans
/// `[pad_inner, pad_inner + width]` outward along `normal` from `at` (the
/// board-edge anchor), never centred on it.
pub fn gasket_pad_footprint(
    at: Vec2,
    tangent: Vec2,
    normal: Vec2,
    length: f64,
    width: f64,
    pad_inner: f64,
) -> Vec<Vec2> {
    rectangle(
        &Candidate {
            at,
            tangent,
            normal,
            anchor: 0.,
        },
        length,
        -pad_inner,
        pad_inner + width,
    )
}

pub fn simple_ring(contour: &Contour) -> Contour {
    let mut points = contour.points.clone();
    if points.first() == points.last() {
        points.pop();
    }
    while points.len() >= 3 {
        let before = points.len();
        points = (0..before)
            .filter_map(|i| {
                let a = points[(i + before - 1) % before];
                let b = points[i];
                let c = points[(i + 1) % before];
                (((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)).abs() > 0.00001)
                    .then_some(b)
            })
            .collect();
        if points.len() == before {
            break;
        }
    }
    if boardstudio_contracts::polygon_signed_area(&points) < 0. {
        points.reverse();
    }
    if let Some((index, _)) = points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)))
    {
        points.rotate_left(index);
    }
    Contour {
        hole: false,
        points,
    }
}
pub fn part_method<'a>(config: &'a MechanicalConfiguration, part_id: &str) -> &'a PlateMethod {
    config
        .part_processes
        .iter()
        .flatten()
        .find(|p| p.part_id == part_id)
        .map_or(&config.method, |p| &p.method)
}
pub fn region_id(document: &ProjectDoc, board_id: &str, ring: &Contour, index: usize) -> String {
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    document
        .layouts
        .iter()
        .filter(|layout| layout.board_id == board_id)
        .find(|layout| {
            document.parts.iter().any(|part| {
                // Ticket 12: containment tests the evaluated board pose, so a
                // half-frame part attributes its ring to its own half.
                (layout.part_ids.contains(&part.id)
                    || layout
                        .matrix_ids
                        .iter()
                        .any(|id| part.id.starts_with(&format!("matrix/{id}/"))))
                    && inside_outline(
                        poses.evaluated_part_pose(part).at,
                        std::slice::from_ref(ring),
                    )
            })
        })
        .map_or_else(|| format!("outline-{index}"), |layout| layout.id.clone())
}
pub fn outline_key(ring: &Contour) -> String {
    let origin = ring.points[0];
    ring.points
        .iter()
        .map(|p| format!("{:.3},{:.3}", p.x - origin.x, p.y - origin.y))
        .collect::<Vec<_>>()
        .join(";")
}

pub fn on_tracks(
    tracks: &[MechanicalGasketTrack],
    region_id: Option<&str>,
    anchor: f64,
) -> Option<Candidate> {
    let track = tracks.iter().find(|track| {
        region_id.is_none_or(|id| track.region_id == id)
            && anchor >= track.start_anchor
            && anchor <= track.end_anchor
            && track.end_anchor > track.start_anchor
            && track.start != track.end
    })?;
    let t = (anchor - track.start_anchor) / (track.end_anchor - track.start_anchor);
    let delta = sub(track.end, track.start);
    let length = distance(track.start, track.end);
    let tangent = scale(delta, 1. / length);
    Some(Candidate {
        at: add(track.start, scale(delta, t)),
        tangent,
        normal: Vec2 {
            x: tangent.y,
            y: -tangent.x,
        },
        anchor,
    })
}

pub fn on_track(region: &Region, anchor: f64) -> Option<Candidate> {
    on_tracks(&region.tracks, None, anchor)
}
pub fn reflect_x(at: Vec2, axis_x: f64) -> Vec2 {
    Vec2 {
        x: 2. * axis_x - at.x,
        y: at.y,
    }
}
pub fn track_fraction(track: &MechanicalGasketTrack, reflected: Vec2) -> Option<f64> {
    let delta = sub(track.end, track.start);
    let length_squared = delta.x * delta.x + delta.y * delta.y;
    (length_squared > 0.).then(|| {
        ((reflected.x - track.start.x) * delta.x + (reflected.y - track.start.y) * delta.y)
            / length_squared
    })
}

/// Projects `at` onto the closest track segment and returns `(region_id, anchor)`.
pub fn project_anchor_on_tracks(
    tracks: &[MechanicalGasketTrack],
    at: Vec2,
) -> Option<(String, f64)> {
    let mut best: Option<(f64, &str, f64)> = None;
    for track in tracks {
        let Some(frac) = track_fraction(track, at) else {
            continue;
        };
        let frac = frac.clamp(0.0, 1.0);
        let dist = crate::geometry2d::point_segment_distance(at, track.start, track.end);
        let anchor =
            (track.start_anchor + frac * (track.end_anchor - track.start_anchor)).clamp(0.0, 1.0);
        if best.is_none_or(|(best_dist, ..)| dist < best_dist) {
            best = Some((dist, track.region_id.as_str(), anchor));
        }
    }
    best.map(|(_, region_id, anchor)| (region_id.to_owned(), anchor))
}
pub fn mirrored_candidate(
    region: &Region,
    track: &MechanicalGasketTrack,
    reflected: Vec2,
    fraction: f64,
) -> Option<Candidate> {
    on_track(
        region,
        track.start_anchor + fraction * (track.end_anchor - track.start_anchor),
    )
    .filter(|c| distance(c.at, reflected) < 0.001)
}
pub fn apply_mirrored_placement(support: &mut MechanicalGasketSupport, candidate: &Candidate) {
    support.at = candidate.at;
    support.anchor = candidate.anchor;
    support.tangent = candidate.tangent;
    support.normal = candidate.normal;
}
pub fn link_mirror_pair(
    supports: &mut [MechanicalGasketSupport],
    first: usize,
    second: usize,
    axis_x: f64,
) {
    let first_id = supports[first].id.clone();
    let second_id = supports[second].id.clone();
    supports[first].pair_id = Some(second_id);
    supports[first].mirror_axis = Some(axis_x);
    supports[second].pair_id = Some(first_id);
    supports[second].mirror_axis = Some(axis_x);
}

/// Default `SimpleRounded` tab footprint for canonical placements (Wave C
/// `boardstudio/gasket_tab` defaults: 14 mm wide, 4.0 mm protrusion, 1.0 mm
/// root overlap into the PCB).
pub const TAB_WIDTH_MM: f64 = 14.0;
pub const TAB_PROTRUSION_MM: f64 = 4.0;
pub const TAB_ROOT_OVERLAP_MM: f64 = 1.0;
pub const TABS_PER_EDGE: usize = 2;
/// Synthesized PCB tab contact pad inside the shared canonical tab solid.
pub const SYNTH_TAB_PAD_LENGTH_MM: f64 = 12.0;
pub const SYNTH_TAB_PAD_WIDTH_MM: f64 = 3.0;
pub use crate::mechanical::profiles::{GASKET_TAB_SOURCE, is_gasket_tab_definition};
/// Part property marking gasket tabs placed automatically by architecture switching.
pub const AUTO_PLACED_GASKET_TAB_PROP: &str = "boardstudio.autoPlacedGasketTab";

pub fn is_auto_placed_gasket_tab(part: &Part) -> bool {
    part.properties
        .as_ref()
        .and_then(|props| props.get(AUTO_PLACED_GASKET_TAB_PROP))
        .is_some_and(|value| *value == true)
}

/// One canonical tab site on a PCB edge.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSite {
    pub at: Vec2,
    pub outward: Vec2,
    pub tangent: Vec2,
    pub edge_slot: usize,
    pub nominal_fraction: f64,
    pub site_slot: usize,
}

/// Deterministic, stable part ID for an auto-placed canonical gasket tab.
pub fn canonical_tab_part_id(region: &str, site: &TabSite) -> String {
    let percent = (site.nominal_fraction.clamp(0.0, 1.0) * 100.0).round() as u32;
    format!("gasket-tab/{region}/e{}/f{percent}", site.edge_slot)
}

/// Tab solid polygon for a site (root overlap inside the board included).
pub fn tab_solid(site: &TabSite) -> Vec<Vec2> {
    let corner = |along: f64, out: f64| {
        add(
            site.at,
            add(scale(site.tangent, along), scale(site.outward, out)),
        )
    };
    vec![
        corner(-TAB_WIDTH_MM / 2., -TAB_ROOT_OVERLAP_MM),
        corner(TAB_WIDTH_MM / 2., -TAB_ROOT_OVERLAP_MM),
        corner(TAB_WIDTH_MM / 2., TAB_PROTRUSION_MM),
        corner(-TAB_WIDTH_MM / 2., TAB_PROTRUSION_MM),
    ]
}

/// Canonical per-ring tab sites: two tabs on each of two opposing long edges
/// (one centered tab when an edge is too short for a pair), nudged along the
/// edge while `fits` rejects the tab solid and spaced apart from accepted
/// sites. Returns `(ring index, site)` pairs; a solid that never fits still
/// resolves un-nudged so compilation and auto-placement never block on
/// crowded edges.
pub fn canonical_tab_sites(
    rings: &[Contour],
    fits: &impl Fn(&[Vec2]) -> bool,
) -> Vec<(usize, TabSite)> {
    canonical_tab_sites_inner(rings, |_| false, |_| Vec::new(), fits)
}

/// Mapping `(source_ring, dest_ring, pair.mapping)` for every
/// `SameBoardLayout` mirror pair whose endpoints resolve on `board_id`.
pub fn same_board_mirror_rings(
    document: &ProjectDoc,
    board_id: &str,
    rings: &[Contour],
) -> Vec<(usize, usize, Pose2)> {
    let region_ids: Vec<String> = rings
        .iter()
        .enumerate()
        .map(|(index, ring)| region_id(document, board_id, ring, index))
        .collect();
    let board_layout = |layout_id: &str| {
        document
            .layouts
            .iter()
            .any(|layout| layout.id == layout_id && layout.board_id == board_id)
    };
    let mut pairs = Vec::new();
    for pair in &document.mirrored_pairs {
        let (
            boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(src_id),
            boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(dst_id),
        ) = (&pair.source, &pair.destination)
        else {
            continue;
        };
        if !board_layout(src_id) || !board_layout(dst_id) {
            continue;
        }
        let Some(src_idx) = region_ids.iter().position(|id| id == src_id) else {
            continue;
        };
        // In a canonical (unprojected) document the destination layout can carry
        // zero parts before projection, so fall back to geometric reflection.
        let dst_idx = region_ids.iter().position(|id| id == dst_id).or_else(|| {
            let reflected: Vec<Vec2> = rings[src_idx]
                .points
                .iter()
                .map(|&point| boardstudio_model::mechanical::pair::forward(pair.mapping, point))
                .collect();
            (0..rings.len()).find(|&idx| idx != src_idx && overlaps(&reflected, &rings[idx].points))
        });
        if let Some(dst_idx) = dst_idx {
            pairs.push((src_idx, dst_idx, pair.mapping));
        }
    }
    pairs
}

/// Canonical tab sites for `board_id`, skipping `SameBoardLayout` destination
/// rings and verifying both the source tab solid and its `pair::forward`
/// reflection against `fits`.
pub fn canonical_tab_sites_for_board(
    document: &ProjectDoc,
    board_id: &str,
    rings: &[Contour],
    fits: &impl Fn(&[Vec2]) -> bool,
) -> Vec<(usize, TabSite)> {
    let region_ids: Vec<String> = rings
        .iter()
        .enumerate()
        .map(|(index, ring)| region_id(document, board_id, ring, index))
        .collect();
    let mirror_rings = same_board_mirror_rings(document, board_id, rings);
    let mut skip_regions = std::collections::BTreeSet::new();
    for &(_, dst_idx, _) in &mirror_rings {
        skip_regions.insert(dst_idx);
    }
    for pair in &document.mirrored_pairs {
        if let boardstudio_model::mirrored_half::MirrorDestination::SameBoardLayout(dst_id) =
            &pair.destination
            && document
                .layouts
                .iter()
                .any(|layout| layout.id == *dst_id && layout.board_id == board_id)
            && let Some(idx) = region_ids.iter().position(|id| id == dst_id)
        {
            skip_regions.insert(idx);
        }
    }
    canonical_tab_sites_inner(
        rings,
        |region| skip_regions.contains(&region),
        |region| {
            mirror_rings
                .iter()
                .filter(|&&(src_idx, _, _)| src_idx == region)
                .map(|&(_, _, mapping)| mapping)
                .collect()
        },
        fits,
    )
}

fn canonical_tab_sites_inner(
    rings: &[Contour],
    skip_region: impl Fn(usize) -> bool,
    ring_mirrors: impl Fn(usize) -> Vec<Pose2>,
    fits: &impl Fn(&[Vec2]) -> bool,
) -> Vec<(usize, TabSite)> {
    let mut sites = Vec::new();
    let mut solids: Vec<Vec<Vec2>> = Vec::new();
    for (region, ring) in rings.iter().enumerate() {
        if skip_region(region) {
            continue;
        }
        let mut frames = Vec::new();
        for (index, a) in ring.points.iter().enumerate() {
            let b = ring.points[(index + 1) % ring.points.len()];
            let length = distance(*a, b);
            if length <= 1e-9 {
                continue;
            }
            let tangent = scale(sub(b, *a), 1. / length);
            frames.push((
                *a,
                tangent,
                Vec2 {
                    x: tangent.y,
                    y: -tangent.x,
                },
                length,
            ));
        }
        if frames.is_empty() {
            continue;
        }
        let first = frames
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.3.total_cmp(&b.3))
            .map(|(index, _)| index);
        let Some(first) = first else {
            continue;
        };
        let opposing = frames
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != first)
            .filter(|(_, frame)| {
                frame.1.x * frames[first].1.x + frame.1.y * frames[first].1.y < -0.5
            })
            .max_by(|(_, a), (_, b)| a.3.total_cmp(&b.3))
            .map(|(index, _)| index)
            .or_else(|| {
                frames
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| *index != first)
                    .max_by(|(_, a), (_, b)| a.3.total_cmp(&b.3))
                    .map(|(index, _)| index)
            });
        let mut edges = vec![first];
        if let Some(second) = opposing {
            edges.push(second);
        }
        let mirrors = ring_mirrors(region);
        let mut site_slot = 0usize;
        for (edge_slot, edge) in edges.into_iter().enumerate() {
            let (a, tangent, outward, length) = frames[edge];
            let fractions: Vec<f64> = if length >= 2. * (TAB_WIDTH_MM + 2.) {
                (1..=TABS_PER_EDGE)
                    .map(|slot| slot as f64 / (TABS_PER_EDGE + 1) as f64)
                    .collect()
            } else {
                vec![0.5]
            };
            for fraction in fractions {
                let mut placed = None;
                for offset in [0., 0.06, -0.06, 0.12, -0.12] {
                    let at = add(
                        a,
                        scale(tangent, (fraction + offset).clamp(0.08, 0.92) * length),
                    );
                    let site = TabSite {
                        at,
                        outward,
                        tangent,
                        edge_slot,
                        nominal_fraction: fraction,
                        site_slot,
                    };
                    let solid = tab_solid(&site);
                    let clear_source =
                        fits(&solid) && !solids.iter().any(|other| overlaps(&solid, other));
                    let clear_mirrors = clear_source
                        && mirrors.iter().all(|&mapping| {
                            let reflected: Vec<Vec2> = solid
                                .iter()
                                .map(|&p| boardstudio_model::mechanical::pair::forward(mapping, p))
                                .collect();
                            fits(&reflected)
                                && !solids.iter().any(|other| overlaps(&reflected, other))
                        });
                    if clear_mirrors {
                        placed = Some(at);
                        break;
                    }
                }
                let at = placed
                    .unwrap_or_else(|| add(a, scale(tangent, fraction.clamp(0.08, 0.92) * length)));
                let site = TabSite {
                    at,
                    outward,
                    tangent,
                    edge_slot,
                    nominal_fraction: fraction,
                    site_slot,
                };
                let solid = tab_solid(&site);
                for &mapping in &mirrors {
                    solids.push(
                        solid
                            .iter()
                            .map(|&p| boardstudio_model::mechanical::pair::forward(mapping, p))
                            .collect(),
                    );
                }
                solids.push(solid);
                sites.push((region, site));
                site_slot += 1;
            }
        }
    }
    sites
}

pub fn resolved_gasket_tab_interfaces(
    definition: &PartDefinition,
    part: &Part,
) -> Result<Vec<MountingTabInterface>, String> {
    let mut resolved = definition.clone();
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
        resolved.mounting_tabs
    };
    if interfaces.is_empty() {
        return Err(format!("{}: invalid gasket tab parameters", part.reference));
    }
    Ok(interfaces)
}

/// Root point inside the PCB edge for a world-space contact pad and outward normal.
pub fn tab_pad_root(pad: &[Vec2], outward: Vec2) -> Option<Vec2> {
    if pad.len() < 3 {
        return None;
    }
    let centroid = scale(
        pad.iter()
            .fold(Vec2::default(), |sum, point| add(sum, *point)),
        1. / pad.len() as f64,
    );
    Some(add(centroid, scale(outward, -SYNTH_TAB_PAD_WIDTH_MM)))
}

/// Ring indices on `board_id` that already contain at least one placed
/// `BoardStudio:GasketTab` root.
pub fn placed_tab_regions(
    document: &ProjectDoc,
    board_id: &str,
    rings: &[Contour],
) -> std::collections::BTreeSet<usize> {
    placed_tab_regions_filtered(document, board_id, rings, |_| true)
}

/// Ring indices on `board_id` with at least one placed `BoardStudio:GasketTab`
/// root among parts for which `include` returns `true`.
pub fn placed_tab_regions_filtered(
    document: &ProjectDoc,
    board_id: &str,
    rings: &[Contour],
    include: impl Fn(&Part) -> bool,
) -> std::collections::BTreeSet<usize> {
    let mut regions = std::collections::BTreeSet::new();
    let Some(board) = document.boards.iter().find(|board| board.id == board_id) else {
        return regions;
    };
    let members: std::collections::BTreeSet<&str> =
        board.part_ids.iter().map(String::as_str).collect();
    let definitions: std::collections::BTreeMap<&str, &PartDefinition> = document
        .definitions
        .iter()
        .filter(|definition| is_gasket_tab_definition(definition))
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    if definitions.is_empty() {
        return regions;
    }
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    for part in document.parts.iter().filter(|part| {
        members.contains(part.id.as_str()) && !part.is_visual_only() && include(part)
    }) {
        let Some(definition) = definitions.get(part.definition_id.as_str()) else {
            continue;
        };
        let Ok(interfaces) = resolved_gasket_tab_interfaces(definition, part) else {
            continue;
        };
        let pose = poses.evaluated_part_pose(part);
        let world = |point| crate::geometry::part_to_world(point, &pose, part.side.clone());
        for interface in &interfaces {
            let outward = crate::geometry::part_to_world(
                interface.outward_normal,
                &Pose2 {
                    at: Vec2::default(),
                    rotation: pose.rotation,
                },
                part.side.clone(),
            );
            for zone in &interface.contact_pads {
                let pad: Vec<Vec2> = zone.points.iter().map(|point| world(*point)).collect();
                let Some(root) = tab_pad_root(&pad, outward) else {
                    continue;
                };
                if let Some(region) = rings
                    .iter()
                    .position(|ring| inside_outline(root, std::slice::from_ref(ring)))
                {
                    regions.insert(region);
                }
            }
        }
    }
    regions
}

/// Returns `true` when `id` encodes a PCB-carried gasket tab support
/// (`{region}:{part_id}:{local_id}[:pad-{n}]` or `{region}:synth:{r}:{s}`),
/// including mirrored-prefix part IDs (`5/right/part/gasket-tab/...`) and
/// custom hand-placed tab part IDs, and `false` for plate-carried supports
/// (`{region}:{slot}`).
pub fn is_pcb_tab_support_id(id: &str) -> bool {
    let Some((region, rest)) = id.split_once(':') else {
        return false;
    };
    if region.is_empty() || rest.is_empty() {
        return false;
    }
    if let Some(synth_rest) = rest.strip_prefix("synth:") {
        let Some((r, s)) = synth_rest.split_once(':') else {
            return false;
        };
        return !r.is_empty()
            && !s.is_empty()
            && r.bytes().all(|b| b.is_ascii_digit())
            && s.bytes().all(|b| b.is_ascii_digit());
    }
    let body = match rest.rsplit_once(':') {
        Some((prefix, suffix))
            if suffix.strip_prefix("pad-").is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            }) =>
        {
            prefix
        }
        _ => rest,
    };
    let Some((part_id, local_id)) = body.rsplit_once(':') else {
        return false;
    };
    !part_id.is_empty() && !local_id.is_empty()
}

pub use crate::mechanical::rules::{GasketFoam, GasketSettings, GasketSpec};

pub use crate::mechanical::types::case_finding;

pub fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    crate::geometry2d::outer_rings(contours)
        .iter()
        .map(simple_ring)
        .filter(|c| c.points.len() >= 3)
        .collect()
}

pub fn anchor_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs();
    d.min(1. - d)
}

/// Returns `true` when the outward normals cover at least three compass sides
/// or an opposing pair (`+X/-X`, `+Y/-Y`, or `dot < -0.5`).
pub fn has_balanced_perimeter_coverage(normals: &[Vec2]) -> bool {
    if normals.is_empty() {
        return false;
    }
    let sides: std::collections::HashSet<usize> =
        normals.iter().map(|&normal| compass_side(normal)).collect();
    let opposing_pair =
        (sides.contains(&0) && sides.contains(&1)) || (sides.contains(&2) && sides.contains(&3));
    let opposed = normals.iter().enumerate().any(|(a, first)| {
        normals
            .iter()
            .skip(a + 1)
            .any(|second| first.x * second.x + first.y * second.y < -0.5)
    });
    sides.len() >= 3 || opposing_pair || opposed
}

pub fn apply_plate_tabs(
    out: &mut CompiledEnclosure,
    nominal: &[Contour],
    tabs: &[Vec<Vec2>],
) -> Result<(), String> {
    let plate_contours = union(nominal, tabs);
    out.bodies
        .iter_mut()
        .find(|b| b.body.role == BodyRole::Plate)
        .ok_or("Plate is missing")?
        .contours = plate_contours.clone();
    out.plate_contours = Some(plate_contours);
    Ok(())
}

pub fn subtract_plate_cuts(out: &mut CompiledEnclosure, cuts: &[Vec<Vec2>]) -> Result<(), String> {
    let plate_contours = out.plate_contours.get_or_insert_with(Vec::new);
    if !cuts.is_empty() {
        // Every cut is a simple ring: counter-clockwise orientation keeps each
        // clip shape's winding at `{1}`, so one `NonZero` difference removes
        // the union of all cuts (duplicates and overlaps subtract exactly
        // once). NEVER batch overlapping cuts here under `FillRule::EvenOdd`.
        let subject: Vec<FloatPath> = plate_contours
            .iter()
            .map(|contour| {
                let path: FloatPath = contour
                    .points
                    .iter()
                    .map(|point| [point.x, point.y])
                    .collect();
                if contour.hole {
                    crate::geometry::ensure_cw(&path)
                } else {
                    crate::geometry::ensure_ccw(&path)
                }
            })
            .collect();
        let clips: Vec<Vec<FloatPath>> = cuts
            .iter()
            .map(|cut| {
                vec![crate::geometry::ensure_ccw(
                    &cut.iter()
                        .map(|point| [point.x, point.y])
                        .collect::<Vec<_>>(),
                )]
            })
            .collect();
        let shapes = crate::geometry::overlay_non_zero(
            &subject,
            &clips,
            crate::geometry::BooleanOverlayRule::Difference,
        );
        *plate_contours = crate::geometry2d::shapes_ref_to_contours(&shapes);
    }
    let plate = out
        .bodies
        .iter_mut()
        .find(|b| b.body.role == BodyRole::Plate)
        .ok_or("Plate is missing")?;
    plate.contours = plate_contours.clone();
    Ok(())
}

/// Tadpole pin `(bulb_radius, stem_radius)` for a support of `width`: the
/// carrier hole is `0.75 * width` clamped to 1.8..3.5 mm, the bulb overhangs
/// it by 0.6 mm per side, and the stem fits 0.05 mm per side inside it. Shared
/// by the compiler and the live placement preview.
pub fn tadpole_pin_radii(width: f64) -> (f64, f64) {
    let hole_dia = (width * 0.75).clamp(1.8, 3.5);
    let outer_dia = hole_dia + 1.2;
    let stem_dia = (hole_dia - 0.1).max(0.8);
    (outer_dia / 2., stem_dia / 2.)
}

pub fn push_gasket_element_body(
    config: &MechanicalConfiguration,
    revision: u64,
    out: &mut CompiledEnclosure,
    id: String,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) {
    let mut body = crate::mechanical::shell_builder::ShellBuilder::flat_plate(
        revision,
        id.clone(),
        id.replace(':', " "),
        &config.board_id,
        BodyRole::GasketElement,
        z,
        thickness,
        contours,
    )
    .map(|builder| builder.build())
    .unwrap_or_else(|_| {
        plate_case_ir(
            revision,
            &id,
            id.replace(':', " "),
            &config.board_id,
            Some(z),
            thickness,
            vec![],
        )
    });
    body.body.role = BodyRole::GasketElement;
    out.bodies.push(body);
    out.stack.push(MechanicalStackLayer { id, z, thickness });
}

pub fn push_gasket_pad_bodies(
    config: &MechanicalConfiguration,
    revision: u64,
    out: &mut CompiledEnclosure,
    support_id: &str,
    pad: Vec<Vec2>,
    sides: [(&str, f64); 2],
    compressed: f64,
) {
    for (side, z) in sides {
        push_gasket_element_body(
            config,
            revision,
            out,
            format!("gasket:{support_id}:{side}"),
            z,
            compressed,
            vec![Contour {
                hole: false,
                points: pad.clone(),
            }],
        );
        if let Some(body) = out.bodies.last_mut() {
            body.body.explosion_group = match side {
                "upper" => Some(ExplosionGroup::UpperGasket),
                "lower" => Some(ExplosionGroup::LowerGasket),
                _ => None,
            };
        }
    }
}

pub fn find_mirror_pair_indices(
    supports: &[MechanicalGasketSupport],
    source_id: &str,
    target_id: &str,
) -> Option<(usize, usize)> {
    let source_index = supports.iter().position(|s| s.id == source_id)?;
    let target_index = supports.iter().position(|s| s.id == target_id)?;
    if [source_index, target_index].iter().any(|&index| {
        let support = &supports[index];
        support.unlinked || (support.pair_id.is_some() && support.mirror_axis.is_none())
    }) {
        return None;
    }
    Some((source_index, target_index))
}

fn canonical_pair_context(
    document: &ProjectDoc,
    accepted_contours: &[Contour],
) -> Option<(String, ProjectDoc, Vec<Contour>)> {
    let instance = document.physical_instance_id.as_ref().and_then(|id| {
        document
            .hardware
            .as_ref()?
            .instances
            .iter()
            .find(|instance| &instance.id == id)
    })?;
    if !document.hardware.as_ref().is_some_and(|hardware| {
        hardware.pairs.iter().any(|pair| {
            pair.members.contains(&instance.id)
                && pair.features.iter().any(|feature| {
                    matches!(
                        feature.kind,
                        MechanicalFeatureKind::GasketSupport | MechanicalFeatureKind::MagneticRail
                    )
                })
        })
    }) {
        return None;
    }
    // Assembly receives parts and contours in the active half's frame. Pair
    // projection consumes canonical frames so it can independently orient the author.
    let mut canonical = document.clone();
    let mut contours = accepted_contours.to_vec();
    if instance.flipped {
        inputs::mirror_document_parts(&mut canonical, document, &instance.board_id);
        contours = inputs::mirror_contours(contours);
    }
    Some((instance.id.clone(), canonical, contours))
}

pub fn pair_gasket_features(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    accepted_contours: &[Contour],
) -> Result<inputs::ResolvedPairGasketFeatures, String> {
    let Some((instance_id, canonical, contours)) =
        canonical_pair_context(document, accepted_contours)
    else {
        return Ok(inputs::ResolvedPairGasketFeatures::default());
    };
    let board_id = canonical
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.instances.iter().find(|i| i.id == instance_id))
        .map(|instance| instance.board_id.clone())
        .unwrap_or_else(|| configuration.board_id.clone());
    inputs::resolved_pair_gasket_features(
        &canonical,
        &[BoardContours { board_id, contours }],
        &MechanicalTarget::Instance { instance_id },
        configuration,
    )
}

pub fn record_support_fit_errors(out: &mut CompiledEnclosure) {
    let Some(gasket) = out.gasket_outputs.as_ref() else {
        return;
    };
    for support in &gasket.supports {
        if let Some(message) = &support.fit_error {
            out.diagnostics.push(case_finding(
                format!("gasket-fit:{}", support.id),
                Severity::Error,
                message.clone(),
                vec![format!("gasket:{}:lower", support.id)],
            ));
            out.generation_blocked = true;
        }
    }
}

pub(crate) fn closure_needs_pcb_hole(mount: &Mount, clearance: f64, contours: &[Contour]) -> bool {
    let keepout = mount.boss_diameter.unwrap_or(mount.hole_diameter) + 2.0 * clearance;
    contours.is_empty() || crate::mechanical::clearance::overlaps_pcb(mount.at, keepout, contours)
}

pub(crate) fn saved_closure_pcb_requirement(
    config: &MechanicalConfiguration,
    id: &str,
    contours: &[Contour],
) -> (bool, Option<f64>) {
    config
        .active_closure_mounts()
        .find(|closure| closure.mount.id == id)
        .map_or((false, None), |closure| {
            let mount = &closure.mount;
            (
                closure_needs_pcb_hole(mount, config.clearance, contours),
                mount.boss_diameter.map(|d| d + 2.0 * config.clearance),
            )
        })
}

pub(crate) fn closure_hardware_spec(
    hardware: &InternalClosureHardware,
    screw_length: f64,
    seat_entry_z: f64,
) -> crate::mechanical::joints::JointHardwareSpec {
    let tapped = hardware.installation == InsertInstallation::Tapped;
    let (pilot_diameter, lead, seat_semantic) = if tapped {
        (
            hardware.thread_diameter - hardware.pitch,
            hardware.thread_diameter,
            FeatureSemantic::TappedHole,
        )
    } else {
        (
            hardware.seat_diameter,
            hardware.seat_lead_diameter,
            FeatureSemantic::HeatSetInsert,
        )
    };
    crate::mechanical::joints::JointHardwareSpec {
        designation: "Custom screw".into(),
        thread: hardware.thread.clone(),
        thread_diameter: hardware.thread_diameter,
        pilot_diameter,
        seat_depth: hardware.seat_depth,
        head_diameter: hardware.head_diameter,
        head_height: hardware.head_height,
        head_profile: hardware.head_profile.clone(),
        screw_length,
        seat_lead: Some((lead, hardware.seat_lead_depth)),
        seat_entry_z: Some(seat_entry_z),
        seat_semantic: Some(seat_semantic),
        insert_length: (!tapped).then_some(hardware.insert_length),
        hardware_notes: Some(format!(
            "Custom geometry {}: process and fit require review",
            hardware.id
        )),
    }
}

/// Merged straight perimeter run along resolved gasket tracks for a region.
#[derive(Clone, Debug)]
pub struct StraightRailRun {
    pub points: Vec<Vec2>,
    pub start_anchor: f64,
    pub end_anchor: f64,
    pub span: f64,
}

impl StraightRailRun {
    pub fn basis(&self) -> Option<(Vec2, Vec2, Vec2, f64)> {
        let start = *self.points.first()?;
        let end = *self.points.last()?;
        let length = (end.x - start.x).hypot(end.y - start.y);
        if !length.is_finite() || length <= 1e-6 || !self.span.is_finite() || self.span <= 1e-6 {
            return None;
        }
        let tangent = Vec2 {
            x: (end.x - start.x) / length,
            y: (end.y - start.y) / length,
        };
        let normal = Vec2 {
            x: tangent.y,
            y: -tangent.x,
        };
        Some((start, tangent, normal, length))
    }
}

fn merge_straight_rail_runs(a: &StraightRailRun, b: &StraightRailRun) -> Option<StraightRailRun> {
    const STRAIGHT_RUN_TOLERANCE_MM: f64 = 0.1;
    let start = *a.points.first()?;
    let end = *b.points.last()?;
    let length = (end.x - start.x).hypot(end.y - start.y);
    if !length.is_finite() || length < 1e-6 {
        return None;
    }
    let tangent = Vec2 {
        x: (end.x - start.x) / length,
        y: (end.y - start.y) / length,
    };
    let points: Vec<_> = a
        .points
        .iter()
        .chain(b.points.iter().skip(1))
        .copied()
        .collect();
    if points.iter().any(|p| {
        let x = p.x - start.x;
        let y = p.y - start.y;
        (x * tangent.y - y * tangent.x).abs() > STRAIGHT_RUN_TOLERANCE_MM
            || x * tangent.x + y * tangent.y < -1e-6
            || x * tangent.x + y * tangent.y > length + 1e-6
    }) {
        return None;
    }
    Some(StraightRailRun {
        points,
        start_anchor: a.start_anchor,
        end_anchor: b.end_anchor,
        span: a.span + b.span,
    })
}

pub fn straight_rail_runs(
    region_id: &str,
    tracks: &[MechanicalGasketTrack],
) -> Vec<StraightRailRun> {
    let mut runs: Vec<StraightRailRun> = Vec::new();
    for track in tracks.iter().filter(|track| track.region_id == region_id) {
        let span = (track.end.x - track.start.x).hypot(track.end.y - track.start.y);
        if !span.is_finite() || span <= 1e-6 {
            continue;
        }
        let run = StraightRailRun {
            points: vec![track.start, track.end],
            start_anchor: track.start_anchor,
            end_anchor: track.end_anchor,
            span,
        };
        match runs
            .last()
            .and_then(|last| merge_straight_rail_runs(last, &run))
        {
            Some(joined) => {
                runs.pop();
                runs.push(joined);
            }
            None => runs.push(run),
        }
    }
    if runs.len() > 1 {
        let first = &runs[0];
        let wrapped = StraightRailRun {
            points: first.points.clone(),
            start_anchor: first.start_anchor + 1.0,
            end_anchor: first.end_anchor + 1.0,
            span: first.span,
        };
        if let Some(joined) = runs
            .last()
            .and_then(|last| merge_straight_rail_runs(last, &wrapped))
        {
            runs.remove(0);
            runs.pop();
            runs.push(joined);
        }
    }
    runs
}

pub fn current_straight_rail_run<'a>(
    rail: &ResolvedMagneticRail,
    runs: &'a [StraightRailRun],
) -> Option<(&'a StraightRailRun, f64)> {
    let mut best: Option<(f64, &'a StraightRailRun, f64)> = None;
    for run in runs {
        let Some((start, tangent, _, line_len)) = run.basis() else {
            continue;
        };
        let aligned = (tangent.x * rail.tangent.x + tangent.y * rail.tangent.y).abs() > 1.0 - 1e-3;
        let dx = rail.at.x - start.x;
        let dy = rail.at.y - start.y;
        let s_line = (dx * tangent.x + dy * tangent.y).clamp(0.0, line_len);
        let proj = Vec2 {
            x: start.x + tangent.x * s_line,
            y: start.y + tangent.y * s_line,
        };
        let dist =
            (rail.at.x - proj.x).hypot(rail.at.y - proj.y) + if aligned { 0.0 } else { 1000.0 };
        let s = s_line / line_len * run.span;
        if best.is_none_or(|(best_dist, ..)| dist < best_dist) {
            best = Some((dist, run, s));
        }
    }
    best.map(|(_, run, s)| (run, s))
}

pub fn rail_channel_offset(rail: &ResolvedMagneticRail) -> f64 {
    (rail.channel_center.x - rail.at.x) * rail.normal.x
        + (rail.channel_center.y - rail.at.y) * rail.normal.y
}

pub fn apply_rail_pose(
    rail: &ResolvedMagneticRail,
    run: &StraightRailRun,
    s: f64,
    length: f64,
    channel_offset: f64,
) -> Option<ResolvedMagneticRail> {
    let (start, tangent, normal, line_len) = run.basis()?;
    let frac = (s / run.span).clamp(0.0, 1.0);
    let line_s = frac * line_len;
    let at = Vec2 {
        x: start.x + tangent.x * line_s,
        y: start.y + tangent.y * line_s,
    };
    let channel_center = Vec2 {
        x: at.x + normal.x * channel_offset,
        y: at.y + normal.y * channel_offset,
    };
    let anchor = (run.start_anchor + (run.end_anchor - run.start_anchor) * frac).rem_euclid(1.0);
    let mut next = rail.clone();
    next.anchor = anchor;
    next.at = at;
    next.channel_center = channel_center;
    next.tangent = tangent;
    next.normal = normal;
    next.length = length;
    next.disc_centers = magnetic_rail_disc_centers(
        channel_center,
        tangent,
        length,
        next.channel_width,
        next.profile,
    );
    Some(next)
}

/// Disc pocket centers along a magnetic rail channel; shared between the compiler and viewport.
pub fn magnetic_rail_disc_centers(
    channel_center: Vec2,
    tangent: Vec2,
    length: f64,
    channel_width: f64,
    profile: MagneticRailProfile,
) -> Vec<Vec2> {
    match profile {
        MagneticRailProfile::Bar { .. } => Vec::new(),
        MagneticRailProfile::DiscArray { spacing_mm } => {
            if !length.is_finite()
                || !channel_width.is_finite()
                || !spacing_mm.is_finite()
                || length + 1e-9 < channel_width
                || spacing_mm <= 1e-9
            {
                return Vec::new();
            }
            let count = (((length - channel_width + 1e-9) / spacing_mm).floor() as usize) + 1;
            (0..count)
                .map(|index| {
                    let offset = (index as f64 - (count as f64 - 1.0) / 2.0) * spacing_mm;
                    add(channel_center, scale(tangent, offset))
                })
                .collect()
        }
    }
}

pub fn clip_polygon_to_band(
    poly: &[Vec2],
    p0: Vec2,
    t: Vec2,
    n: Vec2,
    n_lo: f64,
    n_hi: f64,
) -> Option<(f64, f64)> {
    if poly.len() < 3 {
        return None;
    }
    let mut pts: Vec<(f64, f64)> = poly
        .iter()
        .map(|p| {
            let d = sub(*p, p0);
            (d.x * t.x + d.y * t.y, d.x * n.x + d.y * n.y)
        })
        .collect();
    pts = clip_half_plane(pts, n_lo, true);
    if pts.is_empty() {
        return None;
    }
    pts = clip_half_plane(pts, n_hi, false);
    if pts.is_empty() {
        return None;
    }
    let s_min = pts.iter().map(|p| p.0).fold(f64::INFINITY, f64::min);
    let s_max = pts.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
    Some((s_min, s_max))
}

pub fn subtract_intervals(mut base: Vec<(f64, f64)>, blocked: &[(f64, f64)]) -> Vec<(f64, f64)> {
    if blocked.is_empty() {
        return base;
    }
    let mut sorted = blocked.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(sorted.len());
    for (s, e) in sorted {
        if !s.is_finite() || !e.is_finite() || e <= s {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && s <= last.1 + 1e-9
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    for (bs, be) in merged {
        let mut next = Vec::with_capacity(base.len() + 1);
        for (a, b) in base {
            if be <= a + 1e-9 || bs >= b - 1e-9 {
                next.push((a, b));
            } else {
                if bs > a + 1e-9 {
                    next.push((a, bs));
                }
                if be < b - 1e-9 {
                    next.push((be, b));
                }
            }
        }
        base = next;
    }
    base
}

/// Finite non-negative value, clamping NaN/negative inputs to `0.0`.
pub fn sanitized_nonneg(value: f64) -> f64 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        0.0
    }
}

/// Inset non-hole shell rings to form the alignment-step interior solids.
pub fn offset_step_interior(rings: &[Contour], inset: f64) -> Vec<Contour> {
    if inset <= 0.0 {
        return Vec::new();
    }
    rings
        .iter()
        .filter(|r| !r.hole)
        .flat_map(|r| {
            crate::case::offset_polygon(&r.points, -inset, "gasket-alignment-interior")
                .unwrap_or_default()
        })
        .map(|points| Contour {
            points,
            hole: false,
        })
        .collect()
}

/// Radius plus lower/upper Z bands for opposed blind magnet pockets.
pub type MagnetPocketHint = (f64, (f64, f64), (f64, f64));

/// Pocket bands and bar end-cap rounding flags derived from closure specs.
pub fn closure_magnetic_hints(
    config: &MechanicalConfiguration,
    closure: &CaseClosureSpec,
    seam: f64,
) -> (Option<MagnetPocketHint>, (bool, bool)) {
    let pockets = match closure {
        CaseClosureSpec::Magnets {
            diameter_mm: d,
            depth_mm: z,
            ..
        } => Some(((d + 0.1) / 2.0, (seam - z, seam), (seam, seam + z))),
        _ => None,
    };
    let rounded = |part_id: &str| match closure {
        CaseClosureSpec::MagneticRails {
            profile: MagneticRailProfile::Bar { end_cap },
            ..
        } => match end_cap {
            MagneticRailEndCap::Rounded => true,
            MagneticRailEndCap::Square => false,
            MagneticRailEndCap::Auto => *part_method(config, part_id) == PlateMethod::Cnc,
        },
        _ => false,
    };
    (pockets, (rounded("bottom"), rounded("top-case")))
}

/// Inputs for building [`LiveGasketContext`] and optional [`LiveMagneticShell`].
pub struct LiveGasketOutputsInput {
    pub style: GasketStyle,
    pub carrier: GasketCarrier,
    pub is_magnetic: bool,
    pub front: f64,
    pub pad_inner: f64,
    pub tower_width: f64,
    pub floor: f64,
    pub contact: f64,
    pub seam: f64,
    pub roof: f64,
    pub carrier_bottom: f64,
    pub carrier_top: f64,
    pub compressed: f64,
    pub step_interior: Vec<Contour>,
    pub top_cutouts: Vec<Vec<Vec2>>,
    pub gasket_grooves: Vec<CaseOpening>,
    pub pockets: Option<MagnetPocketHint>,
    pub bar_rounded: (bool, bool),
}

/// Build the shared live gasket and magnetic-shell previews for both the
/// internal gasket compiler and the fallback live-placement path.
pub fn build_live_gasket_outputs(
    i: LiveGasketOutputsInput,
) -> (LiveGasketContext, Option<LiveMagneticShell>) {
    let o_ring = i.style == GasketStyle::ORing;
    let tower = (!o_ring
        && i.tower_width.is_finite()
        && i.tower_width > 0.0
        && i.front.is_finite()
        && i.floor.is_finite()
        && i.contact.is_finite()
        && i.contact > i.floor)
        .then(|| LiveGasketTower {
            inner: i.front,
            width: i.tower_width,
            extra_length: if i.style == GasketStyle::GasketSock {
                1.8
            } else {
                1.0
            },
            z_band: (i.floor, i.contact),
        });
    let upper_z_band =
        (!o_ring && i.compressed.is_finite() && i.compressed > 0.0 && i.carrier_top.is_finite())
            .then_some((i.carrier_top, i.carrier_top + i.compressed));
    let tadpole_stem =
        (i.style == GasketStyle::Tadpole && i.carrier_top > i.carrier_bottom).then(|| {
            let group = match i.carrier {
                GasketCarrier::Plate => ExplosionGroup::Plate,
                GasketCarrier::Pcb => ExplosionGroup::Pcb,
            };
            ((i.carrier_bottom, i.carrier_top), group)
        });
    let gasket = LiveGasketContext {
        style: i.style,
        pad_inner: i.pad_inner,
        upper_z_band,
        tadpole_stem,
        tower,
    };
    let shell = i.is_magnetic.then(|| LiveMagneticShell {
        floor: i.floor,
        seam: i.seam,
        roof: i.roof,
        step_interior: i.step_interior,
        top_cutouts: i.top_cutouts,
        gasket_grooves: i.gasket_grooves,
        magnet_pocket_radius: i.pockets.map(|p| p.0),
        lower_pocket: i.pockets.map(|p| p.1),
        upper_pocket: i.pockets.map(|p| p.2),
        lower_bar_rounded: i.bar_rounded.0,
        upper_bar_rounded: i.bar_rounded.1,
    });
    (gasket, shell)
}

pub(crate) fn fallback_gasket_live_outputs(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    contours: &[Contour],
    frame_contours: &[Contour],
    stack: &[MechanicalStackLayer],
    bottom_contours: Option<&[Contour]>,
    spec: GasketSpec<'_>,
) -> (Vec<Contour>, LiveGasketContext, Option<LiveMagneticShell>) {
    let settings = GasketSettings::resolve(spec);
    let clearance = config.clearance.max(spec.compression.tolerance_mm).max(0.0);
    let compressed = spec.compression.free_thickness_mm * (1.0 - spec.compression.preload_ratio);
    let front = (spec.tuning.support_clearance_mm.unwrap_or(config.clearance)
        + spec.compression.tolerance_mm)
        .max(spec.compression.lateral_clearance_mm);
    let o_ring = spec.style == GasketStyle::ORing;
    let rail_inner = front
        + if o_ring {
            spec.compression.free_thickness_mm.clamp(1.5, 4.0) + clearance
        } else {
            0.0
        };
    let wall = spec.two_piece.map_or(config.wall_thickness, |tp| {
        config.wall_thickness.max(tp.bezel_margin)
    });
    let (step_rc, fallback_offset, pocket_depth, min_wall, is_magnetic) = match spec.closure {
        CaseClosureSpec::Magnets {
            diameter_mm: d,
            depth_mm: z,
            radial_clearance_mm: rc,
            ..
        } => (*rc, Some(rail_inner + 2.1 + clearance + d), *z, 1.0, true),
        CaseClosureSpec::MagneticRails {
            strip_width_mm: w,
            strip_depth_mm: z,
            recess_clearance_mm: rec,
            min_wall_mm: mw,
            radial_clearance_mm: rc,
            ..
        } => (*rc, Some(rail_inner + 2.0 * (mw + rec) + w), *z, *mw, true),
        _ => (0.0, None, 0.0, 0.0, false),
    };
    let step_dims = spec
        .two_piece
        .and_then(|tp| tp.lip.as_ref())
        .map(|lip| (lip.width, lip.radial_clearance))
        .or_else(|| is_magnetic.then_some((1.0, step_rc)));
    let groove_inner = step_dims.map_or(0.0, |(w, rc)| (wall + rc).max(w + rc + 0.4));
    let fallback_offset = fallback_offset
        .map(|base| base + groove_inner + 0.002)
        .filter(|o| o.is_finite());
    let outer_shell_contours = fallback_offset
        .filter(|&o| o > config.wall_thickness + config.clearance)
        .and_then(|o| expanded_outline(contours, o, document.revision).ok())
        .filter(|r| !r.is_empty())
        .or_else(|| {
            bottom_contours
                .filter(|r| r.iter().any(|c| !c.hole && c.points.len() >= 3))
                .map(<[Contour]>::to_vec)
        })
        .unwrap_or_else(|| frame_contours.to_vec());

    let carrier = if spec.plate_mode == PlateMode::Plateless && o_ring {
        GasketCarrier::Pcb
    } else {
        spec.carrier
    };
    let (carrier_bottom, carrier_top) = match carrier {
        GasketCarrier::Plate => (
            config.plate_to_pcb,
            config.plate_to_pcb + config.plate_thickness,
        ),
        GasketCarrier::Pcb => (-config.pcb_thickness, 0.0),
    };
    let (contact, seam) = (carrier_bottom - compressed, carrier_top + compressed);
    let parting = spec
        .two_piece
        .and_then(|tp| tp.parting_seam_z)
        .unwrap_or(seam);
    let occupied_bottom = stack
        .iter()
        .filter(|l| matches!(l.id.as_str(), "pcb" | "bottom-foam" | "battery"))
        .map(|l| l.z)
        .fold(-config.pcb_thickness, f64::min);
    let floor = crate::mechanical::datums::gasket_floor_and_bottom(
        config,
        &settings,
        -config.pcb_thickness,
        occupied_bottom,
        spec.compression.downward_travel_mm,
    )
    .0;
    let tower_width = fallback_offset.unwrap_or(config.wall_thickness + config.clearance)
        - spec.compression.tolerance_mm
        - front;
    let bezel_top = spec.two_piece.map_or(
        if spec.plate_mode == PlateMode::Plateless {
            8.0
        } else {
            8.5
        },
        |tp| tp.bezel_top_height,
    );
    let roof = bezel_top
        .max(parting + pocket_depth + min_wall)
        .max(parting + settings.hardware.roof);
    let step_interior = if is_magnetic {
        offset_step_interior(&outer_shell_contours, groove_inner)
    } else {
        Vec::new()
    };
    let (pockets, bar_rounded) = closure_magnetic_hints(config, spec.closure, parting);
    let (live_gasket, magnetic_shell) = build_live_gasket_outputs(LiveGasketOutputsInput {
        style: spec.style,
        carrier,
        is_magnetic,
        front,
        pad_inner: sanitized_nonneg(front) + 0.5,
        tower_width,
        floor,
        contact,
        seam: parting,
        roof,
        carrier_bottom,
        carrier_top,
        compressed,
        step_interior,
        top_cutouts: Vec::new(),
        gasket_grooves: Vec::new(),
        pockets,
        bar_rounded,
    });
    (outer_shell_contours, live_gasket, magnetic_shell)
}
