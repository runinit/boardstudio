//! Shared gasket types, tab geometry, and placement helpers.

pub use crate::geometry2d::paths;
use crate::geometry2d::{FloatPath, add, distance, inside_outline, overlaps, scale, sub};
use crate::mechanical::inputs;
use crate::mechanical::profiles::plate_case_ir;
use crate::model::*;
use boardstudio_model::mechanical::change::MechanicalTarget;

pub const INTERNAL_GASKET_TRAVEL: f64 = 0.2;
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
pub fn union(contours: &[Contour], extras: &[Vec<Vec2>]) -> Vec<Contour> {
    if extras.is_empty() {
        return contours.to_vec();
    }
    // Every extra is a simple ring, so counter-clockwise orientation keeps
    // each clip shape's winding in `{0, 1}`: one `NonZero` union folds all
    // remaining extras at once instead of a sequential overlay chain. NEVER
    // batch overlapping polygons here under `FillRule::EvenOdd`. Subject
    // rings keep their hole-matched orientation (CCW outers, CW holes) so
    // holes still subtract under `NonZero`.
    let subject: Vec<FloatPath> = contours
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
    let clips: Vec<Vec<FloatPath>> = extras
        .iter()
        .map(|extra| {
            vec![crate::geometry::ensure_ccw(
                &extra
                    .iter()
                    .map(|point| [point.x, point.y])
                    .collect::<Vec<_>>(),
            )]
        })
        .collect();
    let shapes = crate::geometry::overlay_non_zero(
        &subject,
        &clips,
        crate::geometry::BooleanOverlayRule::Union,
    );
    crate::geometry2d::shapes_ref_to_contours(&shapes)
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

/// One canonical tab site on a PCB edge.
pub struct TabSite {
    pub at: Vec2,
    pub outward: Vec2,
    pub tangent: Vec2,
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
    let mut sites = Vec::new();
    let mut solids: Vec<Vec<Vec2>> = Vec::new();
    for (region, ring) in rings.iter().enumerate() {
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
        for edge in edges {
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
                    };
                    let solid = tab_solid(&site);
                    if fits(&solid) && !solids.iter().any(|other| overlaps(&solid, other)) {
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
                };
                solids.push(tab_solid(&site));
                sites.push((region, site));
            }
        }
    }
    sites
}

pub fn fallback_gasket_layout() -> MechanicalGasketLayout {
    MechanicalGasketLayout {
        auto_size: None,
        adhesive_thickness: None,
        minimum_foam_thickness: None,
        preset_id: None,
        material: None,
        length: crate::mechanical::rules::MIN_GASKET_SUPPORT_LENGTH_MM,
        width: 3.,
        thickness: 2.,
        compression: 0.15,
        supports: vec![],
    }
}

pub fn ring_edges(ring: &Contour) -> (Vec<f64>, f64) {
    let lengths: Vec<f64> = ring
        .points
        .iter()
        .enumerate()
        .map(|(i, a)| distance(*a, ring.points[(i + 1) % ring.points.len()]))
        .collect();
    let perimeter = lengths.iter().sum::<f64>();
    (lengths, perimeter)
}

pub fn case_finding(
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

pub fn outer_rings(contours: &[Contour]) -> Vec<Contour> {
    contours
        .iter()
        .filter(|c| !c.hole)
        .map(simple_ring)
        .filter(|c| c.points.len() >= 3)
        .collect()
}

pub fn anchor_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs();
    d.min(1. - d)
}

pub fn compass_side(normal: Vec2) -> usize {
    if normal.x.abs() > normal.y.abs() {
        if normal.x > 0. { 0 } else { 1 }
    } else if normal.y > 0. {
        2
    } else {
        3
    }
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

pub fn subtract_plate_cuts(
    result: &mut MechanicalAssembly,
    cuts: &[Vec<Vec2>],
    slot_semantics: &[String],
) -> Result<(), String> {
    if !cuts.is_empty() {
        // Every cut is a simple ring: counter-clockwise orientation keeps each
        // clip shape's winding at `{1}`, so one `NonZero` difference removes
        // the union of all cuts (duplicates and overlaps subtract exactly
        // once). NEVER batch overlapping cuts here under `FillRule::EvenOdd`.
        let subject: Vec<FloatPath> = result
            .plate_contours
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
        result.plate_contours = crate::geometry2d::shapes_ref_to_contours(&shapes);
    }
    let plate = result
        .case
        .bodies
        .iter_mut()
        .find(|b| b.body.id == "plate")
        .ok_or("Plate is missing")?;
    plate.contours = result.plate_contours.clone();
    for id in slot_semantics {
        plate
            .body
            .feature_semantics
            .insert(id.clone(), FeatureSemantic::ReliefSlot);
    }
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
    result: &mut MechanicalAssembly,
    id: String,
    z: f64,
    thickness: f64,
    contours: Vec<Contour>,
) {
    let mut body = plate_case_ir(
        revision,
        &id,
        id.replace(':', " "),
        &config.board_id,
        Some(z),
        thickness,
        contours,
    );
    body.body.role = Some(BodyRole::GasketElement);
    result.case.bodies.push(body);
    result.stack.push(MechanicalStackLayer { id, z, thickness });
}

pub fn push_gasket_pad_bodies(
    config: &MechanicalConfiguration,
    revision: u64,
    result: &mut MechanicalAssembly,
    support_id: &str,
    pad: Vec<Vec2>,
    sides: [(&str, f64); 2],
    compressed: f64,
) {
    for (side, z) in sides {
        push_gasket_element_body(
            config,
            revision,
            result,
            format!("gasket:{support_id}:{side}"),
            z,
            compressed,
            vec![Contour {
                hole: false,
                points: pad.clone(),
            }],
        );
        if let Some(body) = result.case.bodies.last_mut() {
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

#[derive(Clone, Copy)]
pub struct GasketSpec<'a> {
    pub style: GasketStyle,
    pub carrier: GasketCarrier,
    pub plate_mode: PlateMode,
    pub compression: Option<&'a GasketCompressionSpec>,
    pub closure: Option<&'a CaseClosureSpec>,
    pub two_piece: Option<&'a TwoPieceSpec>,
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
    resolve_author: inputs::ResolveAuthorAssembly<'_>,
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
    inputs::resolved_pair_gasket_features_with(
        &canonical,
        &[BoardContours { board_id, contours }],
        &MechanicalTarget::Instance { instance_id },
        configuration,
        resolve_author,
    )
}

pub fn record_support_fit_errors(result: &mut MechanicalAssembly) {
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

/// One valid discrete magnet closure perimeter candidate in board XY coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MagnetClosureSite {
    pub region_id: String,
    pub center: Vec2,
    pub tangent: Vec2,
    pub normal: Vec2,
}

/// Extracts the case region id encoded by a generated discrete magnet mount id (`"magnet:<region>:<slot>"`).
pub fn magnet_mount_region_id(mount_id: &str) -> Option<&str> {
    mount_id
        .strip_prefix("magnet:")
        .and_then(|rest| rest.rsplit_once(':'))
        .map(|(region, _)| region)
        .filter(|region| !region.is_empty())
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

fn clip_half_plane(pts: Vec<(f64, f64)>, bound: f64, keep_ge: bool) -> Vec<(f64, f64)> {
    let inside = |y: f64| if keep_ge { y >= bound } else { y <= bound };
    let mut out = Vec::with_capacity(pts.len() + 2);
    for i in 0..pts.len() {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let a_in = inside(a.1);
        let b_in = inside(b.1);
        let interp = || {
            let denom = b.1 - a.1;
            let frac = if denom.abs() > 1e-12 {
                (bound - a.1) / denom
            } else {
                0.0
            };
            (a.0 + frac * (b.0 - a.0), bound)
        };
        match (a_in, b_in) {
            (true, true) => out.push(b),
            (true, false) => out.push(interp()),
            (false, true) => {
                out.push(interp());
                out.push(b);
            }
            (false, false) => {}
        }
    }
    out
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
