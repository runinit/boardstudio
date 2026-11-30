//! Discrete plate supports and their matching case/retainer geometry.
use super::*;
use crate::geometry2d::{add, distance, overlaps, paths, polygon_path, scale, sub};
mod internal;
pub(super) use internal::reconcile_installation;
pub(super) const INTERNAL_GASKET_TRAVEL: f64 = 0.2;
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
/// Compiled gasket pad footprint shared by the internal gasket compiler and
/// the live interference evaluator: the pad spans
/// `[pad_inner, pad_inner + width]` outward along `normal` from `at` (the
/// board-edge anchor), never centred on it.
pub(crate) fn gasket_pad_footprint(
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

/// Default `SimpleRounded` tab footprint for canonical placements (Wave C
/// `boardstudio/gasket_tab` defaults: 14 mm wide, 4.0 mm protrusion, 1.0 mm
/// root overlap into the PCB).
pub(super) const TAB_WIDTH_MM: f64 = 14.0;
pub(super) const TAB_PROTRUSION_MM: f64 = 4.0;
pub(super) const TAB_ROOT_OVERLAP_MM: f64 = 1.0;
pub(super) const TABS_PER_EDGE: usize = 2;

/// One canonical tab site on a PCB edge.
pub(super) struct TabSite {
    pub(super) at: Vec2,
    pub(super) outward: Vec2,
    pub(super) tangent: Vec2,
}

/// Tab solid polygon for a site (root overlap inside the board included).
pub(super) fn tab_solid(site: &TabSite) -> Vec<Vec2> {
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
pub(super) fn canonical_tab_sites(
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

pub(super) fn subtract_plate_cuts(
    result: &mut MechanicalAssembly,
    cuts: &[Vec<Vec2>],
    slot_semantics: &[String],
) -> Result<(), String> {
    let mut contours = result.plate_contours.clone();
    for cut in cuts {
        contours = crate::geometry2d::subtract_polygon(&contours, cut);
    }
    result.plate_contours = contours;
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

pub(super) fn push_gasket_element_body(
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

#[derive(Clone, Copy)]
pub(super) struct GasketSpec<'a> {
    pub(super) style: GasketStyle,
    pub(super) carrier: GasketCarrier,
    pub(super) plate_mode: PlateMode,
    pub(super) compression: Option<&'a GasketCompressionSpec>,
    pub(super) closure: Option<&'a CaseClosureSpec>,
    pub(super) two_piece: Option<&'a TwoPieceSpec>,
}

pub(super) fn generate(
    document: &ProjectDoc,
    config: &MechanicalConfiguration,
    spec: GasketSpec<'_>,
    result: &mut MechanicalAssembly,
    component_volumes: &[(String, CaseOpening)],
    keepouts: &super::keepouts::KeepoutMap,
    accepted_contours: &[Contour],
) -> Result<(), String> {
    let default_settings = super::default_internal_gasket();
    let settings = config.internal_gasket.as_ref().unwrap_or(&default_settings);
    internal::generate(
        document,
        config,
        settings,
        spec,
        result,
        component_volumes,
        keepouts,
        accepted_contours,
    )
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
    use crate::test_support::{
        configuration, definition, part_at, part_full, rectangle, switch_document,
    };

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

    fn rectangle_gasket_fixture() -> (ProjectDoc, Vec<Contour>) {
        let input: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/internal-gasket-v1/rectangle.json"
        ))
        .unwrap();
        let document: ProjectDoc = serde_json::from_value(input["document"].clone()).unwrap();
        let contours: Vec<Contour> = serde_json::from_value(input["contours"].clone()).unwrap();
        (document, contours)
    }

    #[test]
    fn all_five_gasket_styles_compile_and_prepare_cleanly() {
        let (base_doc, contours) = rectangle_gasket_fixture();
        for style in [
            GasketStyle::PoronStrip,
            GasketStyle::GasketSock,
            GasketStyle::Tadpole,
            GasketStyle::ORing,
            GasketStyle::LeafSpring,
        ] {
            let mut document = base_doc.clone();
            document.mechanical.as_mut().unwrap().architecture =
                Some(EnclosureArchitecture::Gasket {
                    style,
                    carrier: GasketCarrier::Plate,
                    plate_mode: PlateMode::Plated,
                    compression: None,
                    closure: None,
                    two_piece: None,
                });
            let assembly = crate::mechanical::resolve(&document, &contours);
            assert!(
                !assembly.generation_blocked,
                "style {style:?} blocked: {:?}",
                assembly.diagnostics
            );
            assert!(
                !assembly
                    .diagnostics
                    .iter()
                    .any(|d| d.id == "mechanical:gasket-style-fallback"),
                "style {style:?} emitted fallback warning"
            );
            crate::case::prepare(&assembly.case)
                .unwrap_or_else(|e| panic!("style {style:?} failed case::prepare: {e}"));

            let gasket_bodies: Vec<_> = assembly
                .case
                .bodies
                .iter()
                .filter(|b| b.body.role == Some(BodyRole::GasketElement))
                .collect();
            assert!(
                !gasket_bodies.is_empty(),
                "style {style:?} missing GasketElement bodies"
            );

            match style {
                GasketStyle::PoronStrip => {
                    assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":lower")));
                    assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":upper")));
                    assert!(
                        assembly
                            .generated_materials
                            .iter()
                            .any(|m| m.id.starts_with("foam:"))
                    );
                }
                GasketStyle::GasketSock => {
                    assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":sock")));
                    assert!(
                        gasket_bodies
                            .iter()
                            .any(|b| b.body.id.ends_with(":sock-upper"))
                    );
                    assert!(
                        gasket_bodies
                            .iter()
                            .any(|b| b.body.id.ends_with(":sock-cap"))
                    );
                    assert!(
                        assembly
                            .generated_materials
                            .iter()
                            .all(|m| m.material.as_deref() == Some("Silicone gasket sock"))
                    );
                }
                GasketStyle::Tadpole => {
                    assert!(
                        gasket_bodies
                            .iter()
                            .any(|b| b.body.id.ends_with(":tadpole"))
                    );
                    assert!(
                        gasket_bodies
                            .iter()
                            .any(|b| b.body.id.ends_with(":tadpole-stem"))
                    );
                    assert!(
                        gasket_bodies
                            .iter()
                            .any(|b| b.body.id.ends_with(":tadpole-upper"))
                    );
                    assert!(
                        assembly
                            .generated_materials
                            .iter()
                            .all(|m| m.material.as_deref() == Some("Silicone tadpole pin"))
                    );
                    assert!(
                        assembly.plate_contours.iter().any(|c| c.hole),
                        "Tadpole plate should have circular pin holes"
                    );
                }
                GasketStyle::ORing => {
                    assert_eq!(gasket_bodies.len(), 1);
                    assert_eq!(gasket_bodies[0].body.id, "gasket:o-ring");
                    assert!(
                        assembly
                            .generated_materials
                            .iter()
                            .any(|m| m.material.as_deref() == Some("Silicone O-ring"))
                    );
                    let bottom = assembly
                        .case
                        .bodies
                        .iter()
                        .find(|b| b.body.id == "bottom")
                        .unwrap();
                    assert!(
                        bottom
                            .body
                            .features
                            .iter()
                            .flatten()
                            .any(|f| matches!(f, CaseFeature::SupportPrism { id, .. } if id.starts_with("retainer:")))
                    );
                    // B4: Closure lands must remain outside every O-ring relief channel opening.
                    let gasket_openings: Vec<_> = bottom
                        .body
                        .openings
                        .iter()
                        .flatten()
                        .enumerate()
                        .filter(|(idx, _)| {
                            bottom.body.feature_semantics.get(&format!("opening:{idx}"))
                                == Some(&FeatureSemantic::GasketSeat)
                        })
                        .map(|(_, opening)| opening)
                        .collect();
                    for feature in bottom.body.features.iter().flatten() {
                        if let CaseFeature::RoundSeat { id, at, .. } = feature
                            && id.starts_with("closure:")
                        {
                            assert!(
                                gasket_openings.iter().all(|opening| {
                                    !boardstudio_contracts::polygon_contains(&opening.points, *at)
                                }),
                                "O-ring channel must not cut away closure land {id} at {at:?}"
                            );
                        }
                    }
                }
                GasketStyle::LeafSpring => {
                    assert!(gasket_bodies.iter().any(|b| b.body.id.ends_with(":lower")));
                    assert!(
                        assembly
                            .generated_materials
                            .iter()
                            .all(|m| m.material.as_deref() == Some("Leaf-spring gasket pad"))
                    );
                    let plate = assembly
                        .case
                        .bodies
                        .iter()
                        .find(|b| b.body.id == "plate")
                        .unwrap();
                    assert!(
                        plate
                            .body
                            .feature_semantics
                            .values()
                            .any(|s| *s == FeatureSemantic::ReliefSlot)
                    );
                }
            }
        }
    }

    #[test]
    fn poron_strip_honours_two_piece_bezel_top_height() {
        let (mut document, contours) = rectangle_gasket_fixture();
        document.mechanical.as_mut().unwrap().architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: None,
            two_piece: Some(TwoPieceSpec {
                bezel_top_height: 15.0,
                bezel_margin: 3.0,
                parting_seam_z: None,
                lip: None,
                blocker: None,
            }),
        });
        let assembly = crate::mechanical::resolve(&document, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let top = assembly
            .case
            .bodies
            .iter()
            .find(|b| b.body.id == "top-case")
            .unwrap();
        // `bezel_top_height` is measured from `pcb_top = 0.0` (M2).
        assert!(top.body.z.unwrap() + top.body.thickness >= 15.0 - 1e-9);
    }

    #[test]
    fn triangular_and_concave_l_shaped_outlines_generate_gaskets_without_four_side_error() {
        let (base_doc, _) = rectangle_gasket_fixture();
        let mut triangle_doc = base_doc.clone();
        triangle_doc.parts.clear();
        triangle_doc.layouts.clear();
        let triangle_contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0., y: 0. },
                Vec2 { x: 160., y: 0. },
                Vec2 { x: 80., y: 140. },
            ],
        }];
        let tri_assembly = crate::mechanical::resolve(&triangle_doc, &triangle_contours);
        assert!(
            !tri_assembly.generation_blocked,
            "triangle blocked: {:?}",
            tri_assembly.diagnostics
        );
        assert!(
            !tri_assembly
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("gasket-coverage:"))
        );
        crate::case::prepare(&tri_assembly.case).unwrap();

        let l_contours = vec![Contour {
            hole: false,
            points: vec![
                Vec2 { x: 0., y: 0. },
                Vec2 { x: 180., y: 0. },
                Vec2 { x: 180., y: 70. },
                Vec2 { x: 90., y: 70. },
                Vec2 { x: 90., y: 140. },
                Vec2 { x: 0., y: 140. },
            ],
        }];
        let l_assembly = crate::mechanical::resolve(&triangle_doc, &l_contours);
        assert!(
            !l_assembly.generation_blocked,
            "L-shape blocked: {:?}",
            l_assembly.diagnostics
        );
        assert!(
            !l_assembly
                .diagnostics
                .iter()
                .any(|d| d.id.starts_with("gasket-coverage:"))
        );
        crate::case::prepare(&l_assembly.case).unwrap();
    }

    fn cherish_compression() -> GasketCompressionSpec {
        GasketCompressionSpec {
            free_thickness_mm: 2.0,
            preload_ratio: 0.15,
            downward_travel_mm: 0.25,
            upward_travel_mm: 0.2,
            tolerance_mm: 0.05,
            max_compression_ratio: 0.5,
            lateral_clearance_mm: 0.5,
            hard_stop_clearance_mm: 0.4,
        }
    }

    fn cherish_magnets() -> CaseClosureSpec {
        CaseClosureSpec::Magnets {
            diameter_mm: 3.0,
            depth_mm: 2.1,
            step_height_mm: 3.0,
            radial_clearance_mm: 0.15,
            min_per_half: 4,
        }
    }

    fn gasket_tab_catalogue_definition() -> PartDefinition {
        crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|entry| {
                entry
                    .generator
                    .as_ref()
                    .is_some_and(|generator| generator.source == "boardstudio/gasket_tab")
            })
            .unwrap()
    }

    /// Cherish-75-style floating-PCB board: double-wing tabs on opposing long
    /// edges plus five internal flex slots.
    fn cherish_document(plate_mode: PlateMode) -> (ProjectDoc, Vec<Contour>) {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut tab = gasket_tab_catalogue_definition();
        tab.generator
            .as_mut()
            .unwrap()
            .parameters
            .insert("profile".into(), serde_json::json!("double-wing"));
        let tab_id = tab.id.clone();
        let mut doc = switch_document(
            vec![
                part_at("a", "switch", 30.0, 30.0),
                part_at("b", "switch", 60.0, 30.0),
                part_at("c", "switch", 90.0, 30.0),
                part_full("tab-bottom", &tab_id, "GT1", 60.0, 0.0, 180.0, Side::Front),
                part_full("tab-top", &tab_id, "GT2", 60.0, 60.0, 0.0, Side::Front),
            ],
            vec![switch, tab],
        );
        doc.flex_slots.insert(
            "board".into(),
            (0..5)
                .map(|slot| FlexSlotSpec {
                    id: format!("flex-{slot}"),
                    start: Vec2 {
                        x: 20. + slot as f64 * 20.,
                        y: 20.,
                    },
                    end: Vec2 {
                        x: 20. + slot as f64 * 20.,
                        y: 40.,
                    },
                    width_mm: 0.762,
                    end_radius_mm: 0.381,
                })
                .collect(),
        );
        doc.outline.push(OutlineFeature::Rect {
            anchor_part_id: None,
            id: "board-outline".into(),
            center: Vec2 { x: 60.0, y: 30.0 },
            size: Vec2 { x: 120.0, y: 60.0 },
            radius: 0.0,
            rotation: None,
            operation: Operation::Add,
        });
        doc.boards[0].outline_ids.push("board-outline".into());
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode,
            compression: Some(cherish_compression()),
            closure: Some(cherish_magnets()),
            two_piece: None,
        });
        doc.mechanical = Some(config);
        (doc, vec![rectangle(0.0, 0.0, 120.0, 60.0)])
    }

    fn case_body<'a>(assembly: &'a MechanicalAssembly, id: &str) -> &'a CaseIR {
        assembly
            .case
            .bodies
            .iter()
            .find(|entry| entry.body.id == id)
            .unwrap()
    }

    #[track_caller]
    fn assert_z(actual: Option<f64>, expected: f64) {
        let actual = actual.unwrap();
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected z {expected}, got {actual}"
        );
    }

    fn min_point_to_rings(point: Vec2, rings: &[Contour]) -> f64 {
        rings
            .iter()
            .flat_map(|ring| {
                ring.points.iter().enumerate().map(|(index, a)| {
                    let b = ring.points[(index + 1) % ring.points.len()];
                    crate::geometry2d::point_segment_distance(point, *a, b)
                })
            })
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn cherish_floating_pcb_gasket_seats_magnets_step_and_hard_stops() {
        for (plate_mode, bezel_top, with_plate) in [
            (PlateMode::Plated, 8.5, true),
            (PlateMode::Plateless, 8.0, false),
        ] {
            let (doc, contours) = cherish_document(plate_mode);
            let assembly = crate::mechanical::resolve(&doc, &contours);
            assert!(
                !assembly.generation_blocked,
                "{plate_mode:?} blocked: {:?}",
                assembly.diagnostics
            );
            assert!(
                assembly
                    .diagnostics
                    .iter()
                    .all(|finding| finding.severity != Severity::Error),
                "{plate_mode:?} errors: {:?}",
                assembly.diagnostics
            );
            // Opposed Poron seats around the PCB at -3.30 / +1.70 (2.0 mm @
            // 15% preload), locking a rigid 5.00 mm seat-to-seat gap.
            let lowers: Vec<_> = assembly
                .case
                .bodies
                .iter()
                .filter(|entry| entry.body.id.ends_with(":lower"))
                .collect();
            let uppers: Vec<_> = assembly
                .case
                .bodies
                .iter()
                .filter(|entry| entry.body.id.ends_with(":upper"))
                .collect();
            assert_eq!(lowers.len(), 4, "{plate_mode:?} lower pads");
            assert_eq!(lowers.len(), uppers.len(), "{plate_mode:?} pad pairs");
            for pad in &lowers {
                assert_z(pad.body.z, -3.3);
                assert!((pad.body.thickness - 1.7).abs() < 1e-9);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::LowerGasket));
            }
            for pad in &uppers {
                assert_z(pad.body.z, 0.0);
                assert!((pad.body.thickness - 1.7).abs() < 1e-9);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::UpperGasket));
            }
            let lower_seat = lowers[0].body.z.unwrap();
            let upper_seat = uppers[0].body.z.unwrap() + uppers[0].body.thickness;
            assert!((upper_seat - lower_seat - 5.0).abs() < 1e-9);

            // Magnetic closure lowers to exact shells: opposed blind pockets
            // plus the interlocking 3.0 mm alignment step.
            let bottom = case_body(&assembly, "bottom");
            let top = case_body(&assembly, "top-case");
            assert_z(top.body.z, 1.7);
            assert!((top.body.z.unwrap() + top.body.thickness - bezel_top).abs() < 1e-9);
            let lower_pockets: Vec<_> = bottom
                .body
                .ops
                .iter()
                .filter(|op| matches!(op, BodyOp::SubtractCylinder { id, .. } if id.starts_with("magnet-pocket-lower:")))
                .collect();
            assert!(lower_pockets.len() >= 4, "magnet sites per half");
            for op in &lower_pockets {
                let BodyOp::SubtractCylinder {
                    radius,
                    z_min,
                    z_max,
                    ..
                } = op
                else {
                    unreachable!()
                };
                assert!((radius * 2. - 3.1).abs() < 1e-9);
                assert!((*z_min - -0.4).abs() < 1e-9);
                assert!((*z_max - 1.7).abs() < 1e-9);
            }
            assert!(top.body.ops.iter().any(|op| matches!(
                op,
                BodyOp::SubtractCylinder { id, z_min, z_max, .. }
                if id.starts_with("magnet-pocket-upper:")
                    && (*z_min - 1.7).abs() < 1e-9
                    && (*z_max - 3.8).abs() < 1e-9
            )));
            let (bottom_step, top_step) = (
                bottom.body.ops.iter().find_map(|op| match op {
                    BodyOp::StepRabbet {
                        z_min,
                        z_max,
                        inset,
                        ..
                    } => Some((*z_min, *z_max, *inset)),
                    _ => None,
                }),
                top.body.ops.iter().find_map(|op| match op {
                    BodyOp::StepRabbet {
                        z_min,
                        z_max,
                        inset,
                        ..
                    } => Some((*z_min, *z_max, *inset)),
                    _ => None,
                }),
            );
            let (bottom_step, top_step) = (bottom_step.unwrap(), top_step.unwrap());
            assert!((bottom_step.0 - 1.7).abs() < 1e-9);
            assert!((bottom_step.1 - 4.7).abs() < 1e-9);
            assert!((bottom_step.2 - 1.0).abs() < 1e-9);
            assert!((top_step.0 - 1.7).abs() < 1e-9);
            assert!((top_step.1 - 4.85).abs() < 1e-9);
            assert!((top_step.2 - -1.2).abs() < 1e-9);

            // Floor hard stops bottom out at full downward travel.
            let stops: Vec<_> = bottom
                .body
                .ops
                .iter()
                .filter_map(|op| match op {
                    BodyOp::UnionPrism { id, z_max, .. } if id.starts_with("hard-stop:") => {
                        Some(*z_max)
                    }
                    _ => None,
                })
                .collect();
            assert!(!stops.is_empty(), "hard-stop bosses");
            for z_top in stops {
                assert!((z_top - -1.85).abs() < 1e-9);
            }

            // The optional switch plate floats on the switches: it never
            // inherits PCB tabs and clears the bezel inner wall by 1.0 mm.
            let plates: Vec<_> = assembly
                .case
                .bodies
                .iter()
                .filter(|entry| entry.body.id == "plate")
                .collect();
            assert_eq!(plates.len(), usize::from(with_plate));
            if with_plate {
                for tip in [Vec2 { x: 60.0, y: -4.0 }, Vec2 { x: 60.0, y: 64.0 }] {
                    assert!(
                        !crate::geometry2d::inside_outline(tip, &assembly.plate_contours),
                        "tab tip {tip:?} leaks onto the plate"
                    );
                }
                let holes: Vec<_> = top
                    .contours
                    .iter()
                    .filter(|ring| ring.hole)
                    .cloned()
                    .collect();
                assert!(!holes.is_empty());
                let mut gap = f64::INFINITY;
                for ring in plates[0].contours.iter().filter(|ring| !ring.hole) {
                    for point in &ring.points {
                        gap = gap.min(min_point_to_rings(*point, &holes));
                    }
                }
                assert!(gap >= 1.0 - 1e-6, "floating plate gap {gap}");
            } else {
                assert!(assembly.plate_contours.is_empty());
                assert!(assembly.nominal_plate_contours.is_empty());
            }
            crate::case::prepare(&assembly.case).unwrap();
        }
    }

    #[test]
    fn cherish_floating_pcb_gasket_resolves_with_default_acoustic_foam() {
        for plate_mode in [PlateMode::Plated, PlateMode::Plateless] {
            let (mut doc, contours) = cherish_document(plate_mode);
            let config = doc.mechanical.as_mut().unwrap();
            config.plate_foam_thickness =
                crate::mechanical::default_plate_foam_thickness(config.plate_to_pcb);
            config.bottom_foam_thickness = crate::mechanical::DEFAULT_BOTTOM_FOAM_THICKNESS;
            assert_eq!(config.plate_foam_thickness, 3.0);
            let assembly = crate::mechanical::resolve(&doc, &contours);
            assert!(
                !assembly.generation_blocked
                    && assembly
                        .diagnostics
                        .iter()
                        .all(|finding| finding.severity != Severity::Error),
                "{plate_mode:?} with default foam: {:?}",
                assembly.diagnostics
            );
            let has_body = |id: &str| assembly.case.bodies.iter().any(|entry| entry.body.id == id);
            // Bottom foam always resolves; plate foam follows the plate
            // itself, so plateless builds omit it even at the default
            // thickness. Zero errors above also covers the gasket motion
            // foam-clearance and final validation inside `generate`.
            assert!(has_body("bottom-foam"), "{plate_mode:?} bottom foam");
            assert_eq!(has_body("plate-foam"), plate_mode == PlateMode::Plated);
            assert_eq!(
                assembly.stack.iter().any(|layer| layer.id == "plate-foam"),
                plate_mode == PlateMode::Plated
            );
            crate::case::prepare(&assembly.case).unwrap();
        }
    }

    #[test]
    fn blossom_plate_tab_gasket_seats_and_outboard_screw_closure() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = switch_document(
            vec![
                part_at("a", "switch", 30.0, 30.0),
                part_at("b", "switch", 60.0, 30.0),
                part_at("c", "switch", 90.0, 30.0),
            ],
            vec![switch],
        );
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Plate,
            plate_mode: PlateMode::Plated,
            compression: None,
            closure: Some(CaseClosureSpec::Screws { hardware_id: None }),
            two_piece: None,
        });
        doc.mechanical = Some(config);
        let contours = vec![rectangle(0.0, 0.0, 120.0, 60.0)];
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .all(|finding| finding.severity != Severity::Error)
        );
        // Plate tabs seat at +1.80 / +6.70 around the switch plate.
        let lower = case_body(&assembly, "bottom");
        let pads: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.role == Some(BodyRole::GasketElement))
            .collect();
        assert!(!pads.is_empty());
        for pad in &pads {
            if pad.body.id.ends_with(":lower") {
                assert_z(pad.body.z, 1.8);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::LowerGasket));
            } else if pad.body.id.ends_with(":upper") {
                assert_z(pad.body.z, 5.0);
                assert_eq!(pad.body.explosion_group, Some(ExplosionGroup::UpperGasket));
            } else {
                panic!("unexpected pad body {}", pad.body.id);
            }
            assert!((pad.body.thickness - 1.7).abs() < 1e-9);
        }
        // Outboard bottom-entry screws with blind upper receivers.
        let features = lower.body.features.clone().unwrap_or_default();
        assert!(features.iter().any(|feature| matches!(
            feature,
            CaseFeature::RoundSeat { id, .. } if id.starts_with("bore:")
        )));
        let top = case_body(&assembly, "top-case");
        let top_features = top.body.features.clone().unwrap_or_default();
        assert!(top_features.iter().any(|feature| matches!(
            feature,
            CaseFeature::RoundSeat { id, .. }
            if id.starts_with("insert:") || id.starts_with("tap:")
        )));
        assert!(
            assembly
                .generated_hardware
                .iter()
                .any(|hardware| hardware.id.starts_with("screw:"))
        );
        crate::case::prepare(&assembly.case).unwrap();
    }

    fn switched_board() -> (ProjectDoc, Vec<Contour>) {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let doc = switch_document(
            vec![
                part_at("a", "switch", 30.0, 30.0),
                part_at("b", "switch", 60.0, 30.0),
                part_at("c", "switch", 90.0, 30.0),
            ],
            vec![switch],
        );
        (doc, vec![rectangle(0.0, 0.0, 120.0, 60.0)])
    }

    fn gasket_configured(
        doc: &mut ProjectDoc,
        style: GasketStyle,
        carrier: GasketCarrier,
        plate_mode: PlateMode,
        compression: Option<GasketCompressionSpec>,
        closure: Option<CaseClosureSpec>,
        two_piece: Option<TwoPieceSpec>,
    ) {
        let mut config = configuration("board");
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style,
            carrier,
            plate_mode,
            compression,
            closure,
            two_piece,
        });
        doc.mechanical = Some(config);
    }

    #[test]
    fn gasket_parting_seam_splits_shells_without_moving_seats() {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            None,
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 2.0,
                parting_seam_z: Some(5.0),
                lip: None,
                blocker: None,
            }),
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        // Shells split at the authored seam while pad seats stay solved.
        let bottom = case_body(&assembly, "bottom");
        let top = case_body(&assembly, "top-case");
        let wall_top =
            bottom.body.z.unwrap() + bottom.body.thickness + bottom.body.wall_height.unwrap();
        assert!((wall_top - 5.0).abs() < 1e-9);
        assert_z(top.body.z, 5.0);
        for pad in assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.role == Some(BodyRole::GasketElement))
        {
            if pad.body.id.ends_with(":lower") {
                assert_z(pad.body.z, 1.8);
            } else if pad.body.id.ends_with(":upper") {
                assert_z(pad.body.z, 5.0);
            }
        }
        // The split pad pockets void across the seam in the upper shell.
        assert!(
            top.body
                .openings
                .iter()
                .flatten()
                .any(|opening| opening.z <= 5.0 && opening.z + opening.height >= 6.7 - 1e-9),
            "upper shell voids the split pockets"
        );
        crate::case::prepare(&assembly.case).unwrap();

        // A seam outside the pad sandwich would unload the preload: reject it.
        for seam in [0.0, 7.0] {
            let (mut doc, contours) = switched_board();
            gasket_configured(
                &mut doc,
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated,
                None,
                None,
                Some(TwoPieceSpec {
                    bezel_top_height: 8.5,
                    bezel_margin: 2.0,
                    parting_seam_z: Some(seam),
                    lip: None,
                    blocker: None,
                }),
            );
            let assembly = crate::mechanical::resolve(&doc, &contours);
            assert!(
                assembly.generation_blocked,
                "seam {seam} must block: {:?}",
                assembly.diagnostics
            );
            assert!(
                assembly
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id == "mechanical:gasket-layout"),
                "seam {seam}: {:?}",
                assembly.diagnostics
            );
        }
    }

    #[test]
    fn gasket_two_piece_bezel_margin_and_blocker_shape_the_bezel() {
        let (mut doc, contours) = switched_board();
        doc.parts.retain(|part| part.id != "b");
        doc.boards[0].part_ids.retain(|id| id != "b");
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            None,
            None,
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 4.0,
                parting_seam_z: None,
                lip: None,
                blocker: Some(BlockerSpec {
                    gap_mm: 1.0,
                    blocked_regions: vec![rectangle(51.0, 21.0, 75.0, 39.0).points],
                }),
            }),
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        let bottom = case_body(&assembly, "bottom");
        assert!((bottom.body.wall_thickness.unwrap() - 4.0).abs() < 1e-9);
        // The blocked middle switch stays solid while its neighbors open.
        let top = case_body(&assembly, "top-case");
        assert!(crate::geometry2d::inside_outline(
            Vec2 { x: 60.0, y: 30.0 },
            &top.contours
        ));
        for open in [Vec2 { x: 30.0, y: 30.0 }, Vec2 { x: 90.0, y: 30.0 }] {
            assert!(
                !crate::geometry2d::inside_outline(open, &top.contours),
                "key window stays open above {open:?}"
            );
        }
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn gasket_alignment_lip_lowers_to_stepped_exact_shells() {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            None,
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            Some(TwoPieceSpec {
                bezel_top_height: 8.5,
                bezel_margin: 2.0,
                parting_seam_z: None,
                lip: Some(AlignmentLipSpec {
                    width: 1.0,
                    height: 0.8,
                    radial_clearance: 0.2,
                    vertical_clearance: 0.15,
                }),
                blocker: None,
            }),
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        // The upper gasket seat doubles as the default parting plane.
        let seam = 5.0 + 2.0 * (1.0 - 0.15);
        let bottom = case_body(&assembly, "bottom");
        let tongue = bottom.body.ops.iter().find_map(|op| match op {
            BodyOp::StepRabbet {
                z_min,
                z_max,
                inset,
                ..
            } => Some((*z_min, *z_max, *inset)),
            _ => None,
        });
        let (z_min, z_max, inset) = tongue.unwrap();
        assert!((z_min - seam).abs() < 1e-9);
        assert!((z_max - seam - 0.8).abs() < 1e-9);
        assert!((inset - 1.0).abs() < 1e-9);
        let top = case_body(&assembly, "top-case");
        let rabbet = top.body.ops.iter().find_map(|op| match op {
            BodyOp::StepRabbet {
                z_min,
                z_max,
                inset,
                ..
            } => Some((*z_min, *z_max, *inset)),
            _ => None,
        });
        let (z_min, z_max, inset) = rabbet.unwrap();
        assert!((z_min - seam).abs() < 1e-9);
        assert!((z_max - seam - 0.95).abs() < 1e-9);
        assert!((inset - -1.2).abs() < 1e-9);
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn plateless_validates_switch_and_stabilizer_retention() {
        let (mut doc, contours) = switched_board();
        doc.parts[0].properties = Some(
            [("pins".to_string(), serde_json::json!(3))]
                .into_iter()
                .collect(),
        );
        let mut config = configuration("board");
        let mut stab_profile = crate::test_support::profile("switch");
        stab_profile.cutouts = vec![
            crate::geometry2d::rect_corners(Vec2 { x: -3.0, y: -1.5 }, Vec2 { x: 3.0, y: 1.5 })
                .to_vec(),
        ];
        config.stabilizers = Some(vec![MechanicalStabilizerOverride {
            profile: Some(stab_profile),
            part_id: "a".into(),
            kind: MechanicalStabilizerKind::PlateMount,
            units: 2.0,
            rotation: None,
        }]);
        config.architecture = Some(EnclosureArchitecture::Gasket {
            style: GasketStyle::PoronStrip,
            carrier: GasketCarrier::Pcb,
            plate_mode: PlateMode::Plateless,
            compression: Some(cherish_compression()),
            closure: None,
            two_piece: None,
        });
        doc.mechanical = Some(config);
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        for id in ["plateless-switch-retention", "plateless-stabilizers"] {
            assert!(
                assembly
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id == id && finding.severity == Severity::Warning),
                "missing {id}: {:?}",
                assembly.diagnostics
            );
        }
        // Synthesized tabs keep an untabbed board compiling cleanly.
        assert!(
            assembly
                .gasket_supports
                .iter()
                .all(|support| support.placement == Some(GasketPlacement::Generated))
        );
        assert!(!assembly.gasket_supports.is_empty());
    }

    #[test]
    fn oring_builds_one_interfering_ring_per_physical_half() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = switch_document(
            vec![
                part_at("a", "switch", 20.0, 30.0),
                part_at("b", "switch", 40.0, 30.0),
                part_at("c", "switch", 110.0, 30.0),
                part_at("d", "switch", 130.0, 30.0),
            ],
            vec![switch],
        );
        let contours = vec![
            rectangle(0.0, 0.0, 60.0, 60.0),
            rectangle(90.0, 0.0, 150.0, 60.0),
        ];
        gasket_configured(
            &mut doc,
            GasketStyle::ORing,
            GasketCarrier::Plate,
            PlateMode::Plated,
            None,
            None,
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        let cords: Vec<_> = assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.id.starts_with("gasket:o-ring"))
            .collect();
        assert_eq!(cords.len(), 2);
        for cord in &cords {
            let outer: Vec<_> = cord.contours.iter().filter(|ring| !ring.hole).collect();
            let holes: Vec<_> = cord.contours.iter().filter(|ring| ring.hole).collect();
            assert_eq!(outer.len(), 1);
            assert_eq!(holes.len(), 1);
            let width = |points: &[Vec2]| {
                points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max)
                    - points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min)
            };
            // Ø2.0 cord biting the carrier edge by 0.30 mm/side.
            assert!((width(&outer[0].points) - width(&holes[0].points) - 4.0).abs() < 0.05);
            assert_eq!(cord.body.explosion_group, Some(ExplosionGroup::LowerGasket));
        }
        let materials: Vec<_> = assembly
            .generated_materials
            .iter()
            .filter(|material| material.material.as_deref() == Some("Silicone O-ring"))
            .collect();
        assert_eq!(materials.len(), 2);
        assert!(
            materials
                .iter()
                .all(|material| material.notes.contains("radial interference"))
        );
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn magnet_closure_honors_per_half_minimum_and_blind_roofs() {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Plate,
            PlateMode::Plated,
            None,
            Some(CaseClosureSpec::Magnets {
                diameter_mm: 3.0,
                depth_mm: 2.1,
                step_height_mm: 3.0,
                radial_clearance_mm: 0.15,
                min_per_half: 6,
            }),
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        assert_eq!(
            assembly
                .suggested_mounts
                .iter()
                .filter(|mount| mount.id.starts_with("magnet:"))
                .count(),
            6
        );
        // Every pocket keeps a 1.0 mm blind roof below the bezel top.
        let top = case_body(&assembly, "top-case");
        let bezel_top = top.body.z.unwrap() + top.body.thickness;
        for op in top.body.ops.iter() {
            if let BodyOp::SubtractCylinder { z_max, .. } = op {
                assert!(*z_max <= bezel_top - 1.0 + 1e-9);
            }
        }
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn screw_lands_clear_the_swept_tab_envelope() {
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Pcb,
            PlateMode::Plated,
            Some(cherish_compression()),
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        // Closure rails stay outside the swept PCB + tab + lateral envelope.
        let bottom = case_body(&assembly, "bottom");
        let lands: Vec<_> = bottom
            .body
            .features
            .iter()
            .flatten()
            .filter_map(|feature| match feature {
                CaseFeature::SupportPrism { id, points, .. } if id.starts_with("land:") => {
                    Some(points)
                }
                _ => None,
            })
            .collect();
        assert!(!lands.is_empty());
        for land in lands {
            for point in land {
                assert!(
                    min_point_to_rings(*point, &contours) >= 0.5 - 1e-6,
                    "closure land intrudes into the swept envelope"
                );
            }
        }
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn split_floating_pcb_gasket_synthesizes_tabs_and_magnets_per_half() {
        let mut switch = definition("switch", "switch", None);
        switch.keycap = Some(Vec2 { x: 18.0, y: 18.0 });
        let mut doc = switch_document(
            vec![
                part_at("a", "switch", 30.0, 30.0),
                part_at("b", "switch", 120.0, 30.0),
            ],
            vec![switch],
        );
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Pcb,
            PlateMode::Plated,
            Some(cherish_compression()),
            Some(cherish_magnets()),
            None,
        );
        let contours = vec![
            rectangle(0.0, 0.0, 60.0, 60.0),
            rectangle(90.0, 0.0, 150.0, 60.0),
        ];
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .diagnostics
                .iter()
                .all(|finding| finding.severity != Severity::Error),
            "errors: {:?}",
            assembly.diagnostics
        );
        // Four canonical tabs and four magnet sites per physical half.
        assert_eq!(assembly.gasket_supports.len(), 8);
        assert_eq!(
            assembly
                .suggested_mounts
                .iter()
                .filter(|mount| mount.id.starts_with("magnet:"))
                .count(),
            8
        );
        for pad in assembly
            .case
            .bodies
            .iter()
            .filter(|entry| entry.body.role == Some(BodyRole::GasketElement))
        {
            if pad.body.id.ends_with(":lower") {
                assert_z(pad.body.z, -3.3);
            } else if pad.body.id.ends_with(":upper") {
                assert_z(pad.body.z, 0.0);
            }
        }
        crate::case::prepare(&assembly.case).unwrap();
    }

    #[test]
    fn switching_gasket_carrier_pcb_to_plate_and_back_preserves_saved_pcb_tab_supports() {
        let (mut doc, contours) = switched_board();
        doc.outline.push(OutlineFeature::Polygon {
            id: "base-perimeter".into(),
            anchor_part_id: None,
            points: contours[0].points.clone(),
            operation: Operation::Add,
        });
        doc.boards[0].outline_ids.push("base-perimeter".into());
        let tab = gasket_tab_catalogue_definition();
        for (id, reference, x, y, rotation) in [
            ("gasket-tab/1", "GT1", 60., 60., 0.),
            ("gasket-tab/2", "GT2", 120., 30., 270.),
        ] {
            doc.parts.push(part_full(
                id,
                &tab.id,
                reference,
                x,
                y,
                rotation,
                Side::Front,
            ));
            doc.boards[0].part_ids.push(id.into());
        }
        doc.definitions.push(tab);
        gasket_configured(
            &mut doc,
            GasketStyle::PoronStrip,
            GasketCarrier::Pcb,
            PlateMode::Plated,
            Some(cherish_compression()),
            Some(CaseClosureSpec::Screws { hardware_id: None }),
            None,
        );
        let set_carrier = |doc: &mut ProjectDoc, new_carrier| {
            let Some(EnclosureArchitecture::Gasket { carrier, .. }) =
                &mut doc.mechanical.as_mut().unwrap().architecture
            else {
                panic!("configured gasket architecture");
            };
            *carrier = new_carrier;
        };
        let config = doc.mechanical.as_mut().unwrap();
        // Allow the physical PCB tabs to clear the cavity with either carrier.
        config.clearance = 1.2;
        config.gasket_layout = Some(fallback_gasket_layout());
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(!assembly.generation_blocked, "{:?}", assembly.diagnostics);
        let saved: Vec<_> = assembly
            .gasket_supports
            .iter()
            .filter(|support| support.id.contains(":gasket-tab/"))
            .map(|support| MechanicalGasketAnchor {
                id: support.id.clone(),
                region_id: support.region_id.clone(),
                outline_key: support.outline_key.clone(),
                anchor: support.anchor,
                length: Some(support.length),
                width: Some(support.width),
                placement: Some(GasketPlacement::User),
                unlinked: support.unlinked,
            })
            .collect();
        assert_eq!(saved.len(), 2);
        doc.mechanical
            .as_mut()
            .unwrap()
            .gasket_layout
            .as_mut()
            .unwrap()
            .supports = saved.clone();

        set_carrier(&mut doc, GasketCarrier::Plate);
        let plate = crate::mechanical::resolve(&doc, &contours);
        assert!(!plate.generation_blocked, "{:?}", plate.diagnostics);
        assert!(
            plate
                .diagnostics
                .iter()
                .all(|d| d.severity != Severity::Error)
        );
        assert!(!plate.gasket_supports.is_empty());
        assert!(
            plate
                .gasket_supports
                .iter()
                .all(|s| !s.id.contains(":gasket-tab/"))
        );
        crate::case::prepare(&plate.case).unwrap();
        assert_eq!(
            doc.mechanical
                .as_ref()
                .unwrap()
                .gasket_layout
                .as_ref()
                .unwrap()
                .supports,
            saved
        );

        set_carrier(&mut doc, GasketCarrier::Pcb);
        let restored = crate::mechanical::resolve(&doc, &contours);
        assert!(!restored.generation_blocked, "{:?}", restored.diagnostics);
        assert_eq!(restored.gasket_supports.len(), saved.len());
        for anchor in saved {
            let support = restored
                .gasket_supports
                .iter()
                .find(|s| s.id == anchor.id)
                .unwrap();
            assert_eq!(support.region_id, anchor.region_id);
            assert_eq!(support.outline_key, anchor.outline_key);
            assert_eq!(support.anchor, anchor.anchor);
            assert_eq!(Some(support.length), anchor.length);
            assert_eq!(Some(support.width), anchor.width);
            assert_eq!(support.placement, anchor.placement);
        }
        crate::case::prepare(&restored.case).unwrap();
    }

    #[test]
    fn invalid_carrier_style_combinations_error_actionably() {
        for (style, carrier, plate_mode) in [
            (
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plateless,
            ),
            (GasketStyle::Tadpole, GasketCarrier::Pcb, PlateMode::Plated),
            (
                GasketStyle::LeafSpring,
                GasketCarrier::Pcb,
                PlateMode::Plated,
            ),
        ] {
            let (mut doc, contours) = switched_board();
            gasket_configured(
                &mut doc,
                style,
                carrier,
                plate_mode,
                (carrier == GasketCarrier::Pcb).then(cherish_compression),
                None,
                None,
            );
            let assembly = crate::mechanical::resolve(&doc, &contours);
            assert!(
                assembly.generation_blocked,
                "{style:?}/{carrier:?}/{plate_mode:?} must block"
            );
            assert!(
                assembly
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id == "mechanical:gasket-layout"
                        && finding.severity == Severity::Error),
                "{style:?}/{carrier:?}/{plate_mode:?}: {:?}",
                assembly.diagnostics
            );
        }
        // A plateless O-ring suspends the PCB directly instead of erroring.
        let (mut doc, contours) = switched_board();
        gasket_configured(
            &mut doc,
            GasketStyle::ORing,
            GasketCarrier::Plate,
            PlateMode::Plateless,
            Some(cherish_compression()),
            None,
            None,
        );
        let assembly = crate::mechanical::resolve(&doc, &contours);
        assert!(
            !assembly.generation_blocked,
            "oring plateless blocked: {:?}",
            assembly.diagnostics
        );
        assert!(
            assembly
                .case
                .bodies
                .iter()
                .any(|entry| entry.body.id == "gasket:o-ring"
                    && (entry.body.z.unwrap() - -3.3).abs() < 1e-9)
        );
    }

    #[test]
    fn unmodeled_closures_warn_and_fall_back_to_screws() {
        for closure in [
            CaseClosureSpec::Screws {
                hardware_id: Some("third-party-m2x6".into()),
            },
            CaseClosureSpec::Snap {
                clip_width_mm: 6.0,
                undercut_mm: 0.4,
            },
        ] {
            let (mut doc, contours) = switched_board();
            gasket_configured(
                &mut doc,
                GasketStyle::PoronStrip,
                GasketCarrier::Plate,
                PlateMode::Plated,
                None,
                Some(closure),
                None,
            );
            let assembly = crate::mechanical::resolve(&doc, &contours);
            assert!(
                !assembly.generation_blocked,
                "blocked: {:?}",
                assembly.diagnostics
            );
            assert!(
                assembly
                    .diagnostics
                    .iter()
                    .any(|finding| finding.id.starts_with("closure-")
                        && finding.severity == Severity::Warning),
                "missing closure fallback warning: {:?}",
                assembly.diagnostics
            );
        }
    }
}
