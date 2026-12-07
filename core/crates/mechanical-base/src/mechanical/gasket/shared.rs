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

pub fn on_track(region: &Region, anchor: f64) -> Option<Candidate> {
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
        length: 12.,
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
    kind: MechanicalFeatureKind,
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
                && pair.features.iter().any(|feature| feature.kind == kind)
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

pub fn pair_supports(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    accepted_contours: &[Contour],
    resolve_supports: inputs::ResolveGasketSupports<'_>,
) -> Result<Vec<MechanicalGasketSupport>, String> {
    let Some((instance_id, canonical, contours)) = canonical_pair_context(
        document,
        accepted_contours,
        MechanicalFeatureKind::GasketSupport,
    ) else {
        return Ok(Vec::new());
    };
    let board_id = canonical
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.instances.iter().find(|i| i.id == instance_id))
        .map(|instance| instance.board_id.clone())
        .unwrap_or_else(|| configuration.board_id.clone());
    inputs::resolved_pair_gasket_supports_with(
        &canonical,
        &[BoardContours { board_id, contours }],
        &MechanicalTarget::Instance { instance_id },
        configuration,
        resolve_supports,
    )
}

pub fn pair_magnetic_rails(
    document: &ProjectDoc,
    configuration: &MechanicalConfiguration,
    accepted_contours: &[Contour],
    resolve_rails: inputs::ResolveMagneticRails<'_>,
) -> Result<Vec<ResolvedMagneticRail>, String> {
    let Some((instance_id, canonical, contours)) = canonical_pair_context(
        document,
        accepted_contours,
        MechanicalFeatureKind::MagneticRail,
    ) else {
        return Ok(Vec::new());
    };
    let board_id = canonical
        .hardware
        .as_ref()
        .and_then(|hardware| hardware.instances.iter().find(|i| i.id == instance_id))
        .map(|instance| instance.board_id.clone())
        .unwrap_or_else(|| configuration.board_id.clone());
    inputs::resolved_pair_magnetic_rails_with(
        &canonical,
        &[BoardContours { board_id, contours }],
        &MechanicalTarget::Instance { instance_id },
        configuration,
        resolve_rails,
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
