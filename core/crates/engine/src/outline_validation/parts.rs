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
    if !outside.is_empty() {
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
            vec![contour(body)],
            if blocker {
                Severity::Error
            } else {
                Severity::Warning
            },
        );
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
