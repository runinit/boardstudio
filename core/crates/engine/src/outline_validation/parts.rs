//! Per-board outline checks: shared definition support, finding reporting,
//! part support/body/keycap fit, bridges and eroded connection widths.
use super::{
    ErodedCores, Material, Path, closure_clearance, contour, missing, pad_path, support_paths,
    world_transform,
};
use crate::{geometry, model::*, outline_versions};
use boardstudio_contracts::path_signed_area;
use std::collections::BTreeMap;

/// Definition-local geometry shared by every placement in one validation.
pub(super) struct DefinitionSupport<'d> {
    pub native: BTreeMap<&'d str, Option<Result<MechanicalGeometry, ArtifactError>>>,
    pub support: BTreeMap<&'d str, Vec<Vec<Vec2>>>,
    /// Simplicity is a property of the definition's local courtyard. The fit
    /// and marker geometry still depend on each part's evaluated pose.
    pub valid_courtyards: BTreeMap<&'d str, bool>,
}

impl<'d> DefinitionSupport<'d> {
    pub fn new(doc: &'d ProjectDoc) -> Self {
        let native = doc
            .definitions
            .iter()
            .map(|definition| {
                let source = definition
                    .mechanical_profile
                    .as_ref()
                    .and_then(|profile| profile.source_geometry.as_ref());
                let text = source.map(|source| source.text.as_str()).or_else(|| {
                    definition
                        .kicad_source
                        .as_ref()
                        .map(|source| source.source.as_str())
                });
                let geometry = text.map(|text| {
                    crate::artifact::mechanical_extract::extract(
                        text,
                        source
                            .map(|source| source.mappings.as_slice())
                            .unwrap_or_default(),
                    )
                });
                (definition.id.as_str(), geometry)
            })
            .collect::<BTreeMap<_, _>>();
        // Repeated components share their local pad/drill geometry. Build it once
        // per definition in this validation, then transform for each placement.
        let support = doc
            .definitions
            .iter()
            .map(|definition| {
                let geometry = native
                    .get(definition.id.as_str())
                    .and_then(|value| value.as_ref())
                    .and_then(|value| value.as_ref().ok());
                (definition.id.as_str(), support_paths(definition, geometry))
            })
            .collect();
        Self {
            native,
            support,
            valid_courtyards: BTreeMap::new(),
        }
    }
}

/// Emits `board:{id}:outline:{suffix}` findings and their markers.
pub(super) struct OutlineReporter<'a> {
    pub board_id: &'a str,
    pub findings: &'a mut Vec<Finding>,
    pub markers: &'a mut Vec<FindingMarker>,
}

impl OutlineReporter<'_> {
    pub fn report(
        &mut self,
        suffix: String,
        message: String,
        target: Option<&str>,
        regions: Vec<Contour>,
        severity: Severity,
    ) {
        let id = format!("board:{}:outline:{suffix}", self.board_id);
        self.findings.push(Finding {
            id: id.clone(),
            severity,
            scope: Scope::Pcb,
            message,
            target_ids: std::iter::once(self.board_id.to_owned())
                .chain(target.map(str::to_owned))
                .collect(),
        });
        if !regions.is_empty() {
            self.markers.push(FindingMarker {
                finding_id: id,
                board_id: self.board_id.to_owned(),
                contours: regions,
            });
        }
    }
}

/// Saved repair settings, else those of the first part-envelope feature.
pub(super) fn board_repair_settings(doc: &ProjectDoc, board: &Board) -> OutlineRepairSettings {
    let features = outline_versions::features(doc, board);
    outline_versions::settings(doc, &board.id)
        .cloned()
        .or_else(|| {
            features.iter().find_map(|feature| {
                if let OutlineFeature::PartEnvelope { settings, .. } = feature {
                    Some(settings.clone())
                } else {
                    None
                }
            })
        })
        .unwrap_or_default()
        .repair
        .unwrap_or_default()
}

/// Source, pad/drill support, courtyard and keycap fit of one placed part.
pub(super) fn check_part<'d>(
    doc: &'d ProjectDoc,
    part: &Part,
    material: &Material,
    definitions: &mut DefinitionSupport<'d>,
    edge_clearance: f64,
    clipper: &mut geometry::OutlineClipper,
    reporter: &mut OutlineReporter<'_>,
) {
    let Some(definition) = doc
        .definitions
        .iter()
        .find(|definition| definition.id == part.definition_id)
    else {
        return;
    };
    if definition.kind == PartKind::Utility || closure_clearance(part, definition) {
        return;
    }
    let required = &definitions.support[definition.id.as_str()];
    let world = world_transform(doc, part);
    let effective = definition.effective_courtyard(part.keycap);
    let body = world(&effective.points);
    if let Some(Some(Err(error))) = definitions.native.get(definition.id.as_str()) {
        reporter.report(
            format!("support-source:{}", part.id),
            format!(
                "{}: native support geometry could not be read: {}",
                part.reference, error.message
            ),
            Some(&part.id),
            vec![contour(body.clone())],
            Severity::Error,
        );
    }
    let outside: Vec<_> = required
        .iter()
        .map(|path| world(path))
        .filter(|path| missing(path, material, edge_clearance, clipper))
        .map(contour)
        .collect();
    let support_complete = outside.is_empty();
    if !support_complete {
        reporter.report(
            format!("support:{}", part.id),
            format!(
                "{}: required pad or drill support lies outside the active outline or its {:.3} mm edge clearance",
                part.reference, edge_clearance
            ),
            Some(&part.id),
            outside,
            Severity::Error,
        );
    }
    if effective.source == CourtyardSource::Authored
        && !*definitions
            .valid_courtyards
            .entry(definition.id.as_str())
            .or_insert_with(|| geometry::valid_polygon(&definition.courtyard))
    {
        reporter.report(
            format!("body-source:{}", part.id),
            format!("{}: courtyard support geometry is invalid", part.reference),
            Some(&part.id),
            vec![contour(body.clone())],
            Severity::Error,
        );
    }
    if effective.source == CourtyardSource::Authored && missing(&body, material, 0.0, clipper) {
        let permitted = part
            .outline
            .as_ref()
            .is_some_and(|outline| outline.allow_body_overhang);
        // Without pad/drill sources, the courtyard is the conservative required-support fallback.
        let blocker = !permitted;
        // Edge-access parts (USB-C, side switches, TRRS) sit flush at the board edge:
        // with every required pad and drill supported, body protrusion past a port
        // datum is the intended fit, not a fabrication blocker.
        let port_flush = blocker
            && !required.is_empty()
            && support_complete
            && port_face_overhang_only(doc, part, definition, &body, material, clipper);
        if !port_flush {
            reporter.report(
                format!("body:{}", part.id),
                if required.is_empty() && blocker {
                    format!(
                        "{}: no pad/drill support geometry is available; the courtyard extends outside the outline",
                        part.reference
                    )
                } else {
                    format!(
                        "{}: component body overhangs the outline{}",
                        part.reference,
                        if permitted {
                            " (allowed)"
                        } else {
                            "; verify mechanical fit"
                        }
                    )
                },
                Some(&part.id),
                vec![contour(body.clone())],
                if blocker {
                    Severity::Error
                } else {
                    Severity::Warning
                },
            );
        }
    }
    if definition.kind == PartKind::Switch
        && let Some(size) = part.keycap.or(definition.keycap)
    {
        let keycap = world(&pad_path(Vec2::default(), size, &PadShape::Rect, 0.0));
        if missing(&keycap, material, 0.0, clipper) {
            reporter.report(
                format!("keycap:{}", part.id),
                format!("{}: keycap overhangs the outline", part.reference),
                Some(&part.id),
                vec![contour(keycap)],
                Severity::Warning,
            );
        }
    }
}

/// Whether every part of the courtyard outside the outline lies port-forward of some
/// port datum (the intended flush fit), leaving no overhang on any other side.
///
/// This intentionally tests against the full datum half-plane and ignores
/// `PortInterface::width`: it mirrors
/// `flush_port_envelope` (`core/crates/kernel/src/outline.rs`), which clips the entire
/// expanded part envelope straight across at the datum plane via
/// `ports::clip_shapes_to_datum` rather than carving a port-width notch. Wide-body
/// edge-access footprints (`mcu_nice_nano`, `mcu_supermini_nrf52840`, `mcu_promicro`,
/// `reset_switch_smd_side`, `trrs_pj320a`) have rectangular courtyards wider than
/// `PortInterface::width` that extend past the datum across their full face.
/// `PortInterface::width` scopes only `port_keepout` (gap repair line-of-sight) and
/// case wall cutouts, never the flush-fit overhang test.
fn port_face_overhang_only(
    doc: &ProjectDoc,
    part: &Part,
    definition: &PartDefinition,
    body: &Path,
    material: &Material,
    clipper: &mut geometry::OutlineClipper,
) -> bool {
    use boardstudio_core_kernel::ports;
    let interfaces = ports::resolve_interfaces(part, definition);
    if interfaces.is_empty() {
        return false;
    }
    let pose = crate::matrix::layout::evaluated_part_pose(doc, part);
    // The flush outline edge is snapped to the document grid, so at off-grid or rotated
    // poses it can sit a fraction of a micron inside the exact datum. Testing against a
    // datum shifted inward by this tolerance keeps that body sliver from counting as
    // non-port overhang.
    const FLUSH_TOLERANCE_MM: f64 = 0.01;
    let datums: Vec<_> = interfaces
        .iter()
        .filter_map(|interface| ports::datum_world(part.side.clone(), &pose, interface))
        .map(|datum| ports::PortDatum {
            at: Vec2 {
                x: datum.at.x - datum.out.x * FLUSH_TOLERANCE_MM,
                y: datum.at.y - datum.out.y * FLUSH_TOLERANCE_MM,
            },
            out: datum.out,
        })
        .collect();
    if datums.is_empty() {
        return false;
    }
    let overhang = clipper.difference(body, &material.paths);
    if overhang.is_empty() {
        return false;
    }
    // Non-port overhang keeps the datum-side half-plane of every port; anything left
    // protrudes away from all port faces.
    let mut remaining = 0.0;
    for shape in &overhang {
        for ring in shape {
            let mut kept = ring.clone();
            for datum in &datums {
                kept = ports::clip_path_to_datum(&kept, datum);
                if kept.len() < 3 {
                    break;
                }
            }
            if kept.len() >= 3 {
                remaining += path_signed_area(&kept).abs();
            }
        }
    }
    remaining <= 0.000_001
}

/// Generated bridges narrower than the configured minimum.
pub(super) fn check_bridges(
    source: &BoardOutlineScene,
    minimum_width: f64,
    reporter: &mut OutlineReporter<'_>,
) {
    for bridge in &source.bridges {
        if bridge.width + 0.001 < minimum_width {
            reporter.report(
                format!("bridge:{}", bridge.id),
                format!(
                    "Connection width {:.3} mm is below the {:.3} mm minimum",
                    bridge.width, minimum_width
                ),
                Some(&bridge.id),
                vec![Contour {
                    points: bridge.points.clone(),
                    hole: false,
                }],
                Severity::Error,
            );
        }
    }
}

/// Regions whose eroded core splits into several substantial pieces.
pub(super) fn check_connection_width(
    cores: &[ErodedCores],
    width: f64,
    reporter: &mut OutlineReporter<'_>,
) {
    for (index, cores) in cores.iter().enumerate() {
        let Some(cores) = cores else {
            continue;
        };
        let substantial: Vec<_> = cores
            .iter()
            .filter(|shape| path_signed_area(&shape[0]).abs() > width.powi(2))
            .collect();
        if substantial.len() > 1 {
            let regions = substantial
                .windows(2)
                .filter_map(|pair| bottleneck_marker(pair, width))
                .collect();
            reporter.report(
                format!("connection:{index}"),
                format!("A connection is narrower than the configured {width:.3} mm minimum"),
                None,
                regions,
                Severity::Error,
            );
        }
    }
}

/// A `width`-wide band across the closest approach of two adjacent cores.
fn bottleneck_marker(pair: &[&Vec<Path>], width: f64) -> Option<Contour> {
    let (a, b) = pair[0][0]
        .iter()
        .flat_map(|a| pair[1][0].iter().map(move |b| (*a, *b)))
        .min_by(|(a, b), (c, d)| {
            (a[0] - b[0])
                .hypot(a[1] - b[1])
                .total_cmp(&(c[0] - d[0]).hypot(c[1] - d[1]))
        })?;
    let length = (b[0] - a[0]).hypot(b[1] - a[1]).max(0.001);
    let normal = [
        -(b[1] - a[1]) / length * width,
        (b[0] - a[0]) / length * width,
    ];
    Some(contour(vec![
        [a[0] - normal[0], a[1] - normal[1]],
        [b[0] - normal[0], b[1] - normal[1]],
        [b[0] + normal[0], b[1] + normal[1]],
        [a[0] + normal[0], a[1] + normal[1]],
    ]))
}

#[cfg(test)]
mod port_face_tests {
    use super::*;

    /// A barrel-style edge-access part: the courtyard protrudes to y = 12 while the
    /// port datum sits mid-body at y = 2, so a flush outline leaves port-forward
    /// overhang by design. Pads sit at the origin, inside every test outline.
    fn port_doc(with_interfaces: bool) -> ProjectDoc {
        let mut doc = ProjectDoc::empty("doc", "Doc");
        let mut definition: PartDefinition = serde_json::from_value(serde_json::json!({
            "id": "port-def", "name": "Port", "kind": "custom",
            "courtyard": [
                {"x": -9.0, "y": -9.0}, {"x": 9.0, "y": -9.0},
                {"x": 9.0, "y": 12.0}, {"x": -9.0, "y": 12.0}
            ],
            "pads": [
                {"id": "pad-1", "number": "1", "at": {"x": 0.0, "y": 0.0},
                 "size": {"x": 4.0, "y": 4.0}, "shape": "rect"}
            ],
            "portInterfaces": [
                {"id": "barrel", "label": "Barrel", "at": {"x": 0.0, "y": 2.0},
                 "out": {"x": 0.0, "y": 1.0}, "width": 9.0, "zBottom": 0.0,
                 "height": 4.5, "cornerRadius": 1.2}
            ]
        }))
        .unwrap();
        if !with_interfaces {
            definition.port_interfaces.clear();
        }
        let part: Part = serde_json::from_value(serde_json::json!({
            "id": "J1", "definitionId": "port-def", "reference": "J1", "side": "front",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}
        }))
        .unwrap();
        doc.definitions.push(definition);
        doc.parts.push(part);
        doc
    }

    fn rect(points: &[[f64; 2]]) -> Contour {
        Contour {
            points: points.iter().map(|&[x, y]| Vec2 { x, y }).collect(),
            hole: false,
        }
    }

    fn check_against(doc: &ProjectDoc, material: &Material) -> Vec<Finding> {
        let mut definitions = DefinitionSupport::new(doc);
        let mut clipper = geometry::OutlineClipper::default();
        let mut findings = vec![];
        let mut markers = vec![];
        let mut reporter = OutlineReporter {
            board_id: "board",
            findings: &mut findings,
            markers: &mut markers,
        };
        check_part(
            doc,
            &doc.parts[0],
            material,
            &mut definitions,
            0.0,
            &mut clipper,
            &mut reporter,
        );
        findings
    }

    fn body_errors(findings: &[Finding]) -> Vec<&Finding> {
        findings
            .iter()
            .filter(|finding| {
                finding.severity == Severity::Error && finding.message.contains("overhangs")
            })
            .collect()
    }

    #[test]
    fn port_face_overhang_is_non_blocking_when_pads_are_supported() {
        let doc = port_doc(true);
        // Outline flush at the port datum: the barrel protrudes by design.
        let flush = Material::new(&[rect(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 2.0],
            [-20.0, 2.0],
        ])]);
        let findings = check_against(&doc, &flush);
        assert!(
            findings
                .iter()
                .all(|finding| finding.severity != Severity::Error),
            "port-face protrusion must not block, got {findings:?}"
        );
    }

    #[test]
    fn grid_snapped_flush_edge_inside_the_datum_stays_non_blocking() {
        let mut doc = port_doc(true);
        // A flush edge snapped to the grid can land a fraction of a micron inside an
        // off-grid datum; the full-width body sliver must not read as overhang. The
        // datum sits 0.0007 mm past the grid edge at y = 2 (the pad top stays inside).
        doc.definitions[0].port_interfaces[0].at.y = 2.0007;
        let snapped = Material::new(&[rect(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 2.0],
            [-20.0, 2.0],
        ])]);
        let findings = check_against(&doc, &snapped);
        assert!(
            body_errors(&findings).is_empty(),
            "a sub-micron flush offset must not block, got {findings:?}"
        );
    }

    #[test]
    fn non_port_overhang_still_blocks_with_port_interfaces() {
        let doc = port_doc(true);
        // Same flush top, but a side notch exposes the body away from the port face.
        let notched = Material::new(&[rect(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, -9.0],
            [5.0, -9.0],
            [5.0, 2.0],
            [-20.0, 2.0],
        ])]);
        let findings = check_against(&doc, &notched);
        assert_eq!(body_errors(&findings).len(), 1);
    }

    #[test]
    fn flush_overhang_blocks_without_port_interfaces() {
        let doc = port_doc(false);
        let flush = Material::new(&[rect(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 2.0],
            [-20.0, 2.0],
        ])]);
        let findings = check_against(&doc, &flush);
        assert_eq!(body_errors(&findings).len(), 1);
    }

    #[test]
    fn catalogue_nice_nano_full_face_overhang_is_non_blocking_at_flush_datum() {
        // Real bundled `generator:ceoloide/mcu_nice_nano` definition: its 18.4 mm-wide
        // courtyard reaches y = 18.284 while the 10.0 mm USB-C port datum sits at
        // y = 18.034, so a flush outline leaves full-face overhang well outside the
        // port width by design.
        let definition: PartDefinition = crate::generators::catalogue()
            .unwrap()
            .into_iter()
            .find(|definition| definition.id == "generator:ceoloide/mcu_nice_nano")
            .unwrap();
        let part: Part = serde_json::from_value(serde_json::json!({
            "id": "U1", "definitionId": "generator:ceoloide/mcu_nice_nano",
            "reference": "U1", "side": "front",
            "pose": {"at": {"x": 0.0, "y": 0.0}, "rotation": 0.0}
        }))
        .unwrap();
        let mut doc = ProjectDoc::empty("doc", "Doc");
        doc.definitions.push(definition);
        doc.parts.push(part);
        // Outline flush at the USB-C datum: the full-face courtyard sliver past it
        // is the intended fit, not a fabrication blocker.
        let flush = Material::new(&[rect(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 18.034],
            [-20.0, 18.034],
        ])]);
        let findings = check_against(&doc, &flush);
        assert!(
            body_errors(&findings).is_empty(),
            "flush full-face overhang must not block, got {findings:?}"
        );
        // Pull the board edge behind the datum: every pad (y <= 13.55) stays inside
        // and supported, but the recessed body cut now blocks.
        let recessed = Material::new(&[rect(&[
            [-20.0, -20.0],
            [20.0, -20.0],
            [20.0, 15.0],
            [-20.0, 15.0],
        ])]);
        let findings = check_against(&doc, &recessed);
        assert_eq!(body_errors(&findings).len(), 1);
    }
}
