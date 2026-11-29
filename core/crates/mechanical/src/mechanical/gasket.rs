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
}
