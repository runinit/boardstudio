//! Discrete plate supports and their matching case/retainer geometry.
use super::*;
use crate::geometry2d::{add, distance, overlaps, paths, polygon_path, scale, sub};
mod internal;
pub(super) use internal::reconcile_installation;
pub(super) const INTERNAL_GASKET_TRAVEL: f64 = 0.2;
const SUPPORT_COUNT: usize = 6;
const RETAINER_THICKNESS: f64 = 3.0;
const TAP_DEPTH: f64 = 2.5;
const TAP_DRILL: f64 = 1.6;
#[derive(Clone)]
pub(super) struct Candidate {
    at: Vec2,
    tangent: Vec2,
    normal: Vec2,
    anchor: f64,
}
pub(super) struct Region {
    id: String,
    key: String,
    candidates: Vec<Candidate>,
    tracks: Vec<MechanicalGasketTrack>,
}
fn rectangle(c: &Candidate, length: f64, inside: f64, outside: f64) -> Vec<Vec2> {
    [
        (-length / 2., -inside),
        (length / 2., -inside),
        (length / 2., outside),
        (-length / 2., outside),
    ]
    .map(|(t, n)| add(c.at, add(scale(c.tangent, t), scale(c.normal, n))))
    .to_vec()
}
fn union(contours: &[Contour], extras: &[Vec<Vec2>]) -> Vec<Contour> {
    let Some((first, rest)) = extras.split_first() else {
        return contours.to_vec();
    };
    let mut shapes = crate::geometry::overlay(
        &paths(contours),
        &polygon_path(first),
        crate::geometry::BooleanOverlayRule::Union,
    );
    for extra in rest {
        shapes = crate::geometry::overlay(
            &shapes,
            &polygon_path(extra),
            crate::geometry::BooleanOverlayRule::Union,
        );
    }
    crate::geometry2d::shapes_ref_to_contours(&shapes)
}
fn simple_ring(contour: &Contour) -> Contour {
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
pub(super) fn part_method<'a>(
    config: &'a MechanicalConfiguration,
    part_id: &str,
) -> &'a PlateMethod {
    config
        .part_processes
        .iter()
        .flatten()
        .find(|p| p.part_id == part_id)
        .map_or(&config.method, |p| &p.method)
}
fn region_id(document: &ProjectDoc, board_id: &str, ring: &Contour, index: usize) -> String {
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
                        crate::matrix::layout::evaluated_part_pose(document, part).at,
                        std::slice::from_ref(ring),
                    )
            })
        })
        .map_or_else(|| format!("outline-{index}"), |layout| layout.id.clone())
}
fn outline_key(ring: &Contour) -> String {
    let origin = ring.points[0];
    ring.points
        .iter()
        .map(|p| format!("{:.3},{:.3}", p.x - origin.x, p.y - origin.y))
        .collect::<Vec<_>>()
        .join(";")
}

fn on_track(region: &Region, anchor: f64) -> Option<Candidate> {
    let track = region.tracks.iter().find(|track| {
        anchor >= track.start_anchor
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
pub(super) fn reflect_x(at: Vec2, axis_x: f64) -> Vec2 {
    Vec2 {
        x: 2. * axis_x - at.x,
        y: at.y,
    }
}
pub(super) fn track_fraction(track: &MechanicalGasketTrack, reflected: Vec2) -> Option<f64> {
    let delta = sub(track.end, track.start);
    let length_squared = delta.x * delta.x + delta.y * delta.y;
    (length_squared > 0.).then(|| {
        ((reflected.x - track.start.x) * delta.x + (reflected.y - track.start.y) * delta.y)
            / length_squared
    })
}
pub(super) fn mirrored_candidate(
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
pub(super) fn apply_mirrored_placement(
    support: &mut MechanicalGasketSupport,
    candidate: &Candidate,
) {
    support.at = candidate.at;
    support.anchor = candidate.anchor;
    support.tangent = candidate.tangent;
    support.normal = candidate.normal;
}
pub(super) fn link_mirror_pair(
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

pub(super) fn fallback_gasket_layout() -> MechanicalGasketLayout {
    MechanicalGasketLayout {
        auto_size: None,
        adhesive_thickness: None,
        minimum_foam_thickness: None,
        preset_id: None,
        material: None,
        length: 12.,
        width: 3.,
        thickness: 2.,
        compression: 0.15,
        supports: vec![],
    }
}

pub(super) fn ring_edges(ring: &Contour) -> (Vec<f64>, f64) {
    let lengths: Vec<f64> = ring
        .points
        .iter()
        .enumerate()
        .map(|(i, a)| distance(*a, ring.points[(i + 1) % ring.points.len()]))
        .collect();
    let perimeter = lengths.iter().sum::<f64>();
    (lengths, perimeter)
}

pub(super) fn case_finding(
    id: impl Into<String>,
    severity: Severity,
    message: impl Into<String>,
    target_ids: Vec<String>,
) -> Finding {
    Finding {
        id: id.into(),
        severity,
        scope: Scope::Case,
        message: message.into(),
        target_ids,
    }
}

pub(super) fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours
        .iter()
        .filter(|c| !c.hole)
        .map(simple_ring)
        .filter(|c| c.points.len() >= 3)
        .collect()
}

pub(super) fn anchor_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs();
    d.min(1. - d)
}

pub(super) fn compass_side(normal: Vec2) -> usize {
    if normal.x.abs() > normal.y.abs() {
        if normal.x > 0. { 0 } else { 1 }
    } else if normal.y > 0. {
        2
    } else {
        3
    }
}

pub(super) fn apply_plate_tabs(
    result: &mut MechanicalAssembly,
    nominal: &[Contour],
    tabs: &[Vec<Vec2>],
) -> Result<(), String> {
    result.plate_contours = union(nominal, tabs);
    result
        .case
        .bodies
        .iter_mut()
        .find(|b| b.body.id == "plate")
        .ok_or("Plate is missing")?
        .contours = result.plate_contours.clone();
    Ok(())
}

pub(super) fn push_gasket_pad_bodies(
    config: &MechanicalConfiguration,
    revision: u64,
    result: &mut MechanicalAssembly,
    support_id: &str,
    pad: Vec<Vec2>,
    sides: [(&str, f64); 2],
    compressed: f64,
) {
    for (side, z) in sides {
        let id = format!("gasket:{support_id}:{side}");
        result.case.bodies.push(plate_case_ir(
            revision,
            &id,
            id.replace(':', " "),
            &config.board_id,
            Some(z),
            compressed,
            vec![Contour {
                hole: false,
                points: pad.clone(),
            }],
        ));
        result.stack.push(MechanicalStackLayer {
            id,
            z,
            thickness: compressed,
        });
    }
}

pub(super) fn find_mirror_pair_indices(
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

struct OuterGasket<'a> {
    document: &'a ProjectDoc,
    config: &'a MechanicalConfiguration,
    settings: &'a MechanicalGasketLayout,
    compressed: f64,
    tab_depth: f64,
    bolt_distance: f64,
    lobe_depth: f64,
    lobe_length: f64,
    support_count: usize,
    length: f64,
}

impl OuterGasket<'_> {
    fn collect_region_candidates(
        &self,
        (index, ring): (usize, &Contour),
        original: &[Contour],
        obstacle_rings: &[Contour],
        keepouts: &super::keepouts::KeepoutMap,
    ) -> Result<Region, String> {
        let id = region_id(self.document, &self.config.board_id, ring, index);
        let key = outline_key(ring);
        let (lengths, perimeter) = ring_edges(ring);
        let mut travelled = 0.;
        let mut candidates = Vec::new();
        let mut tracks = Vec::new();
        for (edge, &length) in lengths.iter().enumerate() {
            if length == 0. {
                continue;
            }
            let a = ring.points[edge];
            let b = ring.points[(edge + 1) % ring.points.len()];
            let tangent = Vec2 {
                x: (b.x - a.x) / length,
                y: (b.y - a.y) / length,
            };
            let normal = Vec2 {
                x: tangent.y,
                y: -tangent.x,
            };
            let margin = self.lobe_length / 2. + self.config.clearance + 1.;
            let mut run: Option<Candidate> = None;
            let mut previous: Option<Candidate> = None;
            let steps = ((length - 2. * margin).max(0.) / 1.).floor() as usize;
            for step in 0..=steps + 1 {
                let t = margin + step as f64;
                let candidate = Candidate {
                    at: add(a, scale(tangent, t)),
                    tangent,
                    normal,
                    anchor: (travelled + t) / perimeter,
                };
                let footprint = rectangle(&candidate, self.lobe_length, 0.5, self.lobe_depth);
                let bounds = crate::geometry2d::points_bounds(&footprint);
                let valid = t <= length - margin
                    && !overlaps(
                        &rectangle(&candidate, self.lobe_length, -0.1, self.lobe_depth),
                        &ring.points,
                    )
                    && !obstacle_rings
                        .iter()
                        .filter(|other| {
                            !inside_outline(ring.points[0], std::slice::from_ref(other))
                        })
                        .any(|other| overlaps(&footprint, &other.points))
                    && !original
                        .iter()
                        .filter(|c| c.hole)
                        .any(|hole| overlaps(&footprint, &hole.points))
                    && !keepouts
                        .entries()
                        .iter()
                        .any(|entry| entry.overlaps(&footprint, bounds));
                if valid {
                    if run.is_none() {
                        run = Some(candidate.clone());
                    }
                    previous = Some(candidate.clone());
                    candidates.push(candidate);
                } else if let (Some(start), Some(end)) = (run.take(), previous.take())
                    && distance(start.at, end.at) > 0.1
                {
                    tracks.push(MechanicalGasketTrack {
                        region_id: id.clone(),
                        start: start.at,
                        end: end.at,
                        start_anchor: start.anchor,
                        end_anchor: end.anchor,
                    });
                }
            }
            travelled += length;
        }
        if candidates.is_empty() {
            return Err(format!(
                "No clear gasket/closure positions on {id}; increase perimeter space or move conflicting openings."
            ));
        }
        Ok(Region {
            id,
            key,
            candidates,
            tracks,
        })
    }

    fn collect_regions(
        &self,
        keepouts: &super::keepouts::KeepoutMap,
        rings: &[Contour],
        original: &[Contour],
    ) -> Result<Vec<Region>, String> {
        let obstacle_rings = expanded_outline(
            rings,
            self.config.clearance + self.config.wall_thickness,
            self.document.revision,
        )?;
        rings
            .iter()
            .enumerate()
            .map(|entry| self.collect_region_candidates(entry, original, &obstacle_rings, keepouts))
            .collect()
    }

    fn select_supports(
        &self,
        regions: &[Region],
        mut projected: Vec<MechanicalGasketSupport>,
        result: &mut MechanicalAssembly,
    ) -> Result<Vec<(String, Candidate)>, String> {
        // Reserve every linked placement before selecting automatic neighbors.
        let mut chosen: Vec<_> = projected
            .iter()
            .map(|support| {
                (
                    support.id.clone(),
                    Candidate {
                        at: support.at,
                        tangent: support.tangent,
                        normal: support.normal,
                        anchor: support.anchor,
                    },
                )
            })
            .collect();
        // Claim exact region-id matches first so an earlier region's slot fallback
        // cannot steal a support whose ID belongs to a later region.
        let mut exact_claimed: Vec<Vec<Option<MechanicalGasketSupport>>> = regions
            .iter()
            .map(|region| {
                (0..self.support_count)
                    .map(|slot| {
                        let id = format!("{}:{slot}", region.id);
                        projected
                            .iter()
                            .position(|support| support.id == id)
                            .map(|index| projected.remove(index))
                    })
                    .collect()
            })
            .collect();
        for (region, region_claimed) in regions.iter().zip(&mut exact_claimed) {
            let mut supports = Vec::new();
            for (slot, exact) in region_claimed
                .iter_mut()
                .enumerate()
                .take(self.support_count)
            {
                let id = format!("{}:{slot}", region.id);
                let matched = exact.take().or_else(|| {
                    projected
                        .iter()
                        .enumerate()
                        .filter(|(_, support)| {
                            support
                                .id
                                .rsplit_once(':')
                                .and_then(|(_, value)| value.parse::<usize>().ok())
                                == Some(slot)
                        })
                        .min_by(|(_, a), (_, b)| {
                            let dist = |support: &MechanicalGasketSupport| {
                                region
                                    .tracks
                                    .iter()
                                    .map(|track| {
                                        crate::geometry2d::point_segment_distance(
                                            support.at,
                                            track.start,
                                            track.end,
                                        )
                                    })
                                    .fold(f64::INFINITY, f64::min)
                            };
                            dist(a).total_cmp(&dist(b))
                        })
                        .map(|(index, _)| index)
                        .map(|index| projected.remove(index))
                });
                if let Some(mut support) = matched {
                    support.region_id.clone_from(&region.id);
                    support.outline_key.clone_from(&region.key);
                    supports.push(support);
                    continue;
                }
                let saved = self.settings.supports.iter().find(|a| a.id == id);
                if let Some(saved) = saved
                    && (saved.outline_key != region.key || saved.region_id != region.id)
                {
                    return Err(format!(
                        "Gasket {id} was moved manually and its outline changed. Reset its positions or restore the outline."
                    ));
                }
                let ideal = saved.map_or((slot as f64 + 0.5) / self.support_count as f64, |a| {
                    a.anchor
                });
                let saved_candidate = saved.and_then(|saved| on_track(region, saved.anchor));
                if saved.is_some() && saved_candidate.is_none() {
                    return Err(format!(
                        "Saved gasket {id} is outside its valid perimeter track. Reset its position."
                    ));
                }
                let candidates = saved_candidate
                    .as_ref()
                    .map_or(region.candidates.as_slice(), std::slice::from_ref);
                let candidate = candidates
                    .iter()
                    .filter(|c| {
                        !chosen.iter().any(|(_, other)| {
                            overlaps(
                                &rectangle(c, self.lobe_length + 1., 0.5, self.lobe_depth + 0.5),
                                &rectangle(
                                    other,
                                    self.lobe_length + 1.,
                                    0.5,
                                    self.lobe_depth + 0.5,
                                ),
                            )
                        })
                    })
                    .min_by(|a, b| {
                        anchor_distance(a.anchor, ideal)
                            .total_cmp(&anchor_distance(b.anchor, ideal))
                    })
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "Cannot fit {} separated gasket supports on {}.",
                            self.support_count, region.id
                        )
                    })?;
                if saved.is_some() && (candidate.anchor - ideal).abs() > 0.005 {
                    return Err(format!(
                        "Saved gasket {id} collides with another support or opening. Move it or reset positions."
                    ));
                }
                chosen.push((id.clone(), candidate.clone()));
                supports.push(MechanicalGasketSupport {
                    fit_error: None,
                    placement: None,
                    id,
                    region_id: region.id.clone(),
                    outline_key: region.key.clone(),
                    anchor: candidate.anchor,
                    at: candidate.at,
                    tangent: candidate.tangent,
                    normal: candidate.normal,
                    length: self.length,
                    width: self.settings.width,
                    z: self.config.plate_to_pcb - self.compressed,
                    thickness: self.compressed,
                    pair_id: None,
                    mirror_axis: None,
                    unlinked: saved.is_some_and(|a| a.unlinked),
                });
            }
            result.gasket_supports.extend(supports);
            result.gasket_tracks.extend(region.tracks.clone());
        }
        for mut support in projected {
            if support.fit_error.is_none() {
                support.fit_error = Some(
                    "Pair-linked gasket support has no matching destination slot on this half."
                        .into(),
                );
            }
            result.gasket_supports.push(support);
        }
        Ok(chosen)
    }

    fn apply_mirrors(
        &self,
        regions: &[Region],
        chosen: &mut [(String, Candidate)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        // Linked layouts explicitly own the reflection relationship; geometry alone never creates one.
        for layout in &self.document.layouts {
            let Some(link) = &layout.mirror_link else {
                continue;
            };
            for slot in 0..self.support_count {
                let source_id = format!("{}:{slot}", link.source_id);
                let target_id = format!("{}:{slot}", layout.id);
                let Some((source_index, target_index)) =
                    find_mirror_pair_indices(&result.gasket_supports, &source_id, &target_id)
                else {
                    continue;
                };
                // Outer shells snap to the nearest clamped projection; internal tabs
                // require a bounded capture fraction instead (see internal::generate).
                let reflected = reflect_x(result.gasket_supports[source_index].at, link.axis_x);
                let Some(region) = regions.iter().find(|r| r.id == layout.id) else {
                    return Err("Linked gasket positions do not fit the mirrored outline. Unlink the support or restore symmetric clearance.".into());
                };
                let candidate = region
                    .tracks
                    .iter()
                    .filter_map(|track| {
                        // Preserve exact `length * length` denominator for outer track ULP stability.
                        let delta = sub(track.end, track.start);
                        let length = distance(track.start, track.end);
                        if length == 0. {
                            return None;
                        }
                        let fraction = (((reflected.x - track.start.x) * delta.x
                            + (reflected.y - track.start.y) * delta.y)
                            / (length * length))
                            .clamp(0., 1.);
                        mirrored_candidate(region, track, reflected, fraction)
                    })
                    .min_by(|a, b| distance(a.at, reflected).total_cmp(&distance(b.at, reflected)))
                    .filter(|c| distance(c.at, reflected) < 0.001)
                    .ok_or("Linked gasket positions do not fit the mirrored outline. Unlink the support or restore symmetric clearance.")?;
                apply_mirrored_placement(&mut result.gasket_supports[target_index], &candidate);
                link_mirror_pair(
                    &mut result.gasket_supports,
                    source_index,
                    target_index,
                    link.axis_x,
                );
                if let Some((_, c)) = chosen.iter_mut().find(|(id, _)| id == &target_id) {
                    *c = candidate;
                }
            }
        }
        record_support_fit_errors(result);
        // Recheck all paired placements after reflection.
        for (index, (_, a)) in chosen.iter().enumerate() {
            for (_, b) in &chosen[..index] {
                if overlaps(
                    &rectangle(a, self.lobe_length + 0.5, 0.5, self.lobe_depth),
                    &rectangle(b, self.lobe_length + 0.5, 0.5, self.lobe_depth),
                ) {
                    return Err(
                        "Mirrored gasket supports collide; move or unlink the conflicting pair."
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }

    fn append_hardware(
        &self,
        retainer_z: f64,
        bottom_z: f64,
        mounts: &[Mount],
        tapped: bool,
        result: &mut MechanicalAssembly,
    ) {
        for support in result.gasket_supports.clone() {
            let c = Candidate {
                at: support.at,
                tangent: support.tangent,
                normal: support.normal,
                anchor: support.anchor,
            };
            let pad = rectangle(&c, self.length, -0.5, self.settings.width + 0.5);
            push_gasket_pad_bodies(
                self.config,
                self.document.revision,
                result,
                &support.id,
                pad,
                [
                    ("lower", self.config.plate_to_pcb - self.compressed),
                    (
                        "upper",
                        self.config.plate_to_pcb + self.config.plate_thickness,
                    ),
                ],
                self.compressed,
            );
        }
        let screw_length = if tapped {
            RETAINER_THICKNESS + 2.0
        } else {
            ((retainer_z + RETAINER_THICKNESS - bottom_z) / 2.).ceil() * 2.
        };
        let spec = |prefix: &str,
                    part_id: &str,
                    feature_id: &str,
                    designation: &str,
                    length: f64,
                    notes: &str| {
            MechanicalHardwareSpecification {
                id: format!("{prefix}:{feature_id}"),
                part_id: part_id.into(),
                feature_id: feature_id.into(),
                designation: designation.into(),
                thread: "M2 × 0.4".into(),
                length,
                quantity: 1,
                notes: Some(notes.into()),
                tolerance: None,
            }
        };
        result.generated_hardware = mounts
            .iter()
            .flat_map(|mount| {
                let (notes, nut) = if tapped {
                    (
                        "M2 × 0.4 blind tap in the bottom shell, Ø1.6 mm pilot, 2.5 mm deep",
                        None,
                    )
                } else {
                    (
                        "Through-bolt; length derived from closure stack",
                        Some(spec(
                            "nut",
                            "bottom",
                            &mount.id,
                            "Captive M2 hex nut",
                            1.6,
                            "4 mm across flats; 5 mm pocket circumscribed diameter, 1.8 mm pocket depth",
                        )),
                    )
                };
                std::iter::once(spec(
                    "screw", "retainer", &mount.id, "Socket screw", screw_length, notes,
                )).chain(nut)
            })
            .collect();
        if matches!(
            part_method(self.config, "bottom"),
            PlateMethod::CutSheet | PlateMethod::PcbFr4
        ) {
            result.generation_blocked = true;
            result.diagnostics.push(case_finding(
                "mechanical:gasket-case-process",
                Severity::Error,
                "The gasket shell and captive-nut pockets require printing or milling; assign a compatible bottom process before manufacturing export.",
                vec!["bottom".into()],
            ));
        }
    }

    fn build_case(
        &self,
        (rings, original): (&[Contour], &[Contour]),
        chosen: &[(String, Candidate)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        let config = self.config;
        let revision = self.document.revision;
        let tapped = *part_method(config, "bottom") == PlateMethod::Cnc;
        let bottom_z = result
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "bottom")
            .ok_or("Bottom case is missing")?
            .body
            .z
            .unwrap_or(0.);
        let floor_z = bottom_z + config.bottom_thickness;
        let retainer_z = config.plate_to_pcb + config.plate_thickness + self.compressed;
        let cnc_radius = dfm::cavity_corner_radius(config, "bottom", retainer_z - floor_z);
        let tab_tool_radius = dfm::base_cavity_radius(config, "bottom");
        let clearance = dfm::cavity_clearance(config.clearance, cnc_radius);
        if !tapped && config.bottom_thickness <= 1.8 {
            return Err("Bottom thickness must exceed the 1.8 mm captive-nut pocket depth.".into());
        }
        let tabs = chosen
            .iter()
            .map(|(_, c)| rectangle(c, self.length + 1., 0.6, self.tab_depth))
            .collect::<Vec<_>>();
        apply_plate_tabs(result, original, &tabs)?;
        let base = expanded_outline(rings, clearance + config.wall_thickness, revision)?;
        let lobes = chosen
            .iter()
            .map(|(_, c)| rectangle(c, self.lobe_length, config.wall_thickness, self.lobe_depth))
            .collect::<Vec<_>>();
        let outer = union(&base, &lobes);
        if outer.iter().filter(|c| !c.hole).count() != rings.len() {
            return Err(
                "Gasket supports join disconnected case halves; move the supports away from the split."
                    .into(),
            );
        }
        let lower_cavity = expanded_outline(rings, config.clearance, revision)?;
        let upper_cavity = expanded_outline(
            &outer_rings(&result.plate_contours),
            config.clearance,
            revision,
        )?;
        let mut retainer_contours = outer.clone();
        retainer_contours.extend(lower_cavity.iter().map(|c| Contour {
            hole: true,
            points: c.points.clone(),
        }));
        let bottom = result
            .case
            .bodies
            .iter_mut()
            .find(|b| b.body.id == "bottom")
            .ok_or("Bottom case is missing")?;
        bottom.contours = outer;
        bottom.body.cavity_corner_radius = cnc_radius;
        bottom.body.gasket = None;
        let mut openings = bottom.body.openings.take().unwrap_or_default();
        let retainer_openings = openings.clone();
        let mut features = bottom.body.features.take().unwrap_or_default();
        let mut bottom_mounts = bottom.body.mounts.take().unwrap_or_default();
        let mut mating_mounts = bottom_mounts.clone();
        if tapped {
            // A tray cavity reaches the exact CAD fillet path. Stock added back
            // inside each lobe forms the stepped gasket ledge and blind-tap land.
            bottom.body.kind = CaseKind::Tray;
            bottom.body.thickness = config.bottom_thickness;
            bottom.body.wall_height = Some(retainer_z - floor_z);
        } else {
            bottom.body.kind = CaseKind::Plate;
            bottom.body.thickness = retainer_z - bottom_z;
            bottom.body.wall_height = None;
            openings.extend(lower_cavity.iter().map(|c| CaseOpening {
                points: c.points.clone(),
                z: floor_z,
                height: retainer_z - floor_z + 0.01,
            }));
            openings.extend(upper_cavity.iter().map(|c| CaseOpening {
                points: c.points.clone(),
                z: config.plate_to_pcb - self.compressed,
                height: retainer_z - (config.plate_to_pcb - self.compressed) + 0.01,
            }));
        }
        for (id, c) in chosen {
            let at = add(c.at, scale(c.normal, self.bolt_distance));
            let mount = Mount {
                id: format!("closure:{id}"),
                at,
                kind: MountKind::Hole,
                hole_diameter: 2.2,
                boss_diameter: None,
                height: None,
            };
            if tapped {
                // This shallow tab pocket keeps the base tool. The deeper
                // shell cavity may need a larger radius on its own profile.
                let radius = tab_tool_radius.ok_or("CNC closure requires a pocket tool radius.")?;
                features.push(CaseFeature::SupportPrism {
                    id: format!("land:{}", mount.id),
                    // Inset the land from the quantized exterior and keep
                    // its front clear of the cavity fillet's tangent points.
                    points: rectangle(
                        c,
                        self.lobe_length - 0.004,
                        -(config.clearance + 0.02),
                        self.lobe_depth - 0.002,
                    ),
                    z: floor_z,
                    height: retainer_z - floor_z,
                });
                let tab_floor = config.plate_to_pcb - self.compressed;
                let depth = retainer_z - tab_floor + 0.01;
                let length = self.length + 1.0 + 2.0 * config.clearance;
                let tab_edge = self.tab_depth + config.clearance;
                // The two bars and two circular cuts leave exact tool-radius
                // corners on the closed end of the relief. Allow travel for
                // the square tab up to tab_edge along its full width.
                for (length, outside) in [
                    (length, tab_edge),
                    (length - 2.0 * radius, tab_edge + radius),
                ] {
                    openings.push(CaseOpening {
                        points: rectangle(c, length, 0.6 + config.clearance, outside),
                        z: tab_floor,
                        height: depth,
                    });
                }
                for direction in [-1.0, 1.0] {
                    let corner = add(
                        add(c.at, scale(c.normal, tab_edge)),
                        scale(c.tangent, direction * (length / 2.0 - radius)),
                    );
                    features.push(CaseFeature::RoundSeat {
                        id: format!("tab-relief:{id}:{direction}"),
                        at: corner,
                        z: tab_floor,
                        height: depth,
                        diameter: 2.0 * radius,
                    });
                }
                features.push(CaseFeature::RoundSeat {
                    id: format!("tap:{}", mount.id),
                    at,
                    z: retainer_z - TAP_DEPTH,
                    height: TAP_DEPTH,
                    diameter: TAP_DRILL,
                });
            } else {
                openings.push(CaseOpening {
                    points: crate::geometry2d::regular_polygon(at, 2.5, 2.5, 6, true),
                    z: bottom_z - 0.01,
                    height: 1.81,
                });
                bottom_mounts.push(mount.clone());
            }
            mating_mounts.push(mount);
        }
        bottom.body.openings = Some(openings);
        bottom.body.features = (!features.is_empty()).then_some(features);
        bottom.body.mounts = Some(bottom_mounts);
        let mut retainer = plate_case_ir(
            revision,
            "retainer",
            "retainer",
            &config.board_id,
            Some(retainer_z),
            RETAINER_THICKNESS,
            retainer_contours,
        );
        retainer.body.cavity_corner_radius =
            dfm::cavity_corner_radius(config, "retainer", RETAINER_THICKNESS);
        retainer.body.mounts = Some(mating_mounts.clone());
        retainer.body.openings = (!retainer_openings.is_empty()).then_some(retainer_openings);
        result.case.bodies.push(retainer);
        result.stack.push(MechanicalStackLayer {
            id: "retainer".into(),
            z: retainer_z,
            thickness: RETAINER_THICKNESS,
        });
        // Retain retainer-before-pads assembly order for the native CAD fixture.
        self.append_hardware(retainer_z, bottom_z, &mating_mounts, tapped, result);
        Ok(())
    }
}

pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &super::keepouts::KeepoutMap,
    accepted_contours: &[Contour],
) -> Result<(), String> {
    if let Some(settings) = &config.internal_gasket {
        return internal::generate(
            document,
            config,
            settings,
            result,
            component_volumes,
            keepouts,
            accepted_contours,
        );
    }
    let defaults = fallback_gasket_layout();
    let settings = config.gasket_layout.as_ref().unwrap_or(&defaults);
    if [settings.length, settings.width, settings.thickness]
        .iter()
        .any(|v| !v.is_finite() || *v <= 0.)
        || !settings.compression.is_finite()
        || !(0.0..0.5).contains(&settings.compression)
    {
        return Err(
            "Gasket dimensions must be positive; nominal compression must be between 0% and 50%."
                .into(),
        );
    }
    let compressed = settings.thickness * (1. - settings.compression);
    let travel = config.gasket_travel.unwrap_or(0.3);
    if !travel.is_finite() || travel <= 0. || travel >= compressed || travel >= config.plate_to_pcb
    {
        return Err(
            "Gasket travel must fit within the compressed strip and switch clearance.".into(),
        );
    }
    let tab_depth = settings.width + 1.;
    let bolt_distance = tab_depth + config.clearance + config.wall_thickness + 2.5;
    let lobe_margin = dfm::bottom_rules(config).map_or(2.0, |rules| {
        // Both tool path and exterior are quantized. Leave stock beyond the
        // exact minimum web so a rounded coordinate cannot undercut it.
        const OFFSET_GRID_ALLOWANCE: f64 = 0.002;
        (1.0 + 2.0 * (config.clearance + rules.min_web.0 + OFFSET_GRID_ALLOWANCE)).max(2.0)
    });
    let mut outer = OuterGasket {
        document,
        config,
        settings,
        compressed,
        tab_depth,
        bolt_distance,
        lobe_depth: bolt_distance + 2.5 + config.wall_thickness,
        lobe_length: (settings.length + lobe_margin).max(5. + 2. * config.wall_thickness),
        support_count: SUPPORT_COUNT,
        length: settings.length,
    };
    let original = result.plate_contours.clone();
    let mut indexed = outer_rings(&original)
        .into_iter()
        .enumerate()
        .collect::<Vec<_>>();
    indexed.sort_unstable_by(|(a_index, a), (b_index, b)| {
        a.points[0]
            .x
            .total_cmp(&b.points[0].x)
            .then(a.points[0].y.total_cmp(&b.points[0].y))
            .then_with(|| a_index.cmp(b_index))
    });
    if indexed.is_empty() {
        return Err("Gasket construction needs a nondegenerate outer contour.".into());
    }
    let rings = indexed
        .into_iter()
        .map(|(_, ring)| ring)
        .collect::<Vec<_>>();
    let mut projected = pair_supports(document, config, accepted_contours)?;
    for support in &mut projected {
        let candidate = Candidate {
            at: support.at,
            tangent: support.tangent,
            normal: support.normal,
            anchor: support.anchor,
        };
        let pad = rectangle(&candidate, support.length, -0.5, support.width + 0.5);
        if support.fit_error.is_none() {
            support.fit_error = inputs::pair_support_conflict(document, support, &pad);
        }
    }
    let automatic =
        settings.auto_size != Some(false) && settings.supports.is_empty() && projected.is_empty();
    let mut lengths = vec![settings.length];
    if automatic {
        lengths.extend(
            [20., 14., 10., 8.]
                .into_iter()
                .filter(|length| *length < settings.length),
        );
    }
    let counts: &[usize] = if automatic {
        &[SUPPORT_COUNT, 4, 2]
    } else {
        &[SUPPORT_COUNT]
    };
    let original_supports = result.gasket_supports.len();
    let original_tracks = result.gasket_tracks.len();
    let original_diagnostics = result.diagnostics.len();
    let was_blocked = result.generation_blocked;
    let mut failure = "No clear gasket supports fit this outline.".to_string();
    for &count in counts {
        for &length in &lengths {
            outer.length = length;
            outer.support_count = count;
            outer.lobe_length = (length + lobe_margin).max(5. + 2. * config.wall_thickness);
            let resolved = outer
                .collect_regions(keepouts, &rings, &original)
                .and_then(|regions| {
                    let mut chosen = outer.select_supports(&regions, projected.clone(), result)?;
                    outer.apply_mirrors(&regions, &mut chosen, result)?;
                    Ok(chosen)
                });
            match resolved {
                Ok(chosen) => {
                    if result.generation_blocked {
                        return Ok(());
                    }
                    if count < SUPPORT_COUNT {
                        result.diagnostics.push(case_finding(
                            "mechanical:gasket-support-count",
                            Severity::Warning,
                            format!("Only {count} of {SUPPORT_COUNT} automatic gasket supports fit each perimeter. Review support spacing before manufacturing."),
                            vec!["plate".into()],
                        ));
                    }
                    return outer.build_case((&rings, &original), &chosen, result);
                }
                Err(message) => {
                    failure = message;
                    result.gasket_supports.truncate(original_supports);
                    result.gasket_tracks.truncate(original_tracks);
                    result.diagnostics.truncate(original_diagnostics);
                    result.generation_blocked = was_blocked;
                }
            }
        }
    }
    Err(failure)
}

fn pair_supports(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    accepted_contours: &[Contour],
) -> Result<Vec<MechanicalGasketSupport>, String> {
    let Some(instance) = document.physical_instance_id.as_ref().and_then(|id| {
        document
            .hardware
            .as_ref()?
            .instances
            .iter()
            .find(|instance| &instance.id == id)
    }) else {
        return Ok(Vec::new());
    };
    if !document.hardware.as_ref().is_some_and(|hardware| {
        hardware.pairs.iter().any(|pair| {
            pair.members.contains(&instance.id)
                && pair
                    .features
                    .iter()
                    .any(|feature| feature.kind == MechanicalFeatureKind::GasketSupport)
        })
    }) {
        return Ok(Vec::new());
    }

    // Assembly receives parts and contours in the active half's frame. Pair
    // projection consumes canonical frames so it can independently orient the author.
    let mut canonical = document.clone();
    let mut contours = accepted_contours.to_vec();
    if instance.flipped {
        inputs::mirror_document_parts(&mut canonical, document, &instance.board_id);
        contours = inputs::mirror_contours(contours);
    }
    inputs::resolved_pair_gasket_supports(
        &canonical,
        &[BoardContours {
            board_id: instance.board_id.clone(),
            contours,
        }],
        &MechanicalTarget::Instance {
            instance_id: instance.id.clone(),
        },
        configuration,
    )
}

fn record_support_fit_errors(result: &mut MechanicalAssembly) {
    for support in &result.gasket_supports {
        if let Some(message) = &support.fit_error {
            result.diagnostics.push(case_finding(
                format!("gasket-fit:{}", support.id),
                Severity::Error,
                message.clone(),
                vec![format!("gasket:{}:lower", support.id)],
            ));
            result.generation_blocked = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_retains_enclosed_voids_and_degenerate_rings_create_no_tracks() {
        let rect = |x0, y0, x1, y1| {
            crate::geometry2d::rect_corners(Vec2 { x: x0, y: y0 }, Vec2 { x: x1, y: y1 }).to_vec()
        };
        let base = Contour {
            points: rect(0., 0., 2., 10.),
            hole: false,
        };
        let out = union(
            &[base],
            &[
                rect(8., 0., 10., 10.),
                rect(1., 0., 9., 2.),
                rect(1., 8., 9., 10.),
            ],
        );
        assert_eq!(out.len(), 2);
        assert!(out.iter().any(|ring| ring.hole
            && boardstudio_contracts::polygon_contains(&ring.points, Vec2 { x: 5., y: 5. })));
        for points in [
            vec![],
            vec![Vec2::default()],
            vec![Vec2::default(), Vec2 { x: 1., y: 0. }],
        ] {
            assert!(
                outer_rings(&[Contour {
                    points,
                    hole: false
                }])
                .is_empty()
            );
        }
    }
}
