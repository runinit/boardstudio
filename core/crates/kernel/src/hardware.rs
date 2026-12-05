//! Source provenance and output-specific hardware qualification.
pub use boardstudio_model::hardware::*;
/// Nominal occupied bounds are useful for early fit review even before hardware
/// qualification. They do not establish swept or service clearances.
pub fn nominal_fit(
    document: &crate::model::ProjectDoc,
) -> (Vec<crate::model::Finding>, Vec<crate::model::FindingMarker>) {
    use crate::geometry::{BooleanOverlayRule, overlay};
    use crate::geometry2d::{polygon_path, shapes_ref_to_contours};
    use crate::model::{CaseOpening, Finding, FindingMarker, Scope, Severity, Side};
    let mut findings = Vec::new();
    let mut markers = Vec::new();
    let poses = crate::matrix::layout::EvaluatedPartIndex::build(document);
    for board in &document.boards {
        let mut volumes = Vec::new();
        for part in document
            .parts
            .iter()
            .filter(|part| board.part_ids.contains(&part.id))
        {
            let Some(definition) = document
                .definitions
                .iter()
                .find(|definition| definition.id == part.definition_id)
            else {
                continue;
            };
            let surface = definition
                .hardware_profile
                .as_ref()
                .is_some_and(|profile| profile.footprint_surface_volumes);
            let Some(profile) = definition.mechanical_profile.as_ref() else {
                continue;
            };
            // Ticket 12: hardware volumes follow the evaluated board pose of
            // half-frame parts.
            let pose = poses.evaluated_part_pose(part);
            for volume in profile.clearance_volumes.iter().flatten() {
                if volume.points.len() < 3
                    || !volume.z.is_finite()
                    || !volume.height.is_finite()
                    || volume.height <= 0.0
                    || volume
                        .points
                        .iter()
                        .any(|p| !p.x.is_finite() || !p.y.is_finite())
                {
                    continue;
                }
                let transformed = CaseOpening {
                    points: volume
                        .points
                        .iter()
                        .map(|point| {
                            crate::geometry::part_to_world(*point, &pose, part.side.clone())
                        })
                        .collect(),
                    z: if surface && part.side == Side::Back {
                        -board.thickness - volume.z - volume.height
                    } else {
                        volume.z
                    },
                    height: volume.height,
                };
                volumes.push((part, surface, transformed));
            }
        }
        for (index, (a, a_surface, av)) in volumes.iter().enumerate() {
            for (b, b_surface, bv) in &volumes[index + 1..] {
                if a.id == b.id
                    || !(*a_surface || *b_surface)
                    || av.z >= bv.z + bv.height
                    || bv.z >= av.z + av.height
                {
                    continue;
                }
                let overlap = overlay(
                    &polygon_path(&av.points),
                    &polygon_path(&bv.points),
                    BooleanOverlayRule::Intersect,
                );
                if overlap.is_empty() {
                    continue;
                }
                let id = format!("hardware-fit/{}/{}/{}", board.id, a.id, b.id);
                let contours = shapes_ref_to_contours(&overlap);
                if let Some(marker) = markers
                    .iter_mut()
                    .find(|marker: &&mut FindingMarker| marker.finding_id == id)
                {
                    marker.contours.extend(contours);
                    continue;
                }
                findings.push(Finding {id:id.clone(),scope:Scope::Layout,severity:Severity::Warning,message:format!("{} and {}: nominal occupied model bounds overlap. Review the assembly spacing; wheel travel, tool access and tolerances need separate qualification.",a.reference,b.reference),target_ids:vec![a.id.clone(),b.id.clone()]});
                markers.push(FindingMarker {
                    finding_id: id,
                    board_id: board.id.clone(),
                    contours,
                });
            }
        }
    }
    (findings, markers)
}
