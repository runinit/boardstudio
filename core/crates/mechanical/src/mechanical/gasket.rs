//! Discrete plate supports and their matching case/retainer geometry.
use super::*;
use crate::geometry2d::{add, distance, overlaps, paths, polygon_path, scale, sub};
mod internal;
const SUPPORT_COUNT: usize = 6;
const RETAINER_THICKNESS: f64 = 3.0;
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
    let mut shapes = paths(
        &contours
            .iter()
            .filter(|c| !c.hole)
            .cloned()
            .collect::<Vec<_>>(),
    );
    for extra in extras {
        let p = polygon_path(extra);
        shapes = crate::geometry::overlay(&shapes, &p, crate::geometry::BooleanOverlayRule::Union)
            .into_iter()
            .flatten()
            .collect();
    }
    shapes
        .into_iter()
        .map(|p| Contour {
            hole: false,
            points: p.into_iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect(),
        })
        .chain(contours.iter().filter(|c| c.hole).cloned())
        .collect()
}
fn simple_ring(contour: &Contour) -> Contour {
    let mut points = contour.points.clone();
    if points.first() == points.last() {
        points.pop();
    }
    loop {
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
        if points.len() == before || points.len() < 3 {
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
    let track = region
        .tracks
        .iter()
        .find(|track| anchor >= track.start_anchor && anchor <= track.end_anchor)?;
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
pub(super) fn track_fraction(track: &MechanicalGasketTrack, reflected: Vec2) -> f64 {
    let delta = sub(track.end, track.start);
    ((reflected.x - track.start.x) * delta.x + (reflected.y - track.start.y) * delta.y)
        / (delta.x * delta.x + delta.y * delta.y)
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
        .collect()
}

pub(super) fn anchor_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs();
    d.min(1. - d)
}

pub(super) fn compass_side(c: &Candidate) -> usize {
    if c.normal.x.abs() > c.normal.y.abs() {
        if c.normal.x > 0. { 0 } else { 1 }
    } else if c.normal.y > 0. {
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
    if supports[source_index].unlinked || supports[target_index].unlinked {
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
}

impl OuterGasket<'_> {
    fn collect_region_candidates(
        &self,
        (index, ring): (usize, &Contour),
        original: &[Contour],
        obstacle_rings: &[Contour],
        obstacles: &[Vec<Vec2>],
    ) -> Result<Region, String> {
        let id = region_id(self.document, &self.config.board_id, ring, index);
        let key = outline_key(ring);
        let (lengths, perimeter) = ring_edges(ring);
        let mut travelled = 0.;
        let mut candidates = Vec::new();
        let mut tracks = Vec::new();
        for (edge, &length) in lengths.iter().enumerate() {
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
                    && !obstacles
                        .iter()
                        .any(|opening| overlaps(&footprint, opening));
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
        result: &MechanicalAssembly,
        rings: &[Contour],
        original: &[Contour],
    ) -> Result<Vec<Region>, String> {
        let obstacle_rings = expanded_outline(
            rings,
            self.config.clearance + self.config.wall_thickness,
            self.document.revision,
        )?;
        let mut obstacles = self
            .config
            .openings
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|opening| opening.points())
            .collect::<Vec<_>>();
        for body in &result.case.bodies {
            for opening in body.body.openings.iter().flatten() {
                obstacles.push(opening.points.clone());
            }
        }
        for mount in self
            .config
            .mounts
            .iter()
            .chain(self.config.closure_mounts.iter().flatten())
        {
            let r = mount.boss_diameter.unwrap_or(mount.hole_diameter) / 2.
                + self.config.clearance
                + self.config.wall_thickness;
            obstacles.push(crate::geometry2d::regular_polygon(mount.at, r, r, 16, true));
        }
        rings
            .iter()
            .enumerate()
            .map(|entry| {
                self.collect_region_candidates(entry, original, &obstacle_rings, &obstacles)
            })
            .collect()
    }

    fn select_supports(
        &self,
        regions: &[Region],
        result: &mut MechanicalAssembly,
    ) -> Result<Vec<(String, Candidate)>, String> {
        let mut chosen: Vec<(String, Candidate)> = Vec::new();
        for region in regions {
            let mut supports = Vec::new();
            for slot in 0..SUPPORT_COUNT {
                let id = format!("{}:{slot}", region.id);
                let saved = self.settings.supports.iter().find(|a| a.id == id);
                if let Some(saved) = saved
                    && (saved.outline_key != region.key || saved.region_id != region.id)
                {
                    return Err(format!(
                        "Gasket {id} was moved manually and its outline changed. Reset its positions or restore the outline."
                    ));
                }
                let ideal = saved.map_or((slot as f64 + 0.5) / SUPPORT_COUNT as f64, |a| a.anchor);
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
                        format!("Cannot fit six separated gasket supports on {}.", region.id)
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
                    length: self.settings.length,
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
        Ok(chosen)
    }

    fn apply_mirrors(
        &self,
        accepted_contours: &[Contour],
        regions: &[Region],
        chosen: &mut [(String, Candidate)],
        result: &mut MechanicalAssembly,
    ) -> Result<(), String> {
        // Linked layouts explicitly own the reflection relationship; geometry alone never creates one.
        for layout in &self.document.layouts {
            let Some(link) = &layout.mirror_link else {
                continue;
            };
            for slot in 0..SUPPORT_COUNT {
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
        // Pair-linked supports are pinned to the placement their author resolved, reflected
        // into this half, instead of being re-resolved from the author's perimeter fraction
        // on this contour. The read path already associated the reflected placement with this
        // half's outline and recorded any incompatibility, so the intended geometry is kept
        // exactly as placed rather than snapped to a track or moved.
        if let Some(instance_id) = self.document.physical_instance_id.clone() {
            let target = MechanicalTarget::Instance { instance_id };
            // The accepted (unexpanded) contours are the geometry the author's saved anchors
            // were captured against, so the pair resolution uses them rather than this half's
            // expanded perimeter.
            let accepted = [BoardContours {
                board_id: self.config.board_id.clone(),
                contours: accepted_contours.to_vec(),
            }];
            for support in crate::mechanical::inputs::resolved_pair_gasket_supports(
                self.document,
                &accepted,
                &target,
                self.config,
            )? {
                let candidate = Candidate {
                    at: support.at,
                    tangent: support.tangent,
                    normal: support.normal,
                    anchor: support.anchor,
                };
                if let Some(entry) = chosen.iter_mut().find(|(id, _)| *id == support.id) {
                    entry.1 = candidate.clone();
                }
                if let Some(entry) = result
                    .gasket_supports
                    .iter_mut()
                    .find(|entry| entry.id == support.id)
                {
                    apply_mirrored_placement(entry, &candidate);
                    entry.pair_id = support.pair_id;
                    entry.placement = support.placement;
                    entry.fit_error = support.fit_error;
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
        result: &mut MechanicalAssembly,
    ) {
        for support in result.gasket_supports.clone() {
            let c = Candidate {
                at: support.at,
                tangent: support.tangent,
                normal: support.normal,
                anchor: support.anchor,
            };
            let pad = rectangle(&c, self.settings.length, -0.5, self.settings.width + 0.5);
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
        let screw_length = ((retainer_z + RETAINER_THICKNESS - bottom_z) / 2.).ceil() * 2.;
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
                [
                    spec(
                        "screw",
                        "retainer",
                        &mount.id,
                        "Socket screw",
                        screw_length,
                        "Through-bolt; length derived from closure stack",
                    ),
                    spec(
                        "nut",
                        "bottom",
                        &mount.id,
                        "Captive M2 hex nut",
                        1.6,
                        "4 mm across flats; 5 mm pocket circumscribed diameter, 1.8 mm pocket depth",
                    ),
                ]
            })
            .collect();
        if matches!(
            part_method(self.config, "bottom"),
            PlateMethod::CutSheet | PlateMethod::PcbFr4
        ) {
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
        let tabs = chosen
            .iter()
            .map(|(_, c)| rectangle(c, self.settings.length + 1., 0.6, self.tab_depth))
            .collect::<Vec<_>>();
        apply_plate_tabs(result, original, &tabs)?;
        let base = expanded_outline(rings, config.clearance + config.wall_thickness, revision)?;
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
        let retainer_z = config.plate_to_pcb + config.plate_thickness + self.compressed;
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
        let bottom_z = bottom.body.z.unwrap_or(0.);
        let floor_z = bottom_z + config.bottom_thickness;
        bottom.contours = outer;
        bottom.body.kind = CaseKind::Plate;
        bottom.body.thickness = retainer_z - bottom_z;
        bottom.body.wall_height = None;
        bottom.body.gasket = None;
        let mut openings = bottom.body.openings.take().unwrap_or_default();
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
        let mut mounts = bottom.body.mounts.take().unwrap_or_default();
        for (id, c) in chosen {
            let at = add(c.at, scale(c.normal, self.bolt_distance));
            mounts.push(Mount {
                id: format!("closure:{id}"),
                at,
                kind: MountKind::Hole,
                hole_diameter: 2.2,
                boss_diameter: None,
                height: None,
            });
            openings.push(CaseOpening {
                points: crate::geometry2d::regular_polygon(at, 2.5, 2.5, 6, true),
                z: bottom_z - 0.01,
                height: 1.81,
            });
        }
        bottom.body.openings = Some(openings);
        bottom.body.mounts = Some(mounts.clone());
        let mut retainer = plate_case_ir(
            revision,
            "retainer",
            "retainer",
            &config.board_id,
            Some(retainer_z),
            RETAINER_THICKNESS,
            retainer_contours,
        );
        retainer.body.mounts = Some(mounts.clone());
        result.case.bodies.push(retainer);
        result.stack.push(MechanicalStackLayer {
            id: "retainer".into(),
            z: retainer_z,
            thickness: RETAINER_THICKNESS,
        });
        self.append_hardware(retainer_z, bottom_z, &mounts, result);
        Ok(())
    }
}

pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    accepted_contours: &[Contour],
) -> Result<(), String> {
    if let Some(settings) = &config.internal_gasket {
        return internal::generate(document, config, settings, result, component_volumes);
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
    if travel <= 0. || travel >= compressed || travel >= config.plate_to_pcb {
        return Err(
            "Gasket travel must fit within the compressed strip and switch clearance.".into(),
        );
    }
    let tab_depth = settings.width + 1.;
    let bolt_distance = tab_depth + config.clearance + config.wall_thickness + 2.5;
    let outer = OuterGasket {
        document,
        config,
        settings,
        compressed,
        tab_depth,
        bolt_distance,
        lobe_depth: bolt_distance + 2.5 + config.wall_thickness,
        lobe_length: (settings.length + 2.).max(5. + 2. * config.wall_thickness),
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
    let rings = indexed
        .into_iter()
        .map(|(_, ring)| ring)
        .collect::<Vec<_>>();
    let regions = outer.collect_regions(result, &rings, &original)?;
    let mut chosen = outer.select_supports(&regions, result)?;
    outer.apply_mirrors(accepted_contours, &regions, &mut chosen, result)?;
    outer.build_case((&rings, &original), &chosen, result)
}
